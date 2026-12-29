//! Single SQLite ledger storing deduped calls, session metadata, file bookmarks, and cached quotas.

use anyhow::Result;
use chrono::{Datelike, Local, NaiveDate, TimeZone};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

#[derive(Debug, Clone)]
pub struct CallRecord {
    pub call_key: String,
    pub client: String,
    pub session_id: String,
    pub day: String, // YYYY-MM-DD in local timezone
    pub ts_ms: i64,
    pub model: String,
    pub input_tokens: u64,       // non-cached input ONLY
    pub output_tokens: u64,      // total output incl. reasoning
    pub reasoning_tokens: u64,   // subset of output_tokens
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
    pub cost_usd: f64,
    pub e2e_duration_ms: u64,
    pub e2e_output_tokens: u64,
    pub stream_duration_ms: u64,
    pub stream_output_tokens: u64,
    pub ttft_ms: u64,
    pub has_stream_timing: bool,
}

#[derive(Debug, Clone, Default)]
pub struct SessionPatch {
    pub client: String,
    pub session_id: String,
    pub title: Option<String>,
    pub project_id: Option<String>,
    pub project_label: Option<String>,
    pub last_model: Option<String>,
    pub started_at_ms: Option<i64>,
    pub last_used_at_ms: Option<i64>,
    pub parent_session_id: Option<String>,
    pub is_subagent: Option<bool>,
    pub agent_role: Option<String>,
}

