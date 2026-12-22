//! Quota fetchers for Claude, Codex (HTTP + local JSONL fallback), and Antigravity CLI.
//! Secret tokens are never logged, printed, or echoed in error messages.

use crate::db::{self, LimitWindow, ProviderLimits};
use crate::parsers::{home_dir, parse_ts_ms};
use crate::updater;
use chrono::{Local, TimeZone};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use walkdir::WalkDir;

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
        new.status == "error" && p.status == "ok" && now - p.updated_at_ms <= KEEP_LAST_MS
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
fn overlay(cur: Option<ProviderLimits>, snap: Snapshot) -> ProviderLimits {
    let mut out = cur.filter(|c| c.status == "ok").unwrap_or_else(|| ProviderLimits {
        windows: Vec::new(),
        ..err_limits("claude", "local", "ok", "")
    });
    for w in snap.windows {
        match out.windows.iter_mut().find(|o| o.label == w.label) {
            None => out.windows.push(w),
            Some(old) => {
                let shift = w.reset_at_ms.unwrap_or(0) - old.reset_at_ms.unwrap_or(0);
                if shift > 10 * MINUTE_MS || (shift > -10 * MINUTE_MS && w.used_pct > old.used_pct) {
                    *old = w;
                }
            }
        }
    }
    out.message = None;
    out.updated_at_ms = snap.at_ms;
    out
}

fn refresh_claude(conn: &Connection, home: &Path, prev: Option<&ProviderLimits>, manual: bool) -> Option<ProviderLimits> {
    let now = now_ms();
    let snap = read_snapshot(home, now);
    let pace: Pace = db::get_meta(conn, CLAUDE_PACE_KEY)
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    let mut cur = prev.cloned();
    if pace.allows(now, manual) {
        let mut new = fetch_claude(home);
        let limited = new.status == LIMITED;
        let next = pace.after(limited, snap.is_some(), now);
        if let Ok(txt) = serde_json::to_string(&next) {
            let _ = db::set_meta(conn, CLAUDE_PACE_KEY, &txt);
        }
        if let Some(t) = Local.timestamp_millis_opt(next.next_ms).single().filter(|_| limited) {
            new.message = Some(format!("Claude 额度接口限流，{} 再查", t.format("%H:%M")));
        }
        cur = Some(keep_last_good(prev, new, now));
    }
    match snap {
        Some(s) => Some(overlay(cur, s)),
        None => cur,
    }
}

