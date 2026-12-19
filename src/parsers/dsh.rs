//! DSH (DeepSeek Harness) parser (~/.dsh/sessions/*/*/session*.jsonl(.zstd)).
//! Multi-frame zstd: scans exact RFC 8878 frame boundaries, never decodes torn tails,
//! persists frame_end_offset + tail hash so steady-state scans decode ONLY new frames.
//! Token rules: inputTokens is NON-cached; outputTokens is total output.

use super::{
    file_meta, head_sha256, parse_ts_ms, save_file_cursor, sha256_prefix, slice_sha256,
    ClientScanStats,
};
use crate::db::{self, CallRecord, SessionPatch};
use crate::pricing::PricingTable;
use anyhow::Result;
use rusqlite::Connection;
use ruzstd::decoding::StreamingDecoder;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

const ZSTD_MAGIC: u32 = 0xFD2F_B528;
const SKIPPABLE_MAGIC_MIN: u32 = 0x184D_2A50;
const SKIPPABLE_MAGIC_MAX: u32 = 0x184D_2A5F;

#[derive(Debug, Default, Serialize, Deserialize)]
struct DshState {
    session_id: String,
    cwd: String,
    title: String,
    model: String,
    started_at_ms: Option<i64>,
    last_used_at_ms: Option<i64>,
    #[serde(default)]
    parent_session_id: String,
    #[serde(default)]
    is_subagent: bool,
    #[serde(default)]
    agent_role: String,
    open_steps: HashMap<String, i64>,
    prev_tail_hash: String,
    pending_line: String,
}

pub fn scan(conn: &Connection, pricing: &PricingTable, home: &Path) -> Result<ClientScanStats> {
    let root = home.join(".dsh").join("sessions");
    scan_dir(conn, pricing, &root)
}

fn session_file_rank(name: &str) -> Option<(u32, bool)> {
    let lower = name.to_ascii_lowercase();
    if !lower.starts_with("session") {
        return None;
    }
    let (stem, is_zstd) = if let Some(s) = lower.strip_suffix(".jsonl.zstd") {
        (s, true)
    } else if let Some(s) = lower.strip_suffix(".jsonl") {
        (s, false)
    } else {
        return None;
    };
    let ver = if stem == "session" {
        0
    } else if let Some(rest) = stem.strip_prefix("session.v") {
        rest.parse::<u32>().ok()?
    } else {
        return None;
    };
    Some((ver, is_zstd))
}

fn collect_best_session_files(root: &Path, out: &mut Vec<(PathBuf, bool)>) {
    let Ok(rd) = fs::read_dir(root) else {
        return;
    };
    let mut best: Option<((u32, bool), PathBuf)> = None;
    let mut subdirs = Vec::new();
    for ent in rd.flatten() {
        let p = ent.path();
        if p.is_dir() {
            subdirs.push(p);
        } else if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
            if let Some(rank) = session_file_rank(name) {
                if best.as_ref().is_none_or(|(br, _)| rank > *br) {
                    best = Some((rank, p));
                }
            }
        }
    }
    if let Some(((_, is_zstd), p)) = best {
        out.push((p, is_zstd));
    }
    for sub in subdirs {
        collect_best_session_files(&sub, out);
    }
}

