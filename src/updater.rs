//! Self-updater via GitHub Releases (`linjunsu/token-lite`).
//! - Checks `releases/latest` silently on startup and every 6 hours (0% idle CPU).
//! - Automatically honors env proxies and Windows system proxy (`Internet Settings`).
//! - Verifies PE magic (`MZ`) and exact SHA-256 from `SHA256SUMS.txt` before atomic rename-swap.
//! - Rolls back to the previous binary if the replacement rename fails.

use anyhow::{anyhow, bail, Context, Result};
use chrono::Local;
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");
const REPO_SLUG: &str = "linjunsu/token-lite";
const RELEASE_API_URL: &str = "https://api.github.com/repos/linjunsu/token-lite/releases/latest";
const RELEASE_WEB_LATEST_URL: &str = "https://github.com/linjunsu/token-lite/releases/latest";
const ALLOWED_HTML_PREFIX: &str = "https://github.com/linjunsu/token-lite/";
#[cfg(windows)]
pub const RELEASE_ASSET_NAME: &str = "token-lite.exe";
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
pub const RELEASE_ASSET_NAME: &str = "token-lite-macos-arm64.tar.gz";
#[cfg(all(target_os = "macos", target_arch = "x86_64"))]
pub const RELEASE_ASSET_NAME: &str = "token-lite-macos-x64.tar.gz";
#[cfg(not(any(
    windows,
    all(target_os = "macos", any(target_arch = "aarch64", target_arch = "x86_64"))
)))]
pub const RELEASE_ASSET_NAME: &str = "token-lite.exe";
const CHECKSUM_ASSET_NAME: &str = "SHA256SUMS.txt";
const MAX_BINARY_BYTES: u64 = 128 * 1024 * 1024;
const MAX_CHECKSUM_BYTES: u64 = 256 * 1024;

#[derive(Debug, Clone, Serialize)]
pub struct UpdateStatus {
    pub current_version: String,
    /// `"idle" | "checking" | "up_to_date" | "available" | "downloading" | "applying" | "restarting" | "error"`
    pub status: String,
    pub latest_version: Option<String>,
    pub release_url: Option<String>,
    pub download_url: Option<String>,
    pub checksum_url: Option<String>,
    pub release_notes: Option<String>,
    pub published_at: Option<String>,
    pub asset_size: Option<u64>,
    pub can_self_update: bool,
    pub ignored_version: Option<String>,
    pub checked_at_ms: Option<i64>,
    pub message: Option<String>,
}

