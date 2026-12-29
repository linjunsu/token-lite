//! Quota fetchers for Claude, Codex (HTTP + read-only `codex app-server` RPC fallback), and Antigravity CLI.
//! Secret tokens are never logged, printed, or echoed in error messages.

use crate::db::{self, LimitWindow, ProviderLimits};
use crate::parsers::{home_dir, parse_ts_ms};
use crate::updater;
use chrono::{Local, TimeZone};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

const MINUTE_MS: i64 = 60_000;
/// Anthropic rate-limits its usage endpoint, so it is asked far less often than the 60s poll...
const CLAUDE_EVERY_MS: i64 = 3 * MINUTE_MS;
/// ...and hardly at all while Claude Code's status line hands over the same numbers for free.
const CLAUDE_EVERY_WITH_SNAPSHOT_MS: i64 = 15 * MINUTE_MS;
const SNAPSHOT_FRESH_MS: i64 = 10 * MINUTE_MS;
/// Waits after a 429: 5, 10, 20, then 30 minutes. The endpoint itself answers `Retry-After: 0`.
const LIMITED_FIRST_MS: i64 = 5 * MINUTE_MS;
const LIMITED_MAX_MS: i64 = 30 * MINUTE_MS;
/// How long a quota stays on screen while its source keeps failing.
const KEEP_LAST_MS: i64 = 120 * MINUTE_MS;
const CLAUDE_PACE_KEY: &str = "claude_quota_pace";
const CODEX_PACE_KEY: &str = "codex_quota_pace";
/// `agy usage` boots a whole agy session, MCP servers included: about 20 processes and 800 MB.
const AGY_EVERY_MS: i64 = 10 * MINUTE_MS;
const AGY_PACE_KEY: &str = "antigravity_quota_pace";
/// Cold `agy usage --json` needs room for a 10s TLS retry plus ~5s MCP/server teardown.
const AGY_CMD_TIMEOUT: Duration = Duration::from_secs(45);
/// Two 15s attempts keep total HTTP budget at 30s while recovering from single-connection proxy drops.
const CODEX_HTTP_ATTEMPT_TIMEOUT_SECS: u64 = 15;
const CODEX_HTTP_MAX_ATTEMPTS: usize = 2;
const CODEX_RPC_TIMEOUT: Duration = Duration::from_secs(20);
/// Minimum interval between automatic read-only `codex app-server` spawns when HTTP keeps failing.
const CODEX_RPC_EVERY_MS: i64 = 3 * MINUTE_MS;
/// `status` of a 429 inside this module; stored as "ok" (last quota kept) or "error".
const LIMITED: &str = "limited";

/// When the Claude endpoint may be asked again. Stored, so restarting the app does not reset it.
#[derive(Debug, Default, Clone, Copy, PartialEq, Serialize, Deserialize)]
struct Pace {
    next_ms: i64,
    strikes: u32,
}

impl Pace {
    /// The refresh button skips the normal interval but never a rate-limit wait.
    fn allows(self, now: i64, manual: bool) -> bool {
        let clock_went_back = self.next_ms - now > LIMITED_MAX_MS;
        now >= self.next_ms || clock_went_back || (manual && self.strikes == 0)
    }

    fn after(self, limited: bool, has_snapshot: bool, now: i64) -> Self {
        if limited {
            let wait = (LIMITED_FIRST_MS << self.strikes.min(3)).min(LIMITED_MAX_MS);
            return Self {
                next_ms: now + wait,
                strikes: self.strikes + 1,
            };
        }
        let every = if has_snapshot { CLAUDE_EVERY_WITH_SNAPSHOT_MS } else { CLAUDE_EVERY_MS };
        Self {
            next_ms: now + every,
            strikes: 0,
        }
    }
}

/// A failed query keeps the last quota on screen, with its real age and the reason, instead of
/// wiping it. Windows that have reset since are dropped: their old numbers mean nothing.
fn keep_last_good(prev: Option<&ProviderLimits>, mut new: ProviderLimits, now: i64) -> ProviderLimits {
    if new.status == LIMITED {
        new.status = "error".into();
    }
    let Some(prev) = prev.filter(|p| {
        new.status == "error"
            && p.status == "ok"
            && !(p.provider == "codex" && p.source == "local")
            && now - p.updated_at_ms <= KEEP_LAST_MS
    }) else {
        return new;
    };
    let mut kept = prev.clone();
    kept.windows.retain(|w| w.reset_at_ms.is_none_or(|r| r > now));
    if kept.windows.is_empty() {
        return new;
    }
    kept.message = new.message;
    kept
}

/// The `rate_limits` Claude Code passes to its status line, saved by the user's status line script
/// as `{"at": <ms>, "rate_limits": {...}}`. They ride along with every reply, so reading them costs
/// no request.
struct Snapshot {
    at_ms: i64,
    windows: Vec<LimitWindow>,
}

fn parse_snapshot(raw: &str, now: i64) -> Option<Snapshot> {
    let v: Value = serde_json::from_str(raw).ok()?;
    let at_ms = v.get("at").and_then(parse_ts_ms)?.min(now);
    let mut windows = claude_windows(v.get("rate_limits")?);
    windows.retain(|w| w.reset_at_ms.is_some_and(|r| r > now));
    (now - at_ms <= SNAPSHOT_FRESH_MS && !windows.is_empty()).then_some(Snapshot { at_ms, windows })
}

fn read_snapshot(home: &Path, now: i64) -> Option<Snapshot> {
    let dir = std::env::var_os("CLAUDE_CONFIG_DIR")
        .filter(|v| !v.is_empty())
        .map_or_else(|| home.join(".claude"), PathBuf::from);
    parse_snapshot(&fs::read_to_string(dir.join("token-lite-rate-limits.json")).ok()?, now)
}

/// Brings `cur` up to date with a snapshot. An idle session re-saves numbers from its last reply, so
/// within one window usage only ever goes up and an older window never replaces a newer one.
fn overlay_provider(provider: &str, cur: Option<ProviderLimits>, snap: Snapshot) -> ProviderLimits {
    let mut out = cur.filter(|c| c.status == "ok").unwrap_or_else(|| ProviderLimits {
        windows: Vec::new(),
        ..err_limits(provider, "local", "ok", "")
    });
    for w in snap.windows {
        match out.windows.iter_mut().find(|o| o.label == w.label) {
            None => out.windows.push(w),
            Some(old) => {
                let expired = old.reset_at_ms.is_some_and(|r| r <= snap.at_ms);
                let shift = w.reset_at_ms.unwrap_or(0) - old.reset_at_ms.unwrap_or(0);
                if expired || shift > 10 * MINUTE_MS || (shift > -10 * MINUTE_MS && w.used_pct > old.used_pct) {
                    *old = w;
                }
            }
        }
    }
    out.message = None;
    out.updated_at_ms = snap.at_ms;
    out
}

fn overlay(cur: Option<ProviderLimits>, snap: Snapshot) -> ProviderLimits {
    overlay_provider("claude", cur, snap)
}

fn agy_bucket_order_and_label(id: &str) -> (u8, String) {
    match id {
        "gemini-weekly" => (0, "Gemini Models · 7 天".into()),
        "gemini-5h" => (1, "Gemini Models · 5 小时".into()),
        "3p-weekly" => (2, "Claude and GPT models · 7 天".into()),
        "3p-5h" => (3, "Claude and GPT models · 5 小时".into()),
        other => {
            let low = other.to_ascii_lowercase();
            let group = if low.starts_with("gemini") {
                "Gemini Models"
            } else if low.starts_with("3p") {
                "Claude and GPT models"
            } else {
                ""
            };
            let period = if low.ends_with("-weekly") || low.ends_with("-7d") {
                "7 天"
            } else if low.ends_with("-5h") || low.ends_with("-session") {
                "5 小时"
            } else {
                ""
            };
            let label = match (group, period) {
                ("", "") => other.to_string(),
                ("", p) => p.to_string(),
                (g, "") => format!("{g} · {other}"),
                (g, p) => format!("{g} · {p}"),
            };
            (4, label)
        }
    }
}

/// Parses the `quota` map that `agy` CLI passes to its status line, saved by
/// `~/.gemini/antigravity-cli/statusline.js` as `{"at": <ms>, "quota": {...}}`.
fn parse_agy_snapshot(raw: &str, now: i64) -> Option<Snapshot> {
    let v: Value = serde_json::from_str(raw).ok()?;
    let at_ms = v.get("at").and_then(parse_ts_ms)?.min(now);
    if now - at_ms > SNAPSHOT_FRESH_MS {
        return None;
    }
    let map = v.get("quota")?.as_object()?;
    let mut keyed: Vec<(u8, String, LimitWindow)> = Vec::new();
    for (id, b) in map {
        if b.get("disabled").and_then(|x| x.as_bool()) == Some(true) {
            continue;
        }
        let Some(rem_frac) = b.get("remaining_fraction").and_then(|x| x.as_f64()) else {
            continue;
        };
        if !rem_frac.is_finite() {
            continue;
        }
        let used_pct = (1.0 - rem_frac.clamp(0.0, 1.0)) * 100.0;
        let reset_at_ms = b
            .get("reset_time")
            .and_then(parse_ts_ms)
            .or_else(|| {
                b.get("reset_in_seconds")
                    .and_then(|x| x.as_i64())
                    .filter(|&s| s > 0)
                    .map(|s| at_ms.saturating_add(s.saturating_mul(1000)))
            });
        if reset_at_ms.is_some_and(|r| r <= now) {
            continue;
        }
        let (order, label) = agy_bucket_order_and_label(id);
        let win = make_window(&label, used_pct, reset_at_ms);
        keyed.push((order, label, win));
    }
    keyed.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    let windows: Vec<LimitWindow> = keyed.into_iter().map(|(_, _, w)| w).collect();
    (!windows.is_empty()).then_some(Snapshot { at_ms, windows })
}

