//! Codex CLI JSONL parser (~/.codex/{sessions,archived_sessions}/**/*.jsonl).
//! Token rules: input_tokens INCLUDES cached_input_tokens (+ cache_write_input_tokens).
//! Uses cumulative total_token_usage delta persisted in cursor state_json; falls back
//! to last_token_usage on counter resets. Turn-level TTFT spans tool calls -> no pure tok/s.

use super::{file_meta, head_sha256, open_sqlite_ro, parse_ts_ms, save_file_cursor, ClientScanStats};
use crate::db::{self, CallRecord, SessionPatch};
use crate::pricing::PricingTable;
use anyhow::Result;
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

#[derive(Debug, Default, Serialize, Deserialize)]
struct CodexState {
    session_id: String,
    cwd: String,
    model: String,
    prev_input: u64,
    prev_cached: u64,
    prev_cache_write: u64,
    prev_output: u64,
    prev_reasoning: u64,
    prev_total: u64,
    started_at_ms: Option<i64>,
    last_used_at_ms: Option<i64>,
}

struct ThreadMeta {
    title: String,
    cwd: String,
    model: String,
    parent_id: String,
    agent_role: String,
}

pub fn scan(conn: &Connection, pricing: &PricingTable, home: &Path) -> Result<ClientScanStats> {
    let codex_home = std::env::var_os("CODEX_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".codex"));
    let roots = [codex_home.join("sessions"), codex_home.join("archived_sessions")];
    let titles = load_thread_titles(&codex_home);
    let mut stats = scan_dirs(conn, pricing, &roots)?;

    if !titles.is_empty() {
        for (sid, tm) in titles {
            let proj = db::normalize_project(&tm.cwd);
            let _ = db::upsert_session(
                conn,
                &SessionPatch {
                    client: "codex".into(),
                    session_id: sid,
                    title: (!tm.title.is_empty()).then_some(tm.title),
                    project_id: proj.as_ref().map(|(id, _)| id.clone()),
                    project_label: proj.as_ref().map(|(_, l)| l.clone()),
                    last_model: (!tm.model.is_empty()).then_some(tm.model),
                    started_at_ms: None,
                    last_used_at_ms: None,
                    parent_session_id: (!tm.parent_id.is_empty()).then_some(tm.parent_id),
                    is_subagent: None,
                    agent_role: (!tm.agent_role.is_empty()).then_some(tm.agent_role),
                },
            );
        }
    }
    stats.elapsed_ms = 0;
    Ok(stats)
}

fn find_state_sqlite(codex_home: &Path) -> Option<PathBuf> {
    let mut candidates = Vec::new();
    for dir in [codex_home.to_path_buf(), codex_home.join("sqlite")] {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for ent in rd.flatten() {
            let name = ent.file_name().to_string_lossy().into_owned();
            if name.starts_with("state_") && name.ends_with(".sqlite") {
                if let Some((_, mt)) = file_meta(&ent.path()) {
                    candidates.push((mt, ent.path()));
                }
            }
        }
    }
    candidates.sort_by_key(|(mt, _)| *mt);
    candidates.pop().map(|(_, p)| p)
}

fn load_thread_titles(codex_home: &Path) -> HashMap<String, ThreadMeta> {
    let mut out = HashMap::new();
    let Some(db_path) = find_state_sqlite(codex_home) else {
        return out;
    };
    let Ok(ro) = open_sqlite_ro(&db_path) else {
        return out;
    };
    let Ok(mut stmt) = ro.prepare(
        "SELECT id, COALESCE(NULLIF(name, ''), NULLIF(title, ''), ''), COALESCE(cwd, ''), COALESCE(model, ''), COALESCE(attached_thread_parent_id, ''), COALESCE(agent_role, '') FROM threads",
    ) else {
        return out;
    };
    let Ok(rows) = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, String>(4)?,
            r.get::<_, String>(5)?,
        ))
    }) else {
        return out;
    };
    for row in rows.flatten() {
        if !row.1.is_empty() || !row.2.is_empty() || !row.4.is_empty() {
            out.insert(
                row.0,
                ThreadMeta {
                    title: row.1,
                    cwd: row.2,
                    model: row.3,
                    parent_id: row.4,
                    agent_role: row.5,
                },
            );
        }
    }
    out
}

