//! Claude Code JSONL parser (~/.claude/projects/**/*.jsonl).
//! Token rules: input_tokens is NON-cached; output_tokens includes thinking.
//! Streaming chunks share message.id -> deduped with upsert_call_max.
//! Speed: Claude Code stamps each block when it finishes and records how long thinking / tool-input
//! blocks took to stream, so first token = first block's timestamp - its duration, last token = last
//! block's timestamp, and TTFT = first token - the matching `api-request` line. A reply that opens
//! with plain text has no recorded first token -> has_stream_timing stays false, only e2e is known.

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
use std::time::{Duration, Instant};
use walkdir::WalkDir;

/// `api-request` lines remembered until their reply shows up (parallel requests share one file).
const MAX_OPEN_REQUESTS: usize = 32;
/// Replies whose blocks may still be arriving in a later scan.
const MAX_OPEN_REPLIES: usize = 8;
/// Faster than any model streams: the network held the reply back and delivered it in one burst,
/// so the recorded first token is not the real one.
const BURST_TOK_S: u64 = 1000;
/// Logs scanned before speed support are re-read newest first, at most this long per scan, so years
/// of history fill in over the next scans without holding the ledger locked.
const BACKFILL_BUDGET: Duration = Duration::from_secs(2);

#[derive(Debug, Default, Serialize, Deserialize)]
struct SentRequest {
    id: String,
    sent_ms: i64,
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
struct ReplyTiming {
    msg_id: String,
    sent_ms: Option<i64>,
    first_token_ms: Option<i64>,
    last_token_ms: i64,
}

impl ReplyTiming {
    /// (e2e, Some((stream, ttft))) in ms; the pair only when the first token time is trustworthy.
    fn durations(&self, output_tokens: u64) -> (u64, Option<(u64, u64)>) {
        let Some(sent) = self.sent_ms.filter(|s| *s < self.last_token_ms) else {
            return (0, None);
        };
        let paired = self
            .first_token_ms
            .filter(|first| *first >= sent && *first < self.last_token_ms)
            .map(|first| ((self.last_token_ms - first) as u64, (first - sent) as u64))
            .filter(|(stream, _)| output_tokens * 1000 <= stream * BURST_TOK_S);
        ((self.last_token_ms - sent) as u64, paired)
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct ClaudeState {
    session_id: String,
    cwd: String,
    title: String,
    last_model: String,
    started_at_ms: Option<i64>,
    last_used_at_ms: Option<i64>,
    requests: Vec<SentRequest>,
    replies: Vec<ReplyTiming>,
    /// This file's calls were read with timing; false for cursors saved before speed support.
    timed: bool,
}

impl ClaudeState {
    fn note_request(&mut self, v: &Value, ts_ms: Option<i64>) {
        let (Some(id), Some(sent_ms)) = (v.get("id").and_then(|x| x.as_str()), ts_ms) else {
            return;
        };
        if self.requests.len() >= MAX_OPEN_REQUESTS {
            self.requests.remove(0);
        }
        self.requests.push(SentRequest {
            id: id.to_string(),
            sent_ms,
        });
    }

    /// Folds one content block line into its reply's timing.
    fn note_block(&mut self, v: &Value, msg_id: &str, ts: i64) -> ReplyTiming {
        let idx = match self.replies.iter().position(|r| r.msg_id == msg_id) {
            Some(i) => i,
            None => {
                let sent_ms = v
                    .get("requestRef")
                    .and_then(|x| x.as_str())
                    .and_then(|r| self.requests.iter().rev().find(|q| q.id == r))
                    .map(|q| q.sent_ms);
                let is_first_block = v
                    .get("apiBlockIndex")
                    .and_then(|x| x.as_u64())
                    .is_none_or(|i| i == 0);
                let took_ms = v
                    .get("thinkingDurationMs")
                    .or_else(|| v.get("toolInputStreamMs"))
                    .and_then(|x| x.as_i64())
                    .filter(|d| *d >= 0);
                if self.replies.len() >= MAX_OPEN_REPLIES {
                    self.replies.remove(0);
                }
                self.replies.push(ReplyTiming {
                    msg_id: msg_id.to_string(),
                    sent_ms,
                    first_token_ms: took_ms.filter(|_| is_first_block).map(|d| ts - d),
                    last_token_ms: ts,
                });
                self.replies.len() - 1
            }
        };
        let reply = &mut self.replies[idx];
        reply.last_token_ms = reply.last_token_ms.max(ts);
        reply.clone()
    }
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
        let cs = scan_dir(conn, pricing, &root, BACKFILL_BUDGET)?;
        total.files_total += cs.files_total;
        total.files_scanned += cs.files_scanned;
        total.files_skipped += cs.files_skipped;
        total.calls_emitted += cs.calls_emitted;
    }
    Ok(total)
}

fn has_request_log(path: &Path) -> bool {
    std::fs::read(path).is_ok_and(|b| bytes_contains(&b, b"\"api-request\""))
}

fn is_timed(cur: &db::FileCursor) -> bool {
    serde_json::from_str::<ClaudeState>(&cur.state_json).is_ok_and(|s| s.timed)
}

/// Re-reads an unchanged log for timing the ledger lacks; logs without any are only marked done.
fn backfill_timing(conn: &Connection, pricing: &PricingTable, path: &Path, cur: db::FileCursor) -> u64 {
    if has_request_log(path) {
        return parse_file(conn, pricing, path, &cur.path, (cur.size, cur.mtime_ms));
    }
    let mut state = serde_json::from_str::<ClaudeState>(&cur.state_json).unwrap_or_default();
    state.timed = true;
    let state_json = serde_json::to_string(&state).unwrap_or_else(|_| "{}".into());
    let _ = db::save_cursor(conn, &db::FileCursor { state_json, ..cur });
    0
}

fn scan_dir(
    conn: &Connection,
    pricing: &PricingTable,
    root: &Path,
    backfill_budget: Duration,
) -> Result<ClientScanStats> {
    let mut stats = ClientScanStats::default();
    let mut untimed = Vec::new();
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
                if !is_timed(&cur) {
                    untimed.push((path.to_path_buf(), cur));
                }
                continue;
            }
        }
        stats.files_scanned += 1;
        stats.calls_emitted += parse_file(conn, pricing, path, &path_str, (size, mtime_ms));
    }
    let started = Instant::now();
    untimed.sort_by_key(|(_, cur)| std::cmp::Reverse(cur.mtime_ms));
    for (path, cur) in untimed {
        if started.elapsed() >= backfill_budget {
            break;
        }
        stats.calls_emitted += backfill_timing(conn, pricing, &path, cur);
    }
    Ok(stats)
}