#[derive(Debug, Clone)]
pub struct FileCursor {
    pub path: String,
    pub size: u64,
    pub mtime_ms: i64,
    pub byte_offset: u64,
    pub head_hash: String,
    pub state_json: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LimitWindow {
    pub label: String,
    pub remaining_pct: f64,
    pub used_pct: f64,
    pub reset_at_ms: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderLimits {
    pub provider: String,
    pub source: String, // "oauth" | "cli" | "local" | "error"
    pub status: String, // "ok" | "error" | "unavailable"
    pub message: Option<String>,
    pub updated_at_ms: i64,
    pub windows: Vec<LimitWindow>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SpeedStats {
    pub pure_tok_s: Option<f64>,
    pub e2e_tok_s: Option<f64>,
    pub ttft_ratio: Option<f64>,
    pub avg_ttft_ms: Option<f64>,
    pub stream_samples: u64,
    pub e2e_samples: u64,
    pub total_samples: u64,
    pub mode: &'static str, // "pure" | "e2e" | "none"
}

#[derive(Debug, Clone, Copy, Default)]
pub struct SpeedSums {
    pub e2e_ms: u64,
    pub e2e_out: u64,
    pub stream_ms: u64,
    pub stream_out: u64,
    pub ttft_ms: u64,
    pub stream_samples: u64,
    pub e2e_samples: u64,
    pub total_samples: u64,
}

impl SpeedStats {
    pub fn from_sums(s: SpeedSums) -> Self {
        let pure_tok_s = if s.stream_ms > 0 && s.stream_out > 0 {
            Some((s.stream_out as f64) * 1000.0 / (s.stream_ms as f64))
        } else {
            None
        };
        let e2e_tok_s = if s.e2e_ms > 0 && s.e2e_out > 0 {
            Some((s.e2e_out as f64) * 1000.0 / (s.e2e_ms as f64))
        } else {
            None
        };
        let ttft_ratio = if s.stream_samples > 0 && (s.ttft_ms + s.stream_ms) > 0 {
            Some((s.ttft_ms as f64) / ((s.ttft_ms + s.stream_ms) as f64))
        } else {
            None
        };
        let avg_ttft_ms = if s.stream_samples > 0 {
            Some((s.ttft_ms as f64) / (s.stream_samples as f64))
        } else {
            None
        };
        let mode = if pure_tok_s.is_some() {
            "pure"
        } else if e2e_tok_s.is_some() {
            "e2e"
        } else {
            "none"
        };
        Self {
            pure_tok_s,
            e2e_tok_s,
            ttft_ratio,
            avg_ttft_ms,
            stream_samples: s.stream_samples,
            e2e_samples: s.e2e_samples,
            total_samples: s.total_samples,
            mode,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ModelRow {
    pub model: String,
    pub total_tokens: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cost_usd: f64,
    pub call_count: u64,
    pub speed: SpeedStats,
}

#[derive(Debug, Clone, Serialize)]
pub struct ClientRow {
    pub client: String,
    pub total_tokens: u64,
    pub cost_usd: f64,
    pub session_count: u64,
    pub speed: SpeedStats,
}

#[derive(Debug, Clone, Serialize)]
pub struct DayBucket {
    pub day: String,
    pub total_tokens: u64,
    pub cost_usd: f64,
    pub call_count: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct OverviewPayload {
    pub period: String,
    pub today_key: String,
    pub month_key: String,
    pub total_tokens: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
    pub cost_usd: f64,
    pub cache_hit_pct: f64,
    pub session_count: u64,
    pub call_count: u64,
    pub speed: SpeedStats,
    pub models: Vec<ModelRow>,
    pub clients: Vec<ClientRow>,
    pub daily30: Vec<DayBucket>,
    pub heatmap: Vec<DayBucket>,
    pub last_scan_ms: Option<i64>,
    pub last_scan_duration_ms: Option<u64>,
    pub last_scan_files: Option<u64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SessionItem {
    pub client: String,
    pub session_id: String,
    pub title: String,
    pub project_label: String,
    pub model: String,
    pub total_tokens: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
    pub cache_hit_pct: Option<f64>,
    pub cost_usd: f64,
    pub last_used_at_ms: i64,
    pub call_count: u64,
    pub subagent_count: u64,
    pub is_subagent: bool,
    pub parent_session_id: Option<String>,
    pub agent_role: String,
    pub speed: SpeedStats,
}

#[derive(Debug, Clone, Serialize)]
pub struct SessionChild {
    pub session_id: String,
    pub title: String,
    pub agent_role: String,
    pub model: String,
    pub total_tokens: u64,
    pub cache_hit_pct: Option<f64>,
    pub cost_usd: f64,
    pub call_count: u64,
    pub last_used_at_ms: i64,
    pub speed: SpeedStats,
}

#[derive(Debug, Clone, Serialize)]
pub struct SessionsPayload {
    pub period: String,
    pub total: u64,
    pub page: u64,
    pub page_size: u64,
    pub items: Vec<SessionItem>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ProjectItem {
    pub project_id: String,
    pub project_label: String,
    pub total_tokens: u64,
    pub cost_usd: f64,
    pub session_count: u64,
    pub clients: Vec<String>,
    pub speed: SpeedStats,
}

#[derive(Debug, Clone, Serialize)]
pub struct TraySummary {
    pub today_cost_usd: f64,
    pub today_tokens: u64,
    pub today_pure_tok_s: Option<f64>,
    pub limits: Vec<ProviderLimits>,
    pub quota_window: String,
    pub peripherals: Vec<crate::peripherals::Peripheral>,
}

static INITIALIZED_DBS: OnceLock<Mutex<HashSet<PathBuf>>> = OnceLock::new();

fn ensure_schema(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         PRAGMA synchronous = NORMAL;
         CREATE TABLE IF NOT EXISTS meta (
           key TEXT PRIMARY KEY,
           value TEXT NOT NULL
         );
         CREATE TABLE IF NOT EXISTS file_cursors (
           path TEXT PRIMARY KEY,
           size INTEGER NOT NULL,
           mtime_ms INTEGER NOT NULL,
           byte_offset INTEGER NOT NULL,
           head_hash TEXT NOT NULL,
           state_json TEXT NOT NULL
         );
         CREATE TABLE IF NOT EXISTS sessions (
           client TEXT NOT NULL,
           session_id TEXT NOT NULL,
           title TEXT,
           project_id TEXT,
           project_label TEXT,
           last_model TEXT,
           started_at_ms INTEGER,
           last_used_at_ms INTEGER,
           PRIMARY KEY (client, session_id)
         );
         CREATE TABLE IF NOT EXISTS calls (
           call_key TEXT PRIMARY KEY,
           client TEXT NOT NULL,
           session_id TEXT NOT NULL,
           day TEXT NOT NULL,
           ts_ms INTEGER NOT NULL,
           model TEXT NOT NULL,
           input_tokens INTEGER NOT NULL,
           output_tokens INTEGER NOT NULL,
           reasoning_tokens INTEGER NOT NULL,
           cache_read_tokens INTEGER NOT NULL,
           cache_write_tokens INTEGER NOT NULL,
           cost_usd REAL NOT NULL,
           e2e_duration_ms INTEGER NOT NULL,
           e2e_output_tokens INTEGER NOT NULL,
           stream_duration_ms INTEGER NOT NULL,
           stream_output_tokens INTEGER NOT NULL,
           ttft_ms INTEGER NOT NULL,
           has_stream_timing INTEGER NOT NULL
         );
         CREATE INDEX IF NOT EXISTS idx_calls_day ON calls(day);
         CREATE INDEX IF NOT EXISTS idx_calls_session ON calls(client, session_id);
         CREATE INDEX IF NOT EXISTS idx_calls_client_day ON calls(client, day);
         CREATE TABLE IF NOT EXISTS limits (
           provider TEXT PRIMARY KEY,
           payload_json TEXT NOT NULL
         );
         CREATE TABLE IF NOT EXISTS dirty_days (
           day TEXT PRIMARY KEY
         );
         CREATE TABLE IF NOT EXISTS rollup (
           day TEXT NOT NULL,
           client TEXT NOT NULL,
           session_id TEXT NOT NULL,
           model TEXT NOT NULL,
           input_tokens INTEGER NOT NULL,
           output_tokens INTEGER NOT NULL,
           reasoning_tokens INTEGER NOT NULL,
           cache_read_tokens INTEGER NOT NULL,
           cache_write_tokens INTEGER NOT NULL,
           cost_usd REAL NOT NULL,
           call_count INTEGER NOT NULL,
           e2e_duration_ms INTEGER NOT NULL,
           e2e_output_tokens INTEGER NOT NULL,
           stream_duration_ms INTEGER NOT NULL,
           stream_output_tokens INTEGER NOT NULL,
           ttft_ms INTEGER NOT NULL,
           stream_samples INTEGER NOT NULL,
           e2e_samples INTEGER NOT NULL,
           last_ts_ms INTEGER NOT NULL,
           PRIMARY KEY (day, client, session_id, model)
         );
         CREATE INDEX IF NOT EXISTS idx_rollup_day ON rollup(day);
         CREATE INDEX IF NOT EXISTS idx_rollup_client_day ON rollup(client, day);
         CREATE INDEX IF NOT EXISTS idx_rollup_session ON rollup(client, session_id);
         CREATE TRIGGER IF NOT EXISTS trg_calls_ai AFTER INSERT ON calls BEGIN
           INSERT INTO dirty_days(day) VALUES (NEW.day) ON CONFLICT(day) DO NOTHING;
         END;
         CREATE TRIGGER IF NOT EXISTS trg_calls_au AFTER UPDATE ON calls BEGIN
           INSERT INTO dirty_days(day) VALUES (NEW.day) ON CONFLICT(day) DO NOTHING;
           INSERT INTO dirty_days(day) VALUES (OLD.day) ON CONFLICT(day) DO NOTHING;
         END;",
    )?;
    // Idempotent column additions for existing databases.
    for stmt in [
        "ALTER TABLE sessions ADD COLUMN parent_session_id TEXT",
        "ALTER TABLE sessions ADD COLUMN is_subagent INTEGER NOT NULL DEFAULT 0",
        "ALTER TABLE sessions ADD COLUMN agent_role TEXT",
    ] {
        let _ = conn.execute(stmt, []);
    }
    let _ = conn.execute(
        "CREATE INDEX IF NOT EXISTS idx_sessions_parent ON sessions(client, parent_session_id)",
        [],
    );
    Ok(())
}

pub fn open_db(path: &Path) -> Result<Connection> {
    let is_memory = path == Path::new(":memory:");
    if !is_memory {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
    }
    let conn = Connection::open(path)?;
    // Always set busy_timeout FIRST before any PRAGMA or query so concurrent opens never fail with 0ms SQLITE_BUSY.
    conn.busy_timeout(Duration::from_millis(10_000))?;
    if is_memory {
        ensure_schema(&conn)?;
        return Ok(conn);
    }
    let key = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let registry = INITIALIZED_DBS.get_or_init(|| Mutex::new(HashSet::new()));
    let mut guard = registry.lock().unwrap();
    if !guard.contains(&key) {
        ensure_schema(&conn)?;
        guard.insert(key);
    } else {
        drop(guard);
        conn.execute_batch("PRAGMA synchronous = NORMAL;")?;
    }
    Ok(conn)
}

/// Incrementally refreshes `rollup` strictly for days touched in `dirty_days`,
/// or bootstraps all days once if `rollup` is empty while `calls` is populated.
pub fn sync_rollups(conn: &mut Connection) -> Result<()> {
    let calls_cnt: i64 = conn.query_row("SELECT COUNT(*) FROM calls", [], |r| r.get(0)).unwrap_or(0);
    let rollup_cnt: i64 = conn.query_row("SELECT COUNT(*) FROM rollup", [], |r| r.get(0)).unwrap_or(0);
    if calls_cnt > 0 && rollup_cnt == 0 {
        let tx = conn.transaction()?;
        tx.execute("DELETE FROM rollup", [])?;
        tx.execute(
            "INSERT INTO rollup
             SELECT
               day, client, session_id, model,
               SUM(input_tokens), SUM(output_tokens), SUM(reasoning_tokens),
               SUM(cache_read_tokens), SUM(cache_write_tokens), SUM(cost_usd),
               COUNT(*),
               SUM(CASE WHEN e2e_duration_ms > 0 AND e2e_output_tokens > 0 THEN e2e_duration_ms ELSE 0 END),
               SUM(CASE WHEN e2e_duration_ms > 0 AND e2e_output_tokens > 0 THEN e2e_output_tokens ELSE 0 END),
               SUM(CASE WHEN has_stream_timing = 1 AND stream_duration_ms > 0 THEN stream_duration_ms ELSE 0 END),
               SUM(CASE WHEN has_stream_timing = 1 AND stream_duration_ms > 0 THEN stream_output_tokens ELSE 0 END),
               SUM(CASE WHEN has_stream_timing = 1 AND stream_duration_ms > 0 THEN ttft_ms ELSE 0 END),
               SUM(CASE WHEN has_stream_timing = 1 AND stream_duration_ms > 0 THEN 1 ELSE 0 END),
               SUM(CASE WHEN e2e_duration_ms > 0 AND e2e_output_tokens > 0 THEN 1 ELSE 0 END),
               MAX(ts_ms)
             FROM calls
             GROUP BY day, client, session_id, model",
            [],
        )?;
        tx.execute("DELETE FROM dirty_days", [])?;
        tx.commit()?;
        return Ok(());
    }

    let dirty: Vec<String> = {
        let mut stmt = conn.prepare("SELECT day FROM dirty_days")?;
        let rows = stmt
            .query_map([], |r| r.get::<_, String>(0))?
            .flatten()
            .collect();
        rows
    };
    if dirty.is_empty() {
        return Ok(());
    }
    let tx = conn.transaction()?;
    for d in dirty {
        tx.execute("DELETE FROM rollup WHERE day = ?1", params![d])?;
        tx.execute(
            "INSERT INTO rollup
             SELECT
               day, client, session_id, model,
               SUM(input_tokens), SUM(output_tokens), SUM(reasoning_tokens),
               SUM(cache_read_tokens), SUM(cache_write_tokens), SUM(cost_usd),
               COUNT(*),
               SUM(CASE WHEN e2e_duration_ms > 0 AND e2e_output_tokens > 0 THEN e2e_duration_ms ELSE 0 END),
               SUM(CASE WHEN e2e_duration_ms > 0 AND e2e_output_tokens > 0 THEN e2e_output_tokens ELSE 0 END),
               SUM(CASE WHEN has_stream_timing = 1 AND stream_duration_ms > 0 THEN stream_duration_ms ELSE 0 END),
               SUM(CASE WHEN has_stream_timing = 1 AND stream_duration_ms > 0 THEN stream_output_tokens ELSE 0 END),
               SUM(CASE WHEN has_stream_timing = 1 AND stream_duration_ms > 0 THEN ttft_ms ELSE 0 END),
               SUM(CASE WHEN has_stream_timing = 1 AND stream_duration_ms > 0 THEN 1 ELSE 0 END),
               SUM(CASE WHEN e2e_duration_ms > 0 AND e2e_output_tokens > 0 THEN 1 ELSE 0 END),
               MAX(ts_ms)
             FROM calls WHERE day = ?1
             GROUP BY day, client, session_id, model",
            params![d],
        )?;
        tx.execute("DELETE FROM dirty_days WHERE day = ?1", params![d])?;
    }
    tx.commit()?;
    Ok(())
}

pub fn local_day_from_ms(ts_ms: i64) -> String {
    if ts_ms > 0 {
        if let Some(dt) = Local.timestamp_millis_opt(ts_ms).single() {
            return dt.format("%Y-%m-%d").to_string();
        }
    }
    Local::now().format("%Y-%m-%d").to_string()
}

pub fn normalize_project(raw_cwd: &str) -> Option<(String, String)> {
    let trimmed = raw_cwd.trim();
    if trimmed.is_empty() {
        return None;
    }
    let normalized = trimmed.replace('\\', "/");
    // Strip Windows extended-length path prefix (e.g. \\?\C:\ljs\wb) so Codex/Claude/AG merge cleanly.
    let without_ext = normalized
        .strip_prefix("//?/")
        .or_else(|| normalized.strip_prefix("//./"))
        .unwrap_or(&normalized);
    let stripped = if without_ext == "/" || (without_ext.len() == 3 && without_ext.ends_with(":/")) {
        without_ext.to_string()
    } else {
        without_ext.trim_end_matches('/').to_string()
    };
    let lower = stripped.to_ascii_lowercase();
    let label = stripped
        .rsplit('/')
        .find(|s| !s.is_empty())
        .unwrap_or(&stripped)
        .to_string();
    let mut hasher = Sha256::new();
    hasher.update(lower.as_bytes());
    let id = hex::encode(hasher.finalize())[..16].to_string();
    Some((id, label))
}

pub fn load_cursor(conn: &Connection, path: &str) -> Option<FileCursor> {
    conn.query_row(
        "SELECT path, size, mtime_ms, byte_offset, head_hash, state_json FROM file_cursors WHERE path = ?1",
        params![path],
        |r| {
            Ok(FileCursor {
                path: r.get(0)?,
                size: r.get::<_, i64>(1)?.max(0) as u64,
                mtime_ms: r.get(2)?,
                byte_offset: r.get::<_, i64>(3)?.max(0) as u64,
                head_hash: r.get(4)?,
                state_json: r.get(5)?,
            })
        },
    )
    .optional()
    .ok()
    .flatten()
}

pub fn save_cursor(conn: &Connection, c: &FileCursor) -> Result<()> {
    conn.execute(
        "INSERT INTO file_cursors (path, size, mtime_ms, byte_offset, head_hash, state_json)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT(path) DO UPDATE SET
           size = excluded.size,
           mtime_ms = excluded.mtime_ms,
           byte_offset = excluded.byte_offset,
           head_hash = excluded.head_hash,
           state_json = excluded.state_json",
        params![c.path, c.size as i64, c.mtime_ms, c.byte_offset as i64, c.head_hash, c.state_json],
    )?;
    Ok(())
}

pub fn upsert_session(conn: &Connection, p: &SessionPatch) -> Result<()> {
    let parent_clean = p.parent_session_id.as_deref().map(str::trim).filter(|s| !s.is_empty() && *s != p.session_id);
    let is_sub_int = p.is_subagent.map(i64::from);
    conn.execute(
        "INSERT INTO sessions (
           client, session_id, title, project_id, project_label, last_model,
           started_at_ms, last_used_at_ms, parent_session_id, is_subagent, agent_role
         )
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, COALESCE(?10, 0), ?11)
         ON CONFLICT(client, session_id) DO UPDATE SET
           title = COALESCE(NULLIF(excluded.title, ''), sessions.title),
           project_id = COALESCE(NULLIF(excluded.project_id, ''), sessions.project_id),
           project_label = COALESCE(NULLIF(excluded.project_label, ''), sessions.project_label),
           last_model = COALESCE(NULLIF(excluded.last_model, ''), sessions.last_model),
           started_at_ms = CASE
             WHEN sessions.started_at_ms IS NULL THEN excluded.started_at_ms
             WHEN excluded.started_at_ms IS NOT NULL AND excluded.started_at_ms < sessions.started_at_ms THEN excluded.started_at_ms
             ELSE sessions.started_at_ms
           END,
           last_used_at_ms = CASE
             WHEN sessions.last_used_at_ms IS NULL THEN excluded.last_used_at_ms
             WHEN excluded.last_used_at_ms IS NOT NULL AND excluded.last_used_at_ms > sessions.last_used_at_ms THEN excluded.last_used_at_ms
             ELSE sessions.last_used_at_ms
           END,
           parent_session_id = COALESCE(NULLIF(excluded.parent_session_id, ''), sessions.parent_session_id),
           is_subagent = MAX(sessions.is_subagent, excluded.is_subagent),
           agent_role = COALESCE(NULLIF(excluded.agent_role, ''), sessions.agent_role)",
        params![
            p.client,
            p.session_id,
            p.title,
            p.project_id,
            p.project_label,
            p.last_model,
            p.started_at_ms,
            p.last_used_at_ms,
            parent_clean,
            is_sub_int,
            p.agent_role
        ],
    )?;
    Ok(())
}

pub fn insert_call_ignore(conn: &Connection, r: &CallRecord) -> Result<()> {
    conn.execute(
        "INSERT OR IGNORE INTO calls (
           call_key, client, session_id, day, ts_ms, model,
           input_tokens, output_tokens, reasoning_tokens, cache_read_tokens, cache_write_tokens,
           cost_usd, e2e_duration_ms, e2e_output_tokens, stream_duration_ms, stream_output_tokens,
           ttft_ms, has_stream_timing
         ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18)",
        params![
            r.call_key,
            r.client,
            r.session_id,
            r.day,
            r.ts_ms,
            r.model,
            r.input_tokens as i64,
            r.output_tokens as i64,
            r.reasoning_tokens as i64,
            r.cache_read_tokens as i64,
            r.cache_write_tokens as i64,
            r.cost_usd,
            r.e2e_duration_ms as i64,
            r.e2e_output_tokens as i64,
            r.stream_duration_ms as i64,
            r.stream_output_tokens as i64,
            r.ttft_ms as i64,
            i64::from(r.has_stream_timing)
        ],
    )?;
    Ok(())
}

/// Stores a call as read from an append-only log, correcting whatever an older version stored for it.
pub fn upsert_call(conn: &Connection, r: &CallRecord) -> Result<()> {
    conn.execute(
        "INSERT INTO calls (
           call_key, client, session_id, day, ts_ms, model,
           input_tokens, output_tokens, reasoning_tokens, cache_read_tokens, cache_write_tokens,
           cost_usd, e2e_duration_ms, e2e_output_tokens, stream_duration_ms, stream_output_tokens,
           ttft_ms, has_stream_timing
         ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18)
         ON CONFLICT(call_key) DO UPDATE SET
           input_tokens = excluded.input_tokens,
           output_tokens = excluded.output_tokens,
           reasoning_tokens = excluded.reasoning_tokens,
           cache_read_tokens = excluded.cache_read_tokens,
           cache_write_tokens = excluded.cache_write_tokens,
           cost_usd = excluded.cost_usd,
           model = excluded.model,
           e2e_duration_ms = excluded.e2e_duration_ms,
           e2e_output_tokens = excluded.e2e_output_tokens,
           stream_duration_ms = excluded.stream_duration_ms,
           stream_output_tokens = excluded.stream_output_tokens,
           ttft_ms = excluded.ttft_ms,
           has_stream_timing = excluded.has_stream_timing",
        params![
            r.call_key,
            r.client,
            r.session_id,
            r.day,
            r.ts_ms,
            r.model,
            r.input_tokens as i64,
            r.output_tokens as i64,
            r.reasoning_tokens as i64,
            r.cache_read_tokens as i64,
            r.cache_write_tokens as i64,
            r.cost_usd,
            r.e2e_duration_ms as i64,
            r.e2e_output_tokens as i64,
            r.stream_duration_ms as i64,
            r.stream_output_tokens as i64,
            r.ttft_ms as i64,
            i64::from(r.has_stream_timing)
        ],
    )?;
    Ok(())
}

/// Streaming-safe upsert: keeps the row with larger output_tokens (or total_tokens) for the same call_key.
pub fn upsert_call_max(conn: &Connection, r: &CallRecord) -> Result<()> {
    conn.execute(
        "INSERT INTO calls (
           call_key, client, session_id, day, ts_ms, model,
           input_tokens, output_tokens, reasoning_tokens, cache_read_tokens, cache_write_tokens,
           cost_usd, e2e_duration_ms, e2e_output_tokens, stream_duration_ms, stream_output_tokens,
           ttft_ms, has_stream_timing
         ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18)
         ON CONFLICT(call_key) DO UPDATE SET
           input_tokens = excluded.input_tokens,
           output_tokens = excluded.output_tokens,
           reasoning_tokens = excluded.reasoning_tokens,
           cache_read_tokens = excluded.cache_read_tokens,
           cache_write_tokens = excluded.cache_write_tokens,
           cost_usd = excluded.cost_usd,
           model = excluded.model,
           e2e_duration_ms = MAX(calls.e2e_duration_ms, excluded.e2e_duration_ms),
           e2e_output_tokens = MAX(calls.e2e_output_tokens, excluded.e2e_output_tokens),
           stream_duration_ms = MAX(calls.stream_duration_ms, excluded.stream_duration_ms),
           stream_output_tokens = MAX(calls.stream_output_tokens, excluded.stream_output_tokens),
           ttft_ms = MAX(calls.ttft_ms, excluded.ttft_ms),
           has_stream_timing = MAX(calls.has_stream_timing, excluded.has_stream_timing)
         WHERE (excluded.output_tokens >= calls.output_tokens
                AND (excluded.input_tokens + excluded.cache_read_tokens + excluded.cache_write_tokens + excluded.output_tokens)
                    >= (calls.input_tokens + calls.cache_read_tokens + calls.cache_write_tokens + calls.output_tokens))",
        params![
            r.call_key,
            r.client,
            r.session_id,
            r.day,
            r.ts_ms,
            r.model,
            r.input_tokens as i64,
            r.output_tokens as i64,
            r.reasoning_tokens as i64,
            r.cache_read_tokens as i64,
            r.cache_write_tokens as i64,
            r.cost_usd,
            r.e2e_duration_ms as i64,
            r.e2e_output_tokens as i64,
            r.stream_duration_ms as i64,
            r.stream_output_tokens as i64,
            r.ttft_ms as i64,
            i64::from(r.has_stream_timing)
        ],
    )?;
    Ok(())
}

pub fn set_meta(conn: &Connection, key: &str, value: &str) -> Result<()> {
    conn.execute(
        "INSERT INTO meta (key, value) VALUES (?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![key, value],
    )?;
    Ok(())
}

pub fn get_meta(conn: &Connection, key: &str) -> Option<String> {
    conn.query_row("SELECT value FROM meta WHERE key = ?1", params![key], |r| r.get(0))
        .optional()
        .ok()
        .flatten()
}

pub fn save_limits(conn: &Connection, lim: &ProviderLimits) -> Result<()> {
    let payload = serde_json::to_string(lim)?;
    conn.execute(
        "INSERT INTO limits (provider, payload_json) VALUES (?1, ?2)
         ON CONFLICT(provider) DO UPDATE SET payload_json = excluded.payload_json",
        params![lim.provider, payload],
    )?;
    Ok(())
}

pub fn load_limits(conn: &Connection) -> Vec<ProviderLimits> {
    let Ok(mut stmt) = conn.prepare("SELECT payload_json FROM limits ORDER BY provider") else {
        return Vec::new();
    };
    let rows = stmt
        .query_map([], |r| r.get::<_, String>(0))
        .ok()
        .into_iter()
        .flatten()
        .filter_map(|j| j.ok())
        .filter_map(|s| serde_json::from_str::<ProviderLimits>(&s).ok())
        .collect::<Vec<_>>();
    rows
}

fn period_bounds(period: &str) -> (Option<String>, String, String) {
    let now = Local::now();
    let today = now.format("%Y-%m-%d").to_string();
    let month = format!("{:04}-{:02}", now.year(), now.month());
    let start = match period {
        "today" => Some(today.clone()),
        "month" => Some(format!("{month}-01")),
        _ => None,
    };
    (start, today, month)
}

pub fn query_overview(conn: &Connection, period: &str) -> Result<OverviewPayload> {
    let (start_opt, today_key, month_key) = period_bounds(period);
    let where_sql = if start_opt.is_some() { "WHERE day >= ?1" } else { "" };
    let start_val = start_opt.clone().unwrap_or_default();

    struct OverviewAgg {
        inp: i64,
        out: i64,
        cr: i64,
        cw: i64,
        cost: f64,
        sess_cnt: i64,
        call_cnt: i64,
        e2e_ms: i64,
        e2e_out: i64,
        st_ms: i64,
        st_out: i64,
        ttft: i64,
        st_n: i64,
        e2e_n: i64,
    }
    let agg: OverviewAgg = {
        let sql = format!(
            "SELECT
               COALESCE(SUM(input_tokens),0),
               COALESCE(SUM(output_tokens),0),
               COALESCE(SUM(cache_read_tokens),0),
               COALESCE(SUM(cache_write_tokens),0),
               COALESCE(SUM(cost_usd),0),
               COUNT(DISTINCT client || ':' || session_id),
               COALESCE(SUM(call_count),0),
               COALESCE(SUM(e2e_duration_ms),0),
               COALESCE(SUM(e2e_output_tokens),0),
               COALESCE(SUM(stream_duration_ms),0),
               COALESCE(SUM(stream_output_tokens),0),
               COALESCE(SUM(ttft_ms),0),
               COALESCE(SUM(stream_samples),0),
               COALESCE(SUM(e2e_samples),0)
             FROM rollup {where_sql}"
        );
        let mapper = |r: &rusqlite::Row<'_>| {
            Ok(OverviewAgg {
                inp: r.get(0)?,
                out: r.get(1)?,
                cr: r.get(2)?,
                cw: r.get(3)?,
                cost: r.get(4)?,
                sess_cnt: r.get(5)?,
                call_cnt: r.get(6)?,
                e2e_ms: r.get(7)?,
                e2e_out: r.get(8)?,
                st_ms: r.get(9)?,
                st_out: r.get(10)?,
                ttft: r.get(11)?,
                st_n: r.get(12)?,
                e2e_n: r.get(13)?,
            })
        };
        if start_opt.is_some() {
            conn.query_row(&sql, params![start_val], mapper)?
        } else {
            conn.query_row(&sql, [], mapper)?
        }
    };

    let input_tokens = agg.inp.max(0) as u64;
    let output_tokens = agg.out.max(0) as u64;
    let cache_read_tokens = agg.cr.max(0) as u64;
    let cache_write_tokens = agg.cw.max(0) as u64;
    let cost = agg.cost;
    let sess_cnt = agg.sess_cnt;
    let call_cnt = agg.call_cnt;
    let e2e_ms = agg.e2e_ms;
    let e2e_out = agg.e2e_out;
    let st_ms = agg.st_ms;
    let st_out = agg.st_out;
    let ttft = agg.ttft;
    let st_n = agg.st_n;
    let e2e_n = agg.e2e_n;
    let total_tokens = input_tokens + output_tokens + cache_read_tokens + cache_write_tokens;
    let denom_in = input_tokens + cache_read_tokens + cache_write_tokens;
    let cache_hit_pct = if denom_in > 0 {
        (cache_read_tokens as f64) * 100.0 / (denom_in as f64)
    } else {
        0.0
    };

    // Models
    let models = {
        let sql = format!(
            "SELECT model,
               SUM(input_tokens + output_tokens + cache_read_tokens + cache_write_tokens) AS tot,
               SUM(input_tokens), SUM(output_tokens), SUM(cache_read_tokens),
               SUM(cost_usd), SUM(call_count),
               SUM(e2e_duration_ms), SUM(e2e_output_tokens),
               SUM(stream_duration_ms), SUM(stream_output_tokens),
               SUM(ttft_ms), SUM(stream_samples), SUM(e2e_samples)
             FROM rollup {where_sql}
             GROUP BY model ORDER BY tot DESC LIMIT 12"
        );
        let mut stmt = conn.prepare(&sql)?;
        let map_row = |r: &rusqlite::Row<'_>| {
            let cnt = r.get::<_, i64>(6)?.max(0) as u64;
            Ok(ModelRow {
                model: r.get(0)?,
                total_tokens: r.get::<_, i64>(1)?.max(0) as u64,
                input_tokens: r.get::<_, i64>(2)?.max(0) as u64,
                output_tokens: r.get::<_, i64>(3)?.max(0) as u64,
                cache_read_tokens: r.get::<_, i64>(4)?.max(0) as u64,
                cost_usd: r.get(5)?,
                call_count: cnt,
                speed: SpeedStats::from_sums(SpeedSums {
                    e2e_ms: r.get::<_, i64>(7)?.max(0) as u64,
                    e2e_out: r.get::<_, i64>(8)?.max(0) as u64,
                    stream_ms: r.get::<_, i64>(9)?.max(0) as u64,
                    stream_out: r.get::<_, i64>(10)?.max(0) as u64,
                    ttft_ms: r.get::<_, i64>(11)?.max(0) as u64,
                    stream_samples: r.get::<_, i64>(12)?.max(0) as u64,
                    e2e_samples: r.get::<_, i64>(13)?.max(0) as u64,
                    total_samples: cnt,
                }),
            })
        };
        let rows: Vec<ModelRow> = if start_opt.is_some() {
            stmt.query_map(params![start_val], map_row)?.filter_map(|x| x.ok()).collect()
        } else {
            stmt.query_map([], map_row)?.filter_map(|x| x.ok()).collect()
        };
        rows
    };

    // Clients
    let clients = {
        let sql = format!(
            "SELECT client,
               SUM(input_tokens + output_tokens + cache_read_tokens + cache_write_tokens),
               SUM(cost_usd),
               COUNT(DISTINCT session_id),
               SUM(call_count),
               SUM(e2e_duration_ms), SUM(e2e_output_tokens),
               SUM(stream_duration_ms), SUM(stream_output_tokens),
               SUM(ttft_ms), SUM(stream_samples), SUM(e2e_samples)
             FROM rollup {where_sql}
             GROUP BY client ORDER BY 2 DESC"
        );
        let mut stmt = conn.prepare(&sql)?;
        let map_row = |r: &rusqlite::Row<'_>| {
            let cnt = r.get::<_, i64>(4)?.max(0) as u64;
            Ok(ClientRow {
                client: r.get(0)?,
                total_tokens: r.get::<_, i64>(1)?.max(0) as u64,
                cost_usd: r.get(2)?,
                session_count: r.get::<_, i64>(3)?.max(0) as u64,
                speed: SpeedStats::from_sums(SpeedSums {
                    e2e_ms: r.get::<_, i64>(5)?.max(0) as u64,
                    e2e_out: r.get::<_, i64>(6)?.max(0) as u64,
                    stream_ms: r.get::<_, i64>(7)?.max(0) as u64,
                    stream_out: r.get::<_, i64>(8)?.max(0) as u64,
                    ttft_ms: r.get::<_, i64>(9)?.max(0) as u64,
                    stream_samples: r.get::<_, i64>(10)?.max(0) as u64,
                    e2e_samples: r.get::<_, i64>(11)?.max(0) as u64,
                    total_samples: cnt,
                }),
            })
        };
        let rows: Vec<ClientRow> = if start_opt.is_some() {
            stmt.query_map(params![start_val], map_row)?.filter_map(|x| x.ok()).collect()
        } else {
            stmt.query_map([], map_row)?.filter_map(|x| x.ok()).collect()
        };
        rows
    };