pub fn scan_dirs(conn: &Connection, pricing: &PricingTable, roots: &[PathBuf]) -> Result<ClientScanStats> {
    let mut stats = ClientScanStats::default();
    for root in roots {
        if !root.is_dir() {
            continue;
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
    }
    Ok(stats)
}

fn read_u64(v: &Value, key: &str) -> u64 {
    v.get(key).and_then(|x| x.as_u64()).unwrap_or(0)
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
            let st = serde_json::from_str::<CodexState>(&c.state_json).unwrap_or_default();
            (c.byte_offset, st)
        }
        _ => (0u64, CodexState::default()),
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
    let Some(last_nl) = buf.iter().rposition(|&b| b == b'\n') else {
        let state_json = serde_json::to_string(&state).unwrap_or_else(|_| "{}".into());
        save_file_cursor(conn, path_str, size, mtime_ms, start_off, head, state_json);
        return 0;
    };

    let committed_end = start_off + (last_nl as u64) + 1;
    let slice = &buf[..=last_nl];
    let mut line_start = 0usize;
    let mut emitted = 0u64;

    while line_start < slice.len() {
        let rel_nl = slice[line_start..]
            .iter()
            .position(|&b| b == b'\n')
            .unwrap_or(slice.len() - line_start);
        let raw_line = &slice[line_start..line_start + rel_nl];
        let line_end_abs = start_off + (line_start + rel_nl + 1) as u64;
        line_start += rel_nl + 1;
        if raw_line.is_empty() {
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
        let typ = v.get("type").and_then(|x| x.as_str()).unwrap_or("");
        let payload = v.get("payload").unwrap_or(&Value::Null);
        match typ {
            "session_meta" => {
                if let Some(id) = payload.get("id").and_then(|x| x.as_str()).filter(|s| !s.is_empty()) {
                    state.session_id = id.to_string();
                }
                if let Some(cwd) = payload.get("cwd").and_then(|x| x.as_str()).filter(|s| !s.is_empty()) {
                    state.cwd = cwd.to_string();
                }
            }
            "turn_context" => {
                if let Some(m) = payload.get("model").and_then(|x| x.as_str()).filter(|s| !s.is_empty()) {
                    state.model = m.to_string();
                }
                if state.cwd.is_empty() {
                    if let Some(cwd) = payload.get("cwd").and_then(|x| x.as_str()).filter(|s| !s.is_empty()) {
                        state.cwd = cwd.to_string();
                    }
                }
            }
            "event_msg" if payload.get("type").and_then(|x| x.as_str()) == Some("token_count") => {
                let Some(info) = payload.get("info").and_then(|x| x.as_object()) else {
                    continue;
                };
                let Some(tot) = info.get("total_token_usage") else {
                    continue;
                };
                let curr_in = read_u64(tot, "input_tokens");
                let curr_cr = read_u64(tot, "cached_input_tokens");
                let curr_cw = read_u64(tot, "cache_write_input_tokens");
                let curr_out = read_u64(tot, "output_tokens");
                let curr_rs = read_u64(tot, "reasoning_output_tokens");
                let curr_total = read_u64(tot, "total_tokens");

                let (d_in_raw, d_cr, d_cw, d_out, d_rs) = if curr_total > state.prev_total {
                    (
                        curr_in.saturating_sub(state.prev_input),
                        curr_cr.saturating_sub(state.prev_cached),
                        curr_cw.saturating_sub(state.prev_cache_write),
                        curr_out.saturating_sub(state.prev_output),
                        curr_rs.saturating_sub(state.prev_reasoning),
                    )
                } else if curr_total < state.prev_total {
                    let Some(last) = info.get("last_token_usage") else {
                        state.prev_input = curr_in;
                        state.prev_cached = curr_cr;
                        state.prev_cache_write = curr_cw;
                        state.prev_output = curr_out;
                        state.prev_reasoning = curr_rs;
                        state.prev_total = curr_total;
                        continue;
                    };
                    (
                        read_u64(last, "input_tokens"),
                        read_u64(last, "cached_input_tokens"),
                        read_u64(last, "cache_write_input_tokens"),
                        read_u64(last, "output_tokens"),
                        read_u64(last, "reasoning_output_tokens"),
                    )
                } else {
                    continue; // duplicate token_count event
                };

                state.prev_input = curr_in;
                state.prev_cached = curr_cr;
                state.prev_cache_write = curr_cw;
                state.prev_output = curr_out;
                state.prev_reasoning = curr_rs;
                state.prev_total = curr_total;

                let non_cached = d_in_raw.saturating_sub(d_cr.saturating_add(d_cw));
                if non_cached == 0 && d_cr == 0 && d_cw == 0 && d_out == 0 {
                    continue;
                }
                let model = if state.model.is_empty() {
                    "codex-unknown".to_string()
                } else {
                    state.model.clone()
                };
                let ts = ts_ms.unwrap_or(mtime_ms);
                let cost = pricing.cost_usd(&model, non_cached, d_out, d_cr, d_cw);
                let rec = CallRecord {
                    call_key: format!("codex:{}:{line_end_abs}", state.session_id),
                    client: "codex".into(),
                    session_id: state.session_id.clone(),
                    day: db::local_day_from_ms(ts),
                    ts_ms: ts,
                    model,
                    input_tokens: non_cached,
                    output_tokens: d_out,
                    reasoning_tokens: d_rs,
                    cache_read_tokens: d_cr,
                    cache_write_tokens: d_cw,
                    cost_usd: cost,
                    e2e_duration_ms: 0,
                    e2e_output_tokens: 0,
                    stream_duration_ms: 0,
                    stream_output_tokens: 0,
                    ttft_ms: 0,
                    has_stream_timing: false,
                };
                if db::insert_call_ignore(conn, &rec).is_ok() {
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
            client: "codex".into(),
            session_id: state.session_id.clone(),
            title: None,
            project_id: proj.as_ref().map(|(id, _)| id.clone()),
            project_label: proj.as_ref().map(|(_, l)| l.clone()),
            last_model: (!state.model.is_empty()).then(|| state.model.clone()),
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
    fn computes_deltas_subtracts_cached_and_handles_reset() {
        let dir = std::env::temp_dir().join(format!("tl_codex_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("rollout-1.jsonl");
        {
            let mut f = File::create(&file).unwrap();
            writeln!(f, r#"{{"type":"session_meta","timestamp":"2026-12-19T01:00:00Z","payload":{{"id":"cx-1","cwd":"C:\\ljs\\wb"}}}}"#).unwrap();
            writeln!(f, r#"{{"type":"turn_context","timestamp":"2026-12-19T01:00:01Z","payload":{{"model":"gpt-5"}}}}"#).unwrap();
            // input=1000 includes cached=600 -> non-cached=400, output=100
            writeln!(f, r#"{{"type":"event_msg","timestamp":"2026-12-19T01:00:02Z","payload":{{"type":"token_count","info":{{"total_token_usage":{{"input_tokens":1000,"cached_input_tokens":600,"cache_write_input_tokens":0,"output_tokens":100,"reasoning_output_tokens":40,"total_tokens":1100}},"last_token_usage":{{"input_tokens":1000,"cached_input_tokens":600,"cache_write_input_tokens":0,"output_tokens":100,"total_tokens":1100}}}}}}}}"#).unwrap();
            // Duplicate total_tokens -> ignored
            writeln!(f, r#"{{"type":"event_msg","timestamp":"2026-12-19T01:00:03Z","payload":{{"type":"token_count","info":{{"total_token_usage":{{"input_tokens":1000,"cached_input_tokens":600,"cache_write_input_tokens":0,"output_tokens":100,"total_tokens":1100}},"last_token_usage":{{"input_tokens":1000,"cached_input_tokens":600,"cache_write_input_tokens":0,"output_tokens":100,"total_tokens":1100}}}}}}}}"#).unwrap();
            // Incremental update: delta input=500, cached=200 -> non-cached=300, output=50
            writeln!(f, r#"{{"type":"event_msg","timestamp":"2026-12-19T01:00:04Z","payload":{{"type":"token_count","info":{{"total_token_usage":{{"input_tokens":1500,"cached_input_tokens":800,"cache_write_input_tokens":0,"output_tokens":150,"total_tokens":1650}},"last_token_usage":{{"input_tokens":500,"cached_input_tokens":200,"cache_write_input_tokens":0,"output_tokens":50,"total_tokens":550}}}}}}}}"#).unwrap();
            // Reset (< prev total): uses last_token_usage (input=200, cached=50 -> non-cached=150, out=25)
            writeln!(f, r#"{{"type":"event_msg","timestamp":"2026-12-19T01:00:05Z","payload":{{"type":"token_count","info":{{"total_token_usage":{{"input_tokens":200,"cached_input_tokens":50,"cache_write_input_tokens":0,"output_tokens":25,"total_tokens":225}},"last_token_usage":{{"input_tokens":200,"cached_input_tokens":50,"cache_write_input_tokens":0,"output_tokens":25,"total_tokens":225}}}}}}}}"#).unwrap();
        }

        let mut conn = db::open_db(Path::new(":memory:")).unwrap();
        let pricing = PricingTable::from_files(&[]);
        scan_dirs(&conn, &pricing, std::slice::from_ref(&dir)).unwrap();
        db::sync_rollups(&mut conn).unwrap();
        let ov = db::query_overview(&conn, "all").unwrap();
        assert_eq!(ov.call_count, 3);
        assert_eq!(ov.input_tokens, 850); // 400 + 300 + 150
        assert_eq!(ov.cache_read_tokens, 850); // 600 + 200 + 50
        assert_eq!(ov.output_tokens, 175); // 100 + 50 + 25

        // Re-scan identical file -> zero change
        scan_dirs(&conn, &pricing, std::slice::from_ref(&dir)).unwrap();
        db::sync_rollups(&mut conn).unwrap();
        let ov2 = db::query_overview(&conn, "all").unwrap();
        assert_eq!(ov2.call_count, 3);
        assert_eq!(ov2.input_tokens, 850);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