pub fn scan_dir(conn: &Connection, pricing: &PricingTable, root: &Path) -> Result<ClientScanStats> {
    let mut stats = ClientScanStats::default();
    if !root.is_dir() {
        return Ok(stats);
    }
    let mut files = Vec::new();
    collect_best_session_files(root, &mut files);

    for (path, is_zstd) in files {
        stats.files_total += 1;
        let Some((size, mtime_ms)) = file_meta(&path) else {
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
        stats.calls_emitted += if is_zstd {
            parse_zstd_file(conn, pricing, &path, &path_str, size, mtime_ms)
        } else {
            parse_jsonl_file(conn, pricing, &path, &path_str, size, mtime_ms)
        };
    }
    Ok(stats)
}

/// Scans complete zstd frames inside `data`, returning `(start, end)` byte ranges.
/// Stops cleanly before any torn or malformed trailing frame.
pub fn scan_zstd_frames(data: &[u8]) -> Vec<(usize, usize)> {
    let mut frames = Vec::new();
    let mut pos = 0usize;
    while pos + 4 <= data.len() {
        let magic = u32::from_le_bytes(data[pos..pos + 4].try_into().unwrap());
        if (SKIPPABLE_MAGIC_MIN..=SKIPPABLE_MAGIC_MAX).contains(&magic) {
            if pos + 8 > data.len() {
                break;
            }
            let sz = u32::from_le_bytes(data[pos + 4..pos + 8].try_into().unwrap()) as usize;
            let Some(end) = pos.checked_add(8).and_then(|x| x.checked_add(sz)) else {
                break;
            };
            if end > data.len() {
                break;
            }
            pos = end;
            continue;
        }
        if magic != ZSTD_MAGIC {
            break;
        }
        let frame_start = pos;
        let mut p = pos + 4;
        if p >= data.len() {
            break;
        }
        let fhd = data[p];
        p += 1;
        let fcs_flag = (fhd >> 6) & 3;
        let single_segment = (fhd >> 5) & 1 != 0;
        let checksum = (fhd >> 2) & 1 != 0;
        let did_flag = fhd & 3;
        let did_sz = match did_flag {
            0 => 0,
            1 => 1,
            2 => 2,
            _ => 4,
        };
        let fcs_sz = match fcs_flag {
            0 => usize::from(single_segment),
            1 => 2,
            2 => 4,
            _ => 8,
        };
        let win_sz = usize::from(!single_segment);
        let Some(next_p) = p.checked_add(win_sz + did_sz + fcs_sz) else {
            break;
        };
        if next_p > data.len() {
            break;
        }
        p = next_p;
        let mut complete = false;
        loop {
            if p + 3 > data.len() {
                break;
            }
            let bh = u32::from(data[p]) | (u32::from(data[p + 1]) << 8) | (u32::from(data[p + 2]) << 16);
            p += 3;
            let is_last = (bh & 1) != 0;
            let btype = (bh >> 1) & 3;
            let bsize = (bh >> 3) as usize;
            let payload_len = match btype {
                0 | 2 => bsize,
                1 => 1,
                _ => break, // reserved block type
            };
            let Some(end_blk) = p.checked_add(payload_len) else {
                break;
            };
            if end_blk > data.len() {
                break;
            }
            p = end_blk;
            if is_last {
                if checksum {
                    if p + 4 > data.len() {
                        break;
                    }
                    p += 4;
                }
                complete = true;
                break;
            }
        }
        if !complete {
            break;
        }
        frames.push((frame_start, p));
        pos = p;
    }
    frames
}

fn decompress_frame(frame: &[u8]) -> Option<Vec<u8>> {
    let mut dec = StreamingDecoder::new(frame).ok()?;
    let mut out = Vec::new();
    dec.read_to_end(&mut out).ok()?;
    Some(out)
}

fn tail_hash_at(path: &Path, end_offset: u64) -> String {
    let len = end_offset.min(256) as usize;
    let start = end_offset - len as u64;
    slice_sha256(path, start, len).unwrap_or_default()
}

fn parse_zstd_file(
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
            let st = serde_json::from_str::<DshState>(&c.state_json).unwrap_or_default();
            let tail_ok = c.byte_offset == 0 || tail_hash_at(path, c.byte_offset) == st.prev_tail_hash;
            if tail_ok {
                (c.byte_offset, st)
            } else {
                (0u64, DshState::default())
            }
        }
        _ => (0u64, DshState::default()),
    };

    if state.session_id.is_empty() {
        state.session_id = path
            .parent()
            .and_then(|p| p.file_name())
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
    let mut raw = Vec::new();
    if f.read_to_end(&mut raw).is_err() {
        return 0;
    }

    let frames = scan_zstd_frames(&raw);
    let mut committed_end = start_off;
    let mut emitted = 0u64;

    for (fs_off, fe_off) in frames {
        let Some(decomp) = decompress_frame(&raw[fs_off..fe_off]) else {
            break;
        };
        committed_end = start_off + fe_off as u64;
        let Ok(text) = std::str::from_utf8(&decomp) else {
            let lossy = String::from_utf8_lossy(&decomp);
            emitted += process_chunk_text(conn, pricing, &mut state, &lossy, mtime_ms);
            continue;
        };
        emitted += process_chunk_text(conn, pricing, &mut state, text, mtime_ms);
    }

    if committed_end > start_off {
        let end_rel = (committed_end - start_off) as usize;
        if end_rel >= 256 {
            state.prev_tail_hash = sha256_prefix(&raw[end_rel - 256..end_rel]);
        } else {
            state.prev_tail_hash = tail_hash_at(path, committed_end);
        }
    }

    flush_session(conn, &state);
    let state_json = serde_json::to_string(&state).unwrap_or_else(|_| "{}".into());
    save_file_cursor(conn, path_str, size, mtime_ms, committed_end, head, state_json);
    emitted
}