    // Heatmap (365 days) & daily30
    let today_date = Local::now().date_naive();
    let heat_start = today_date - chrono::Duration::days(364);
    let heat_start_str = heat_start.format("%Y-%m-%d").to_string();
    let mut by_day: BTreeMap<String, (u64, f64, u64)> = BTreeMap::new();
    {
        let mut stmt = conn.prepare(
            "SELECT day, SUM(input_tokens + output_tokens + cache_read_tokens + cache_write_tokens), SUM(cost_usd), SUM(call_count)
             FROM rollup WHERE day >= ?1 GROUP BY day ORDER BY day",
        )?;
        for (d, t, c, n) in stmt
            .query_map(params![heat_start_str], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?.max(0) as u64,
                    r.get::<_, f64>(2)?,
                    r.get::<_, i64>(3)?.max(0) as u64,
                ))
            })?
            .flatten()
        {
            by_day.insert(d, (t, c, n));
        }
    }

    let mut heatmap = Vec::with_capacity(365);
    let mut cur: NaiveDate = heat_start;
    while cur <= today_date {
        let key = cur.format("%Y-%m-%d").to_string();
        let (t, c, n) = by_day.get(&key).copied().unwrap_or((0, 0.0, 0));
        heatmap.push(DayBucket { day: key, total_tokens: t, cost_usd: c, call_count: n });
        cur += chrono::Duration::days(1);
    }
    let daily30 = heatmap.iter().rev().take(30).cloned().rev().collect::<Vec<_>>();

    Ok(OverviewPayload {
        period: period.to_string(),
        today_key,
        month_key,
        total_tokens,
        input_tokens,
        output_tokens,
        cache_read_tokens,
        cache_write_tokens,
        cost_usd: cost,
        cache_hit_pct,
        session_count: sess_cnt.max(0) as u64,
        call_count: call_cnt.max(0) as u64,
        speed: SpeedStats::from_sums(SpeedSums {
            e2e_ms: e2e_ms.max(0) as u64,
            e2e_out: e2e_out.max(0) as u64,
            stream_ms: st_ms.max(0) as u64,
            stream_out: st_out.max(0) as u64,
            ttft_ms: ttft.max(0) as u64,
            stream_samples: st_n.max(0) as u64,
            e2e_samples: e2e_n.max(0) as u64,
            total_samples: call_cnt.max(0) as u64,
        }),
        models,
        clients,
        daily30,
        heatmap,
        last_scan_ms: get_meta(conn, "last_scan_ms").and_then(|s| s.parse().ok()),
        last_scan_duration_ms: get_meta(conn, "last_scan_duration_ms").and_then(|s| s.parse().ok()),
        last_scan_files: get_meta(conn, "last_scan_files").and_then(|s| s.parse().ok()),
    })
}