impl UpdateStatus {
    pub fn initial(ignored_version: Option<String>) -> Self {
        let can_self_update = std::env::current_exe().ok().is_some_and(|p| {
            let target = macos_app_bundle_root(&p).unwrap_or(p);
            dir_is_writable(&target)
        });
        Self {
            current_version: CURRENT_VERSION.to_string(),
            status: "idle".to_string(),
            latest_version: None,
            release_url: None,
            download_url: None,
            checksum_url: None,
            release_notes: None,
            published_at: None,
            asset_size: None,
            can_self_update,
            ignored_version,
            checked_at_ms: None,
            message: None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ReleaseInfo {
    pub version: String,
    pub release_url: String,
    pub download_url: String,
    pub checksum_url: String,
    pub release_notes: String,
    pub published_at: Option<String>,
    pub asset_size: Option<u64>,
}

/// Parses a strict stable `major.minor.patch` version (with optional leading `v`).
/// Rejects prerelease tags (`-rc1`, `-beta`, `-dv`) so colleagues never auto-upgrade to unstable builds.
pub fn parse_stable_semver(raw: &str) -> Option<(u32, u32, u32)> {
    let trimmed = raw.trim();
    let stripped = trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed);
    if stripped.is_empty() || stripped.contains('-') || stripped.contains('+') {
        return None;
    }
    let mut parts = stripped.split('.');
    let major: u32 = parts.next()?.parse().ok()?;
    let minor: u32 = parts.next()?.parse().ok()?;
    let patch: u32 = parts.next()?.parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

pub fn is_newer_version(current: &str, latest: &str) -> bool {
    match (parse_stable_semver(current), parse_stable_semver(latest)) {
        (Some(cur), Some(lat)) => lat > cur,
        _ => false,
    }
}

/// Extracts the expected lowercase 64-hex SHA-256 digest for `asset_name` from a `SHA256SUMS.txt` file.
pub fn parse_checksum_for_asset(checksums_text: &str, asset_name: &str) -> Option<String> {
    let want = asset_name.trim().to_ascii_lowercase();
    for line in checksums_text.lines() {
        let clean = line.trim().trim_start_matches('\u{feff}');
        if clean.is_empty() || clean.starts_with('#') {
            continue;
        }
        let mut parts = clean.split_whitespace();
        let hash = parts.next()?;
        let name_raw = parts.next()?;
        if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            continue;
        }
        let norm_name = name_raw
            .trim_start_matches('*')
            .trim_start_matches("./")
            .trim_start_matches(".\\")
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or(name_raw)
            .to_ascii_lowercase();
        if norm_name == want {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

/// Normalizes a Windows `ProxyServer` registry value into a proxy URL usable by `ureq::Proxy`.
pub fn normalize_windows_proxy(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let pick = if trimmed.contains('=') {
        let mut https_val = None;
        let mut http_val = None;
        let mut socks_val = None;
        for entry in trimmed.split(';') {
            let Some((scheme, addr)) = entry.split_once('=') else {
                continue;
            };
            let s = scheme.trim().to_ascii_lowercase();
            let a = addr.trim();
            if a.is_empty() {
                continue;
            }
            match s.as_str() {
                "https" => https_val = Some(a),
                "http" => http_val = Some(a),
                "socks" | "socks5" => socks_val = Some(a),
                _ => {}
            }
        }
        if let Some(a) = https_val.or(http_val) {
            if a.contains("://") {
                a.to_string()
            } else {
                format!("http://{a}")
            }
        } else {
            let a = socks_val?;
            if a.contains("://") {
                a.to_string()
            } else {
                format!("socks5://{a}")
            }
        }
    } else if trimmed.contains("://") {
        trimmed.to_string()
    } else {
        format!("http://{trimmed}")
    };
    if pick.contains(char::is_whitespace) {
        return None;
    }
    Some(pick)
}

#[cfg(windows)]
fn detect_windows_system_proxy() -> Option<String> {
    use std::ffi::c_void;
    const HKEY_CURRENT_USER: isize = -2147483647; // 0x80000001
    const RRF_RT_REG_DWORD: u32 = 0x0000_0010;
    const RRF_RT_REG_SZ: u32 = 0x0000_0002;

    #[link(name = "advapi32")]
    extern "system" {
        fn RegGetValueW(
            hkey: isize,
            lp_sub_key: *const u16,
            lp_value: *const u16,
            dw_flags: u32,
            pdw_type: *mut u32,
            pv_data: *mut c_void,
            pcb_data: *mut u32,
        ) -> i32;
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    let sub = wide(r"Software\Microsoft\Windows\CurrentVersion\Internet Settings");
    let key_enable = wide("ProxyEnable");
    let mut enabled: u32 = 0;
    let mut sz_enable: u32 = std::mem::size_of::<u32>() as u32;
    let rc_en = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            sub.as_ptr(),
            key_enable.as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            (&mut enabled as *mut u32).cast::<c_void>(),
            &mut sz_enable,
        )
    };
    if rc_en != 0 || enabled == 0 {
        return None;
    }

    let key_srv = wide("ProxyServer");
    let mut buf = [0u16; 512];
    let mut sz_srv: u32 = (buf.len() * 2) as u32;
    let rc_srv = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            sub.as_ptr(),
            key_srv.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            buf.as_mut_ptr().cast::<c_void>(),
            &mut sz_srv,
        )
    };
    if rc_srv != 0 || sz_srv < 2 {
        return None;
    }
    let words = (sz_srv as usize / 2).min(buf.len());
    let end = buf[..words].iter().position(|&c| c == 0).unwrap_or(words);
    let raw = String::from_utf16_lossy(&buf[..end]);
    normalize_windows_proxy(&raw)
}

#[cfg(not(windows))]
fn detect_windows_system_proxy() -> Option<String> {
    None
}

/// Parses macOS `scutil --proxy` output into an HTTP/SOCKS proxy URL usable by `ureq::Proxy`.
#[cfg(any(target_os = "macos", test))]
pub fn parse_scutil_proxy(text: &str) -> Option<String> {
    let mut http_en = false;
    let mut http_host = String::new();
    let mut http_port = String::new();
    let mut https_en = false;
    let mut https_host = String::new();
    let mut https_port = String::new();
    let mut socks_en = false;
    let mut socks_host = String::new();
    let mut socks_port = String::new();

    for line in text.lines() {
        let Some((k, v)) = line.split_once(':') else {
            continue;
        };
        let key = k.trim();
        let val = v.trim();
        match key {
            "HTTPEnable" => http_en = val == "1",
            "HTTPProxy" => http_host = val.to_string(),
            "HTTPPort" => http_port = val.to_string(),
            "HTTPSEnable" => https_en = val == "1",
            "HTTPSProxy" => https_host = val.to_string(),
            "HTTPSPort" => https_port = val.to_string(),
            "SOCKSEnable" => socks_en = val == "1",
            "SOCKSProxy" => socks_host = val.to_string(),
            "SOCKSPort" => socks_port = val.to_string(),
            _ => {}
        }
    }
    if https_en && !https_host.is_empty() && !https_port.is_empty() {
        return Some(format!("http://{https_host}:{https_port}"));
    }
    if http_en && !http_host.is_empty() && !http_port.is_empty() {
        return Some(format!("http://{http_host}:{http_port}"));
    }
    if socks_en && !socks_host.is_empty() && !socks_port.is_empty() {
        return Some(format!("socks5://{socks_host}:{socks_port}"));
    }
    None
}

#[cfg(target_os = "macos")]
fn detect_macos_system_proxy() -> Option<String> {
    let out = Command::new("/usr/sbin/scutil")
        .arg("--proxy")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    parse_scutil_proxy(&String::from_utf8_lossy(&out.stdout))
}

#[cfg(not(target_os = "macos"))]
fn detect_macos_system_proxy() -> Option<String> {
    None
}

/// Returns the enclosing `*.app` bundle root when `exe_path` is `.../Foo.app/Contents/MacOS/<bin>`.
pub fn macos_app_bundle_root(exe_path: &Path) -> Option<PathBuf> {
    let macos_dir = exe_path.parent()?;
    if macos_dir.file_name().and_then(|n| n.to_str()) != Some("MacOS") {
        return None;
    }
    let contents_dir = macos_dir.parent()?;
    if contents_dir.file_name().and_then(|n| n.to_str()) != Some("Contents") {
        return None;
    }
    let app_dir = contents_dir.parent()?;
    if app_dir.extension().and_then(|e| e.to_str()) == Some("app") {
        Some(app_dir.to_path_buf())
    } else {
        None
    }
}

fn detect_proxy_url(target_url: &str) -> Option<String> {
    // Never proxy loopback requests (used by unit tests).
    if target_url.starts_with("http://127.0.0.1") || target_url.starts_with("http://localhost") {
        return None;
    }
    for var in ["HTTPS_PROXY", "https_proxy", "HTTP_PROXY", "http_proxy", "ALL_PROXY", "all_proxy"] {
        if let Ok(v) = std::env::var(var) {
            if let Some(p) = normalize_windows_proxy(&v) {
                return Some(p);
            }
        }
    }
    detect_windows_system_proxy().or_else(detect_macos_system_proxy)
}

pub fn build_http_agent(target_url: &str, timeout_secs: u64) -> ureq::Agent {
    let mut b = ureq::AgentBuilder::new().timeout(Duration::from_secs(timeout_secs));
    if let Some(proxy_url) = detect_proxy_url(target_url) {
        if let Ok(p) = ureq::Proxy::new(&proxy_url) {
            b = b.proxy(p);
        }
    }
    b.build()
}

fn is_allowed_download_url(url: &str, allow_http_loopback: bool) -> bool {
    if url.starts_with("https://") {
        return true;
    }
    allow_http_loopback
        && (url.starts_with("http://127.0.0.1:") || url.starts_with("http://localhost:"))
}

/// Parses GitHub's `/releases/latest` JSON payload into a verified `ReleaseInfo`.
pub fn parse_release_json(val: &Value, allow_http_loopback: bool) -> Result<ReleaseInfo> {
    if val.get("draft").and_then(Value::as_bool) == Some(true) {
        bail!("远端最新版本处于草稿状态");
    }
    if val.get("prerelease").and_then(Value::as_bool) == Some(true) {
        bail!("远端最新版本为预发布版本");
    }
    let tag = val
        .get("tag_name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow!("发布信息缺少版本号"))?;
    let (maj, min, pat) = parse_stable_semver(tag)
        .ok_or_else(|| anyhow!("远端版本号格式非正式稳定版: {tag}"))?;
    let version = format!("{maj}.{min}.{pat}");

    let release_url = val
        .get("html_url")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("https://github.com/{REPO_SLUG}/releases/tag/{tag}"));

    let assets = val
        .get("assets")
        .and_then(Value::as_array)
        .ok_or_else(|| anyhow!("发布信息缺少附件列表"))?;

    let mut download_url = None;
    let mut checksum_url = None;
    let mut asset_size = None;
    for a in assets {
        let name = a.get("name").and_then(Value::as_str).unwrap_or("");
        let url = a
            .get("browser_download_url")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        if !is_allowed_download_url(url, allow_http_loopback) {
            continue;
        }
        if name.eq_ignore_ascii_case(RELEASE_ASSET_NAME) {
            download_url = Some(url.to_string());
            asset_size = a.get("size").and_then(Value::as_u64);
        } else if name.eq_ignore_ascii_case(CHECKSUM_ASSET_NAME) {
            checksum_url = Some(url.to_string());
        }
    }

    let download_url =
        download_url.ok_or_else(|| anyhow!("该版本尚未上传 {RELEASE_ASSET_NAME} 安装包"))?;
    let checksum_url =
        checksum_url.ok_or_else(|| anyhow!("该版本缺少 {CHECKSUM_ASSET_NAME} 校验文件"))?;

    let release_notes = val
        .get("body")
        .and_then(Value::as_str)
        .map(summarize_release_notes)
        .unwrap_or_default();
    let published_at = val
        .get("published_at")
        .and_then(Value::as_str)
        .map(str::to_string);

    Ok(ReleaseInfo {
        version,
        release_url,
        download_url,
        checksum_url,
        release_notes,
        published_at,
        asset_size,
    })
}

fn summarize_release_notes(raw: &str) -> String {
    let mut lines = Vec::new();
    for line in raw.lines() {
        let clean = line
            .trim()
            .trim_start_matches('#')
            .trim_start_matches(['-', '*', '•'])
            .trim();
        if clean.is_empty()
            || clean.starts_with("Full Changelog:")
            || clean.starts_with("http://")
            || clean.starts_with("https://")
        {
            continue;
        }
        lines.push(clean.to_string());
        if lines.len() >= 3 {
            break;
        }
    }
    let joined = lines.join("；");
    if joined.chars().count() > 140 {
        let mut s: String = joined.chars().take(138).collect();
        s.push('…');
        s
    } else {
        joined
    }
}

pub fn parse_redirect_location(location: &str) -> Result<ReleaseInfo> {
    let trimmed = location.trim();
    let tag_part = trimmed
        .split("/releases/tag/")
        .nth(1)
        .map(|s| s.split(['?', '#', '/']).next().unwrap_or(""))
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow!("尚未发布正式版本"))?;
    let (maj, min, pat) = parse_stable_semver(tag_part)
        .ok_or_else(|| anyhow!("远端版本号格式非正式稳定版: {tag_part}"))?;
    let version = format!("{maj}.{min}.{pat}");
    Ok(ReleaseInfo {
        version,
        release_url: format!("https://github.com/{REPO_SLUG}/releases/tag/{tag_part}"),
        download_url: format!(
            "https://github.com/{REPO_SLUG}/releases/download/{tag_part}/{RELEASE_ASSET_NAME}"
        ),
        checksum_url: format!(
            "https://github.com/{REPO_SLUG}/releases/download/{tag_part}/{CHECKSUM_ASSET_NAME}"
        ),
        release_notes: String::new(),
        published_at: None,
        asset_size: None,
    })
}

fn fetch_latest_via_web_redirect(web_url: &str) -> Result<ReleaseInfo> {
    let mut b = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(12))
        .redirects(0);
    if let Some(proxy_url) = detect_proxy_url(web_url) {
        if let Ok(p) = ureq::Proxy::new(&proxy_url) {
            b = b.proxy(p);
        }
    }
    let agent = b.build();
    let resp = agent
        .get(web_url)
        .set("User-Agent", &format!("token-lite/{CURRENT_VERSION}"))
        .call();
    match resp {
        Ok(r) => {
            if let Some(loc) = r.header("location") {
                return parse_redirect_location(loc);
            }
            parse_redirect_location(r.get_url())
        }
        Err(ureq::Error::Status(404, _)) => bail!("尚未发布正式版本"),
        Err(_) => bail!("无法连接 GitHub 检查更新"),
    }
}