fn parse_jsonl_file(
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
            let st = serde_json::from_str::<DshState>(&c.state_json).unwrap_or_default();
            (c.byte_offset, st)
        }
        _ => (0u64, DshState::default()),
    };
    if state.session_id.is_empty() {
        state.session_id = path
            .parent()
            .and_then(|p| p.file_name())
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
    let mut raw = Vec::new();
    if f.read_to_end(&mut raw).is_err() {
        return 0;
    }
    let Some(last_nl) = raw.iter().rposition(|&b| b == b'\n') else {
        let state_json = serde_json::to_string(&state).unwrap_or_else(|_| "{}".into());
        save_file_cursor(conn, path_str, size, mtime_ms, start_off, head, state_json);
        return 0;
    };
    let committed_end = start_off + last_nl as u64 + 1;
    let text = String::from_utf8_lossy(&raw[..=last_nl]);
    let emitted = process_chunk_text(conn, pricing, &mut state, &text, mtime_ms);
    flush_session(conn, &state);
    let state_json = serde_json::to_string(&state).unwrap_or_else(|_| "{}".into());
    save_file_cursor(conn, path_str, size, mtime_ms, committed_end, head, state_json);
    emitted
}

fn process_chunk_text(
    conn: &Connection,
    pricing: &PricingTable,
    state: &mut DshState,
    text: &str,
    fallback_ms: i64,
) -> u64 {
    let mut combined = String::with_capacity(state.pending_line.len() + text.len());
    combined.push_str(&state.pending_line);
    combined.push_str(text);
    state.pending_line.clear();

    let mut emitted = 0u64;
    let (complete, rem) = if let Some(pos) = combined.rfind('\n') {
        (&combined[..pos], &combined[pos + 1..])
    } else {
        ("", combined.as_str())
    };
    if !rem.is_empty() {
        state.pending_line.push_str(rem);
    }

    for line in complete.split('\n') {
        let t = line.trim();
        if t.is_empty() {
            continue;
        }
        // Skip JSON decoding on bulky system/user/tool/attempt lines that carry no committed metrics.
        let relevant = t.contains("assistant/message")
            || t.contains("step/start")
            || t.contains("request/context")
            || t.contains("model/selection")
            || t.contains("session/title")
            || t.contains("subagent/descriptor")
            || t.contains("\"type\":\"session\"")
            || t.contains("\"type\": \"session\"");
        if !relevant {
            continue;
        }
        let Ok(v) = serde_json::from_str::<Value>(t) else {
            continue;
        };
        if process_event(conn, pricing, state, &v, fallback_ms) {
            emitted += 1;
        }
    }
    emitted
}

fn stream_timing_and_model(stream: Option<&Vec<Value>>) -> (Option<i64>, Option<i64>, Option<String>) {
    let Some(items) = stream else {
        return (None, None, None);
    };
    let mut first_ms: Option<i64> = None;
    let mut last_ms: Option<i64> = None;
    let mut model: Option<String> = None;

    for item in items {
        let kind = item.get("type").and_then(|x| x.as_str()).unwrap_or("");
        if kind == "chunk" {
            if let Some(t) = item.get("time").and_then(parse_ts_ms) {
                first_ms = Some(first_ms.map_or(t, |p| p.min(t)));
                last_ms = Some(last_ms.map_or(t, |p| p.max(t)));
            }
            if let Some(m) = item
                .get("chunk")
                .and_then(|c| c.get("replayState"))
                .and_then(|r| r.get("response"))
                .and_then(|r| r.get("model"))
                .and_then(|x| x.as_str())
                .filter(|s| !s.is_empty())
            {
                model = Some(m.to_string());
            }
        } else if kind.ends_with("-chunks") {
            if let Some(t0) = item.get("time0").and_then(parse_ts_ms) {
                let mut dt_sum = 0i64;
                if let Some(dts) = item.get("dt").and_then(|x| x.as_array()) {
                    for d in dts {
                        dt_sum = dt_sum.saturating_add(d.as_i64().unwrap_or(0).max(0));
                    }
                }
                let t1 = t0.saturating_add(dt_sum);
                first_ms = Some(first_ms.map_or(t0, |p| p.min(t0)));
                last_ms = Some(last_ms.map_or(t1, |p| p.max(t1)));
            } else if let Some(t) = item.get("time").and_then(parse_ts_ms) {
                first_ms = Some(first_ms.map_or(t, |p| p.min(t)));
                last_ms = Some(last_ms.map_or(t, |p| p.max(t)));
            }
        }
    }
    (first_ms, last_ms, model)
}