pub struct SessionQuery<'a> {
    pub period: &'a str,
    pub client_filter: &'a str,
    pub query: &'a str,
    pub sort: &'a str,
    pub page: u64,
    pub page_size: u64,
    pub include_subagents: bool,
}

pub fn query_sessions(conn: &Connection, q: &SessionQuery<'_>) -> Result<SessionsPayload> {
    let period = q.period;
    let client_filter = q.client_filter;
    let query = q.query;
    let sort = q.sort;
    let page = q.page;
    let page_size = q.page_size;
    let include_subagents = q.include_subagents;
    let (start_opt, _, _) = period_bounds(period);
    let page_size = page_size.clamp(10, 100);
    let page = page.max(1);

    let mut conds = Vec::new();
    let mut binds: Vec<String> = Vec::new();
    if let Some(st) = start_opt {
        conds.push(format!("c.day >= ?{}", binds.len() + 1));
        binds.push(st);
    }
    if !client_filter.is_empty() && client_filter != "all" {
        conds.push(format!("c.client = ?{}", binds.len() + 1));
        binds.push(client_filter.to_string());
    }
    let where_sql = if conds.is_empty() {
        String::new()
    } else {
        format!("WHERE {}", conds.join(" AND "))
    };

    let mut having_sql = String::new();
    let q_trim = query.trim().to_ascii_lowercase();
    if !q_trim.is_empty() {
        let idx = binds.len() + 1;
        having_sql = format!(
            "HAVING LOWER(disp_title) LIKE ?{idx} OR LOWER(proj_label) LIKE ?{idx} OR LOWER(disp_model) LIKE ?{idx}"
        );
        binds.push(format!("%{q_trim}%"));
    }

    let order_sql = match sort {
        "cost" => "cost_sum DESC",
        "tokens" => "tot_sum DESC",
        "cache" => "CASE WHEN (in_sum + cr_sum + cw_sum) > 0 THEN cr_sum * 100.0 / (in_sum + cr_sum + cw_sum) ELSE -1.0 END DESC, tot_sum DESC",
        "speed" => "CASE WHEN st_ms > 0 AND st_out > 0 THEN st_out * 1000.0 / st_ms WHEN e2e_ms > 0 AND e2e_out > 0 THEN e2e_out * 1000.0 / e2e_ms ELSE 0 END DESC",
        _ => "last_ts DESC",
    };

    let root_expr = if include_subagents {
        "c.session_id"
    } else {
        "COALESCE(NULLIF(s.parent_session_id, ''), c.session_id)"
    };
    let sub_join = if include_subagents {
        "LEFT JOIN sessions p ON p.client = c.client AND p.session_id = c.session_id"
    } else {
        "LEFT JOIN sessions p ON p.client = c.client AND p.session_id = COALESCE(NULLIF(s.parent_session_id, ''), c.session_id)"
    };
    let sub_count_expr = if include_subagents {
        "0"
    } else {
        "COUNT(DISTINCT CASE WHEN c.session_id != COALESCE(NULLIF(s.parent_session_id, ''), c.session_id) THEN c.session_id END)"
    };

    let base_sql = format!(
        "SELECT
           c.client,
           {root_expr} AS root_id,
           COALESCE(NULLIF(p.title, ''), NULLIF(p.agent_role, ''), {root_expr}) AS disp_title,
           COALESCE(NULLIF(p.project_label, ''), NULLIF(MAX(s.project_label), ''), '') AS proj_label,
           COALESCE(NULLIF(p.last_model, ''), MAX(c.model)) AS disp_model,
           SUM(c.input_tokens + c.output_tokens + c.cache_read_tokens + c.cache_write_tokens) AS tot_sum,
           SUM(c.input_tokens) AS in_sum,
           SUM(c.output_tokens),
           SUM(c.cache_read_tokens) AS cr_sum,
           SUM(c.cache_write_tokens) AS cw_sum,
           SUM(c.cost_usd) AS cost_sum,
           MAX(c.last_ts_ms) AS last_ts,
           SUM(c.call_count) AS call_n,
           SUM(c.e2e_duration_ms) AS e2e_ms,
           SUM(c.e2e_output_tokens) AS e2e_out,
           SUM(c.stream_duration_ms) AS st_ms,
           SUM(c.stream_output_tokens) AS st_out,
           SUM(c.ttft_ms) AS ttft_sum,
           SUM(c.stream_samples) AS st_n,
           SUM(c.e2e_samples) AS e2e_n,
           {sub_count_expr} AS sub_n,
           COALESCE(p.is_subagent, 0) AS p_is_sub,
           p.parent_session_id AS p_parent,
           COALESCE(p.agent_role, '') AS p_role
         FROM rollup c
         LEFT JOIN sessions s ON s.client = c.client AND s.session_id = c.session_id
         {sub_join}
         {where_sql}
         GROUP BY c.client, root_id
         {having_sql}"
    );

    let count_sql = format!("SELECT COUNT(*) FROM ({base_sql})");
    let total: i64 = conn.query_row(
        &count_sql,
        rusqlite::params_from_iter(binds.iter()),
        |r| r.get(0),
    )?;

    let offset = (page - 1) * page_size;
    let page_sql = format!("{base_sql} ORDER BY {order_sql} LIMIT {page_size} OFFSET {offset}");
    let mut stmt = conn.prepare(&page_sql)?;
    let items = stmt
        .query_map(rusqlite::params_from_iter(binds.iter()), |r| {
            let cnt = r.get::<_, i64>(12)?.max(0) as u64;
            let input_tokens = r.get::<_, i64>(6)?.max(0) as u64;
            let output_tokens = r.get::<_, i64>(7)?.max(0) as u64;
            let cache_read_tokens = r.get::<_, i64>(8)?.max(0) as u64;
            let cache_write_tokens = r.get::<_, i64>(9)?.max(0) as u64;
            let denom_in = input_tokens + cache_read_tokens + cache_write_tokens;
            let cache_hit_pct = if denom_in > 0 {
                Some((cache_read_tokens as f64) * 100.0 / (denom_in as f64))
            } else {
                None
            };
            Ok(SessionItem {
                client: r.get(0)?,
                session_id: r.get(1)?,
                title: r.get(2)?,
                project_label: r.get(3)?,
                model: r.get(4)?,
                total_tokens: r.get::<_, i64>(5)?.max(0) as u64,
                input_tokens,
                output_tokens,
                cache_read_tokens,
                cache_write_tokens,
                cache_hit_pct,
                cost_usd: r.get(10)?,
                last_used_at_ms: r.get(11)?,
                call_count: cnt,
                subagent_count: r.get::<_, i64>(20)?.max(0) as u64,
                is_subagent: r.get::<_, i64>(21)? != 0,
                parent_session_id: r.get(22)?,
                agent_role: r.get(23)?,
                speed: SpeedStats::from_sums(SpeedSums {
                    e2e_ms: r.get::<_, i64>(13)?.max(0) as u64,
                    e2e_out: r.get::<_, i64>(14)?.max(0) as u64,
                    stream_ms: r.get::<_, i64>(15)?.max(0) as u64,
                    stream_out: r.get::<_, i64>(16)?.max(0) as u64,
                    ttft_ms: r.get::<_, i64>(17)?.max(0) as u64,
                    stream_samples: r.get::<_, i64>(18)?.max(0) as u64,
                    e2e_samples: r.get::<_, i64>(19)?.max(0) as u64,
                    total_samples: cnt,
                }),
            })
        })?
        .filter_map(|x| x.ok())
        .collect();

    Ok(SessionsPayload {
        period: period.to_string(),
        total: total.max(0) as u64,
        page,
        page_size,
        items,
    })
}