pub fn fetch_latest_release(api_url_override: Option<&str>) -> Result<ReleaseInfo> {
    let url = api_url_override.unwrap_or(RELEASE_API_URL);
    let allow_http = api_url_override.is_some();
    let agent = build_http_agent(url, 12);
    let resp = agent
        .get(url)
        .set("Accept", "application/vnd.github+json")
        .set("User-Agent", &format!("token-lite/{CURRENT_VERSION}"))
        .call();

    match resp {
        Ok(r) => {
            let body = r.into_json::<Value>().context("解析更新响应失败")?;
            parse_release_json(&body, allow_http)
        }
        Err(ureq::Error::Status(404, _)) => bail!("尚未发布正式版本"),
        // Shared proxy exit IPs frequently hit GitHub's 60 req/hr unauthenticated API limit;
        // fall back transparently to the rate-limit-free web `/releases/latest` 302 redirect.
        Err(ureq::Error::Status(403 | 429, _)) if api_url_override.is_none() => {
            fetch_latest_via_web_redirect(RELEASE_WEB_LATEST_URL)
        }
        Err(ureq::Error::Status(403 | 429, _)) => bail!("GitHub 接口暂时限流，稍后会自动重试"),
        Err(_) if api_url_override.is_none() => {
            fetch_latest_via_web_redirect(RELEASE_WEB_LATEST_URL)
        }
        Err(_) => bail!("无法连接 GitHub 检查更新"),
    }
}