fn process_event(
    conn: &Connection,
    pricing: &PricingTable,
    state: &mut DshState,
    v: &Value,
    fallback_ms: i64,
) -> bool {
    let typ = v.get("type").and_then(|x| x.as_str()).unwrap_or("");
    let ev_time = v.get("time").and_then(parse_ts_ms).or_else(|| v.get("createdAt").and_then(parse_ts_ms));
    if let Some(ts) = ev_time {
        state.started_at_ms = Some(state.started_at_ms.map_or(ts, |p| p.min(ts)));
        state.last_used_at_ms = Some(state.last_used_at_ms.map_or(ts, |p| p.max(ts)));
    }
    let data = v.get("data").unwrap_or(&Value::Null);

    match typ {
        "session" => {
            if let Some(id) = v.get("id").and_then(|x| x.as_str()).filter(|s| !s.is_empty()) {
                state.session_id = id.to_string();
            }
            if let Some(cwd) = v.get("cwd").and_then(|x| x.as_str()).filter(|s| !s.is_empty()) {
                state.cwd = cwd.to_string();
            }
            if let Some(ps) = v.get("parentSession").and_then(|x| x.as_str()).filter(|s| !s.is_empty()) {
                let clean = ps.strip_prefix("session-").unwrap_or(ps);
                state.parent_session_id = clean.to_string();
                state.is_subagent = true;
            }
            if v.get("origin").and_then(|x| x.as_str()) == Some("subagent") {
                state.is_subagent = true;
            }
            false
        }
        "session/title" => {
            if let Some(t) = data.get("title").and_then(|x| x.as_str()).filter(|s| !s.trim().is_empty()) {
                state.title = t.trim().to_string();
            }
            false
        }
        "subagent/descriptor" => {
            if let Some(lbl) = data.get("label").and_then(|x| x.as_str()).filter(|s| !s.trim().is_empty()) {
                state.agent_role = lbl.trim().to_string();
                if state.title.is_empty() {
                    state.title = lbl.trim().to_string();
                }
            }
            false
        }
        "request/context" | "model/selection" => {
            if let Some(m) = data.get("model").and_then(|x| x.as_str()).filter(|s| !s.is_empty()) {
                state.model = m.to_string();
            }
            false
        }
        "step/start" => {
            if let Some(ts) = ev_time {
                let turn = data.get("turn").and_then(|x| x.as_i64()).unwrap_or(0);
                let step = data.get("step").and_then(|x| x.as_i64()).unwrap_or(0);
                state.open_steps.insert(format!("{turn}:{step}"), ts);
                // Keep open_steps bounded.
                if state.open_steps.len() > 64 {
                    state.open_steps.clear();
                    state.open_steps.insert(format!("{turn}:{step}"), ts);
                }
            }
            false
        }
        "assistant/message" => {
            let Some(usage) = data.get("usage") else {
                return false;
            };
            let input = usage.get("inputTokens").and_then(|x| x.as_u64()).unwrap_or(0);
            let output = usage.get("outputTokens").and_then(|x| x.as_u64()).unwrap_or(0);
            let reasoning = usage.get("reasoningTokens").and_then(|x| x.as_u64()).unwrap_or(0);
            let cache_read = usage.get("cacheReadTokens").and_then(|x| x.as_u64()).unwrap_or(0);
            let cache_write = usage.get("cacheWriteTokens").and_then(|x| x.as_u64()).unwrap_or(0);
            if input == 0 && output == 0 && cache_read == 0 && cache_write == 0 {
                return false;
            }
            let seq = v.get("seq").and_then(|x| x.as_i64()).unwrap_or(-1);
            if seq < 0 {
                return false;
            }
            let turn = data.get("turn").and_then(|x| x.as_i64()).unwrap_or(0);
            let step = data.get("step").and_then(|x| x.as_i64()).unwrap_or(0);
            let step_start_ms = state.open_steps.remove(&format!("{turn}:{step}"));
            let (first_ms, last_ms, stream_model) =
                stream_timing_and_model(data.get("stream").and_then(|x| x.as_array()));
            let model = stream_model
                .or_else(|| (!state.model.is_empty()).then(|| state.model.clone()))
                .unwrap_or_else(|| "dsh-unknown".to_string());
            state.model = model.clone();

            let (has_stream_timing, ttft_ms, stream_ms, e2e_ms, e2e_out, st_out) =
                match (step_start_ms, first_ms, last_ms) {
                    (Some(ss), Some(f0), Some(f1))
                        if output > 0 && f1 > f0 && f0 >= ss && (f1 - ss) < 600_000 =>
                    {
                        let ttft = (f0 - ss) as u64;
                        let st = (f1 - f0) as u64;
                        (true, ttft, st, ttft + st, output, output)
                    }
                    _ => (false, 0, 0, 0, 0, 0),
                };

            let ts = ev_time.unwrap_or(fallback_ms);
            let cost = pricing.cost_usd(&model, input, output, cache_read, cache_write);
            let rec = CallRecord {
                call_key: format!("dsh:{}:{seq}", state.session_id),
                client: "dsh".into(),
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
                e2e_output_tokens: e2e_out,
                stream_duration_ms: stream_ms,
                stream_output_tokens: st_out,
                ttft_ms,
                has_stream_timing,
            };
            db::insert_call_ignore(conn, &rec).is_ok()
        }
        _ => false,
    }
}