/// Refreshes every provider that is due and stores the result.
pub fn refresh(conn: &Connection, manual: bool) -> Vec<ProviderLimits> {
    let Some(home) = home_dir() else {
        return Vec::new();
    };
    let stored = db::load_limits(conn);
    let prev = |key: &str| stored.iter().find(|p| p.provider == key);
    let mut out = Vec::new();
    let mut put = |lim: ProviderLimits| {
        let _ = db::save_limits(conn, &lim);
        out.push(lim);
    };
    if let Some(claude) = refresh_claude(conn, &home, prev("claude"), manual) {
        put(claude);
    }
    put(keep_last_good(prev("codex"), fetch_codex(&home), now_ms()));
    put(keep_last_good(prev("antigravity"), fetch_antigravity(&home), now_ms()));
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

fn fetch_codex(home: &Path) -> ProviderLimits {
    let codex_home = std::env::var_os("CODEX_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".codex"));

    let http_res = fetch_codex_http(&codex_home);
    if let Ok(lim) = http_res {
        return lim;
    }
    let http_msg = http_res.err().unwrap_or_else(|| "Codex 额度接口不可用".into());

    // Local fallback: latest rate_limits embedded inside newest Codex session JSONL.
    if let Some(local) = read_codex_local_rate_limits(&codex_home) {
        return local;
    }
    err_limits("codex", "oauth", "error", http_msg)
}

fn extract_codex_tokens(raw: &str) -> Option<(String, Option<String>)> {
    let val: Value = serde_json::from_str(raw).ok()?;
    let tokens = val.get("tokens").unwrap_or(&val);
    let access_token = tokens
        .get("access_token")
        .and_then(|x| x.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())?
        .to_string();
    let account_id = tokens
        .get("account_id")
        .and_then(|x| x.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    Some((access_token, account_id))
}

fn fetch_codex_http(codex_home: &Path) -> Result<ProviderLimits, String> {
    let auth_path = codex_home.join("auth.json");
    let creds = fs::read_to_string(&auth_path)
        .ok()
        .and_then(|raw| extract_codex_tokens(&raw))
        .or_else(|| {
            if cfg!(target_os = "macos") {
                read_macos_keychain("Codex Auth").and_then(|raw| extract_codex_tokens(&raw))
            } else {
                None
            }
        });
    let Some((access_token, account_id)) = creds else {
        return Err("未找到 Codex 登录凭据".to_string());
    };

    let base = codex_base_url(codex_home);
    let path = if base.contains("/backend-api") {
        "/wham/usage"
    } else {
        "/api/codex/usage"
    };
    let full_url = format!("{base}{path}");
    let agent = updater::build_http_agent(&full_url, 12);
    let mut req = agent
        .get(&full_url)
        .set("Authorization", &format!("Bearer {access_token}"))
        .set("Accept", "application/json")
        .set("User-Agent", "token-lite/0.1");
    if let Some(ref aid) = account_id {
        req = req.set("chatgpt-account-id", aid);
    }

    let body: Value = match req.call() {
        Ok(r) => r
            .into_json::<Value>()
            .map_err(|_| "Codex 额度响应解析失败".to_string())?,
        Err(ureq::Error::Status(401 | 403, _)) => return Err("Codex 登录已过期".into()),
        Err(ureq::Error::Status(429, _)) => return Err("Codex 额度接口限流".into()),
        Err(_) => return Err("Codex 额度查询失败".into()),
    };

    let rl = body
        .get("rate_limit")
        .or_else(|| body.get("rateLimit"))
        .or_else(|| body.get("rate_limits"))
        .or_else(|| body.get("rateLimits"))
        .unwrap_or(&Value::Null);

    let mut windows = Vec::new();
    for (keys, default_lbl) in [
        (&["primary_window", "primaryWindow", "primary"][..], "主窗口"),
        (&["secondary_window", "secondaryWindow", "secondary"][..], "次窗口"),
    ] {
        let win = keys.iter().find_map(|k| rl.get(*k));
        let Some(w) = win else { continue };
        let used = w
            .get("used_percent")
            .or_else(|| w.get("usedPercent"))
            .and_then(|x| x.as_f64());
        if let Some(u) = used {
            let mins = w
                .get("limit_window_seconds")
                .or_else(|| w.get("limitWindowSeconds"))
                .and_then(|x| x.as_f64())
                .map(|s| s / 60.0)
                .or_else(|| {
                    w.get("window_minutes")
                        .or_else(|| w.get("windowDurationMins"))
                        .and_then(|x| x.as_f64())
                });
            let reset = w
                .get("reset_at")
                .or_else(|| w.get("resetAt"))
                .or_else(|| w.get("resets_at"))
                .or_else(|| w.get("resetsAt"))
                .and_then(parse_ts_ms);
            windows.push(make_window(&window_label_from_minutes(mins, default_lbl), u, reset));
        }
    }

    if windows.is_empty() {
        return Err("Codex 暂无可用额度窗口".into());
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

fn read_codex_local_rate_limits(codex_home: &Path) -> Option<ProviderLimits> {
    let sessions_dir = codex_home.join("sessions");
    if !sessions_dir.is_dir() {
        return None;
    }
    let mut files = Vec::new();
    for ent in WalkDir::new(&sessions_dir).into_iter().filter_map(|e| e.ok()) {
        if !ent.file_type().is_file() {
            continue;
        }
        let p = ent.path();
        if p.extension().and_then(|e| e.to_str()) != Some("jsonl") {
            continue;
        }
        if let Ok(m) = ent.metadata() {
            if let Ok(mt) = m.modified() {
                files.push((mt, p.to_path_buf(), m.len()));
            }
        }
    }
    files.sort_by_key(|(mt, _, _)| std::cmp::Reverse(*mt));

    for (_, path, size) in files.into_iter().take(6) {
        let Ok(mut f) = File::open(&path) else {
            continue;
        };
        let tail_start = size.saturating_sub(262_144);
        let _ = f.seek(SeekFrom::Start(tail_start));
        let mut buf = Vec::new();
        if f.read_to_end(&mut buf).is_err() {
            continue;
        }
        let text = String::from_utf8_lossy(&buf);
        for line in text.lines().rev() {
            if !line.contains("rate_limits") {
                continue;
            }
            let Ok(v) = serde_json::from_str::<Value>(line) else {
                continue;
            };
            let Some(rl) = v.get("payload").and_then(|p| p.get("rate_limits")) else {
                continue;
            };
            let mut windows = Vec::new();
            for (k, lbl) in [("primary", "主窗口"), ("secondary", "次窗口")] {
                if let Some(w) = rl.get(k) {
                    if let Some(u) = w.get("used_percent").and_then(|x| x.as_f64()) {
                        let mins = w.get("window_minutes").and_then(|x| x.as_f64());
                        let reset = w.get("resets_at").and_then(parse_ts_ms);
                        windows.push(make_window(&window_label_from_minutes(mins, lbl), u, reset));
                    }
                }
            }
            if !windows.is_empty() {
                let ts = v.get("timestamp").and_then(parse_ts_ms).unwrap_or_else(now_ms);
                return Some(ProviderLimits {
                    provider: "codex".into(),
                    source: "local".into(),
                    status: "ok".into(),
                    message: Some("来自本地会话快照".into()),
                    updated_at_ms: ts,
                    windows,
                });
            }
        }
    }
    None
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

    let mut child = cmd.spawn().ok()?;
    let stdout_handle = child.stdout.take().map(|mut stdout| {
        std::thread::spawn(move || {
            let mut out = String::new();
            let _ = stdout.read_to_string(&mut out);
            out
        })
    });
    let start = Instant::now();
    loop {
        if let Ok(Some(status)) = child.try_wait() {
            let out = stdout_handle
                .and_then(|h| h.join().ok())
                .unwrap_or_default();
            if !status.success() {
                return None;
            }
            return Some(out);
        }
        if start.elapsed() >= timeout {
            let _ = child.kill();
            let _ = child.wait();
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
        run_cmd_timeout(&exe, &["usage", "--json"], Duration::from_secs(20))
    } else {
        run_cmd_timeout(
            &exe,
            &["-p", "/usage", "--output-format", "json", "--log-file", null_log],
            Duration::from_secs(20),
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
}