pub fn query_session_children(
    conn: &Connection,
    client: &str,
    parent_session_id: &str,
    period: &str,
) -> Result<Vec<SessionChild>> {
    let (start_opt, _, _) = period_bounds(period);
    let day_cond = if start_opt.is_some() { "AND c.day >= ?3" } else { "" };
    let sql = format!(
        "SELECT
           s.session_id,
           COALESCE(NULLIF(s.title, ''), NULLIF(s.agent_role, ''), s.session_id),
           COALESCE(s.agent_role, ''),
           COALESCE(NULLIF(s.last_model, ''), MAX(c.model)),
           SUM(c.input_tokens + c.output_tokens + c.cache_read_tokens + c.cache_write_tokens),
           SUM(c.cost_usd),
           SUM(c.call_count),
           MAX(c.last_ts_ms),
           SUM(c.e2e_duration_ms),
           SUM(c.e2e_output_tokens),
           SUM(c.stream_duration_ms),
           SUM(c.stream_output_tokens),
           SUM(c.ttft_ms),
           SUM(c.stream_samples),
           SUM(c.e2e_samples),
           SUM(c.input_tokens),
           SUM(c.cache_read_tokens),
           SUM(c.cache_write_tokens)
         FROM sessions s
         JOIN rollup c ON c.client = s.client AND c.session_id = s.session_id
         WHERE s.client = ?1 AND s.parent_session_id = ?2 {day_cond}
         GROUP BY s.session_id
         ORDER BY MAX(c.last_ts_ms) DESC"
    );
    let mut stmt = conn.prepare(&sql)?;
    let map_row = |r: &rusqlite::Row<'_>| {
        let cnt = r.get::<_, i64>(6)?.max(0) as u64;
        let inp = r.get::<_, i64>(15)?.max(0) as u64;
        let cr = r.get::<_, i64>(16)?.max(0) as u64;
        let cw = r.get::<_, i64>(17)?.max(0) as u64;
        let denom_in = inp + cr + cw;
        let cache_hit_pct = if denom_in > 0 {
            Some((cr as f64) * 100.0 / (denom_in as f64))
        } else {
            None
        };
        Ok(SessionChild {
            session_id: r.get(0)?,
            title: r.get(1)?,
            agent_role: r.get(2)?,
            model: r.get(3)?,
            total_tokens: r.get::<_, i64>(4)?.max(0) as u64,
            cache_hit_pct,
            cost_usd: r.get(5)?,
            call_count: cnt,
            last_used_at_ms: r.get(7)?,
            speed: SpeedStats::from_sums(SpeedSums {
                e2e_ms: r.get::<_, i64>(8)?.max(0) as u64,
                e2e_out: r.get::<_, i64>(9)?.max(0) as u64,
                stream_ms: r.get::<_, i64>(10)?.max(0) as u64,
                stream_out: r.get::<_, i64>(11)?.max(0) as u64,
                ttft_ms: r.get::<_, i64>(12)?.max(0) as u64,
                stream_samples: r.get::<_, i64>(13)?.max(0) as u64,
                e2e_samples: r.get::<_, i64>(14)?.max(0) as u64,
                total_samples: cnt,
            }),
        })
    };
    let rows = if let Some(st) = start_opt {
        stmt.query_map(params![client, parent_session_id, st], map_row)?
            .flatten()
            .collect()
    } else {
        stmt.query_map(params![client, parent_session_id], map_row)?
            .flatten()
            .collect()
    };
    Ok(rows)
}