fn parse_file(
    conn: &Connection,
    pricing: &PricingTable,
    path: &Path,
    path_str: &str,
    (size, mtime_ms): (u64, i64),
) -> u64 {
    // A cursor from before speed support starts over, or the calls it already passed stay untimed.
    let cursor = db::load_cursor(conn, path_str).filter(is_timed);
    let head = head_sha256(path, 4096);
    let (start_off, mut state) = match cursor {
        Some(ref c) if size > c.size && c.head_hash == head && c.byte_offset <= size => {
            let st = serde_json::from_str::<ClaudeState>(&c.state_json).unwrap_or_default();
            (c.byte_offset, st)
        }
        _ => (0u64, ClaudeState::default()),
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
            || bytes_contains(raw_line, b"\"api-request\"")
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
            "api-request" => state.note_request(&v, ts_ms),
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
                let timing = state.note_block(&v, mid, ts);
                // A cut-off reply (no stop_reason) reports unfinished output tokens: never time it.
                let finished = msg.get("stop_reason").is_some_and(|x| x.is_string()) && output > 0;
                let (e2e_ms, paired) = if finished && ts_ms.is_some() {
                    timing.durations(output)
                } else {
                    (0, None)
                };
                let (stream_ms, ttft_ms) = paired.unwrap_or_default();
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
                    e2e_duration_ms: e2e_ms,
                    e2e_output_tokens: if e2e_ms > 0 { output } else { 0 },
                    stream_duration_ms: stream_ms,
                    stream_output_tokens: if paired.is_some() { output } else { 0 },
                    ttft_ms,
                    has_stream_timing: paired.is_some(),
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
        scan_dir(&conn, &pricing, &dir, Duration::ZERO).unwrap();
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
        scan_dir(&conn, &pricing, &dir, Duration::ZERO).unwrap();
        db::sync_rollups(&mut conn).unwrap();
        let ov2 = db::query_overview(&conn, "all").unwrap();
        assert_eq!(ov2.call_count, 2);
        assert_eq!(ov2.output_tokens, 160);

        let _ = std::fs::remove_dir_all(&dir);
    }

    const T0: i64 = 1_797_900_000_000;

    fn request(id: &str, at: i64) -> String {
        serde_json::json!({"type":"api-request","sessionId":"s","id":id,"timestamp":T0 + at}).to_string()
    }

    /// One finished content block; `took` = (field, ms) as Claude Code records it.
    fn block(msg: &str, req: &str, idx: u64, at: i64, took: Option<(&str, i64)>, out: u64) -> Value {
        let mut v = serde_json::json!({
            "type":"assistant","sessionId":"s","cwd":"C:\\ljs\\demo","timestamp":T0 + at,
            "requestRef":req,"apiBlockIndex":idx,
            "message":{"id":msg,"model":"claude-opus-5-6","stop_reason":"tool_use",
                "usage":{"input_tokens":10,"output_tokens":out}}
        });
        if let Some((k, ms)) = took {
            v[k] = ms.into();
        }
        v
    }

    /// Appends each chunk to one log and scans after every append, like the 60s poller does.
    fn speed_after(tag: &str, chunks: &[Vec<String>]) -> db::SpeedStats {
        let dir = std::env::temp_dir().join(format!("tl_claude_speed_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("s.jsonl");
        let mut conn = db::open_db(Path::new(":memory:")).unwrap();
        let pricing = PricingTable::from_files(&[]);
        for chunk in chunks {
            let mut f = std::fs::OpenOptions::new().create(true).append(true).open(&file).unwrap();
            for line in chunk {
                writeln!(f, "{line}").unwrap();
            }
            drop(f);
            scan_dir(&conn, &pricing, &dir, Duration::ZERO).unwrap();
        }
        db::sync_rollups(&mut conn).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        db::query_overview(&conn, "all").unwrap().speed
    }

    /// Sent at 0, first token at 1000, last token at 3000, 400 tokens -> 200 tok/s, 1000ms TTFT.
    fn timed_reply() -> Vec<String> {
        vec![
            request("r1", 0),
            block("m1", "r1", 0, 1500, Some(("thinkingDurationMs", 500)), 400).to_string(),
            block("m1", "r1", 1, 1600, None, 400).to_string(),
            block("m1", "r1", 2, 3000, Some(("toolInputStreamMs", 1400)), 400).to_string(),
        ]
    }

    #[test]
    fn speed_is_the_same_however_the_log_is_split_across_scans() {
        let lines = timed_reply();
        for mask in 0..1u32 << (lines.len() - 1) {
            let mut chunks = vec![vec![lines[0].clone()]];
            for (i, line) in lines.iter().enumerate().skip(1) {
                if mask >> (i - 1) & 1 == 1 {
                    chunks.push(Vec::new());
                }
                chunks.last_mut().unwrap().push(line.clone());
            }
            let sp = speed_after(&format!("split{mask}"), &chunks);
            assert_eq!(sp.pure_tok_s, Some(200.0), "mask {mask:b}");
            assert_eq!(sp.avg_ttft_ms, Some(1000.0), "mask {mask:b}");
            assert_eq!(sp.stream_samples, 1, "mask {mask:b}");
        }
    }

    #[test]
    fn parallel_requests_keep_their_own_start_time() {
        let mut lines = vec![request("r0", -9000)];
        lines.extend(timed_reply());
        lines.insert(2, request("r2", 900));
        lines.push(block("m2", "r2", 0, 2400, Some(("toolInputStreamMs", 1000)), 200).to_string());
        let sp = speed_after("parallel", &[lines]);
        // (400 + 200) tokens over (2000 + 1000) ms; TTFT (1000 + 500) / 2.
        assert_eq!(sp.pure_tok_s, Some(200.0));
        assert_eq!(sp.avg_ttft_ms, Some(750.0));
        assert_eq!(sp.stream_samples, 2);
    }

    #[test]
    fn replies_without_a_trustworthy_first_token_are_not_timed_as_pure() {
        let text_first = vec![request("r", 0), block("m", "r", 0, 2000, None, 200).to_string()];
        let burst = vec![
            request("r", 0),
            block("m", "r", 0, 2000, Some(("toolInputStreamMs", 1)), 200).to_string(),
        ];
        for (tag, lines) in [("text", text_first), ("burst", burst)] {
            let sp = speed_after(tag, &[lines]);
            assert_eq!(sp.pure_tok_s, None, "{tag}");
            assert_eq!(sp.e2e_tok_s, Some(100.0), "{tag}");
        }

        let mut cut = block("m", "r", 0, 2000, Some(("thinkingDurationMs", 1000)), 2);
        cut["message"]["stop_reason"] = Value::Null;
        let no_request = block("m", "r", 0, 2000, Some(("thinkingDurationMs", 1000)), 200);
        for (tag, lines) in [
            ("cut", vec![request("r", 0), cut.to_string()]),
            ("norequest", vec![no_request.to_string()]),
        ] {
            assert_eq!(speed_after(tag, &[lines]).mode, "none", "{tag}");
        }
    }

    #[test]
    fn backfill_times_old_ledger_rows_without_changing_totals() {
        let dir = std::env::temp_dir().join(format!("tl_claude_backfill_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("s.jsonl"), timed_reply().join("\n") + "\n").unwrap();
        let mut conn = db::open_db(Path::new(":memory:")).unwrap();
        let pricing = PricingTable::from_files(&[]);
        scan_dir(&conn, &pricing, &dir, Duration::ZERO).unwrap();
        // What a pre-0.2.3 ledger looks like: same tokens, no timing, cursor state without new fields.
        conn.execute_batch(
            "UPDATE calls SET e2e_duration_ms=0, e2e_output_tokens=0, stream_duration_ms=0,
               stream_output_tokens=0, ttft_ms=0, has_stream_timing=0;
             UPDATE file_cursors SET state_json='{\"session_id\":\"s\",\"cwd\":\"C:\\\\ljs\\\\demo\",
               \"title\":\"旧标题\",\"last_model\":\"\",\"started_at_ms\":1,\"last_used_at_ms\":2}';",
        )
        .unwrap();
        let old: String = conn
            .query_row("SELECT state_json FROM file_cursors", [], |r| r.get(0))
            .unwrap();
        assert_eq!(serde_json::from_str::<ClaudeState>(&old).unwrap().title, "旧标题");

        let skipped = scan_dir(&conn, &pricing, &dir, Duration::ZERO).unwrap();
        assert_eq!(skipped.files_skipped, 1);
        db::sync_rollups(&mut conn).unwrap();
        assert_eq!(db::query_overview(&conn, "all").unwrap().speed.mode, "none");

        // Reached by the backfill, or appended to before the backfill got there: same result.
        for appended in [false, true] {
            conn.execute("UPDATE file_cursors SET state_json = ?1", [&old]).unwrap();
            conn.execute("UPDATE calls SET has_stream_timing=0, stream_duration_ms=0", []).unwrap();
            let budget = if appended {
                let mut f = std::fs::OpenOptions::new().append(true).open(dir.join("s.jsonl")).unwrap();
                writeln!(f, r#"{{"type":"user"}}"#).unwrap();
                Duration::ZERO
            } else {
                Duration::from_secs(60)
            };
            scan_dir(&conn, &pricing, &dir, budget).unwrap();
            db::sync_rollups(&mut conn).unwrap();
            let ov = db::query_overview(&conn, "all").unwrap();
            assert_eq!(ov.speed.pure_tok_s, Some(200.0), "appended {appended}");
            assert_eq!((ov.call_count, ov.output_tokens, ov.input_tokens), (1, 400, 10));
            let cur = db::load_cursor(&conn, &dir.join("s.jsonl").to_string_lossy()).unwrap();
            assert!(is_timed(&cur), "must not be re-read on every scan");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
