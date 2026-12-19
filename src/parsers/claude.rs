//! Claude Code JSONL parser (~/.claude/projects/**/*.jsonl).
//! Token rules: input_tokens is NON-cached; output_tokens includes thinking.
//! Streaming chunks share message.id -> deduped with upsert_call_max.
//! Pure-text calls lack reliable single-call TTFT -> has_stream_timing stays false.

use super::{bytes_contains, file_meta, head_sha256, parse_ts_ms, save_file_cursor, ClientScanStats};
use crate::db::{self, CallRecord, SessionPatch};
use crate::pricing::PricingTable;
use anyhow::Result;
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

#[derive(Debug, Default, Serialize, Deserialize)]
struct ClaudeState {
    session_id: String,
    cwd: String,
    title: String,
    last_model: String,
    started_at_ms: Option<i64>,
    last_used_at_ms: Option<i64>,
}

pub fn resolve_project_roots(home: &Path, env_config_dir: Option<&str>) -> Vec<PathBuf> {
    let mut raw = Vec::new();
    if let Some(val) = env_config_dir {
        for part in val.split([',', ';']) {
            let trimmed = part.trim();
            if !trimmed.is_empty() {
                raw.push(PathBuf::from(trimmed).join("projects"));
            }
        }
    }
    raw.push(home.join(".claude").join("projects"));
    raw.push(home.join(".config").join("claude").join("projects"));

    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for p in raw {
        let key = std::fs::canonicalize(&p).unwrap_or_else(|_| p.clone());
        if seen.insert(key) {
            out.push(p);
        }
    }
    out
}

pub fn scan(conn: &Connection, pricing: &PricingTable, home: &Path) -> Result<ClientScanStats> {
    let env_dir = std::env::var("CLAUDE_CONFIG_DIR").ok();
    let roots = resolve_project_roots(home, env_dir.as_deref());
    let mut total = ClientScanStats::default();
    for root in roots {
        let cs = scan_dir(conn, pricing, &root)?;
        total.files_total += cs.files_total;
        total.files_scanned += cs.files_scanned;
        total.files_skipped += cs.files_skipped;
        total.calls_emitted += cs.calls_emitted;
    }
    Ok(total)
}

pub fn scan_dir(conn: &Connection, pricing: &PricingTable, root: &Path) -> Result<ClientScanStats> {
    let mut stats = ClientScanStats::default();
    if !root.is_dir() {
        return Ok(stats);
    }

    for entry in WalkDir::new(root).into_iter().filter_map(|e| e.ok()) {
        if !entry.file_type().is_file() {
            continue;
        }
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("jsonl") {
            continue;
        }
        stats.files_total += 1;
        let Some((size, mtime_ms)) = file_meta(path) else {
            continue;
        };
        let path_str = path.to_string_lossy().into_owned();
        if let Some(cur) = db::load_cursor(conn, &path_str) {
            if cur.size == size && cur.mtime_ms == mtime_ms {
                stats.files_skipped += 1;
                continue;
            }
        }
        stats.files_scanned += 1;
        stats.calls_emitted += parse_file(conn, pricing, path, &path_str, size, mtime_ms);
    }
    Ok(stats)
}