pub fn query_projects(conn: &Connection, period: &str) -> Result<Vec<ProjectItem>> {
    let (start_opt, _, _) = period_bounds(period);
    let where_sql = if start_opt.is_some() { "WHERE c.day >= ?1" } else { "" };
    let sql = format!(
        "SELECT
           COALESCE(NULLIF(s.project_id, ''), 'unassigned'),
           COALESCE(NULLIF(s.project_label, ''), '未归类'),
           SUM(c.input_tokens + c.output_tokens + c.cache_read_tokens + c.cache_write_tokens) AS tot,
           SUM(c.cost_usd),
           COUNT(DISTINCT c.client || ':' || c.session_id),
           GROUP_CONCAT(DISTINCT c.client),
           SUM(c.call_count),
           SUM(c.e2e_duration_ms),
           SUM(c.e2e_output_tokens),
           SUM(c.stream_duration_ms),
           SUM(c.stream_output_tokens),
           SUM(c.ttft_ms),
           SUM(c.stream_samples),
           SUM(c.e2e_samples)
         FROM rollup c
         LEFT JOIN sessions s ON s.client = c.client AND s.session_id = c.session_id
         {where_sql}
         GROUP BY 1, 2 ORDER BY tot DESC LIMIT 80"
    );
    let mut stmt = conn.prepare(&sql)?;
    let map_row = |r: &rusqlite::Row<'_>| {
        let csv: String = r.get::<_, Option<String>>(5)?.unwrap_or_default();
        let mut clients: Vec<String> = csv.split(',').filter(|s| !s.is_empty()).map(str::to_string).collect();
        clients.sort();
        let cnt = r.get::<_, i64>(6)?.max(0) as u64;
        Ok(ProjectItem {
            project_id: r.get(0)?,
            project_label: r.get(1)?,
            total_tokens: r.get::<_, i64>(2)?.max(0) as u64,
            cost_usd: r.get(3)?,
            session_count: r.get::<_, i64>(4)?.max(0) as u64,
            clients,
            speed: SpeedStats::from_sums(SpeedSums {
                e2e_ms: r.get::<_, i64>(7)?.max(0) as u64,
                e2e_out: r.get::<_, i64>(8)?.max(0) as u64,
                stream_ms: r.get::<_, i64>(9)?.max(0) as u64,
                stream_out: r.get::<_, i64>(10)?.max(0) as u64,
                ttft_ms: r.get::<_, i64>(11)?.max(0) as u64,
                stream_samples: r.get::<_, i64>(12)?.max(0) as u64,
                e2e_samples: r.get::<_, i64>(13)?.max(0) as u64,
                total_samples: cnt,
            }),
        })
    };
    let rows = if let Some(st) = start_opt {
        stmt.query_map(params![st], map_row)?.filter_map(|x| x.ok()).collect()
    } else {
        stmt.query_map([], map_row)?.filter_map(|x| x.ok()).collect()
    };
    Ok(rows)
}