fn read_agy_snapshot(home: &Path, now: i64) -> Option<Snapshot> {
    let path = home
        .join(".gemini")
        .join("antigravity-cli")
        .join("token-lite-quota.json");
    parse_agy_snapshot(&fs::read_to_string(path).ok()?, now)
}

/// Independent HTTP (429) and RPC (subprocess) pacing for Codex so idle CPU stays ~0%
/// and a broken CLI / offline network never spawns `codex app-server` every 60 seconds.
#[derive(Debug, Default, Clone, Copy, PartialEq, Serialize, Deserialize)]
struct CodexPace {
    #[serde(default)]
    http_next_ms: i64,
    #[serde(default)]
    http_strikes: u32,
    #[serde(default)]
    rpc_next_ms: i64,
    #[serde(default)]
    rpc_strikes: u32,
}

impl CodexPace {
    fn allows_http(self, now: i64) -> bool {
        let clock_went_back = self.http_next_ms - now > LIMITED_MAX_MS;
        now >= self.http_next_ms || clock_went_back
    }

    fn allows_rpc(self, now: i64, manual: bool) -> bool {
        let clock_went_back = self.rpc_next_ms - now > LIMITED_MAX_MS;
        now >= self.rpc_next_ms || clock_went_back || manual
    }

    fn after_http_ok() -> Self {
        Self::default()
    }

    fn after_http_limited(self, now: i64) -> Self {
        let wait = (LIMITED_FIRST_MS << self.http_strikes.min(3)).min(LIMITED_MAX_MS);
        Self {
            http_next_ms: now + wait,
            http_strikes: self.http_strikes + 1,
            ..self
        }
    }

    fn after_rpc_ok(self, now: i64) -> Self {
        Self {
            http_next_ms: 0,
            http_strikes: 0,
            rpc_next_ms: now + CODEX_RPC_EVERY_MS,
            rpc_strikes: 0,
        }
    }

    fn after_rpc_fail(self, now: i64) -> Self {
        let wait = (LIMITED_FIRST_MS << self.rpc_strikes.min(3)).min(LIMITED_MAX_MS);
        Self {
            rpc_next_ms: now + wait,
            rpc_strikes: self.rpc_strikes + 1,
            ..self
        }
    }
}

/// Decides whether `agy` may be started now. `None` means it was left alone and the stored quota
/// still stands. While an active `agy` session is saving fresh status-line snapshots, automatic polls
/// reuse them directly without spawning the heavy `agy usage --json` subprocess.
fn resolve_agy_with(
    prev: Option<&ProviderLimits>,
    pace: Pace,
    snap: Option<Snapshot>,
    manual: bool,
    now: i64,
    fetch: impl FnOnce() -> ProviderLimits,
) -> Option<(ProviderLimits, Pace)> {
    if !manual {
        if let Some(s) = snap {
            let next = Pace {
                next_ms: now + AGY_EVERY_MS,
                strikes: 0,
            };
            return Some((overlay_provider("antigravity", prev.cloned(), s), next));
        }
    }
    let clock_went_back = pace.next_ms - now > LIMITED_MAX_MS;
    let just_reset = pace.strikes == 0
        && prev.is_some_and(|p| {
            let since_last = |r: i64| r > p.updated_at_ms && r <= now;
            p.windows.iter().any(|w| w.reset_at_ms.is_some_and(since_last))
        });
    let due = now >= pace.next_ms || clock_went_back || just_reset || prev.is_none();
    if !due && !manual {
        return None;
    }
    let new = fetch();
    let failed = new.status == "error";
    let next = if failed {
        pace.after(true, false, now)
    } else {
        Pace {
            next_ms: now + AGY_EVERY_MS,
            strikes: 0,
        }
    };
    let mut lim = keep_last_good(prev, new, now);
    if failed {
        if let Some(s) = snap {
            lim = overlay_provider("antigravity", Some(lim), s);
        }
    }
    Some((lim, next))
}

fn fetch_claude_step(
    home: &Path,
    prev: Option<&ProviderLimits>,
    pace: Pace,
    manual: bool,
) -> (Option<ProviderLimits>, Option<Pace>) {
    let now = now_ms();
    let snap = read_snapshot(home, now);
    let mut cur = prev.cloned();
    let mut next_pace = None;
    if pace.allows(now, manual) {
        let mut new = fetch_claude(home);
        let limited = new.status == LIMITED;
        let next = pace.after(limited, snap.is_some(), now);
        next_pace = Some(next);
        if let Some(t) = Local.timestamp_millis_opt(next.next_ms).single().filter(|_| limited) {
            new.message = Some(format!("Claude 额度接口限流，{} 再查", t.format("%H:%M")));
        }
        cur = Some(keep_last_good(prev, new, now));
    }
    let lim = match snap {
        Some(s) => Some(overlay(cur, s)),
        None => cur,
    };
    (lim, next_pace)
}

/// Refreshes every provider that is due in parallel and stores the results.
pub fn refresh(conn: &Connection, manual: bool) -> Vec<ProviderLimits> {
    let Some(home) = home_dir() else {
        return Vec::new();
    };
    let stored = db::load_limits(conn);
    let prev_claude = stored.iter().find(|p| p.provider == "claude").cloned();
    let prev_codex = stored.iter().find(|p| p.provider == "codex").cloned();
    let prev_agy = stored.iter().find(|p| p.provider == "antigravity").cloned();
    let claude_pace: Pace = db::get_meta(conn, CLAUDE_PACE_KEY)
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    let codex_pace: CodexPace = db::get_meta(conn, CODEX_PACE_KEY)
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();

    let agy_pace: Pace = db::get_meta(conn, AGY_PACE_KEY)
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();

    let (claude_res, codex_res, agy_res) = std::thread::scope(|s| {
        let h_claude = s.spawn(|| fetch_claude_step(&home, prev_claude.as_ref(), claude_pace, manual));
        let h_codex = s.spawn(|| fetch_codex_step(&home, prev_codex.as_ref(), codex_pace, manual));
        let agy_now = now_ms();
        let agy_snap = read_agy_snapshot(&home, agy_now);
        let agy = resolve_agy_with(prev_agy.as_ref(), agy_pace, agy_snap, manual, agy_now, || {
            fetch_antigravity(&home)
        });
        let claude = h_claude.join().unwrap_or((prev_claude.clone(), None));
        let codex = h_codex.join().unwrap_or_else(|_| {
            (
                keep_last_good(
                    prev_codex.as_ref(),
                    err_limits("codex", "oauth", "error", "Codex 额度查询失败"),
                    now_ms(),
                ),
                None,
            )
        });
        (claude, codex, agy)
    });

    if let Some(next) = claude_res.1 {
        if let Ok(txt) = serde_json::to_string(&next) {
            let _ = db::set_meta(conn, CLAUDE_PACE_KEY, &txt);
        }
    }
    if let Some(next) = codex_res.1 {
        if let Ok(txt) = serde_json::to_string(&next) {
            let _ = db::set_meta(conn, CODEX_PACE_KEY, &txt);
        }
    }

    let mut out = Vec::new();
    let mut put = |lim: ProviderLimits| {
        let _ = db::save_limits(conn, &lim);
        out.push(lim);
    };
    if let Some(claude) = claude_res.0 {
        put(claude);
    }
    put(codex_res.0);
    if let Some((agy, next)) = agy_res {
        if let Ok(txt) = serde_json::to_string(&next) {
            let _ = db::set_meta(conn, AGY_PACE_KEY, &txt);
        }
        put(agy);
    }
    out
}

fn now_ms() -> i64 {
    Local::now().timestamp_millis()
}

fn err_limits(provider: &str, source: &str, status: &str, msg: impl Into<String>) -> ProviderLimits {
    ProviderLimits {
        provider: provider.to_string(),
        source: source.to_string(),
        status: status.to_string(),
        message: Some(msg.into()),
        updated_at_ms: now_ms(),
        windows: Vec::new(),
    }
}

fn make_window(label: &str, used_pct_raw: f64, reset_at_ms: Option<i64>) -> LimitWindow {
    let used = used_pct_raw.clamp(0.0, 100.0);
    let rem = (100.0 - used).clamp(0.0, 100.0);
    LimitWindow {
        label: label.to_string(),
        remaining_pct: (rem * 10.0).round() / 10.0,
        used_pct: (used * 10.0).round() / 10.0,
        reset_at_ms,
    }
}