fn parse_file(
    conn: &Connection,
    pricing: &PricingTable,
    path: &Path,
    path_str: &str,
    size: u64,
    mtime_ms: i64,
) -> u64 {
    let cursor = db::load_cursor(conn, path_str);
    let head = head_sha256(path, 4096);
    let (start_off, mut state) = match cursor {
        Some(ref c) if size > c.size && c.head_hash == head && c.byte_offset <= size => {
            let st = serde_json::from_str::<ClaudeState>(&c.state_json).unwrap_or_default();
            (c.byte_offset, st)
        }
        _ => (0u64, ClaudeState::default()),
    };

    if state.session_id.is_empty() {
        state.session_id = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("unknown")
            .to_string();
    }

    let Ok(mut f) = File::open(path) else {
        return 0;
    };
    if start_off > 0 && f.seek(SeekFrom::Start(start_off)).is_err() {
        return 0;
    }
    let mut buf = Vec::new();
    if f.read_to_end(&mut buf).is_err() {
        return 0;
    }

    // Never commit past an incomplete trailing line without '\n'.
    let Some(last_nl) = buf.iter().rposition(|&b| b == b'\n') else {
        let state_json = serde_json::to_string(&state).unwrap_or_else(|_| "{}".into());
        save_file_cursor(conn, path_str, size, mtime_ms, start_off, head, state_json);
        return 0;
    };

    let committed_end = start_off + (last_nl as u64) + 1;
    let slice = &buf[..=last_nl];
    let mut emitted = 0u64;

    for raw_line in slice.split(|&b| b == b'\n') {
        if raw_line.is_empty() {
            continue;
        }
        // Skip JSON decoding on massive user/tool-result lines unless they carry usage, title,
        // or we still need initial cwd metadata.
        let relevant = bytes_contains(raw_line, b"\"usage\"")
            || bytes_contains(raw_line, b"custom-title")
            || bytes_contains(raw_line, b"ai-title")
            || (state.cwd.is_empty() && bytes_contains(raw_line, b"\"cwd\""));
        if !relevant {
            continue;
        }
        let Ok(v) = serde_json::from_slice::<Value>(raw_line) else {
            continue;
        };
        let ts_ms = v.get("timestamp").and_then(parse_ts_ms);
        if let Some(ts) = ts_ms {
            state.started_at_ms = Some(state.started_at_ms.map_or(ts, |p| p.min(ts)));
            state.last_used_at_ms = Some(state.last_used_at_ms.map_or(ts, |p| p.max(ts)));
        }
        if let Some(sid) = v.get("sessionId").and_then(|x| x.as_str()).filter(|s| !s.is_empty()) {
            state.session_id = sid.to_string();
        }
        if let Some(cwd) = v.get("cwd").and_then(|x| x.as_str()).filter(|s| !s.is_empty()) {
            if state.cwd.is_empty() {
                state.cwd = cwd.to_string();
            }
        }
        let typ = v.get("type").and_then(|x| x.as_str()).unwrap_or("");
        match typ {
            "custom-title" => {
                if let Some(t) = v.get("customTitle").and_then(|x| x.as_str()).filter(|s| !s.trim().is_empty()) {
                    state.title = t.trim().to_string();
                }
            }
            "ai-title" => {
                if state.title.is_empty() {
                    if let Some(t) = v.get("aiTitle").and_then(|x| x.as_str()).filter(|s| !s.trim().is_empty()) {
                        state.title = t.trim().to_string();
                    }
                }
            }
            "assistant" => {
                let Some(msg) = v.get("message") else {
                    continue;
                };
                let Some(usage) = msg.get("usage") else {
                    continue;
                };
                let model = msg
                    .get("model")
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .trim()
                    .to_string();
                if model.is_empty() || model == "<synthetic>" {
                    continue;
                }
                let input = usage.get("input_tokens").and_then(|x| x.as_u64()).unwrap_or(0);
                let cache_read = usage
                    .get("cache_read_input_tokens")
                    .and_then(|x| x.as_u64())
                    .unwrap_or(0);
                let cache_write = usage
                    .get("cache_creation_input_tokens")
                    .and_then(|x| x.as_u64())
                    .unwrap_or(0);
                let output = usage.get("output_tokens").and_then(|x| x.as_u64()).unwrap_or(0);
                let reasoning = usage
                    .get("output_tokens_details")
                    .and_then(|d| d.get("thinking_tokens"))
                    .and_then(|x| x.as_u64())
                    .unwrap_or(0);
                if input == 0 && cache_read == 0 && cache_write == 0 && output == 0 {
                    continue;
                }
                let msg_id = msg
                    .get("id")
                    .and_then(|x| x.as_str())
                    .filter(|s| !s.is_empty())
                    .or_else(|| v.get("requestId").and_then(|x| x.as_str()).filter(|s| !s.is_empty()))
                    .or_else(|| v.get("uuid").and_then(|x| x.as_str()).filter(|s| !s.is_empty()));
                let Some(mid) = msg_id else {
                    continue;
                };
                let ts = ts_ms.unwrap_or(mtime_ms);
                let cost = pricing.cost_usd(&model, input, output, cache_read, cache_write);
                state.last_model = model.clone();
                let rec = CallRecord {
                    call_key: format!("claude:{}:{mid}", state.session_id),
                    client: "claude".into(),
                    session_id: state.session_id.clone(),
                    day: db::local_day_from_ms(ts),
                    ts_ms: ts,
                    model,
                    input_tokens: input,
                    output_tokens: output,
                    reasoning_tokens: reasoning,
                    cache_read_tokens: cache_read,
                    cache_write_tokens: cache_write,
                    cost_usd: cost,
                    e2e_duration_ms: 0,
                    e2e_output_tokens: 0,
                    stream_duration_ms: 0,
                    stream_output_tokens: 0,
                    ttft_ms: 0,
                    has_stream_timing: false,
                };
                if db::upsert_call_max(conn, &rec).is_ok() {
                    emitted += 1;
                }
            }
            _ => {}
        }
    }

    let proj = db::normalize_project(&state.cwd);
    let _ = db::upsert_session(
        conn,
        &SessionPatch {
            client: "claude".into(),
            session_id: state.session_id.clone(),
            title: (!state.title.is_empty()).then(|| state.title.clone()),
            project_id: proj.as_ref().map(|(id, _)| id.clone()),
            project_label: proj.as_ref().map(|(_, lbl)| lbl.clone()),
            last_model: (!state.last_model.is_empty()).then(|| state.last_model.clone()),
            started_at_ms: state.started_at_ms,
            last_used_at_ms: state.last_used_at_ms,
            ..Default::default()
        },
    );

    let state_json = serde_json::to_string(&state).unwrap_or_else(|_| "{}".into());
    save_file_cursor(conn, path_str, size, mtime_ms, committed_end, head, state_json);
    emitted
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn dedupes_streaming_chunks_handles_torn_tail_and_resumes() {
        let dir = std::env::temp_dir().join(format!("tl_claude_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let proj = dir.join("proj1");
        std::fs::create_dir_all(&proj).unwrap();
        let file = proj.join("sess-1.jsonl");
        {
            let mut f = File::create(&file).unwrap();
            writeln!(f, r#"{{"type":"custom-title","customTitle":"Claude 标题","sessionId":"sess-1","cwd":"C:\\ljs\\demo"}}"#).unwrap();
            writeln!(f, r#"{{"type":"assistant","timestamp":"2026-12-19T02:00:00Z","sessionId":"sess-1","cwd":"C:\\ljs\\demo","message":{{"id":"msg1","model":"claude-opus-4","usage":{{"input_tokens":100,"cache_creation_input_tokens":50,"cache_read_input_tokens":200,"output_tokens":30}}}}}}"#).unwrap();
            writeln!(f, r#"{{"type":"assistant","timestamp":"2026-12-19T02:00:01Z","sessionId":"sess-1","message":{{"id":"msg1","model":"claude-opus-4","usage":{{"input_tokens":100,"cache_creation_input_tokens":50,"cache_read_input_tokens":200,"output_tokens":120}}}}}}"#).unwrap();
            // Torn trailing line (no newline)
            write!(f, r#"{{"type":"assistant","timestamp":"2026-12-19T02:00:02Z","message":{{"id":"msg2""#).unwrap();
        }

        let mut conn = db::open_db(Path::new(":memory:")).unwrap();
        let pricing = PricingTable::from_files(&[]);
        scan_dir(&conn, &pricing, &dir).unwrap();
        db::sync_rollups(&mut conn).unwrap();
        let ov1 = db::query_overview(&conn, "all").unwrap();
        assert_eq!(ov1.call_count, 1);
        assert_eq!(ov1.input_tokens, 100);
        assert_eq!(ov1.cache_read_tokens, 200);
        assert_eq!(ov1.output_tokens, 120);

        // Complete torn line and append msg2
        {
            let mut f = std::fs::OpenOptions::new().append(true).open(&file).unwrap();
            writeln!(f, r#","model":"claude-opus-4","usage":{{"input_tokens":20,"cache_creation_input_tokens":0,"cache_read_input_tokens":80,"output_tokens":40}}}}}}"#).unwrap();
        }
        scan_dir(&conn, &pricing, &dir).unwrap();
        db::sync_rollups(&mut conn).unwrap();
        let ov2 = db::query_overview(&conn, "all").unwrap();
        assert_eq!(ov2.call_count, 2);
        assert_eq!(ov2.output_tokens, 160);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