/// Downloads `SHA256SUMS.txt` and `token-lite.exe` into `staged_new`, then verifies PE magic + SHA-256.
/// Cleans up `staged_new` automatically if any step fails.
pub fn download_and_verify(
    download_url: &str,
    checksum_url: &str,
    staged_new: &Path,
) -> Result<()> {
    let cs_agent = build_http_agent(checksum_url, 20);
    let cs_resp = cs_agent
        .get(checksum_url)
        .set("User-Agent", &format!("token-lite/{CURRENT_VERSION}"))
        .call()
        .map_err(|_| anyhow!("下载校验文件失败"))?;
    let mut cs_buf = Vec::new();
    cs_resp
        .into_reader()
        .take(MAX_CHECKSUM_BYTES)
        .read_to_end(&mut cs_buf)
        .context("读取校验文件失败")?;
    let cs_text = String::from_utf8_lossy(&cs_buf);
    let expected_sha = parse_checksum_for_asset(&cs_text, RELEASE_ASSET_NAME)
        .ok_or_else(|| anyhow!("校验文件中未找到 {RELEASE_ASSET_NAME} 的有效 SHA-256"))?;

    let bin_agent = build_http_agent(download_url, 120);
    let bin_resp = bin_agent
        .get(download_url)
        .set("User-Agent", &format!("token-lite/{CURRENT_VERSION}"))
        .call()
        .map_err(|_| anyhow!("下载新版程序失败"))?;

    let write_res = (|| -> Result<()> {
        let mut reader = bin_resp.into_reader().take(MAX_BINARY_BYTES + 1);
        let mut out = File::create(staged_new).context("无法创建更新临时文件")?;
        let mut buf = [0u8; 64 * 1024];
        let mut total: u64 = 0;
        loop {
            let n = reader.read(&mut buf).context("下载新版程序中断")?;
            if n == 0 {
                break;
            }
            total += n as u64;
            if total > MAX_BINARY_BYTES {
                bail!("下载文件超出安全体积上限");
            }
            out.write_all(&buf[..n]).context("写入更新临时文件失败")?;
        }
        out.sync_all().context("刷新临时文件到磁盘失败")?;
        Ok(())
    })();

    if let Err(err) = write_res {
        let _ = fs::remove_file(staged_new);
        return Err(err);
    }

    if let Err(err) = verify_staged_binary(staged_new, &expected_sha) {
        let _ = fs::remove_file(staged_new);
        return Err(err);
    }
    Ok(())
}