pub fn query_tray_summary(conn: &Connection) -> TraySummary {
    let today = Local::now().format("%Y-%m-%d").to_string();
    let (cost, tokens, st_ms, st_out): (f64, i64, i64, i64) = conn
        .query_row(
            "SELECT COALESCE(SUM(cost_usd),0),
                    COALESCE(SUM(input_tokens + output_tokens + cache_read_tokens + cache_write_tokens),0),
                    COALESCE(SUM(stream_duration_ms),0),
                    COALESCE(SUM(stream_output_tokens),0)
             FROM rollup WHERE day = ?1",
            params![today],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .unwrap_or((0.0, 0, 0, 0));
    let today_pure_tok_s = if st_ms > 0 && st_out > 0 {
        Some((st_out as f64) * 1000.0 / (st_ms as f64))
    } else {
        None
    };
    TraySummary {
        today_cost_usd: cost,
        today_tokens: tokens.max(0) as u64,
        today_pure_tok_s,
        limits: load_limits(conn),
        quota_window: "weekly".to_string(),
        peripherals: crate::peripherals::load(conn),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dedupes_and_computes_paired_speed_without_mixing() {
        let mut conn = open_db(Path::new(":memory:")).unwrap();
        upsert_session(
            &conn,
            &SessionPatch {
                client: "antigravity".into(),
                session_id: "s1".into(),
                title: Some("测试会话".into()),
                project_id: Some("p1".into()),
                project_label: Some("token-lite".into()),
                last_model: Some("gemini-4-helium".into()),
                started_at_ms: Some(1_797_652_000_000),
                last_used_at_ms: Some(1_797_652_100_000),
                ..Default::default()
            },
        )
        .unwrap();

        let r1 = CallRecord {
            call_key: "ag:s1:0".into(),
            client: "antigravity".into(),
            session_id: "s1".into(),
            day: Local::now().format("%Y-%m-%d").to_string(),
            ts_ms: Local::now().timestamp_millis(),
            model: "gemini-4-helium".into(),
            input_tokens: 1000,
            output_tokens: 300,
            reasoning_tokens: 100,
            cache_read_tokens: 500,
            cache_write_tokens: 0,
            cost_usd: 0.01,
            e2e_duration_ms: 2000,
            e2e_output_tokens: 300,
            stream_duration_ms: 1000,
            stream_output_tokens: 300,
            ttft_ms: 1000,
            has_stream_timing: true,
        };
        insert_call_ignore(&conn, &r1).unwrap();
        // Re-inserting same call_key must NOT double-count.
        insert_call_ignore(&conn, &r1).unwrap();

        // Add second call WITHOUT stream timing; pure ratio must stay 300 tok/s (never polluted by r2!).
        let r2 = CallRecord {
            call_key: "ag:s1:1".into(),
            e2e_duration_ms: 5000,
            e2e_output_tokens: 500,
            output_tokens: 500,
            stream_duration_ms: 0,
            stream_output_tokens: 0,
            ttft_ms: 0,
            has_stream_timing: false,
            ..r1.clone()
        };
        insert_call_ignore(&conn, &r2).unwrap();
        sync_rollups(&mut conn).unwrap();

        let ov = query_overview(&conn, "today").unwrap();
        assert_eq!(ov.call_count, 2);
        assert_eq!(ov.output_tokens, 800);
        assert!((ov.speed.pure_tok_s.unwrap() - 300.0).abs() < 0.01);
        assert!((ov.speed.e2e_tok_s.unwrap() - (800.0 * 1000.0 / 7000.0)).abs() < 0.01);
        assert_eq!(ov.speed.stream_samples, 1);
        assert_eq!(ov.speed.total_samples, 2);
    }

    #[test]
    fn claude_streaming_upsert_keeps_larger_update() {
        let mut conn = open_db(Path::new(":memory:")).unwrap();
        let day = Local::now().format("%Y-%m-%d").to_string();
        let mut r = CallRecord {
            call_key: "claude:s1:msg1".into(),
            client: "claude".into(),
            session_id: "s1".into(),
            day,
            ts_ms: 1000,
            model: "claude-opus-5-5".into(),
            input_tokens: 10,
            output_tokens: 50,
            reasoning_tokens: 0,
            cache_read_tokens: 100,
            cache_write_tokens: 0,
            cost_usd: 0.001,
            e2e_duration_ms: 0,
            e2e_output_tokens: 0,
            stream_duration_ms: 0,
            stream_output_tokens: 0,
            ttft_ms: 0,
            has_stream_timing: false,
        };
        upsert_call_max(&conn, &r).unwrap();
        r.output_tokens = 240;
        r.cost_usd = 0.005;
        upsert_call_max(&conn, &r).unwrap();
        // Stale smaller replay must not overwrite 240.
        r.output_tokens = 100;
        r.cost_usd = 0.002;
        upsert_call_max(&conn, &r).unwrap();
        sync_rollups(&mut conn).unwrap();

        let ov = query_overview(&conn, "all").unwrap();
        assert_eq!(ov.call_count, 1);
        assert_eq!(ov.output_tokens, 240);
    }

    #[test]
    fn normalize_project_merges_windows_extended_prefix() {
        let a = normalize_project(r"\\?\C:\ljs\workbench").unwrap();
        let b = normalize_project("C:/ljs/workbench/").unwrap();
        let c = normalize_project(r"c:\LJS\Workbench").unwrap();
        assert_eq!(a, b);
        assert_eq!(b.0, c.0);
        assert_eq!(a.1, "workbench");
    }

    #[test]
    fn session_cache_hit_pct_and_sort_work_for_parent_and_children() {
        let mut conn = open_db(Path::new(":memory:")).unwrap();
        let day = Local::now().format("%Y-%m-%d").to_string();
        for (sid, parent, title) in [
            ("s_low", None, "低缓存"),
            ("s_high", None, "高缓存"),
            ("s_child", Some("s_high"), "子代理"),
        ] {
            upsert_session(
                &conn,
                &SessionPatch {
                    client: "antigravity".into(),
                    session_id: sid.into(),
                    title: Some(title.into()),
                    is_subagent: Some(parent.is_some()),
                    parent_session_id: parent.map(str::to_string),
                    ..Default::default()
                },
            )
            .unwrap();
        }
        let mk = |key: &str, sid: &str, inp: u64, cr: u64, cw: u64| CallRecord {
            call_key: key.into(),
            client: "antigravity".into(),
            session_id: sid.into(),
            day: day.clone(),
            ts_ms: 1000,
            model: "gemini-4-neon".into(),
            input_tokens: inp,
            output_tokens: 100,
            reasoning_tokens: 0,
            cache_read_tokens: cr,
            cache_write_tokens: cw,
            cost_usd: 0.01,
            e2e_duration_ms: 0,
            e2e_output_tokens: 0,
            stream_duration_ms: 0,
            stream_output_tokens: 0,
            ttft_ms: 0,
            has_stream_timing: false,
        };
        insert_call_ignore(&conn, &mk("k1", "s_low", 800, 200, 0)).unwrap();
        insert_call_ignore(&conn, &mk("k2", "s_high", 100, 900, 0)).unwrap();
        insert_call_ignore(&conn, &mk("k3", "s_child", 200, 800, 0)).unwrap();
        sync_rollups(&mut conn).unwrap();

        let res = query_sessions(
            &conn,
            &SessionQuery {
                period: "all",
                client_filter: "all",
                query: "",
                sort: "cache",
                page: 1,
                page_size: 20,
                include_subagents: false,
            },
        )
        .unwrap();
        assert_eq!(res.items.len(), 2);
        assert_eq!(res.items[0].session_id, "s_high");
        assert!((res.items[0].cache_hit_pct.unwrap() - 85.0).abs() < 0.01);
        assert_eq!(res.items[1].session_id, "s_low");
        assert!((res.items[1].cache_hit_pct.unwrap() - 20.0).abs() < 0.01);

        let kids = query_session_children(&conn, "antigravity", "s_high", "all").unwrap();
        assert_eq!(kids.len(), 1);
        assert!((kids[0].cache_hit_pct.unwrap() - 80.0).abs() < 0.01);
    }

    #[test]
    fn concurrent_open_db_reads_do_not_hit_sqlite_busy_during_active_write_tx() {
        use std::sync::{
            atomic::{AtomicBool, Ordering},
            Arc,
        };
        let path = std::env::temp_dir().join(format!(
            "token_lite_wal_concurrency_{}.sqlite",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(path.with_extension("sqlite-wal"));
        let _ = std::fs::remove_file(path.with_extension("sqlite-shm"));

        // Bootstrap schema once.
        let mut writer = open_db(&path).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_w = stop.clone();
        let writer_handle = std::thread::spawn(move || {
            let mut n = 0u64;
            while !stop_w.load(Ordering::Relaxed) {
                let tx = writer.transaction().unwrap();
                tx.execute(
                    "INSERT OR REPLACE INTO meta(key, value) VALUES ('tick', ?1)",
                    params![n.to_string()],
                )
                .unwrap();
                std::thread::sleep(Duration::from_millis(8));
                tx.commit().unwrap();
                n += 1;
            }
        });

        let mut readers = Vec::new();
        for _ in 0..8 {
            let p = path.clone();
            readers.push(std::thread::spawn(move || {
                for _ in 0..30 {
                    let conn = open_db(&p).expect("open_db must not fail with SQLITE_BUSY");
                    let _ = query_overview(&conn, "today").expect("query_overview must succeed");
                }
            }));
        }
        for h in readers {
            h.join().unwrap();
        }
        stop.store(true, Ordering::Relaxed);
        writer_handle.join().unwrap();

        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(path.with_extension("sqlite-wal"));
        let _ = std::fs::remove_file(path.with_extension("sqlite-shm"));
    }
}