fn flush_session(conn: &Connection, state: &DshState) {
    let proj = db::normalize_project(&state.cwd);
    let _ = db::upsert_session(
        conn,
        &SessionPatch {
            client: "dsh".into(),
            session_id: state.session_id.clone(),
            title: (!state.title.is_empty()).then(|| state.title.clone()),
            project_id: proj.as_ref().map(|(id, _)| id.clone()),
            project_label: proj.as_ref().map(|(_, l)| l.clone()),
            last_model: (!state.model.is_empty()).then(|| state.model.clone()),
            started_at_ms: state.started_at_ms,
            last_used_at_ms: state.last_used_at_ms,
            parent_session_id: (!state.parent_session_id.is_empty()).then(|| state.parent_session_id.clone()),
            is_subagent: state.is_subagent.then_some(true),
            agent_role: (!state.agent_role.is_empty()).then(|| state.agent_role.clone()),
        },
    );
}

/// One-time fast peek of first zstd frame / first lines to populate parentSession for existing DSH sessions.
pub fn sync_metadata(conn: &Connection, home: &Path) {
    let root = home.join(".dsh").join("sessions");
    if !root.is_dir() {
        return;
    }
    let mut files = Vec::new();
    collect_best_session_files(&root, &mut files);
    for (path, is_zstd) in files {
        let Ok(mut f) = File::open(&path) else { continue };
        let mut head = vec![0u8; 8192];
        let n = f.read(&mut head).unwrap_or(0);
        if n == 0 {
            continue;
        }
        let text = if is_zstd {
            let frames = scan_zstd_frames(&head[..n]);
            if let Some((a, b)) = frames.first() {
                decompress_frame(&head[*a..*b])
                    .map(|v| String::from_utf8_lossy(&v).into_owned())
                    .unwrap_or_default()
            } else {
                String::new()
            }
        } else {
            String::from_utf8_lossy(&head[..n]).into_owned()
        };
        if let Some(first) = text.lines().next() {
            let Ok(v) = serde_json::from_str::<Value>(first) else { continue };
            if v.get("type").and_then(|x| x.as_str()) != Some("session") {
                continue;
            }
            let Some(sid) = v.get("id").and_then(|x| x.as_str()).filter(|s| !s.is_empty()) else {
                continue;
            };
            let parent = v
                .get("parentSession")
                .and_then(|x| x.as_str())
                .filter(|s| !s.is_empty())
                .map(|s| s.strip_prefix("session-").unwrap_or(s).to_string());
            let is_sub = parent.is_some() || v.get("origin").and_then(|x| x.as_str()) == Some("subagent");
            if parent.is_some() || is_sub {
                let _ = db::upsert_session(
                    conn,
                    &SessionPatch {
                        client: "dsh".into(),
                        session_id: sid.to_string(),
                        parent_session_id: parent,
                        is_subagent: Some(is_sub),
                        ..Default::default()
                    },
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raw_zstd_frame(payload: &[u8], with_checksum: bool) -> Vec<u8> {
        // Valid minimal single-segment RFC 8878 raw block frame (magic + FHD + FCS + block header + payload)
        let mut out = Vec::new();
        out.extend_from_slice(&ZSTD_MAGIC.to_le_bytes());
        let fhd: u8 = 0x20 | if with_checksum { 0x04 } else { 0x00 }; // single_segment, 1-byte FCS
        out.push(fhd);
        out.push(payload.len() as u8);
        let bh: u32 = 1 | ((payload.len() as u32) << 3); // last_block=1, type=0(raw)
        out.push((bh & 0xff) as u8);
        out.push(((bh >> 8) & 0xff) as u8);
        out.push(((bh >> 16) & 0xff) as u8);
        out.extend_from_slice(payload);
        if with_checksum {
            out.extend_from_slice(&[0xAA, 0xBB, 0xCC, 0xDD]);
        }
        out
    }

    #[test]
    fn scans_multi_frame_zstd_and_stops_before_torn_tail() {
        let mut buf = Vec::new();
        let f1 = raw_zstd_frame(b"hello", false);
        let f2 = raw_zstd_frame(b"world!", true);
        buf.extend_from_slice(&f1);
        buf.extend_from_slice(&f2);
        let valid_len = buf.len();
        buf.extend_from_slice(&raw_zstd_frame(b"incomplete", false)[..8]); // torn tail

        let frames = scan_zstd_frames(&buf);
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[0], (0, f1.len()));
        assert_eq!(frames[1], (f1.len(), valid_len));
    }

    #[test]
    fn parses_stream_chunks_timing_and_preserves_non_cached_input() {
        let mut conn = db::open_db(Path::new(":memory:")).unwrap();
        let pricing = PricingTable::from_files(&[]);
        let mut st = DshState::default();
        let chunk = concat!(
            r#"{"type":"session","id":"dsh-1","cwd":"C:\\ljs\\app","createdAt":1797650001000}"#, "\n",
            r#"{"type":"session/title","seq":1,"time":1797650001001,"data":{"title":"DSH 测试"}}"#, "\n",
            r#"{"type":"request/context","seq":2,"time":1797650001002,"data":{"model":"deepseek-chat"}}"#, "\n",
            r#"{"type":"step/start","seq":3,"time":1797650010000,"data":{"turn":1,"step":1}}"#, "\n",
            r#"{"type":"assistant/message","seq":4,"time":1797650013000,"data":{"turn":1,"step":1,"usage":{"inputTokens":2000,"cacheReadTokens":3000,"outputTokens":400},"stream":[{"type":"chunk","time":1797650011000,"chunk":{"type":"block-start"}},{"type":"text-chunks","time0":1797650011100,"dt":[500,400]},{"type":"chunk","time":1797650013000,"chunk":{"type":"finish"}}]}}"#, "\n"
        );
        let n = process_chunk_text(&conn, &pricing, &mut st, chunk, 1_797_650_013_000);
        flush_session(&conn, &st);
        db::sync_rollups(&mut conn).unwrap();
        assert_eq!(n, 1);

        let ov = db::query_overview(&conn, "all").unwrap();
        assert_eq!(ov.input_tokens, 2000);
        assert_eq!(ov.cache_read_tokens, 3000);
        assert_eq!(ov.output_tokens, 400);
        // ttft = 11000 - 10000 = 1000ms, stream = 13000 - 11000 = 2000ms -> 200 tok/s pure, 133.3 e2e
        assert!((ov.speed.pure_tok_s.unwrap() - 200.0).abs() < 0.01);
        assert!((ov.speed.e2e_tok_s.unwrap() - (400.0 * 1000.0 / 3000.0)).abs() < 0.05);
        assert!((ov.speed.ttft_ratio.unwrap() - (1.0 / 3.0)).abs() < 0.01);
    }

    #[test]
    fn chooses_highest_version_session_file() {
        assert!(session_file_rank("session.v4.jsonl.zstd") > session_file_rank("session.v3.jsonl.zstd"));
        assert!(session_file_rank("session.v4.jsonl.zstd") > session_file_rank("session.jsonl"));
        assert_eq!(session_file_rank("other.jsonl"), None);
    }
}
