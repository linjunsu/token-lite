//! Orchestrates read-only incremental parsing across the 5 selected local AI tools.

pub mod antigravity;
pub mod claude;
pub mod codex;
pub mod dsh;
pub mod zcode;

use crate::db::{self, FileCursor};
use crate::pricing::PricingTable;
use anyhow::Result;
use chrono::{DateTime, Local};
use rusqlite::Connection;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, UNIX_EPOCH};

#[derive(Debug, Clone, Default, Serialize)]
pub struct ClientScanStats {
    pub files_total: u64,
    pub files_scanned: u64,
    pub files_skipped: u64,
    pub calls_emitted: u64,
    pub elapsed_ms: u64,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct ScanStats {
    pub files_total: u64,
    pub files_scanned: u64,
    pub files_skipped: u64,
    pub calls_emitted: u64,
    pub elapsed_ms: u64,
    pub per_client: BTreeMap<String, ClientScanStats>,
}

pub fn home_dir() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
}

pub fn file_meta(path: &Path) -> Option<(u64, i64)> {
    let m = fs::metadata(path).ok()?;
    let size = m.len();
    let mtime_ms = m
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    Some((size, mtime_ms))
}

pub fn sha256_prefix(buf: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(buf);
    hex::encode(h.finalize())[..16].to_string()
}

pub fn head_sha256(path: &Path, max_bytes: usize) -> String {
    let Ok(mut f) = File::open(path) else {
        return String::new();
    };
    let mut buf = vec![0u8; max_bytes];
    let n = f.read(&mut buf).unwrap_or(0);
    sha256_prefix(&buf[..n])
}

pub fn slice_sha256(path: &Path, offset: u64, len: usize) -> Option<String> {
    if len == 0 {
        return Some(String::new());
    }
    let mut f = File::open(path).ok()?;
    f.seek(SeekFrom::Start(offset)).ok()?;
    let mut buf = vec![0u8; len];
    let mut got = 0usize;
    while got < len {
        let n = f.read(&mut buf[got..]).ok()?;
        if n == 0 {
            break;
        }
        got += n;
    }
    if got < len {
        return None;
    }
    Some(sha256_prefix(&buf))
}

/// Faster than any model streams: the network held the reply back and delivered it in one burst,
/// so the recorded first token is not the real one.
const BURST_TOK_S: u64 = 1000;

/// Logs scanned before speed support are re-read newest first, at most this long per scan, so years
/// of history fill in over the next scans without holding the ledger locked.
pub const BACKFILL_BUDGET: Duration = Duration::from_secs(2);

/// (e2e, Some((stream, ttft))) in ms of one reply; the pair only when its first token time is trustworthy.
pub fn reply_durations(
    sent_ms: Option<i64>,
    first_token_ms: Option<i64>,
    last_token_ms: i64,
    output_tokens: u64,
) -> (u64, Option<(u64, u64)>) {
    let Some(sent) = sent_ms.filter(|s| *s < last_token_ms) else {
        return (0, None);
    };
    let paired = first_token_ms
        .filter(|first| *first >= sent && *first < last_token_ms)
        .map(|first| ((last_token_ms - first) as u64, (first - sent) as u64))
        .filter(|(stream, _)| output_tokens * 1000 <= stream * BURST_TOK_S);
    ((last_token_ms - sent) as u64, paired)
}

pub fn parse_ts_ms(val: &serde_json::Value) -> Option<i64> {
    if let Some(n) = val.as_i64() {
        if n > 20_000_000_000 {
            return Some(n);
        }
        if n > 1_000_000_000 {
            return Some(n * 1000);
        }
        return None;
    }
    if let Some(f) = val.as_f64() {
        if f.is_finite() && f > 1_000_000_000.0 {
            return Some(if f > 20_000_000_000.0 {
                f as i64
            } else {
                (f * 1000.0) as i64
            });
        }
        return None;
    }
    if let Some(s) = val.as_str() {
        return parse_ts_str(s);
    }
    None
}

pub fn parse_ts_str(raw: &str) -> Option<i64> {
    let s = raw.trim();
    if s.is_empty() || s.starts_with("0001-") {
        return None;
    }
    if let Ok(dt) = DateTime::parse_from_rfc3339(s) {
        return Some(dt.timestamp_millis());
    }
    // Handle SQLite "YYYY-MM-DD HH:MM:SS.ffffff+00:00"
    let normalized = if s.len() > 10 && s.as_bytes()[10] == b' ' {
        format!("{}T{}", &s[..10], &s[11..])
    } else {
        s.to_string()
    };
    DateTime::parse_from_rfc3339(&normalized)
        .ok()
        .map(|dt| dt.timestamp_millis())
}