/// Verifies the downloaded payload magic (PE `MZ` on Windows, gzip `1F 8B` on macOS)
/// and exact SHA-256 against `expected_sha256`.
pub fn verify_staged_binary(staged_path: &Path, expected_sha256: &str) -> Result<()> {
    let want = expected_sha256.trim().to_ascii_lowercase();
    if want.len() != 64 || !want.bytes().all(|b| b.is_ascii_hexdigit()) {
        bail!("目标 SHA-256 校验码格式非法");
    }
    let meta = fs::metadata(staged_path).context("读取下载文件元数据失败")?;
    if meta.len() < 2 || meta.len() > MAX_BINARY_BYTES {
        bail!("下载文件体积异常");
    }
    let mut f = File::open(staged_path).context("无法打开下载文件进行校验")?;
    let mut magic = [0u8; 2];
    f.read_exact(&mut magic).context("读取文件头失败")?;
    #[cfg(target_os = "macos")]
    {
        if magic != [0x1f, 0x8b] {
            bail!("下载内容不是有效的 macOS 安装归档");
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        if &magic != b"MZ" {
            bail!("下载内容不是有效的 Windows 可执行文件");
        }
    }

    let mut hasher = Sha256::new();
    hasher.update(magic);
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf).context("计算 SHA-256 失败")?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let actual = hex::encode(hasher.finalize());
    if actual != want {
        bail!("文件 SHA-256 校验未通过，已取消替换");
    }
    Ok(())
}

pub fn staged_paths_for(current_exe: &Path) -> (PathBuf, PathBuf) {
    let base = macos_app_bundle_root(current_exe).unwrap_or_else(|| current_exe.to_path_buf());
    let mut new_os = base.as_os_str().to_os_string();
    new_os.push(".new");
    let mut old_os = base.as_os_str().to_os_string();
    old_os.push(".old");
    (PathBuf::from(new_os), PathBuf::from(old_os))
}

#[cfg(target_os = "macos")]
fn is_macho_binary(path: &Path) -> bool {
    let Ok(mut f) = File::open(path) else {
        return false;
    };
    let mut magic = [0u8; 4];
    if f.read_exact(&mut magic).is_err() {
        return false;
    }
    matches!(
        magic,
        [0xcf, 0xfa, 0xed, 0xfe]
            | [0xce, 0xfa, 0xed, 0xfe]
            | [0xfe, 0xed, 0xfa, 0xcf]
            | [0xca, 0xfe, 0xba, 0xbe]
    )
}

