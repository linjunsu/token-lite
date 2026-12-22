//! Codex CLI JSONL parser (~/.codex/{sessions,archived_sessions}/**/*.jsonl).
//! Token rules: input_tokens INCLUDES cached_input_tokens (+ cache_write_input_tokens).
//! Uses cumulative total_token_usage delta persisted in cursor state_json; falls back
//! to last_token_usage on counter resets, and for the first count of a file: a resumed or edited
//! session continues in a new file whose counter already includes everything in the previous one.
//!
//! Speed: `item_completed` carries when each reasoning / message item began and ended, so a reply
//! streams from its earliest item until its `token_usage_record` (output can go on after the last logged
//! item) or, in older logs without one, its last item. The turn-level `time_to_first_token_ms` spans tool
//! runs and is no use here. A reply that opens with a tool call has no start time on this clock
//! (`create_time` is up to a second off), so it only counts towards end-to-end speed.

use super::{
    file_meta, head_sha256, open_sqlite_ro, parse_ts_ms, reply_durations, save_file_cursor, ClientScanStats,
    BACKFILL_BUDGET,
};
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
use std::time::{Duration, Instant};
use walkdir::WalkDir;

/// The reply being streamed; its token count arrives later, after the tools it called have run.
#[derive(Debug, Default, Serialize, Deserialize)]
struct Reply {
    sent_ms: Option<i64>,
    first_token_ms: Option<i64>,
    last_token_ms: i64,
    reasoned: bool,
    /// Its `token_usage_record` was seen; notices logged after that are not part of it.
    done: bool,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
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
    /// When the latest input (prompt or tool result) was logged, i.e. when the next request goes out.
    input_ms: Option<i64>,
    reply: Option<Reply>,
    /// This file was read with timing; false for cursors saved before speed support.
    timed: bool,
}

impl CodexState {
    fn note_output(&mut self, first_token_ms: Option<i64>, last_token_ms: i64, reasoning: bool) {
        let sent_ms = self.input_ms;
        if let Some(done) = self.reply.as_ref().filter(|r| r.done) {
            if sent_ms <= Some(done.last_token_ms) {
                return;
            }
            self.reply = None; // its token count never came, and this is the next reply
        }
        let reply = self.reply.get_or_insert_with(|| Reply {
            sent_ms,
            ..Default::default()
        });
        reply.first_token_ms = match (reply.first_token_ms, first_token_ms) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        reply.last_token_ms = reply.last_token_ms.max(last_token_ms);
        reply.reasoned |= reasoning;
    }

    fn note_line(&mut self, typ: &str, payload: &Value, ts_ms: i64) {
        let text = |v: &Value, key: &str| v.get(key).and_then(|x| x.as_str()).unwrap_or("").to_string();
        let kind = text(payload, "type");
        match (typ, kind.as_str()) {
            // Whatever an interrupted turn left behind belongs to no later reply.
            ("event_msg", "task_started") => self.reply = None,
            ("token_usage_record", _) => {
                if let Some(reply) = self.reply.as_mut() {
                    reply.last_token_ms = reply.last_token_ms.max(ts_ms);
                    reply.done = true;
                }
            }
            ("event_msg", "item_completed") => {
                let item = text(payload.get("item").unwrap_or(&Value::Null), "type");
                let at = |key: &str| payload.get(key).and_then(|x| x.as_i64());
                if let ("Reasoning" | "AgentMessage", Some(end)) = (item.as_str(), at("completed_at_ms")) {
                    self.note_output(at("started_at_ms"), end, item == "Reasoning");
                }
            }
            ("response_item", "message") if text(payload, "role") != "assistant" => self.input_ms = Some(ts_ms),
            ("response_item", k) if k == "message" || k == "reasoning" || k.ends_with("_call") => {
                self.note_output(None, ts_ms, false);
            }
            ("response_item", k) if k.ends_with("_output") => self.input_ms = Some(ts_ms),
            _ => {}
        }
    }