pub fn open_sqlite_ro(path: &Path) -> Result<Connection> {
    let flags = rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let conn = Connection::open_with_flags(path, flags)?;
    let _ = conn.busy_timeout(std::time::Duration::from_millis(2500));
    Ok(conn)
}

pub fn db_wal_fingerprint(db_path: &Path) -> Option<(u64, i64, String)> {
    let (sz, mt) = file_meta(db_path)?;
    let mut wal_os = db_path.as_os_str().to_os_string();
    wal_os.push("-wal");
    let wal_path = PathBuf::from(wal_os);
    // Treat absent or 0-byte WAL identically: opening a WAL DB read-only can touch/create
    // a transient 0-byte WAL with no uncommitted frames, which must not bust bookmarks.
    let (wsz, wmt) = match file_meta(&wal_path) {
        Some((s, m)) if s > 0 => (s, m),
        _ => (0, 0),
    };
    Some((sz.saturating_add(wsz), mt.max(wmt), format!("{sz}:{mt}|{wsz}:{wmt}")))
}

pub fn bytes_contains(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty() && memchr::memmem::find(haystack, needle).is_some()
}

pub fn save_file_cursor(
    conn: &Connection,
    path: &str,
    size: u64,
    mtime_ms: i64,
    byte_offset: u64,
    head_hash: String,
    state_json: String,
) {
    let _ = db::save_cursor(
        conn,
        &FileCursor {
            path: path.to_string(),
            size,
            mtime_ms,
            byte_offset,
            head_hash,
            state_json,
        },
    );
}

pub fn url_decode_simple(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hi = (bytes[i + 1] as char).to_digit(16);
            let lo = (bytes[i + 2] as char).to_digit(16);
            if let (Some(h), Some(l)) = (hi, lo) {
                out.push(((h << 4) | l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn uri_to_fs_path(uri: &str) -> String {
    let raw = uri.trim();
    let rest = raw
        .strip_prefix("file:///")
        .or_else(|| raw.strip_prefix("file://"))
        .unwrap_or(raw);
    let decoded = url_decode_simple(rest);
    if decoded.starts_with('/') && decoded.len() >= 3 && decoded.as_bytes()[2] == b':' {
        decoded[1..].to_string()
    } else {
        decoded
    }
}

pub fn run_scan(conn: &mut Connection, pricing: &PricingTable) -> Result<ScanStats> {
    let t0 = Instant::now();
    let mut stats = ScanStats::default();
    let Some(home) = home_dir() else {
        return Ok(stats);
    };

    type ScannerFn = fn(&Connection, &PricingTable, &Path) -> Result<ClientScanStats>;
    let jobs: Vec<(&str, ScannerFn)> = vec![
        ("claude", claude::scan),
        ("codex", codex::scan),
        ("dsh", dsh::scan),
        ("zcode", zcode::scan),
        ("antigravity", antigravity::scan),
    ];

    for (name, func) in jobs {
        let ct0 = Instant::now();
        let res = (|| -> Result<ClientScanStats> {
            let tx = conn.transaction()?;
            let s = func(&tx, pricing, &home)?;
            tx.commit()?;
            Ok(s)
        })();
        let mut cs = match res {
            Ok(s) => s,
            Err(err) => ClientScanStats {
                error: Some(err.to_string()),
                ..Default::default()
            },
        };
        cs.elapsed_ms = ct0.elapsed().as_millis() as u64;
        stats.files_total += cs.files_total;
        stats.files_scanned += cs.files_scanned;
        stats.files_skipped += cs.files_skipped;
        stats.calls_emitted += cs.calls_emitted;
        stats.per_client.insert(name.to_string(), cs);
    }

    db::sync_rollups(conn)?;
    // Fast parent/subagent sync for SQLite-backed tools (~30ms); DSH header backfill runs once.
    if let Some(home) = home_dir() {
        let tx = conn.transaction()?;
        antigravity::sync_metadata(&tx, &home);
        zcode::sync_metadata(&tx, &home);
        if db::get_meta(&tx, "dsh_parents_v1").is_none() {
            dsh::sync_metadata(&tx, &home);
            let _ = db::set_meta(&tx, "dsh_parents_v1", "1");
        }
        tx.commit()?;
    }
    stats.elapsed_ms = t0.elapsed().as_millis() as u64;
    let now_ms = Local::now().timestamp_millis();
    let _ = db::set_meta(conn, "last_scan_ms", &now_ms.to_string());
    let _ = db::set_meta(conn, "last_scan_duration_ms", &stats.elapsed_ms.to_string());
    let _ = db::set_meta(conn, "last_scan_files", &stats.files_total.to_string());
    Ok(stats)
}