#[cfg(target_os = "macos")]
pub fn swap_binary_atomically(current_exe: &Path, staged_archive: &Path) -> Result<PathBuf> {
    use std::os::unix::fs::PermissionsExt;

    if !staged_archive.is_file() {
        bail!("待替换的新版临时文件不存在");
    }
    let app_root = macos_app_bundle_root(current_exe);
    let target = app_root
        .clone()
        .unwrap_or_else(|| current_exe.to_path_buf());
    let parent = target
        .parent()
        .ok_or_else(|| anyhow!("无法定位程序所在目录"))?;
    let extract_dir = parent.join(format!(".token-lite-stage-{}", std::process::id()));
    let _ = fs::remove_dir_all(&extract_dir);
    fs::create_dir_all(&extract_dir).context("无法创建更新解压目录")?;

    let status = Command::new("/usr/bin/tar")
        .args([
            "-xzf",
            staged_archive.to_string_lossy().as_ref(),
            "-C",
            extract_dir.to_string_lossy().as_ref(),
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .context("解压 macOS 更新包失败")?;
    if !status.success() {
        let _ = fs::remove_dir_all(&extract_dir);
        let _ = fs::remove_file(staged_archive);
        bail!("macOS 更新包解压失败");
    }

    let extracted_app = extract_dir.join("Token Lite.app");
    let extracted_bin = extracted_app.join("Contents").join("MacOS").join("token-lite");
    if !is_macho_binary(&extracted_bin) {
        let _ = fs::remove_dir_all(&extract_dir);
        let _ = fs::remove_file(staged_archive);
        bail!("更新包内缺少有效的 macOS 可执行文件");
    }
    let _ = fs::set_permissions(&extracted_bin, fs::Permissions::from_mode(0o755));

    let (_, backup_old) = staged_paths_for(current_exe);
    if backup_old.exists() {
        if backup_old.is_dir() {
            let _ = fs::remove_dir_all(&backup_old);
        } else {
            let _ = fs::remove_file(&backup_old);
        }
    }

    let replacement_src = if app_root.is_some() {
        extracted_app
    } else {
        extracted_bin
    };
    if let Err(err) = fs::rename(&target, &backup_old) {
        let _ = fs::remove_dir_all(&extract_dir);
        return Err(err).context("无法备份当前程序（请确认应用程序目录可写）");
    }
    if let Err(err) = fs::rename(&replacement_src, &target) {
        let _ = fs::rename(&backup_old, &target);
        let _ = fs::remove_dir_all(&extract_dir);
        return Err(err).context("替换新版程序失败，已自动恢复旧版");
    }
    let _ = fs::remove_dir_all(&extract_dir);
    let _ = fs::remove_file(staged_archive);
    Ok(backup_old)
}

/// Atomically swaps `current_exe` with `staged_new` by renaming `current_exe -> .old`,
/// then `staged_new -> current_exe`. If the second rename fails, rolls back `.old -> current_exe`.
#[cfg(not(target_os = "macos"))]
pub fn swap_binary_atomically(current_exe: &Path, staged_new: &Path) -> Result<PathBuf> {
    if !staged_new.is_file() {
        bail!("待替换的新版临时文件不存在");
    }
    let (_, backup_old) = staged_paths_for(current_exe);
    if backup_old.exists() {
        let _ = fs::remove_file(&backup_old);
    }
    fs::rename(current_exe, &backup_old).context("无法备份当前程序文件（请确认目录可写）")?;
    if let Err(err) = fs::rename(staged_new, current_exe) {
        // Critical rollback: never leave the user without a working executable.
        let _ = fs::rename(&backup_old, current_exe);
        return Err(err).context("替换新版程序失败，已自动恢复旧版");
    }
    Ok(backup_old)
}

/// Cleans up leftover `.old` and `.new` artifacts from a previous self-update.
pub fn cleanup_old_binary() {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let (staged_new, backup_old) = staged_paths_for(&exe);
    if backup_old.exists() {
        if backup_old.is_dir() {
            let _ = fs::remove_dir_all(&backup_old);
        } else {
            let _ = fs::remove_file(&backup_old);
        }
    }
    if staged_new.exists() {
        let _ = fs::remove_file(&staged_new);
    }
}

pub fn dir_is_writable(exe_path: &Path) -> bool {
    let Some(dir) = exe_path.parent() else {
        return false;
    };
    let probe = dir.join(format!(".token-lite-write-probe-{}.tmp", std::process::id()));
    match File::create(&probe) {
        Ok(_) => {
            let _ = fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

pub fn spawn_updated_exe(exe_path: &Path) -> Result<()> {
    #[cfg(target_os = "macos")]
    {
        if let Some(app_root) = macos_app_bundle_root(exe_path) {
            Command::new("/usr/bin/open")
                .args(["-n", app_root.to_string_lossy().as_ref(), "--args", "--after-update"])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .context("启动新版 macOS 应用失败")?;
            return Ok(());
        }
    }
    let mut cmd = Command::new(exe_path);
    cmd.arg("--after-update")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd.spawn().context("启动新版程序失败")?;
    Ok(())
}

pub fn open_release_url(url: &str) -> Result<()> {
    let clean = url.trim();
    if !clean.starts_with(ALLOWED_HTML_PREFIX)
        || clean.contains('"')
        || clean.contains('\n')
        || clean.contains('\r')
    {
        bail!("不支持打开非官方发布页链接");
    }
    #[cfg(windows)]
    {
        Command::new("cmd")
            .args(["/C", "start", "", clean])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .context("无法打开浏览器")?;
    }
    #[cfg(target_os = "macos")]
    {
        Command::new("/usr/bin/open")
            .arg(clean)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .context("无法打开浏览器")?;
    }
    Ok(())
}

pub fn now_ms() -> i64 {
    Local::now().timestamp_millis()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;

    #[test]
    fn semver_comparison_handles_stable_and_rejects_prerelease() {
        assert!(is_newer_version("0.1.0", "v0.2.0"));
        assert!(is_newer_version("0.1.0", "0.1.1"));
        assert!(is_newer_version("0.9.9", "v1.0.0"));
        assert!(!is_newer_version("0.2.0", "v0.2.0"));
        assert!(!is_newer_version("0.2.0", "v0.1.9"));
        assert!(!is_newer_version("0.1.0", "v0.2.0-rc1"));
        assert!(!is_newer_version("0.1.0", "v0.2.0-dv"));
        assert!(!is_newer_version("0.1.0", "not-a-version"));
    }

    #[test]
    fn checksum_parser_extracts_exact_asset_and_rejects_malformed() {
        let h = "a".repeat(64);
        let other = "b".repeat(64);
        let txt = format!(
            "\u{feff}# sha256 sums\n{other}  other-tool.exe\n{} *./token-lite.exe\n",
            h.to_uppercase()
        );
        assert_eq!(parse_checksum_for_asset(&txt, "token-lite.exe"), Some(h));
        assert_eq!(
            parse_checksum_for_asset("short123  token-lite.exe\n", "token-lite.exe"),
            None
        );
        assert_eq!(
            parse_checksum_for_asset(
                &format!("{}  token-lite.exe\n", "z".repeat(64)),
                "token-lite.exe"
            ),
            None
        );
    }

    #[test]
    fn windows_proxy_parser_handles_plain_and_protocol_map() {
        assert_eq!(
            normalize_windows_proxy("127.0.0.1:7897"),
            Some("http://127.0.0.1:7897".to_string())
        );
        assert_eq!(
            normalize_windows_proxy("http=127.0.0.1:7897;https=127.0.0.1:7898"),
            Some("http://127.0.0.1:7898".to_string())
        );
        assert_eq!(
            normalize_windows_proxy("socks=127.0.0.1:1080"),
            Some("socks5://127.0.0.1:1080".to_string())
        );
        assert_eq!(normalize_windows_proxy("   "), None);
    }

    #[test]
    fn parse_redirect_location_extracts_stable_release_urls() {
        let r = parse_redirect_location(
            "https://github.com/linjunsu/token-lite/releases/tag/v0.2.0",
        )
        .unwrap();
        assert_eq!(r.version, "0.2.0");
        assert_eq!(
            r.download_url,
            format!(
                "https://github.com/linjunsu/token-lite/releases/download/v0.2.0/{RELEASE_ASSET_NAME}"
            )
        );
        assert_eq!(
            r.checksum_url,
            "https://github.com/linjunsu/token-lite/releases/download/v0.2.0/SHA256SUMS.txt"
        );
        // Relative location header also supported; prerelease and bare /releases rejected.
        let rel = parse_redirect_location("/linjunsu/token-lite/releases/tag/v1.3.4").unwrap();
        assert_eq!(rel.version, "1.3.4");
        assert!(parse_redirect_location("https://github.com/linjunsu/token-lite/releases").is_err());
        assert!(parse_redirect_location(
            "https://github.com/linjunsu/token-lite/releases/tag/v0.2.0-rc1"
        )
        .is_err());
    }

    #[test]
    fn macos_scutil_proxy_and_bundle_root_parse_correctly() {
        let scutil = "<dictionary> {\n  HTTPEnable : 1\n  HTTPPort : 7897\n  HTTPProxy : 127.0.0.1\n  HTTPSEnable : 1\n  HTTPSPort : 7898\n  HTTPSProxy : 127.0.0.1\n}\n";
        assert_eq!(
            parse_scutil_proxy(scutil),
            Some("http://127.0.0.1:7898".to_string())
        );
        let socks_only = "<dictionary> {\n  HTTPEnable : 0\n  SOCKSEnable : 1\n  SOCKSPort : 1080\n  SOCKSProxy : 127.0.0.1\n}\n";
        assert_eq!(
            parse_scutil_proxy(socks_only),
            Some("socks5://127.0.0.1:1080".to_string())
        );
        assert_eq!(parse_scutil_proxy("<dictionary> { HTTPEnable : 0 }"), None);

        assert_eq!(
            macos_app_bundle_root(Path::new(
                "/Applications/Token Lite.app/Contents/MacOS/token-lite"
            )),
            Some(PathBuf::from("/Applications/Token Lite.app"))
        );
        assert_eq!(
            macos_app_bundle_root(Path::new("/usr/local/bin/token-lite")),
            None
        );
    }

    #[test]
    fn verify_staged_binary_catches_hash_mismatch_and_non_pe_payload() {
        let tmp = std::env::temp_dir().join(format!("tl-upd-verify-{}", std::process::id()));
        let _ = fs::create_dir_all(&tmp);

        let pe_path = tmp.join(RELEASE_ASSET_NAME);
        let payload: &[u8] = if cfg!(target_os = "macos") {
            b"\x1f\x8b\x08\x00fake-tgz-payload-for-test"
        } else {
            b"MZ\x90\x00fake-pe-payload-for-test"
        };
        fs::write(&pe_path, payload).unwrap();
        let good_sha = hex::encode(Sha256::digest(payload));
        assert!(verify_staged_binary(&pe_path, &good_sha).is_ok());

        // Corrupted hash must be rejected.
        let bad_sha = "0".repeat(64);
        assert!(verify_staged_binary(&pe_path, &bad_sha).is_err());

        // HTML proxy error page must be rejected even if hash matches!
        let html_path = tmp.join("captive.bin");
        let html_bytes = b"<html><body>502 Bad Gateway</body></html>";
        fs::write(&html_path, html_bytes).unwrap();
        let html_sha = hex::encode(Sha256::digest(html_bytes));
        assert!(verify_staged_binary(&html_path, &html_sha).is_err());

        let _ = fs::remove_dir_all(&tmp);
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn swap_binary_atomically_replaces_and_rolls_back_on_failure() {
        let tmp = std::env::temp_dir().join(format!("tl-upd-swap-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();

        let cur = tmp.join("token-lite.exe");
        let (staged, backup) = staged_paths_for(&cur);
        fs::write(&cur, b"MZ-old-v0.1.0").unwrap();

        // Counterexample: missing staged file must fail and keep current exe intact.
        assert!(swap_binary_atomically(&cur, &staged).is_err());
        assert_eq!(fs::read(&cur).unwrap(), b"MZ-old-v0.1.0");

        // Happy path: staged replaces current and backup holds old binary.
        fs::write(&staged, b"MZ-new-v0.2.0").unwrap();
        let old_path = swap_binary_atomically(&cur, &staged).unwrap();
        assert_eq!(old_path, backup);
        assert_eq!(fs::read(&cur).unwrap(), b"MZ-new-v0.2.0");
        assert_eq!(fs::read(&backup).unwrap(), b"MZ-old-v0.1.0");
        assert!(!staged.exists());

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn end_to_end_local_mock_release_download_verify_and_tamper_rejection() {
        let pe_bytes: Vec<u8> = if cfg!(target_os = "macos") {
            b"\x1f\x8b\x08\x00token-lite-release-v9.9.9-macos-tgz".to_vec()
        } else {
            b"MZ\x90\x00token-lite-release-v9.9.9-binary".to_vec()
        };
        let good_sha = hex::encode(Sha256::digest(&pe_bytes));
        let bad_sha = "f".repeat(64);
        let asset_dl_path = format!("/dl/{RELEASE_ASSET_NAME}");

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let pe_clone = pe_bytes.clone();
        let good_clone = good_sha.clone();
        let bad_clone = bad_sha.clone();
        let dl_path_clone = asset_dl_path.clone();

        std::thread::spawn(move || {
            for stream in listener.incoming().take(5).flatten() {
                let mut reader = BufReader::new(&stream);
                let mut req_line = String::new();
                if reader.read_line(&mut req_line).is_err() {
                    continue;
                }
                let path = req_line.split_whitespace().nth(1).unwrap_or("/");
                let mut s = stream;
                let (ct, body): (&str, Vec<u8>) = if path == "/releases/latest" {
                    (
                        "application/json",
                        json!({
                            "tag_name": "v9.9.9",
                            "draft": false,
                            "prerelease": false,
                            "html_url": "https://github.com/linjunsu/token-lite/releases/tag/v9.9.9",
                            "body": "## 更新内容\n- 性能再提升\n- 修复小问题",
                            "published_at": "2026-12-20T00:00:00Z",
                            "assets": [
                                {
                                    "name": RELEASE_ASSET_NAME,
                                    "size": pe_clone.len(),
                                    "browser_download_url": format!("http://127.0.0.1:{port}{dl_path_clone}")
                                },
                                {
                                    "name": "SHA256SUMS.txt",
                                    "size": 90,
                                    "browser_download_url": format!("http://127.0.0.1:{port}/dl/SHA256SUMS.txt")
                                }
                            ]
                        })
                        .to_string()
                        .into_bytes(),
                    )
                } else if path == dl_path_clone {
                    ("application/octet-stream", pe_clone.clone())
                } else if path == "/dl/SHA256SUMS.txt" {
                    (
                        "text/plain",
                        format!("{good_clone}  {RELEASE_ASSET_NAME}\n").into_bytes(),
                    )
                } else if path == "/dl/BAD_SUMS.txt" {
                    (
                        "text/plain",
                        format!("{bad_clone}  {RELEASE_ASSET_NAME}\n").into_bytes(),
                    )
                } else {
                    ("text/plain", b"not found".to_vec())
                };
                let hdr = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: {ct}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = s.write_all(hdr.as_bytes());
                let _ = s.write_all(&body);
            }
        });

        let api_url = format!("http://127.0.0.1:{port}/releases/latest");
        let info = fetch_latest_release(Some(&api_url)).unwrap();
        assert_eq!(info.version, "9.9.9");
        assert!(is_newer_version(CURRENT_VERSION, &info.version));
        assert!(info.release_notes.contains("性能再提升"));

        let tmp = std::env::temp_dir().join(format!("tl-upd-e2e-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();
        let staged = tmp.join("token-lite.exe.new");

        // 1. Happy path download + SHA256 verify
        download_and_verify(&info.download_url, &info.checksum_url, &staged).unwrap();
        assert_eq!(fs::read(&staged).unwrap(), pe_bytes);

        // 2. Counterexample: tampered checksum must fail AND delete staged temp file!
        let bad_sum_url = format!("http://127.0.0.1:{port}/dl/BAD_SUMS.txt");
        let bad_staged = tmp.join("token-lite-bad.exe.new");
        assert!(download_and_verify(&info.download_url, &bad_sum_url, &bad_staged).is_err());
        assert!(!bad_staged.exists());

        let _ = fs::remove_dir_all(&tmp);
    }
}