#[cfg(target_os = "macos")]
fn read_macos_keychain(service: &str) -> Option<String> {
    let out = Command::new("/usr/bin/security")
        .args(["find-generic-password", "-s", service, "-w"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!text.is_empty()).then_some(text)
}

#[cfg(not(target_os = "macos"))]
fn read_macos_keychain(_service: &str) -> Option<String> {
    None
}

fn claude_keychain_services(custom_config_dir: Option<&Path>) -> Vec<String> {
    let mut services = Vec::new();
    if let Some(dir) = custom_config_dir {
        let canonical = fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
        let hash = hex::encode(Sha256::digest(canonical.to_string_lossy().as_bytes()));
        services.push(format!("Claude Code-credentials-{}", &hash[..8]));
    }
    services.push("Claude Code-credentials".to_string());
    services
}

fn extract_claude_access_token(raw: &str) -> Option<String> {
    let val = serde_json::from_str::<Value>(raw).ok()?;
    val.get("claudeAiOauth")
        .or_else(|| val.get("oauth"))
        .unwrap_or(&val)
        .get("accessToken")
        .and_then(|x| x.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn read_claude_access_token(home: &Path) -> Result<String, (&'static str, &'static str)> {
    let custom_dir = std::env::var_os("CLAUDE_CONFIG_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);
    // On macOS, Claude Code keeps durable OAuth credentials in Keychain and may leave stale files behind.
    if cfg!(target_os = "macos") {
        for svc in claude_keychain_services(custom_dir.as_deref()) {
            if let Some(raw) = read_macos_keychain(&svc) {
                if let Some(tok) = extract_claude_access_token(&raw) {
                    return Ok(tok);
                }
            }
        }
    }
    let mut candidates = Vec::new();
    if let Some(dir) = custom_dir {
        candidates.push(dir.join(".credentials.json"));
    }
    candidates.push(home.join(".claude").join(".credentials.json"));
    candidates.push(home.join(".config").join("claude").join(".credentials.json"));

    let mut saw_file = false;
    for p in candidates {
        if let Ok(raw) = fs::read_to_string(&p) {
            saw_file = true;
            if let Some(tok) = extract_claude_access_token(&raw) {
                return Ok(tok);
            }
        }
    }
    if saw_file {
        Err(("unavailable", "Claude 未登录或令牌缺失"))
    } else {
        Err(("unavailable", "未找到 Claude 登录凭据"))
    }
}

/// Windows of a usage response or of a status line `rate_limits` object.
fn claude_windows(body: &Value) -> Vec<LimitWindow> {
    let mut windows = Vec::new();
    for (key, label) in [("five_hour", "5 小时窗口"), ("seven_day", "7 天窗口")] {
        if let Some(w) = body.get(key).or_else(|| {
            if key == "five_hour" {
                body.get("fiveHour")
            } else {
                body.get("sevenDay")
            }
        }) {
            let used = w
                .get("used_percent")
                .or_else(|| w.get("used_percentage"))
                .or_else(|| w.get("usedPercent"))
                .or_else(|| w.get("utilization"))
                .or_else(|| w.get("percent"))
                .and_then(|x| x.as_f64());
            if let Some(u) = used {
                let reset = w
                    .get("resets_at")
                    .or_else(|| w.get("resetsAt"))
                    .and_then(parse_ts_ms);
                windows.push(make_window(label, u, reset));
            }
        }
    }
    // Weekly limits of their own for single models, on top of the one for all of them.
    let scoped = body.get("limits").and_then(|l| l.as_array()).into_iter().flatten();
    for l in scoped.filter(|l| l.get("kind").and_then(|k| k.as_str()) == Some("weekly_scoped")) {
        let model = l.pointer("/scope/model/display_name").and_then(|n| n.as_str());
        let used = l.get("percent_precise").or_else(|| l.get("percent")).and_then(|x| x.as_f64());
        if let (Some(model), Some(used)) = (model, used) {
            let reset = l.get("resets_at").and_then(parse_ts_ms);
            windows.push(make_window(&format!("{model} · 7 天"), used, reset));
        }
    }
    windows
}

fn fetch_claude(home: &Path) -> ProviderLimits {
    let access_token = match read_claude_access_token(home) {
        Ok(t) => t,
        Err((status, msg)) => return err_limits("claude", "oauth", status, msg),
    };

    let url = "https://api.anthropic.com/api/oauth/usage?cedar_ember=1";
    let agent = updater::build_http_agent(url, 12);
    let resp = agent
        .get(url)
        .set("Authorization", &format!("Bearer {access_token}"))
        .set("anthropic-beta", "oauth-2025-04-20")
        .set("Accept", "application/json")
        .set("User-Agent", "claude-cli/2.1.280 (external, cli)")
        .call();

    let body = match resp {
        Ok(r) => match r.into_json::<Value>() {
            Ok(j) => j,
            Err(_) => return err_limits("claude", "oauth", "error", "Claude 额度响应解析失败"),
        },
        Err(ureq::Error::Status(401 | 403, _)) => {
            return err_limits("claude", "oauth", "error", "Claude 登录已过期");
        }
        Err(ureq::Error::Status(429, _)) => {
            return err_limits("claude", "oauth", LIMITED, "Claude 额度接口限流");
        }
        Err(_) => {
            return err_limits("claude", "oauth", "error", "Claude 额度查询失败");
        }
    };

    let windows = claude_windows(&body);
    if windows.is_empty() {
        return err_limits("claude", "oauth", "unavailable", "Claude 暂无可用额度窗口");
    }

    ProviderLimits {
        provider: "claude".into(),
        source: "oauth".into(),
        status: "ok".into(),
        message: None,
        updated_at_ms: now_ms(),
        windows,
    }
}

fn codex_base_url(codex_home: &Path) -> String {
    let cfg = codex_home.join("config.toml");
    if let Ok(text) = fs::read_to_string(cfg) {
        for line in text.lines() {
            let clean = line.split('#').next().unwrap_or("").trim();
            if let Some(rest) = clean.strip_prefix("chatgpt_base_url") {
                if let Some((_, val)) = rest.split_once('=') {
                    let mut u = val
                        .trim()
                        .trim_matches('"')
                        .trim_matches('\'')
                        .trim_end_matches('/')
                        .to_string();
                    if !u.is_empty() {
                        if u.eq_ignore_ascii_case("https://chatgpt.com")
                            || u.eq_ignore_ascii_case("https://chat.openai.com")
                        {
                            u.push_str("/backend-api");
                        }
                        return u;
                    }
                }
            }
        }
    }
    "https://chatgpt.com/backend-api".to_string()
}

fn window_label_from_minutes(mins: Option<f64>, fallback: &str) -> String {
    match mins.unwrap_or(0.0).round() as i64 {
        290..=310 => "5 小时窗口".to_string(),
        1400..=1500 => "每日窗口".to_string(),
        9900..=10300 => "7 天窗口".to_string(),
        42000..=45000 => "月度窗口".to_string(),
        _ => fallback.to_string(),
    }
}

#[derive(Debug, Clone, PartialEq)]
enum CodexHttpError {
    NotConfigured(String),
    Unauthorized(String),
    RateLimited,
    Transient(String),
}

#[derive(Debug, Clone, PartialEq)]
enum CodexRpcError {
    NotConfigured(String),
    Transport(String),
    Failed(String),
}

#[derive(Debug, Clone, PartialEq)]
struct CodexAuthContext {
    access_token: String,
    account_id: Option<String>,
    is_fedramp: bool,
}

fn format_clock_hm(ts_ms: i64) -> Option<String> {
    Local
        .timestamp_millis_opt(ts_ms)
        .single()
        .map(|t| t.format("%H:%M").to_string())
}

fn rate_limited_msg(next_ms: i64) -> String {
    match format_clock_hm(next_ms) {
        Some(hm) => format!("Codex 额度接口限流，{hm} 再查"),
        None => "Codex 额度接口限流".to_string(),
    }
}

/// Pure Codex quota resolution state machine (OAuth HTTP -> optional read-only RPC fallback ->
/// post-401 HTTP retry -> keep_last_good), decoupled from I/O for deterministic testing.
fn resolve_codex_with<FH, FR>(
    prev: Option<&ProviderLimits>,
    pace: CodexPace,
    manual: bool,
    now: i64,
    mut fetch_http: FH,
    mut fetch_rpc: FR,
) -> (ProviderLimits, Option<CodexPace>)
where
    FH: FnMut() -> Result<ProviderLimits, CodexHttpError>,
    FR: FnMut() -> Result<ProviderLimits, CodexRpcError>,
{
    if !pace.allows_http(now) {
        let err = err_limits("codex", "oauth", "error", rate_limited_msg(pace.http_next_ms));
        return (keep_last_good(prev, err, now), None);
    }

    match fetch_http() {
        Ok(lim) => {
            let next = CodexPace::after_http_ok();
            let changed = (next != pace).then_some(next);
            (lim, changed)
        }
        Err(CodexHttpError::RateLimited) => {
            let next = pace.after_http_limited(now);
            let err = err_limits("codex", "oauth", "error", rate_limited_msg(next.http_next_ms));
            (keep_last_good(prev, err, now), Some(next))
        }
        Err(http_err) => {
            let is_unauthorized = matches!(http_err, CodexHttpError::Unauthorized(_));
            let is_not_configured = matches!(http_err, CodexHttpError::NotConfigured(_));
            let http_msg = match &http_err {
                CodexHttpError::NotConfigured(m)
                | CodexHttpError::Unauthorized(m)
                | CodexHttpError::Transient(m) => m.clone(),
                CodexHttpError::RateLimited => unreachable!(),
            };

            if pace.allows_rpc(now, manual) {
                match fetch_rpc() {
                    Ok(rpc_lim) => {
                        if is_unauthorized {
                            if let Ok(fresh_http) = fetch_http() {
                                let next = CodexPace::after_http_ok();
                                let changed = (next != pace).then_some(next);
                                return (fresh_http, changed);
                            }
                        }
                        let next = pace.after_rpc_ok(now);
                        return (rpc_lim, Some(next));
                    }
                    Err(rpc_err) => {
                        let next = pace.after_rpc_fail(now);
                        let (status, msg) = match (&http_err, rpc_err) {
                            (CodexHttpError::NotConfigured(_), CodexRpcError::NotConfigured(_))
                            | (CodexHttpError::NotConfigured(_), CodexRpcError::Transport(_))
                            | (CodexHttpError::NotConfigured(_), CodexRpcError::Failed(_)) => {
                                ("unavailable", http_msg)
                            }
                            _ => ("error", http_msg),
                        };
                        let err = err_limits("codex", "oauth", status, msg);
                        return (keep_last_good(prev, err, now), Some(next));
                    }
                }
            }

            let status = if is_not_configured { "unavailable" } else { "error" };
            let err = err_limits("codex", "oauth", status, http_msg);
            (keep_last_good(prev, err, now), None)
        }
    }
}

fn fetch_codex_step(
    home: &Path,
    prev: Option<&ProviderLimits>,
    pace: CodexPace,
    manual: bool,
) -> (ProviderLimits, Option<CodexPace>) {
    let codex_home = std::env::var_os("CODEX_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".codex"));
    let now = now_ms();
    resolve_codex_with(
        prev,
        pace,
        manual,
        now,
        || fetch_codex_http(&codex_home),
        || fetch_codex_rpc(home, &codex_home),
    )
}

fn decode_base64url(input: &str) -> Option<Vec<u8>> {
    let mut vals = Vec::with_capacity(input.len());
    for b in input.bytes() {
        let v = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'-' | b'+' => 62,
            b'_' | b'/' => 63,
            b'=' => continue,
            _ => return None,
        };
        vals.push(v);
    }
    let mut out = Vec::with_capacity(vals.len() * 3 / 4);
    let mut i = 0;
    while i + 1 < vals.len() {
        let a = vals[i];
        let b = vals[i + 1];
        out.push((a << 2) | (b >> 4));
        if i + 2 < vals.len() {
            let c = vals[i + 2];
            out.push((b << 4) | (c >> 2));
            if i + 3 < vals.len() {
                let d = vals[i + 3];
                out.push((c << 6) | d);
            }
        }
        i += 4;
    }
    Some(out)
}

fn decode_jwt_payload(token: &str) -> Option<Value> {
    let payload_b64 = token.split('.').nth(1)?;
    let bytes = decode_base64url(payload_b64)?;
    serde_json::from_slice::<Value>(&bytes).ok()
}

fn extract_codex_auth(raw: &str) -> Option<CodexAuthContext> {
    let val: Value = serde_json::from_str(raw).ok()?;
    let tokens = val.get("tokens").unwrap_or(&val);
    let pick_str = |obj: &Value, keys: &[&str]| -> Option<String> {
        keys.iter()
            .find_map(|k| obj.get(*k).and_then(|x| x.as_str()))
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };
    let access_token = pick_str(tokens, &["access_token", "accessToken"])
        .or_else(|| pick_str(&val, &["access_token", "accessToken"]))?;
    let stored_aid = pick_str(tokens, &["account_id", "accountId"])
        .or_else(|| pick_str(&val, &["account_id", "accountId"]));

    let id_tok = pick_str(tokens, &["id_token", "idToken"])
        .or_else(|| pick_str(&val, &["id_token", "idToken"]));
    let claims = id_tok.as_deref().and_then(decode_jwt_payload);
    let nested = claims.as_ref().and_then(|c| {
        c.get("https://api.openai.com/auth")
            .or_else(|| c.get("https://api.openai.com/profile"))
    });
    let claimed_aid = claims
        .as_ref()
        .and_then(|c| pick_str(c, &["chatgpt_account_id"]))
        .or_else(|| nested.and_then(|n| pick_str(n, &["chatgpt_account_id"])));
    let claimed_fedramp = nested
        .and_then(|n| n.get("chatgpt_account_is_fedramp").and_then(|x| x.as_bool()))
        .or_else(|| {
            claims
                .as_ref()
                .and_then(|c| c.get("chatgpt_account_is_fedramp").and_then(|x| x.as_bool()))
        })
        .unwrap_or(false);

    let account_id = stored_aid.or_else(|| claimed_aid.clone());
    let is_fedramp = claimed_fedramp
        && account_id
            .as_deref()
            .zip(claimed_aid.as_deref())
            .is_some_and(|(a, b)| a.eq_ignore_ascii_case(b));

    Some(CodexAuthContext {
        access_token,
        account_id,
        is_fedramp,
    })
}

fn parse_codex_window(w: &Value, default_lbl: &str) -> Option<LimitWindow> {
    let used = w
        .get("used_percent")
        .or_else(|| w.get("usedPercent"))
        .and_then(|x| x.as_f64())?;
    let mins = w
        .get("limit_window_seconds")
        .or_else(|| w.get("limitWindowSeconds"))
        .and_then(|x| x.as_f64())
        .map(|s| s / 60.0)
        .or_else(|| {
            w.get("windowDurationMins")
                .or_else(|| w.get("window_duration_mins"))
                .or_else(|| w.get("window_minutes"))
                .and_then(|x| x.as_f64())
        });
    let reset = w
        .get("reset_at")
        .or_else(|| w.get("resetAt"))
        .or_else(|| w.get("resets_at"))
        .or_else(|| w.get("resetsAt"))
        .and_then(parse_ts_ms);
    Some(make_window(&window_label_from_minutes(mins, default_lbl), used, reset))
}

fn parse_codex_snapshot_windows(snapshot: &Value) -> Vec<LimitWindow> {
    let mut windows = Vec::new();
    for (keys, default_lbl) in [
        (&["primary_window", "primaryWindow", "primary"][..], "主窗口"),
        (&["secondary_window", "secondaryWindow", "secondary"][..], "次窗口"),
    ] {
        let Some(w) = keys.iter().find_map(|k| snapshot.get(*k)) else {
            continue;
        };
        if let Some(win) = parse_codex_window(w, default_lbl) {
            windows.push(win);
        }
    }
    windows
}

fn parse_codex_http_windows(body: &Value) -> Vec<LimitWindow> {
    let rl = body
        .get("rate_limit")
        .or_else(|| body.get("rateLimit"))
        .or_else(|| body.get("rate_limits"))
        .or_else(|| body.get("rateLimits"))
        .unwrap_or(&Value::Null);
    parse_codex_snapshot_windows(rl)
}

fn fetch_codex_http(codex_home: &Path) -> Result<ProviderLimits, CodexHttpError> {
    let auth_path = codex_home.join("auth.json");
    let creds = fs::read_to_string(&auth_path)
        .ok()
        .and_then(|raw| extract_codex_auth(&raw))
        .or_else(|| {
            if cfg!(target_os = "macos") {
                read_macos_keychain("Codex Auth").and_then(|raw| extract_codex_auth(&raw))
            } else {
                None
            }
        });
    let Some(ctx) = creds else {
        return Err(CodexHttpError::NotConfigured("未找到 Codex 登录凭据".to_string()));
    };

    let base = codex_base_url(codex_home);
    let path = if base.contains("/backend-api") {
        "/wham/usage"
    } else {
        "/api/codex/usage"
    };
    let full_url = format!("{base}{path}");
    let ua = format!("token-lite/{}", updater::CURRENT_VERSION);

    let mut body: Option<Value> = None;
    let mut last_err = CodexHttpError::Transient("Codex 额度查询超时或失败".into());
    for attempt in 0..CODEX_HTTP_MAX_ATTEMPTS {
        let agent = updater::build_http_agent(&full_url, CODEX_HTTP_ATTEMPT_TIMEOUT_SECS);
        let mut req = agent
            .get(&full_url)
            .set("Authorization", &format!("Bearer {}", ctx.access_token))
            .set("Accept", "application/json")
            .set("User-Agent", &ua);
        if let Some(ref aid) = ctx.account_id {
            req = req.set("chatgpt-account-id", aid);
        }
        if ctx.is_fedramp {
            req = req.set("x-openai-fedramp", "true");
        }
        match req.call() {
            Ok(r) => {
                body = Some(
                    r.into_json::<Value>()
                        .map_err(|_| CodexHttpError::Transient("Codex 额度响应解析失败".to_string()))?,
                );
                break;
            }
            Err(ureq::Error::Status(401 | 403, _)) => {
                return Err(CodexHttpError::Unauthorized("Codex 登录已过期".into()));
            }
            Err(ureq::Error::Status(429, _)) => return Err(CodexHttpError::RateLimited),
            Err(ureq::Error::Status(code, _)) => {
                last_err = CodexHttpError::Transient(format!("Codex 额度接口异常 ({code})"));
                let retryable = code == 408 || code >= 500;
                if !retryable || attempt + 1 >= CODEX_HTTP_MAX_ATTEMPTS {
                    return Err(last_err);
                }
            }
            Err(_) => {
                last_err = CodexHttpError::Transient("Codex 额度查询超时或失败".into());
                if attempt + 1 >= CODEX_HTTP_MAX_ATTEMPTS {
                    return Err(last_err);
                }
            }
        }
    }
    let body = body.ok_or(last_err)?;

    let windows = parse_codex_http_windows(&body);
    if windows.is_empty() {
        return Err(CodexHttpError::Transient("Codex 暂无可用额度窗口".into()));
    }
    Ok(ProviderLimits {
        provider: "codex".into(),
        source: "oauth".into(),
        status: "ok".into(),
        message: None,
        updated_at_ms: now_ms(),
        windows,
    })
}

/// Parses `account/rateLimits/read` JSON-RPC result into windows, following the canonical
/// `codex` bucket first and falling back to unambiguous alternate buckets only when absent.
fn parse_codex_rpc_windows(result: &Value) -> Vec<LimitWindow> {
    let by_id = result
        .get("rateLimitsByLimitId")
        .or_else(|| result.get("rate_limits_by_limit_id"))
        .and_then(|v| v.as_object());
    if let Some(map) = by_id {
        if let Some(codex_snap) = map.get("codex") {
            return parse_codex_snapshot_windows(codex_snap);
        }
    }
    if let Some(direct) = result.get("rateLimits").or_else(|| result.get("rate_limits")) {
        let wins = parse_codex_snapshot_windows(direct);
        if !wins.is_empty() {
            return wins;
        }
    }
    if let Some(map) = by_id {
        let mut parsed: Vec<Vec<LimitWindow>> = map
            .iter()
            .filter(|(k, _)| k.as_str() != "codex")
            .map(|(_, v)| parse_codex_snapshot_windows(v))
            .filter(|w| !w.is_empty())
            .collect();
        if parsed.len() == 1 {
            return parsed.remove(0);
        }
        if parsed.len() > 1 {
            let first = &parsed[0];
            let all_same = parsed.iter().skip(1).all(|w| {
                w.len() == first.len()
                    && w.iter().zip(first.iter()).all(|(a, b)| {
                        a.label == b.label
                            && (a.used_pct - b.used_pct).abs() < 1e-6
                            && a.reset_at_ms == b.reset_at_ms
                    })
            });
            if all_same {
                return parsed.remove(0);
            }
        }
    }
    Vec::new()
}

#[cfg(windows)]
fn parse_windows_codex_pkg_version(name: &str) -> Vec<u32> {
    let Some(rest) = name.strip_prefix("OpenAI.Codex_") else {
        return Vec::new();
    };
    let ver = rest.split('_').next().unwrap_or("");
    ver.split('.').filter_map(|p| p.parse::<u32>().ok()).collect()
}

#[cfg(windows)]
fn find_npm_native_codex_exes(appdata: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let scope = appdata
        .join("npm")
        .join("node_modules")
        .join("@openai")
        .join("codex")
        .join("node_modules")
        .join("@openai");
    let Ok(rd) = fs::read_dir(&scope) else {
        return out;
    };
    for ent in rd.flatten() {
        let name = ent.file_name().to_string_lossy().to_ascii_lowercase();
        if !name.starts_with("codex-win32-") {
            continue;
        }
        let vendor = ent.path().join("vendor");
        let Ok(vrd) = fs::read_dir(&vendor) else {
            continue;
        };
        for vent in vrd.flatten() {
            for sub in ["bin", "codex"] {
                let exe = vent.path().join(sub).join("codex.exe");
                if exe.is_file() {
                    out.push(exe);
                }
            }
        }
    }
    out
}

fn find_codex_candidates(home: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut push_unique = |p: PathBuf| {
        if p.is_file() && !out.iter().any(|x| x == &p) {
            out.push(p);
        }
    };

    #[cfg(windows)]
    {
        if let Some(appdata) = std::env::var_os("APPDATA").map(PathBuf::from) {
            for exe in find_npm_native_codex_exes(&appdata) {
                push_unique(exe);
            }
        }
        if let Some(local) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) {
            push_unique(local.join("Programs").join("Codex").join("resources").join("codex.exe"));
            push_unique(local.join("OpenAI").join("Codex").join("bin").join("codex.exe"));
        }
        for env_key in ["PROGRAMFILES", "ProgramW6432", "PROGRAMFILES(X86)"] {
            let Some(root) = std::env::var_os(env_key).map(PathBuf::from) else {
                continue;
            };
            push_unique(root.join("Codex").join("resources").join("codex.exe"));
            let appx = root.join("WindowsApps");
            if let Ok(rd) = fs::read_dir(&appx) {
                let mut pkgs: Vec<(Vec<u32>, PathBuf)> = rd
                    .flatten()
                    .filter_map(|e| {
                        let name = e.file_name().to_string_lossy().to_string();
                        if !name.starts_with("OpenAI.Codex_") {
                            return None;
                        }
                        Some((parse_windows_codex_pkg_version(&name), e.path()))
                    })
                    .collect();
                pkgs.sort_by(|a, b| b.0.cmp(&a.0));
                for (_, dir) in pkgs {
                    push_unique(dir.join("app").join("resources").join("codex.exe"));
                }
            }
        }
        if let Some(path_var) = std::env::var_os("PATH") {
            for d in std::env::split_paths(&path_var) {
                push_unique(d.join("codex.exe"));
            }
            for d in std::env::split_paths(&path_var) {
                push_unique(d.join("codex.cmd"));
            }
        }
        if let Some(local) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) {
            push_unique(local.join("Microsoft").join("WindowsApps").join("codex.exe"));
        }
        if let Some(appdata) = std::env::var_os("APPDATA").map(PathBuf::from) {
            push_unique(appdata.join("npm").join("codex.cmd"));
        }
        push_unique(home.join(".bun").join("bin").join("codex.exe"));
    }

    #[cfg(not(windows))]
    {
        for p in [
            "/Applications/Codex.app/Contents/Resources/codex",
            "/Applications/ChatGPT.app/Contents/Resources/codex-cli/bin/codex",
            "/Applications/ChatGPT.app/Contents/Resources/codex",
        ] {
            push_unique(PathBuf::from(p));
        }
        if let Some(path_var) = std::env::var_os("PATH") {
            for d in std::env::split_paths(&path_var) {
                push_unique(d.join("codex"));
            }
        }
        for d in [
            home.join(".npm-global").join("bin"),
            home.join(".bun").join("bin"),
            home.join(".local").join("bin"),
            PathBuf::from("/opt/homebrew/bin"),
            PathBuf::from("/usr/local/bin"),
        ] {
            push_unique(d.join("codex"));
        }
    }

    out
}

struct ChildGuard {
    child: Child,
    kill_tree: bool,
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        #[cfg(windows)]
        if self.kill_tree {
            let root = std::env::var_os("SystemRoot")
                .or_else(|| std::env::var_os("windir"))
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
            let taskkill = root.join("System32").join("taskkill.exe");
            let mut cmd = Command::new(taskkill);
            cmd.args(["/pid", &self.child.id().to_string(), "/t", "/f"])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .creation_flags(CREATE_NO_WINDOW);
            let _ = cmd.status();
        }
        #[cfg(not(windows))]
        let _ = self.kill_tree;
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn recv_rpc_response(
    rx: &mpsc::Receiver<String>,
    want_id: u64,
    deadline: Instant,
    transport_on_io: bool,
) -> Result<Value, CodexRpcError> {
    let io_err = |msg: &str| {
        if transport_on_io {
            CodexRpcError::Transport(msg.into())
        } else {
            CodexRpcError::Failed(msg.into())
        }
    };
    loop {
        let Some(rem) = deadline.checked_duration_since(Instant::now()) else {
            return Err(io_err("Codex CLI 响应超时"));
        };
        let line = match rx.recv_timeout(rem) {
            Ok(l) => l,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                return Err(io_err("Codex CLI 响应超时"));
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                return Err(io_err("Codex CLI 提前退出"));
            }
        };
        let Ok(msg) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if msg.get("id").and_then(|v| v.as_u64()) != Some(want_id) {
            continue;
        }
        if let Some(err) = msg.get("error") {
            let text = err
                .get("message")
                .and_then(|m| m.as_str())
                .unwrap_or("Codex CLI 返回错误");
            let low = text.to_ascii_lowercase();
            if low.contains("not logged in")
                || low.contains("not authenticated")
                || low.contains("no account")
                || low.contains("not configured")
            {
                return Err(CodexRpcError::NotConfigured("未找到 Codex 登录凭据".into()));
            }
            return Err(CodexRpcError::Failed(text.to_string()));
        }
        return Ok(msg.get("result").cloned().unwrap_or(Value::Null));
    }
}

fn run_codex_rpc_command(exe: &Path, codex_home: &Path) -> Result<ProviderLimits, CodexRpcError> {
    let is_cmd_shim = cfg!(windows)
        && exe
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("cmd") || e.eq_ignore_ascii_case("bat"));
    let mut cmd = if is_cmd_shim {
        let mut c = Command::new("cmd.exe");
        c.args(["/d", "/s", "/c"]);
        c.arg(exe);
        c.args(["-s", "read-only", "-a", "never", "app-server"]);
        c
    } else {
        let mut c = Command::new(exe);
        c.args(["-s", "read-only", "-a", "never", "app-server"]);
        c
    };
    cmd.current_dir(std::env::temp_dir())
        .env("CODEX_HOME", codex_home)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let child = cmd
        .spawn()
        .map_err(|_| CodexRpcError::Transport("无法启动 Codex CLI".into()))?;
    let mut guard = ChildGuard {
        child,
        kill_tree: is_cmd_shim,
    };
    let mut stdin = guard
        .child
        .stdin
        .take()
        .ok_or_else(|| CodexRpcError::Transport("无法连接 Codex CLI".into()))?;
    let stdout = guard
        .child
        .stdout
        .take()
        .ok_or_else(|| CodexRpcError::Transport("无法读取 Codex CLI 输出".into()))?;

    let (tx, rx) = mpsc::channel::<String>();
    std::thread::spawn(move || {
        let reader = BufReader::new(stdout);
        for line in reader.lines().map_while(Result::ok) {
            let t = line.trim();
            if !t.is_empty() && tx.send(t.to_string()).is_err() {
                break;
            }
        }
    });

    let deadline = Instant::now() + CODEX_RPC_TIMEOUT;
    let init_req = serde_json::json!({
        "id": 1,
        "method": "initialize",
        "params": {
            "clientInfo": {
                "name": "token-lite",
                "title": "Token Lite",
                "version": updater::CURRENT_VERSION
            }
        }
    });
    writeln!(stdin, "{init_req}")
        .and_then(|_| stdin.flush())
        .map_err(|_| CodexRpcError::Transport("发送初始化请求失败".into()))?;
    let _ = recv_rpc_response(&rx, 1, deadline, true)?;

    writeln!(stdin, "{{\"method\":\"initialized\",\"params\":{{}}}}")
        .and_then(|_| writeln!(stdin, "{{\"id\":2,\"method\":\"account/rateLimits/read\"}}"))
        .and_then(|_| stdin.flush())
        .map_err(|_| CodexRpcError::Transport("发送额度查询请求失败".into()))?;
    let result = recv_rpc_response(&rx, 2, deadline, false)?;
    drop(stdin);
    drop(guard);

    let windows = parse_codex_rpc_windows(&result);
    if windows.is_empty() {
        return Err(CodexRpcError::Failed("Codex CLI 未返回额度窗口".into()));
    }
    Ok(ProviderLimits {
        provider: "codex".into(),
        source: "rpc".into(),
        status: "ok".into(),
        message: None,
        updated_at_ms: now_ms(),
        windows,
    })
}

fn fetch_codex_rpc(home: &Path, codex_home: &Path) -> Result<ProviderLimits, CodexRpcError> {
    let candidates = find_codex_candidates(home);
    if candidates.is_empty() {
        return Err(CodexRpcError::NotConfigured("未找到 Codex CLI".into()));
    }
    let mut last_err = CodexRpcError::NotConfigured("未找到 Codex CLI".into());
    for exe in candidates {
        match run_codex_rpc_command(&exe, codex_home) {
            Ok(lim) => return Ok(lim),
            Err(CodexRpcError::Transport(m)) => last_err = CodexRpcError::Transport(m),
            Err(e) => return Err(e),
        }
    }
    Err(last_err)
}

fn find_agy_exe(home: &Path) -> Option<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Some(path_var) = std::env::var_os("PATH") {
        dirs.extend(std::env::split_paths(&path_var));
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        dirs.push(PathBuf::from(local).join("agy").join("bin"));
    }
    // GUI apps launched from Finder/Spotlight on macOS do not inherit shell PATH from ~/.zshrc.
    dirs.push(home.join(".local").join("bin"));
    dirs.push(home.join(".antigravity").join("bin"));
    dirs.push(PathBuf::from("/opt/homebrew/bin"));
    dirs.push(PathBuf::from("/usr/local/bin"));
    dirs.push(PathBuf::from(
        "/Applications/Antigravity.app/Contents/Resources/app/bin",
    ));

    let names: &[&str] = if cfg!(windows) {
        &["agy.exe", "agy.EXE", "agy"]
    } else {
        &["agy"]
    };
    for d in dirs {
        for name in names {
            let p = d.join(name);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}

fn run_cmd_timeout(exe: &Path, args: &[&str], timeout: Duration) -> Option<String> {
    let mut cmd = Command::new(exe);
    cmd.args(args)
        .current_dir(std::env::temp_dir())
        .env("AGY_CLI_DISABLE_AUTO_UPDATE", "true")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let child = cmd.spawn().ok()?;
    let mut guard = ChildGuard {
        child,
        kill_tree: cfg!(windows),
    };
    let stdout_handle = guard.child.stdout.take().map(|mut stdout| {
        std::thread::spawn(move || {
            let mut out = String::new();
            let _ = stdout.read_to_string(&mut out);
            out
        })
    });
    let start = Instant::now();
    loop {
        if let Ok(Some(status)) = guard.child.try_wait() {
            guard.kill_tree = false;
            let out = stdout_handle
                .and_then(|h| h.join().ok())
                .unwrap_or_default();
            if !status.success() {
                return None;
            }
            return Some(out);
        }
        if start.elapsed() >= timeout {
            drop(guard);
            return None;
        }
        std::thread::sleep(Duration::from_millis(80));
    }
}

fn parse_semver(raw: &str) -> Option<(u32, u32, u32)> {
    let mut parts = raw.trim().split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch_str = parts.next()?;
    let patch_digits: String = patch_str.chars().take_while(|c| c.is_ascii_digit()).collect();
    let patch = patch_digits.parse().ok()?;
    Some((major, minor, patch))
}

fn fetch_antigravity(home: &Path) -> ProviderLimits {
    let Some(exe) = find_agy_exe(home) else {
        return err_limits("antigravity", "cli", "unavailable", "未找到 agy 命令");
    };
    let Some(ver_raw) = run_cmd_timeout(&exe, &["--version"], Duration::from_secs(4)) else {
        return err_limits("antigravity", "cli", "error", "无法读取 agy 版本");
    };
    let Some((maj, min, pat)) = parse_semver(&ver_raw) else {
        return err_limits("antigravity", "cli", "error", "agy 版本格式异常");
    };
    // Older versions treat /usage as a prompt; guard strictly.
    if (maj, min, pat) < (1, 1, 11) {
        return err_limits("antigravity", "cli", "unavailable", "agy 版本过旧不支持查询额度");
    }
    let null_log = if cfg!(windows) { "NUL" } else { "/dev/null" };
    let out = if (maj, min, pat) >= (1, 5, 22) {
        run_cmd_timeout(&exe, &["usage", "--json"], AGY_CMD_TIMEOUT)
    } else {
        run_cmd_timeout(
            &exe,
            &["-p", "/usage", "--output-format", "json", "--log-file", null_log],
            AGY_CMD_TIMEOUT,
        )
    };
    let Some(stdout) = out else {
        return err_limits("antigravity", "cli", "error", "agy 额度查询超时或失败");
    };
    let Ok(val) = serde_json::from_str::<Value>(&stdout) else {
        return err_limits("antigravity", "cli", "error", "agy 额度响应无法解析");
    };
    let groups = val
        .get("command")
        .and_then(|c| c.get("data"))
        .and_then(|d| d.get("groups"))
        .and_then(|g| g.as_array());
    let Some(groups) = groups else {
        return err_limits("antigravity", "cli", "unavailable", "agy 未返回分组额度");
    };

    let mut windows = Vec::new();
    for g in groups {
        let gname = g.get("name").and_then(|x| x.as_str()).unwrap_or("").trim();
        let Some(buckets) = g.get("buckets").and_then(|x| x.as_array()) else {
            continue;
        };
        for b in buckets {
            if b.get("disabled").and_then(|x| x.as_bool()) == Some(true) {
                continue;
            }
            let Some(rem_frac) = b.get("remaining_fraction").and_then(|x| x.as_f64()) else {
                continue;
            };
            let used_pct = (1.0 - rem_frac.clamp(0.0, 1.0)) * 100.0;
            let w_kind = b.get("window").and_then(|x| x.as_str()).unwrap_or("");
            let w_lbl = match w_kind {
                "5h" | "session" => "5 小时",
                "7d" | "weekly" => "7 天",
                other if !other.is_empty() => other,
                _ => "窗口",
            };
            let label = if gname.is_empty() {
                w_lbl.to_string()
            } else {
                format!("{gname} · {w_lbl}")
            };
            let reset = b.get("reset_time").and_then(parse_ts_ms);
            windows.push(make_window(&label, used_pct, reset));
        }
    }

    if windows.is_empty() {
        return err_limits("antigravity", "cli", "unavailable", "agy 暂无可用额度");
    }

    ProviderLimits {
        provider: "antigravity".into(),
        source: "cli".into(),
        status: "ok".into(),
        message: None,
        updated_at_ms: now_ms(),
        windows,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_797_900_000_000;
    const HOUR: i64 = 60 * MINUTE_MS;

    #[test]
    fn claude_reads_the_shared_week_and_single_model_weeks() {
        // Shape of a real answer for a plan without a five-hour limit.
        let body = serde_json::json!({
            "five_hour": null,
            "seven_day": {"utilization": 20.0, "resets_at": "2026-12-24T07:00:00+00:00"},
            "limits": [
                {"kind": "weekly_all", "percent": 20, "resets_at": "2026-12-24T07:00:00+00:00", "scope": null},
                {"kind": "weekly_scoped", "percent": 12, "percent_precise": 11.2,
                 "resets_at": "2026-12-24T07:00:00+00:00", "scope": {"model": {"id": null, "display_name": "Fable"}}},
                {"kind": "weekly_scoped", "percent": 5, "scope": {"model": null, "surface": "cowork"}},
            ],
        });
        let got: Vec<_> = claude_windows(&body)
            .into_iter()
            .map(|w| (w.label, w.remaining_pct, w.reset_at_ms))
            .collect();
        let reset = Some(1_798_095_600_000);
        assert_eq!(got, [("7 天窗口".into(), 80.0, reset), ("Fable · 7 天".into(), 88.8, reset)]);
        // The status line snapshot has no such list.
        let snapshot = serde_json::json!({"seven_day": {"used_percentage": 20, "resets_at": 1_798_095_600}});
        assert_eq!(claude_windows(&snapshot).len(), 1);
    }

    fn quota(used: f64, reset: i64, age: i64) -> ProviderLimits {
        ProviderLimits {
            windows: vec![make_window("7 天窗口", used, Some(NOW + reset))],
            updated_at_ms: NOW - age,
            message: None,
            ..err_limits("claude", "oauth", "ok", "")
        }
    }

    fn snapshot(used: f64, reset: i64) -> Snapshot {
        let raw = serde_json::json!({"at": NOW, "rate_limits": {
            "seven_day": {"used_percentage": used, "resets_at": (NOW + reset) / 1000}}});
        parse_snapshot(&raw.to_string(), NOW).unwrap()
    }

    #[test]
    fn rate_limited_endpoint_is_left_alone_for_longer_each_time() {
        let mut pace = Pace::default();
        let mut now = NOW;
        for minutes in [5, 10, 20, 30, 30, 30] {
            assert!(pace.allows(now, false));
            pace = pace.after(true, false, now);
            let due = now + minutes * MINUTE_MS;
            assert!(!pace.allows(due - 1, false) && !pace.allows(due - 1, true), "{minutes}");
            now = due;
        }
        pace = pace.after(false, false, now);
        assert_eq!(pace, Pace { next_ms: now + CLAUDE_EVERY_MS, strikes: 0 });
        assert!(!pace.allows(now + MINUTE_MS, false));
        assert!(pace.allows(now + MINUTE_MS, true), "the refresh button still works");
        assert!(pace.allows(now - 24 * HOUR, false), "a clock set back must not freeze it");
    }

    #[test]
    fn a_failed_query_keeps_the_last_quota_until_it_is_meaningless() {
        for status in [LIMITED, "error"] {
            let fail = || err_limits("claude", "oauth", status, "原因");
            let last = quota(57.0, HOUR, 20 * MINUTE_MS);
            let kept = keep_last_good(Some(&last), fail(), NOW);
            assert_eq!((kept.status.as_str(), kept.windows[0].used_pct), ("ok", 57.0));
            assert_eq!(kept.updated_at_ms, last.updated_at_ms, "age must stay honest");
            assert_eq!(kept.message.as_deref(), Some("原因"));

            let window_reset = quota(57.0, -1, 20 * MINUTE_MS);
            let too_old = quota(57.0, HOUR, KEEP_LAST_MS + 1);
            for prev in [None, Some(&window_reset), Some(&too_old)] {
                let shown = keep_last_good(prev, fail(), NOW);
                assert_eq!((shown.status.as_str(), shown.windows.len()), ("error", 0));
            }
        }
        // Logged out is a fact, not a hiccup; a good answer always wins.
        let out = err_limits("claude", "oauth", "unavailable", "未登录");
        let last = quota(57.0, HOUR, 0);
        assert_eq!(keep_last_good(Some(&last), out, NOW).status, "unavailable");
        assert_eq!(keep_last_good(Some(&last), quota(3.0, HOUR, 0), NOW).windows[0].used_pct, 3.0);
    }

    /// Replays the 60s poll against a fake `agy` and returns the minutes at which it was started.
    /// The pace goes through JSON each time, as it does across app restarts.
    fn agy_starts(minutes: i64, reset: i64, answers: impl Fn(i64) -> bool) -> Vec<i64> {
        let (mut stored, mut pace, mut starts) = (None, Pace::default(), Vec::new());
        for minute in 0..minutes {
            let now = NOW + minute * MINUTE_MS;
            let saved: Pace = serde_json::from_str(&serde_json::to_string(&pace).unwrap()).unwrap();
            let step = resolve_agy_with(stored.as_ref(), saved, None, false, now, || {
                starts.push(minute);
                if answers(minute) {
                    let next_reset = if now >= NOW + reset { reset + 5 * HOUR } else { reset };
                    ProviderLimits { updated_at_ms: now, ..quota(9.0, next_reset, 0) }
                } else {
                    err_limits("antigravity", "cli", "error", "超时")
                }
            });
            if let Some((lim, next)) = step {
                (stored, pace) = (Some(lim), next);
            }
        }
        starts
    }

    #[test]
    fn agy_is_started_rarely_and_backs_off_while_it_fails() {
        assert_eq!(agy_starts(60, 24 * HOUR, |_| true), [0, 10, 20, 30, 40, 50]);
        assert_eq!(agy_starts(120, 24 * HOUR, |_| false), [0, 5, 15, 35, 65, 95]);
        // One good answer ends the backoff.
        assert_eq!(agy_starts(40, 24 * HOUR, |m| m >= 15), [0, 5, 15, 25, 35]);
        // A quota window that just reset is asked about at once, and only once.
        assert_eq!(agy_starts(30, 13 * MINUTE_MS, |_| true), [0, 10, 13, 23]);
        // ...but a reset does not break through a failure backoff.
        assert_eq!(agy_starts(30, 13 * MINUTE_MS, |m| m == 0), [0, 10, 15, 25]);
    }

    #[test]
    fn agy_refresh_button_clock_change_and_missing_quota_always_ask() {
        let last = quota(57.0, HOUR, 0);
        let asked = |prev: Option<&ProviderLimits>, pace, manual, now| {
            resolve_agy_with(prev, pace, None, manual, now, || quota(3.0, HOUR, 0)).is_some()
        };
        let waiting = |strikes| Pace { next_ms: NOW + 8 * MINUTE_MS, strikes };
        assert!(!asked(Some(&last), waiting(0), false, NOW));
        assert!(asked(Some(&last), waiting(0), true, NOW) && asked(Some(&last), waiting(3), true, NOW));
        assert!(asked(Some(&last), waiting(0), false, NOW - 24 * HOUR), "a clock set back");
        assert!(asked(None, waiting(0), false, NOW), "nothing to show yet");
        for (ms, due) in [(-1, false), (0, true), (1, true)] {
            assert_eq!(asked(Some(&last), waiting(0), false, NOW + 8 * MINUTE_MS + ms), due, "{ms}");
        }
    }

    fn agy_snap_json(at: i64, g_wk_rem: f64, g_5h_rem: f64, reset_wk: &str, reset_5h: &str) -> String {
        serde_json::json!({
            "at": at,
            "email": "user@example.com",
            "quota": {
                "3p-5h": {"remaining_fraction": 0.805, "reset_time": reset_5h},
                "3p-weekly": {"remaining_fraction": 0.902, "reset_time": reset_wk},
                "gemini-5h": {"remaining_fraction": g_5h_rem, "reset_time": reset_5h},
                "gemini-weekly": {"remaining_fraction": g_wk_rem, "reset_time": reset_wk}
            }
        })
        .to_string()
    }

    #[test]
    fn agy_status_line_snapshot_parses_all_buckets_and_skips_heavy_cli() {
        let wk_iso = "2027-01-05T02:18:42Z";
        let h5_iso = "2026-12-29T12:18:42Z";
        let now = parse_ts_ms(&Value::String("2026-12-29T08:10:00Z".into())).unwrap();

        let raw = agy_snap_json(now - 5_000, 0.723, 0.822, wk_iso, h5_iso);
        let snap = parse_agy_snapshot(&raw, now).unwrap();
        let labels: Vec<_> = snap.windows.iter().map(|w| (w.label.as_str(), w.remaining_pct)).collect();
        assert_eq!(labels, [
            ("Gemini Models · 7 天", 72.3),
            ("Gemini Models · 5 小时", 82.2),
            ("Claude and GPT models · 7 天", 90.2),
            ("Claude and GPT models · 5 小时", 80.5),
        ]);

        // Auto poll with fresh snapshot recovers from error without spawning `agy usage`.
        let prev_err = err_limits("antigravity", "cli", "error", "agy 额度查询超时或失败");
        let backoff = Pace { next_ms: now + 25 * MINUTE_MS, strikes: 10 };
        let mut spawned = 0usize;
        let (lim, next) = resolve_agy_with(Some(&prev_err), backoff, Some(snap), false, now, || {
            spawned += 1;
            err_limits("antigravity", "cli", "error", "should not run")
        }).unwrap();
        assert_eq!(spawned, 0);
        assert_eq!((lim.status.as_str(), lim.source.as_str(), lim.windows.len()), ("ok", "local", 4));
        assert_eq!(lim.message, None);
        assert_eq!(next, Pace { next_ms: now + AGY_EVERY_MS, strikes: 0 });

        // Manual refresh still tries CLI, and falls back to fresh snapshot if CLI fails.
        let snap2 = parse_agy_snapshot(&raw, now).unwrap();
        let mut manual_spawns = 0usize;
        let (lim2, next2) = resolve_agy_with(Some(&prev_err), backoff, Some(snap2), true, now, || {
            manual_spawns += 1;
            err_limits("antigravity", "cli", "error", "agy 额度查询超时或失败")
        }).unwrap();
        assert_eq!(manual_spawns, 1);
        assert_eq!((lim2.status.as_str(), lim2.windows.len()), ("ok", 4));
        assert_eq!(next2.strikes, 11);

        // Stale snapshot is ignored.
        let stale = agy_snap_json(now - SNAPSHOT_FRESH_MS - 1, 0.7, 0.8, wk_iso, h5_iso);
        assert!(parse_agy_snapshot(&stale, now).is_none());
    }

    #[test]
    fn status_line_numbers_fill_in_but_never_turn_back_time() {
        let failed = err_limits("claude", "oauth", "error", "限流");
        for cur in [None, Some(failed)] {
            let got = overlay(cur, snapshot(57.0, HOUR));
            assert_eq!((got.status.as_str(), got.windows[0].remaining_pct), ("ok", 43.0));
            assert_eq!(got.message, None);
        }
        for (cur_used, cur_reset, snap_used, snap_reset, want) in [
            (50.0, HOUR, 57.0, HOUR, 57.0),           // newer reply
            (57.0, HOUR, 50.0, HOUR, 57.0),           // idle session repeating an old reply
            (90.0, HOUR, 2.0, HOUR + 168 * HOUR, 2.0), // window rolled over
            (2.0, 168 * HOUR, 90.0, HOUR, 2.0),       // idle session from before the rollover
        ] {
            let got = overlay(Some(quota(cur_used, cur_reset, HOUR)), snapshot(snap_used, snap_reset));
            assert_eq!(got.windows.len(), 1);
            assert_eq!(got.windows[0].used_pct, want, "{cur_used} + {snap_used}");
        }
    }

    #[test]
    fn stale_or_broken_status_line_files_are_ignored() {
        let file = |at: i64, reset: i64| {
            serde_json::json!({"at": at, "rate_limits": {"five_hour":
                {"used_percentage": 5, "resets_at": reset / 1000}}})
            .to_string()
        };
        assert!(parse_snapshot(&file(NOW, NOW + HOUR), NOW).is_some());
        assert!(parse_snapshot(&file(NOW - SNAPSHOT_FRESH_MS - 1, NOW + HOUR), NOW).is_none());
        assert!(parse_snapshot(&file(NOW, NOW - HOUR), NOW).is_none());
        for raw in ["", "{\"at\":17", "{}", "{\"at\":1797900000000,\"rate_limits\":null}"] {
            assert!(parse_snapshot(raw, NOW).is_none(), "{raw}");
        }
    }

    fn codex_quota(source: &str, used: f64, reset: i64, age: i64) -> ProviderLimits {
        ProviderLimits {
            windows: vec![make_window("7 天窗口", used, Some(NOW + reset))],
            updated_at_ms: NOW - age,
            message: None,
            ..err_limits("codex", source, "ok", "")
        }
    }

    #[test]
    fn codex_http_success_never_spawns_rpc_and_resets_pace() {
        let mut rpc_calls = 0usize;
        let stale_pace = CodexPace {
            http_next_ms: NOW - 1,
            http_strikes: 2,
            rpc_next_ms: NOW + 10 * MINUTE_MS,
            rpc_strikes: 3,
        };
        let (lim, next) = resolve_codex_with(
            None,
            stale_pace,
            false,
            NOW,
            || Ok(codex_quota("oauth", 12.0, 7 * 24 * HOUR, 0)),
            || {
                rpc_calls += 1;
                Ok(codex_quota("rpc", 99.0, HOUR, 0))
            },
        );
        assert_eq!(rpc_calls, 0);
        assert_eq!((lim.source.as_str(), lim.status.as_str(), lim.windows[0].remaining_pct), ("oauth", "ok", 88.0));
        assert_eq!(next, Some(CodexPace::default()));
    }

    #[test]
    fn codex_401_uses_rpc_to_refresh_and_retries_http_once() {
        let mut http_calls = 0usize;
        let mut rpc_calls = 0usize;
        let (lim, next) = resolve_codex_with(
            None,
            CodexPace::default(),
            false,
            NOW,
            || {
                http_calls += 1;
                if http_calls == 1 {
                    Err(CodexHttpError::Unauthorized("Codex 登录已过期".into()))
                } else {
                    Ok(codex_quota("oauth", 15.0, 7 * 24 * HOUR, 0))
                }
            },
            || {
                rpc_calls += 1;
                Ok(codex_quota("rpc", 16.0, 7 * 24 * HOUR, 0))
            },
        );
        assert_eq!((http_calls, rpc_calls), (2, 1));
        assert_eq!((lim.source.as_str(), lim.windows[0].remaining_pct), ("oauth", 85.0));
        assert_eq!(next, None);

        // If post-RPC HTTP retry still fails, keep the live RPC reading and pace auto RPC spawns.
        let (lim2, next2) = resolve_codex_with(
            None,
            CodexPace::default(),
            false,
            NOW,
            || Err(CodexHttpError::Unauthorized("Codex 登录已过期".into())),
            || Ok(codex_quota("rpc", 22.0, 7 * 24 * HOUR, 0)),
        );
        assert_eq!((lim2.source.as_str(), lim2.windows[0].remaining_pct), ("rpc", 78.0));
        assert_eq!(next2, Some(CodexPace { rpc_next_ms: NOW + CODEX_RPC_EVERY_MS, ..CodexPace::default() }));
    }

    #[test]
    fn codex_transient_failure_backs_off_rpc_and_keeps_only_valid_non_local_quota() {
        let prev_ok = codex_quota("oauth", 12.0, HOUR, 20 * MINUTE_MS);
        let mut pace = CodexPace::default();
        let mut now = NOW;

        // Repeated failures escalate RPC cooldown (5, 10, 20, 30 min) and skip RPC during cooldown.
        for minutes in [5, 10, 20, 30] {
            let mut rpc_calls = 0usize;
            let (lim, next) = resolve_codex_with(
                Some(&prev_ok),
                pace,
                false,
                now,
                || Err(CodexHttpError::Transient("Codex 额度查询超时或失败".into())),
                || {
                    rpc_calls += 1;
                    Err(CodexRpcError::Failed("cli failed".into()))
                },
            );
            assert_eq!(rpc_calls, 1);
            assert_eq!((lim.status.as_str(), lim.source.as_str(), lim.windows[0].remaining_pct), ("ok", "oauth", 88.0));
            assert_eq!(lim.updated_at_ms, prev_ok.updated_at_ms);
            assert_eq!(lim.message.as_deref(), Some("Codex 额度查询超时或失败"));
            pace = next.unwrap();
            assert_eq!(pace.rpc_next_ms, now + minutes * MINUTE_MS);

            // Auto poll right before cooldown expires must NOT spawn Codex CLI.
            let mut skipped_rpc = 0usize;
            let (_, next_skip) = resolve_codex_with(
                Some(&prev_ok),
                pace,
                false,
                pace.rpc_next_ms - 1,
                || Err(CodexHttpError::Transient("Codex 额度查询超时或失败".into())),
                || {
                    skipped_rpc += 1;
                    Err(CodexRpcError::Failed("should not run".into()))
                },
            );
            assert_eq!(skipped_rpc, 0);
            assert_eq!(next_skip, None);

            // Manual refresh button is still allowed to try RPC once.
            let mut manual_rpc = 0usize;
            let _ = resolve_codex_with(
                Some(&prev_ok),
                pace,
                true,
                pace.rpc_next_ms - 1,
                || Err(CodexHttpError::Transient("Codex 额度查询超时或失败".into())),
                || {
                    manual_rpc += 1;
                    Err(CodexRpcError::Failed("still offline".into()))
                },
            );
            assert_eq!(manual_rpc, 1);

            now = pace.rpc_next_ms;
        }

        // Legacy local Codex snapshot must NEVER be kept on error (fixes stale 12-25 snapshot bug).
        let legacy_local = codex_quota("local", 87.0, HOUR, 5 * MINUTE_MS);
        let (lim, _) = resolve_codex_with(
            Some(&legacy_local),
            CodexPace { rpc_next_ms: NOW + 5 * MINUTE_MS, ..CodexPace::default() },
            false,
            NOW,
            || Err(CodexHttpError::Transient("Codex 额度查询超时或失败".into())),
            || unreachable!(),
        );
        assert_eq!((lim.status.as_str(), lim.windows.len()), ("error", 0));

        // Clock jumped backwards past LIMITED_MAX_MS must unfreeze cooldown.
        assert!(CodexPace { rpc_next_ms: NOW + HOUR, ..CodexPace::default() }.allows_rpc(NOW, false));
        assert!(CodexPace { http_next_ms: NOW + HOUR, ..CodexPace::default() }.allows_http(NOW));
    }

    #[test]
    fn rpc_reader_skips_notifications_and_classifies_auth_errors() {
        let (tx, rx) = mpsc::channel();
        tx.send("not json".into()).unwrap();
        tx.send(r#"{"method":"server/notice","params":{}}"#.into()).unwrap();
        tx.send(r#"{"id":1,"result":{"ok":true}}"#.into()).unwrap();
        tx.send(r#"{"id":2,"error":{"code":-32603,"message":"User is not logged in"}}"#.into()).unwrap();
        drop(tx);

        let deadline = Instant::now() + Duration::from_secs(2);
        let r1 = recv_rpc_response(&rx, 1, deadline, true).unwrap();
        assert_eq!(r1.get("ok").and_then(|v| v.as_bool()), Some(true));
        let r2 = recv_rpc_response(&rx, 2, deadline, false).unwrap_err();
        assert!(matches!(r2, CodexRpcError::NotConfigured(_)));
        let r3 = recv_rpc_response(&rx, 3, deadline, true).unwrap_err();
        assert!(matches!(r3, CodexRpcError::Transport(_)));
    }

    #[test]
    fn codex_429_never_spawns_rpc_and_honors_http_backoff() {
        let prev_ok = codex_quota("oauth", 20.0, HOUR, 5 * MINUTE_MS);
        let mut rpc_calls = 0usize;
        let (lim, next) = resolve_codex_with(
            Some(&prev_ok),
            CodexPace::default(),
            true,
            NOW,
            || Err(CodexHttpError::RateLimited),
            || {
                rpc_calls += 1;
                Ok(codex_quota("rpc", 1.0, HOUR, 0))
            },
        );
        assert_eq!(rpc_calls, 0);
        let pace = next.unwrap();
        assert_eq!(pace.http_next_ms, NOW + 5 * MINUTE_MS);
        assert_eq!(lim.status, "ok");
        assert!(lim.message.as_deref().unwrap_or("").contains("限流"));

        // While 429 cooldown is active, neither HTTP nor RPC runs.
        let mut http_calls = 0usize;
        let (lim2, next2) = resolve_codex_with(
            Some(&prev_ok),
            pace,
            true,
            pace.http_next_ms - 1,
            || {
                http_calls += 1;
                Ok(codex_quota("oauth", 1.0, HOUR, 0))
            },
            || {
                rpc_calls += 1;
                Ok(codex_quota("rpc", 1.0, HOUR, 0))
            },
        );
        assert_eq!((http_calls, rpc_calls), (0, 0));
        assert_eq!(next2, None);
        assert_eq!(lim2.windows[0].remaining_pct, 80.0);
    }

    #[test]
    fn codex_not_configured_clears_stale_quota_when_rpc_also_unavailable() {
        let prev_ok = codex_quota("oauth", 20.0, HOUR, 5 * MINUTE_MS);
        let (lim, next) = resolve_codex_with(
            Some(&prev_ok),
            CodexPace::default(),
            false,
            NOW,
            || Err(CodexHttpError::NotConfigured("未找到 Codex 登录凭据".into())),
            || Err(CodexRpcError::NotConfigured("未找到 Codex CLI".into())),
        );
        assert_eq!((lim.status.as_str(), lim.windows.len()), ("unavailable", 0));
        assert!(next.is_some());
    }

    #[test]
    fn codex_auth_extracts_jwt_account_id_and_fedramp_and_rpc_windows() {
        // JWT payload: {"https://api.openai.com/auth":{"chatgpt_account_id":"acc-jwt","chatgpt_account_is_fedramp":true}}
        let jwt_payload = "eyJodHRwczovL2FwaS5vcGVuYWkuY29tL2F1dGgiOnsiY2hhdGdwdF9hY2NvdW50X2lkIjoiYWNjLWp3dCIsImNoYXRncHRfYWNjb3VudF9pc19mZWRyYW1wIjp0cnVlfX0";
        let raw = serde_json::json!({
            "tokens": {
                "access_token": "tok-123",
                "id_token": format!("eyJhbGciOiJub25lIn0.{jwt_payload}.sig")
            }
        })
        .to_string();
        let ctx = extract_codex_auth(&raw).unwrap();
        assert_eq!(ctx.access_token, "tok-123");
        assert_eq!(ctx.account_id.as_deref(), Some("acc-jwt"));
        assert!(ctx.is_fedramp);

        let rpc_res = serde_json::json!({
            "rateLimitsByLimitId": {
                "codex": {
                    "primary": {"usedPercent": 12, "windowDurationMins": 10080, "resetsAt": 1799027883},
                    "secondary": null
                },
                "extra_feature": {
                    "primary": {"usedPercent": 95, "windowDurationMins": 300, "resetsAt": 1799027883}
                }
            }
        });
        let wins = parse_codex_rpc_windows(&rpc_res);
        assert_eq!(wins.len(), 1);
        assert_eq!((wins[0].label.as_str(), wins[0].remaining_pct), ("7 天窗口", 88.0));

        // Ambiguous alternate buckets without canonical `codex` key must NOT guess.
        let ambiguous = serde_json::json!({
            "rateLimitsByLimitId": {
                "a": {"primary": {"usedPercent": 10, "windowDurationMins": 10080, "resetsAt": 1799027883}},
                "b": {"primary": {"usedPercent": 50, "windowDurationMins": 10080, "resetsAt": 1799027883}}
            }
        });
        assert!(parse_codex_rpc_windows(&ambiguous).is_empty());
    }
}