    /// Ends the reply: (e2e, Some((stream, ttft))) in ms.
    fn take_durations(&mut self, output_tokens: u64, reasoning_tokens: u64) -> (u64, Option<(u64, u64)>) {
        let Some(reply) = self.reply.take() else {
            return (0, None);
        };
        // A relay can strip the reasoning items yet still bill them: the visible part alone would
        // then look many times faster than it was.
        let hidden = reasoning_tokens > 0 && !reply.reasoned;
        let first = reply.first_token_ms.filter(|_| !hidden);
        reply_durations(reply.sent_ms, first, reply.last_token_ms, output_tokens)
    }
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
    let mut stats = scan_dirs(conn, pricing, &roots, BACKFILL_BUDGET)?;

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

fn is_timed(cur: &db::FileCursor) -> bool {
    serde_json::from_str::<CodexState>(&cur.state_json).is_ok_and(|s| s.timed)
}

/// Unchanged files last read before speed support are read again, newest first, for up to `backfill` per scan.
pub fn scan_dirs(
    conn: &Connection,
    pricing: &PricingTable,
    roots: &[PathBuf],
    backfill: Duration,
) -> Result<ClientScanStats> {
    let mut stats = ClientScanStats::default();
    let mut untimed = Vec::new();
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
                    if !is_timed(&cur) {
                        untimed.push((mtime_ms, size, path.to_path_buf()));
                    }
                    continue;
                }
            }
            stats.files_scanned += 1;
            stats.calls_emitted += parse_file(conn, pricing, path, &path_str, size, mtime_ms);
        }
    }
    let started = Instant::now();
    untimed.sort_unstable_by(|a, b| b.cmp(a));
    for (mtime_ms, size, path) in untimed {
        if started.elapsed() >= backfill {
            break;
        }
        parse_file(conn, pricing, &path, &path.to_string_lossy(), size, mtime_ms);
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
    // A cursor from before speed support starts over, or the calls it already passed stay untimed.
    let cursor = db::load_cursor(conn, path_str).filter(is_timed);
    let head = head_sha256(path, 4096);
    let (start_off, mut state) = match cursor {
        Some(ref c) if size > c.size && c.head_hash == head && c.byte_offset <= size => {
            let st = serde_json::from_str::<CodexState>(&c.state_json).unwrap_or_default();
            (c.byte_offset, st)
        }
        _ => (0u64, CodexState::default()),
    };

    state.timed = true;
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
        if let Some(ts) = ts_ms {
            state.note_line(typ, payload, ts);
        }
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

                let last = info.get("last_token_usage");
                let first_in_file = state.prev_total == 0 && last.is_some();
                let (d_in_raw, d_cr, d_cw, d_out, d_rs) = if curr_total > state.prev_total && !first_in_file {
                    (
                        curr_in.saturating_sub(state.prev_input),
                        curr_cr.saturating_sub(state.prev_cached),
                        curr_cw.saturating_sub(state.prev_cache_write),
                        curr_out.saturating_sub(state.prev_output),
                        curr_rs.saturating_sub(state.prev_reasoning),
                    )
                } else if curr_total != state.prev_total {
                    let Some(last) = last else {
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

                let (e2e_ms, paired) = state.take_durations(d_out, d_rs);
                let (stream_ms, ttft_ms) = paired.unwrap_or_default();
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
                    e2e_duration_ms: e2e_ms,
                    e2e_output_tokens: if e2e_ms > 0 { d_out } else { 0 },
                    stream_duration_ms: stream_ms,
                    stream_output_tokens: if paired.is_some() { d_out } else { 0 },
                    ttft_ms,
                    has_stream_timing: paired.is_some(),
                };
                if db::upsert_call(conn, &rec).is_ok() {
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
        scan_dirs(&conn, &pricing, std::slice::from_ref(&dir), Duration::ZERO).unwrap();
        db::sync_rollups(&mut conn).unwrap();
        let ov = db::query_overview(&conn, "all").unwrap();
        assert_eq!(ov.call_count, 3);
        assert_eq!(ov.input_tokens, 850); // 400 + 300 + 150
        assert_eq!(ov.cache_read_tokens, 850); // 600 + 200 + 50
        assert_eq!(ov.output_tokens, 175); // 100 + 50 + 25

        // Re-scan identical file -> zero change
        scan_dirs(&conn, &pricing, std::slice::from_ref(&dir), Duration::ZERO).unwrap();
        db::sync_rollups(&mut conn).unwrap();
        let ov2 = db::query_overview(&conn, "all").unwrap();
        assert_eq!(ov2.call_count, 3);
        assert_eq!(ov2.input_tokens, 850);

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Milliseconds after 2026-12-19T01:00:00Z.
    fn line(ms: i64, typ: &str, payload: Value) -> String {
        let t0 = parse_ts_ms(&Value::from("2026-12-19T01:00:00Z")).unwrap();
        let ts = chrono::DateTime::from_timestamp_millis(t0 + ms).unwrap().to_rfc3339();
        serde_json::json!({"timestamp": ts, "type": typ, "payload": payload}).to_string()
    }

    fn item(kind: &str, from: i64, to: i64) -> String {
        let t0 = parse_ts_ms(&Value::from("2026-12-19T01:00:00Z")).unwrap();
        line(to, "event_msg", serde_json::json!({"type": "item_completed", "item": {"type": kind},
            "started_at_ms": t0 + from, "completed_at_ms": t0 + to}))
    }

    fn input(ms: i64, kind: &str) -> String {
        line(ms, "response_item", serde_json::json!({"type": kind, "role": "user"}))
    }

    fn count(ms: i64, total: u64, input: u64, output: u64, reasoning: u64) -> String {
        line(ms, "event_msg", serde_json::json!({"type": "token_count", "info": {
            "total_token_usage": {"input_tokens": total - output, "output_tokens": output, "total_tokens": total,
                "reasoning_output_tokens": reasoning},
            "last_token_usage": {"input_tokens": input, "output_tokens": output, "total_tokens": input + output,
                "reasoning_output_tokens": reasoning}}}))
    }

    /// Scans one file and returns (input, output, e2e, stream, ttft, has_stream_timing) per call.
    fn scan_lines(name: &str, lines: &[String]) -> Vec<(i64, i64, i64, i64, i64, bool)> {
        let dir = std::env::temp_dir().join(format!("tl_codex_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("s.jsonl"), lines.join("\n") + "\n").unwrap();
        let conn = db::open_db(Path::new(":memory:")).unwrap();
        scan_dirs(&conn, &PricingTable::from_files(&[]), std::slice::from_ref(&dir), Duration::ZERO).unwrap();
        let got = calls(&conn);
        let _ = std::fs::remove_dir_all(&dir);
        got
    }

    fn calls(conn: &Connection) -> Vec<(i64, i64, i64, i64, i64, bool)> {
        conn.prepare(
            "SELECT input_tokens, output_tokens, e2e_duration_ms, stream_duration_ms, ttft_ms, has_stream_timing
             FROM calls ORDER BY ts_ms",
        )
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)))
        .unwrap()
        .flatten()
        .collect()
    }

    #[test]
    fn speed_covers_reasoning_to_last_item_and_leaves_tool_time_out() {
        let got = scan_lines("speed", &[
            input(1_000, "message"),
            item("Reasoning", 3_000, 5_000),
            item("AgentMessage", 5_000, 6_000),
            line(7_000, "response_item", serde_json::json!({"type": "custom_tool_call"})),
            // The tool runs for a minute, and only then is the reply's count logged.
            input(67_000, "custom_tool_call_output"),
            count(67_010, 1_200, 1_000, 200, 50),
            item("AgentMessage", 69_000, 71_000),
            count(71_010, 2_400, 1_100, 300, 50),
        ]);
        assert_eq!(got, [(1_000, 200, 6_000, 4_000, 2_000, true), (1_100, 100, 4_000, 2_000, 2_000, true)]);
    }

    #[test]
    fn replies_without_a_trustworthy_start_are_not_timed_as_pure() {
        // Opens with a tool call: no start time, end-to-end only.
        let tool_first = scan_lines("tool", &[
            input(1_000, "message"),
            line(4_000, "response_item", serde_json::json!({"type": "function_call"})),
            count(4_010, 1_100, 1_000, 100, 0),
        ]);
        assert_eq!(tool_first, [(1_000, 100, 3_000, 0, 0, false)]);
        // Billed reasoning that the log never shows would make the visible second look 10x too fast.
        let hidden = scan_lines("hidden", &[
            input(1_000, "message"),
            item("AgentMessage", 11_000, 12_000),
            count(12_010, 1_900, 1_000, 900, 850),
        ]);
        assert_eq!(hidden, [(1_000, 900, 11_000, 0, 0, false)]);
        // An interrupted turn must not stretch the next reply.
        let interrupted = scan_lines("interrupted", &[
            input(1_000, "message"),
            item("Reasoning", 2_000, 3_000),
            line(500_000, "event_msg", serde_json::json!({"type": "task_started"})),
            input(500_100, "message"),
            item("AgentMessage", 502_000, 504_000),
            count(504_010, 1_100, 1_000, 100, 0),
        ]);
        assert_eq!(interrupted, [(1_000, 100, 3_900, 2_000, 1_900, true)]);
    }

    #[test]
    fn a_reply_ends_at_its_usage_record_not_at_its_last_item_or_a_later_notice() {
        let usage = |ms| line(ms, "token_usage_record", serde_json::json!({}));
        let got = scan_lines("record", &[
            input(1_000, "message"),
            item("AgentMessage", 2_000, 4_000),
            usage(10_000), // still streaming for 6s after the last logged item
            item("AgentMessage", 10_020, 10_020),
            input(30_000, "function_call_output"),
            count(30_010, 1_700, 1_000, 700, 0),
            item("AgentMessage", 32_000, 33_000),
            usage(33_050), // this one's count never comes
            input(40_000, "function_call_output"),
            item("AgentMessage", 41_000, 43_000),
            usage(43_000),
            count(43_010, 2_800, 1_000, 800, 0),
        ]);
        assert_eq!(got, [(1_000, 700, 9_000, 8_000, 1_000, true), (1_000, 100, 3_000, 2_000, 1_000, true)]);
    }

    #[test]
    fn a_continued_session_does_not_bill_the_previous_file_again() {
        let got = scan_lines("continued", &[
            input(1_000, "message"),
            item("AgentMessage", 2_000, 4_000),
            count(4_010, 13_298_175, 234_593, 100, 0),
        ]);
        assert_eq!(got, [(234_593, 100, 3_000, 2_000, 1_000, true)]);
    }

    #[test]
    fn files_read_by_an_older_version_are_timed_and_corrected_once() {
        let dir = std::env::temp_dir().join(format!("tl_codex_old_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("s.jsonl");
        let lines = [input(1_000, "message"), item("AgentMessage", 2_000, 4_000), count(4_010, 9_000_100, 500, 100, 0)];
        std::fs::write(&file, lines.join("\n") + "\n").unwrap();
        let conn = db::open_db(Path::new(":memory:")).unwrap();
        let pricing = PricingTable::from_files(&[]);
        let scan = |budget| scan_dirs(&conn, &pricing, std::slice::from_ref(&dir), budget).unwrap();
        scan(Duration::ZERO);
        // What the previous version left behind: an inflated, untimed call and a cursor without `timed`.
        conn.execute("UPDATE calls SET input_tokens = 9000000, stream_duration_ms = 0, has_stream_timing = 0", []).unwrap();
        let path = file.to_string_lossy().into_owned();
        let mut cur = db::load_cursor(&conn, &path).unwrap();
        cur.state_json = cur.state_json.replace("\"timed\":true", "\"timed\":false");
        db::save_cursor(&conn, &cur).unwrap();

        scan(Duration::ZERO);
        assert_eq!(calls(&conn)[0].0, 9_000_000, "no budget, no re-read");
        scan(Duration::from_secs(5));
        assert_eq!(calls(&conn), [(500, 100, 3_000, 2_000, 1_000, true)]);
        assert!(is_timed(&db::load_cursor(&conn, &path).unwrap()), "must not be re-read on every scan");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
