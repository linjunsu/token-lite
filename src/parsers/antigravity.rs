//! Antigravity CLI & IDE conversation DB parser.
//! Strictly scans ONLY ~/.gemini/{antigravity-cli,antigravity}/conversations/*.db
//! (NEVER walks the 100k+ files under brain/).
//! Pure decode uses f1.f12 (decode duration) and TTFT uses f1.f11 (server-side Duration).

use super::{
    db_wal_fingerprint, open_sqlite_ro, parse_ts_str, save_file_cursor, uri_to_fs_path,
    ClientScanStats,
};
use crate::db::{self, CallRecord, SessionPatch};
use crate::pricing::PricingTable;
use crate::proto::{decode_duration_ms, decode_fields, WireValue};
use anyhow::Result;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Default, Serialize, Deserialize)]
struct AgState {
    fingerprint: String,
    last_idx: i64,
}

#[derive(Debug, Default)]
struct AgSummary {
    title: String,
    cwd: String,
    last_modified_ms: Option<i64>,
    parent_id: String,
    agent_name: String,
    is_subagent: bool,
}

const AG_SUBDIRS: &[&str] = &[
    "antigravity-cli",
    "antigravity",
    "antigravity-ide",
    "antigravity-insiders",
    "antigravity-acp",
];

fn gemini_homes(home: &Path) -> Vec<PathBuf> {
    let mut raw = Vec::new();
    if let Some(env_h) = std::env::var_os("GEMINI_CLI_HOME").filter(|v| !v.is_empty()) {
        raw.push(PathBuf::from(env_h));
    }
    raw.push(home.join(".gemini"));
    let mut seen = std::collections::HashSet::new();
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
    let homes = gemini_homes(home);
    let summary_paths: Vec<PathBuf> = homes
        .iter()
        .flat_map(|g| AG_SUBDIRS.iter().map(move |sub| g.join(sub).join("conversation_summaries.db")))
        .collect();
    let mut total = ClientScanStats::default();
    let summaries = load_summaries(&summary_paths);

    for (cid, s) in &summaries {
        let proj = (!s.cwd.is_empty()).then(|| db::normalize_project(&s.cwd)).flatten();
        let _ = db::upsert_session(
            conn,
            &SessionPatch {
                client: "antigravity".into(),
                session_id: cid.clone(),
                title: (!s.title.is_empty()).then(|| s.title.clone()),
                project_id: proj.as_ref().map(|(id, _)| id.clone()),
                project_label: proj.as_ref().map(|(_, l)| l.clone()),
                last_used_at_ms: s.last_modified_ms,
                parent_session_id: (!s.parent_id.is_empty()).then(|| s.parent_id.clone()),
                is_subagent: s.is_subagent.then_some(true),
                agent_role: (!s.agent_name.is_empty()).then(|| s.agent_name.clone()),
                ..Default::default()
            },
        );
    }

    for g in &homes {
        for sub in AG_SUBDIRS {
            let conv_dir = g.join(sub).join("conversations");
            let cs = scan_conversations_dir(conn, pricing, &conv_dir, &summaries)?;
            total.files_total += cs.files_total;
            total.files_scanned += cs.files_scanned;
            total.files_skipped += cs.files_skipped;
            total.calls_emitted += cs.calls_emitted;
        }
    }
    Ok(total)
}

pub fn sync_metadata(conn: &Connection, home: &Path) {
    let homes = gemini_homes(home);
    let summary_paths: Vec<PathBuf> = homes
        .iter()
        .flat_map(|g| AG_SUBDIRS.iter().map(move |sub| g.join(sub).join("conversation_summaries.db")))
        .collect();
    let summaries = load_summaries(&summary_paths);
    for (cid, s) in &summaries {
        if s.parent_id.is_empty() && !s.is_subagent && s.agent_name.is_empty() {
            continue;
        }
        let _ = db::upsert_session(
            conn,
            &SessionPatch {
                client: "antigravity".into(),
                session_id: cid.clone(),
                title: (!s.title.is_empty()).then(|| s.title.clone()),
                parent_session_id: (!s.parent_id.is_empty()).then(|| s.parent_id.clone()),
                is_subagent: s.is_subagent.then_some(true),
                agent_role: (!s.agent_name.is_empty()).then(|| s.agent_name.clone()),
                ..Default::default()
            },
        );
    }
}

fn load_summaries(paths: &[std::path::PathBuf]) -> HashMap<String, AgSummary> {
    let mut map = HashMap::new();
    for p in paths {
        if !p.is_file() {
            continue;
        }
        let Ok(ro) = open_sqlite_ro(p) else {
            continue;
        };
        let Ok(mut stmt) = ro.prepare(
            "SELECT conversation_id, COALESCE(NULLIF(title,''), NULLIF(preview,''), ''), COALESCE(workspace_uris,''), COALESCE(last_modified_time,''), COALESCE(parent_conversation_id,''), COALESCE(agent_name,''), COALESCE(nesting_depth,0) FROM conversation_summaries",
        ) else {
            continue;
        };
        let Ok(rows) = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, String>(5)?,
                r.get::<_, i64>(6)?,
            ))
        }) else {
            continue;
        };
        for (cid, title, uris_json, lmt, parent_id, agent_name, depth) in rows.flatten() {
            let cwd = serde_json::from_str::<Vec<String>>(&uris_json)
                .ok()
                .and_then(|arr| arr.into_iter().next())
                .map(|u| uri_to_fs_path(&u))
                .unwrap_or_default();
            let last_modified_ms = parse_ts_str(&lmt);
            let entry = map.entry(cid).or_insert_with(AgSummary::default);
            if entry.title.is_empty() && !title.trim().is_empty() {
                entry.title = title.trim().to_string();
            }
            if entry.cwd.is_empty() && !cwd.is_empty() {
                entry.cwd = cwd;
            }
            if entry.parent_id.is_empty() && !parent_id.trim().is_empty() {
                entry.parent_id = parent_id.trim().to_string();
            }
            if entry.agent_name.is_empty() && !agent_name.trim().is_empty() {
                entry.agent_name = agent_name.trim().to_string();
            }
            if depth > 0 || !parent_id.trim().is_empty() {
                entry.is_subagent = true;
            }
            if last_modified_ms.is_some()
                && entry
                    .last_modified_ms
                    .is_none_or(|prev| last_modified_ms.unwrap() > prev)
            {
                entry.last_modified_ms = last_modified_ms;
            }
        }
    }
    map
}

fn scan_conversations_dir(
    conn: &Connection,
    pricing: &PricingTable,
    conv_dir: &Path,
    summaries: &HashMap<String, AgSummary>,
) -> Result<ClientScanStats> {
    let mut stats = ClientScanStats::default();
    if !conv_dir.is_dir() {
        return Ok(stats);
    }
    let Ok(rd) = fs::read_dir(conv_dir) else {
        return Ok(stats);
    };
    for ent in rd.flatten() {
        let path = ent.path();
        if path.extension().and_then(|e| e.to_str()) != Some("db") {
            continue;
        }
        stats.files_total += 1;
        let Some((agg_size, agg_mtime, fp)) = db_wal_fingerprint(&path) else {
            continue;
        };
        let path_str = path.to_string_lossy().into_owned();
        let prev_state = if let Some(cur) = db::load_cursor(conn, &path_str) {
            let st = serde_json::from_str::<AgState>(&cur.state_json).unwrap_or_default();
            if st.fingerprint == fp {
                stats.files_skipped += 1;
                continue;
            }
            st
        } else {
            AgState {
                fingerprint: String::new(),
                last_idx: -1,
            }
        };

        stats.files_scanned += 1;
        let session_id = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("unknown")
            .to_string();
        let (emitted, next_idx) = parse_conv_db(
            conn,
            pricing,
            &path,
            &session_id,
            prev_state.last_idx,
            agg_mtime,
            summaries.get(&session_id),
        );
        stats.calls_emitted += emitted;

        let next_state = serde_json::to_string(&AgState {
            fingerprint: fp,
            last_idx: next_idx,
        })
        .unwrap_or_else(|_| "{}".into());
        save_file_cursor(conn, &path_str, agg_size, agg_mtime, 0, String::new(), next_state);
    }
    Ok(stats)
}

fn load_step_timestamps(ro: &Connection) -> HashMap<String, i64> {
    let mut map = HashMap::new();
    // Only planner/generation steps (step_type = 15) link to gen_metadata join keys.
    let Ok(mut stmt) = ro.prepare("SELECT metadata FROM steps WHERE step_type = 15 AND metadata IS NOT NULL") else {
        return map;
    };
    let Ok(rows) = stmt.query_map([], |r| r.get::<_, Vec<u8>>(0)) else {
        return map;
    };
    for blob in rows.flatten() {
        let mut ts_ms: Option<i64> = None;
        let mut k12: Option<String> = None;
        let mut k35: Option<String> = None;
        for (f, v) in decode_fields(&blob) {
            if let WireValue::Bytes(b) = v {
                match f {
                    1 => ts_ms = decode_duration_ms(b),
                    12 => k12 = std::str::from_utf8(b).ok().filter(|s| !s.is_empty()).map(str::to_string),
                    35 => k35 = std::str::from_utf8(b).ok().filter(|s| !s.is_empty()).map(str::to_string),
                    _ => {}
                }
            }
        }
        if let Some(ts) = ts_ms {
            if let Some(k) = k12 {
                map.entry(k).or_insert(ts);
            }
            if let Some(k) = k35 {
                map.entry(k).or_insert(ts);
            }
        }
    }
    map
}

#[derive(Default)]
struct GenParsed {
    join_key_1: Option<String>,
    join_key_2: Option<String>,
    input: u64,
    cache_read: u64,
    output: u64,
    reasoning: u64,
    ttft_ms: Option<i64>,
    decode_ms: Option<i64>,
    model: String,
}

fn parse_gen_blob(blob: &[u8]) -> GenParsed {
    let mut out = GenParsed::default();
    for (f, v) in decode_fields(blob) {
        if let WireValue::Bytes(b) = v {
            match f {
                4 => out.join_key_1 = std::str::from_utf8(b).ok().filter(|s| !s.is_empty()).map(str::to_string),
                1 => {
                    for (sf, sv) in decode_fields(b) {
                        if let WireValue::Bytes(sb) = sv {
                            match sf {
                                4 => {
                                    for (uf, uv) in decode_fields(sb) {
                                        match (uf, uv) {
                                            (1, WireValue::Varint(n)) => out.input = n,
                                            (2, WireValue::Varint(n)) => out.cache_read = n,
                                            (3, WireValue::Varint(n)) => out.output = n,
                                            (7, WireValue::Bytes(kb)) => {
                                                out.join_key_2 = std::str::from_utf8(kb)
                                                    .ok()
                                                    .filter(|s| !s.is_empty())
                                                    .map(str::to_string);
                                            }
                                            (9, WireValue::Varint(n)) => out.reasoning = n,
                                            _ => {}
                                        }
                                    }
                                }
                                11 => out.ttft_ms = decode_duration_ms(sb),
                                12 => out.decode_ms = decode_duration_ms(sb),
                                19 => {
                                    if let Ok(m) = std::str::from_utf8(sb) {
                                        out.model = m.trim().to_string();
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }
    out
}

fn parse_conv_db(
    conn: &Connection,
    pricing: &PricingTable,
    db_path: &Path,
    session_id: &str,
    last_idx: i64,
    fallback_mtime: i64,
    summary: Option<&AgSummary>,
) -> (u64, i64) {
    let Ok(ro) = open_sqlite_ro(db_path) else {
        return (0, last_idx);
    };
    let step_ts = load_step_timestamps(&ro);
    let Ok(mut stmt) = ro.prepare(
        "SELECT idx, data FROM gen_metadata WHERE idx > ?1 AND data IS NOT NULL ORDER BY idx ASC",
    ) else {
        return (0, last_idx);
    };
    let Ok(rows) = stmt.query_map(params![last_idx], |r| {
        Ok((r.get::<_, i64>(0)?, r.get::<_, Vec<u8>>(1)?))
    }) else {
        return (0, last_idx);
    };

    let mut emitted = 0u64;
    let mut max_idx = last_idx;
    let mut last_model = String::new();
    let mut started_ms: Option<i64> = None;
    let mut last_used_ms: Option<i64> = summary.and_then(|s| s.last_modified_ms);

    for (idx, blob) in rows.flatten() {
        if idx > max_idx {
            max_idx = idx;
        }
        let g = parse_gen_blob(&blob);
        if g.input == 0 && g.cache_read == 0 && g.output == 0 {
            continue;
        }
        let ts_ms = g
            .join_key_1
            .as_ref()
            .and_then(|k| step_ts.get(k).copied())
            .or_else(|| g.join_key_2.as_ref().and_then(|k| step_ts.get(k).copied()))
            .or_else(|| summary.and_then(|s| s.last_modified_ms))
            .unwrap_or(fallback_mtime);

        started_ms = Some(started_ms.map_or(ts_ms, |p| p.min(ts_ms)));
        last_used_ms = Some(last_used_ms.map_or(ts_ms, |p| p.max(ts_ms)));

        let model = if g.model.is_empty() {
            "antigravity-unknown".to_string()
        } else {
            g.model.clone()
        };
        last_model = model.clone();

        let dec = g.decode_ms.unwrap_or(0).max(0) as u64;
        let ttft = g.ttft_ms.unwrap_or(0).max(0) as u64;
        let (has_stream, st_ms, st_out, e2e_ms, e2e_out) = if dec > 0 && g.output > 0 {
            (true, dec, g.output, ttft.saturating_add(dec), g.output)
        } else {
            (false, 0, 0, 0, 0)
        };

        let cost = pricing.cost_usd(&model, g.input, g.output, g.cache_read, 0);
        let rec = CallRecord {
            call_key: format!("antigravity:{session_id}:{idx}"),
            client: "antigravity".into(),
            session_id: session_id.to_string(),
            day: db::local_day_from_ms(ts_ms),
            ts_ms,
            model,
            input_tokens: g.input,
            output_tokens: g.output,
            reasoning_tokens: g.reasoning,
            cache_read_tokens: g.cache_read,
            cache_write_tokens: 0,
            cost_usd: cost,
            e2e_duration_ms: e2e_ms,
            e2e_output_tokens: e2e_out,
            stream_duration_ms: st_ms,
            stream_output_tokens: st_out,
            ttft_ms: if has_stream { ttft } else { 0 },
            has_stream_timing: has_stream,
        };
        if db::insert_call_ignore(conn, &rec).is_ok() {
            emitted += 1;
        }
    }

    let proj = summary.and_then(|s| db::normalize_project(&s.cwd));
    let _ = db::upsert_session(
        conn,
        &SessionPatch {
            client: "antigravity".into(),
            session_id: session_id.to_string(),
            title: summary.and_then(|s| (!s.title.is_empty()).then(|| s.title.clone())),
            project_id: proj.as_ref().map(|(id, _)| id.clone()),
            project_label: proj.as_ref().map(|(_, l)| l.clone()),
            last_model: (!last_model.is_empty()).then_some(last_model),
            started_at_ms: started_ms,
            last_used_at_ms: last_used_ms,
            parent_session_id: summary.and_then(|s| (!s.parent_id.is_empty()).then(|| s.parent_id.clone())),
            is_subagent: summary.and_then(|s| s.is_subagent.then_some(true)),
            agent_role: summary.and_then(|s| (!s.agent_name.is_empty()).then(|| s.agent_name.clone())),
        },
    );

    (emitted, max_idx)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encode_varint(out: &mut Vec<u8>, mut n: u64) {
        while n >= 0x80 {
            out.push(((n & 0x7f) as u8) | 0x80);
            n >>= 7;
        }
        out.push(n as u8);
    }

    fn push_varint_field(out: &mut Vec<u8>, field: u32, n: u64) {
        encode_varint(out, u64::from(field << 3));
        encode_varint(out, n);
    }

    fn push_bytes_field(out: &mut Vec<u8>, field: u32, data: &[u8]) {
        encode_varint(out, u64::from((field << 3) | 2));
        encode_varint(out, data.len() as u64);
        out.extend_from_slice(data);
    }

    fn make_duration(secs: u64, nanos: u64) -> Vec<u8> {
        let mut b = Vec::new();
        push_varint_field(&mut b, 1, secs);
        push_varint_field(&mut b, 2, nanos);
        b
    }

    #[test]
    fn decodes_protobuf_speed_and_skips_unchanged_db() {
        let tmp_dir = std::env::temp_dir().join(format!("tl_ag_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp_dir);
        std::fs::create_dir_all(&tmp_dir).unwrap();
        let db_file = tmp_dir.join("sess-ag.db");

        // Build synthetic gen_metadata: input=1000, cache_read=2000, output=600 (reasoning=200),
        // ttft=2500ms, decode=2000ms => pure 300 tok/s, e2e 133.3 tok/s, ttft ratio 55.56%
        let mut usage = Vec::new();
        push_varint_field(&mut usage, 1, 1000);
        push_varint_field(&mut usage, 2, 2000);
        push_varint_field(&mut usage, 3, 600);
        push_varint_field(&mut usage, 9, 200);
        let mut inner = Vec::new();
        push_bytes_field(&mut inner, 4, &usage);
        push_bytes_field(&mut inner, 11, &make_duration(2, 500_000_000));
        push_bytes_field(&mut inner, 12, &make_duration(2, 0));
        push_bytes_field(&mut inner, 19, b"gemini-4-helium");
        let mut blob = Vec::new();
        push_bytes_field(&mut blob, 1, &inner);
        push_bytes_field(&mut blob, 4, b"join-uuid-1");

        let mut step_meta = Vec::new();
        push_bytes_field(&mut step_meta, 1, &make_duration(1_797_650_000, 0));
        push_bytes_field(&mut step_meta, 12, b"join-uuid-1");

        {
            let src = Connection::open(&db_file).unwrap();
            src.execute_batch(
                "CREATE TABLE steps (idx INTEGER, step_type INTEGER, metadata BLOB);
                 CREATE TABLE gen_metadata (idx INTEGER, data BLOB);",
            )
            .unwrap();
            src.execute("INSERT INTO steps VALUES (0, 15, ?1)", params![step_meta]).unwrap();
            src.execute("INSERT INTO gen_metadata VALUES (0, ?1)", params![blob]).unwrap();
        }

        let mut conn = db::open_db(Path::new(":memory:")).unwrap();
        let pricing = PricingTable::from_files(&[]);
        let mut sums = HashMap::new();
        sums.insert(
            "sess-ag".to_string(),
            AgSummary {
                title: "AG 标题".into(),
                cwd: "C:/ljs/token-lite".into(),
                last_modified_ms: Some(1_797_650_000_000),
                ..Default::default()
            },
        );
        let s1 = scan_conversations_dir(&conn, &pricing, &tmp_dir, &sums).unwrap();
        db::sync_rollups(&mut conn).unwrap();
        assert_eq!(s1.calls_emitted, 1);

        let ov = db::query_overview(&conn, "all").unwrap();
        assert_eq!(ov.input_tokens, 1000);
        assert_eq!(ov.cache_read_tokens, 2000);
        assert_eq!(ov.output_tokens, 600);
        assert!((ov.speed.pure_tok_s.unwrap() - 300.0).abs() < 0.01);
        assert!((ov.speed.e2e_tok_s.unwrap() - (600.0 * 1000.0 / 4500.0)).abs() < 0.05);
        assert!((ov.speed.ttft_ratio.unwrap() - (2500.0 / 4500.0)).abs() < 0.01);

        // Re-scan identical DB -> skipped cleanly without opening
        let s2 = scan_conversations_dir(&conn, &pricing, &tmp_dir, &sums).unwrap();
        assert_eq!(s2.files_skipped, 1);

        let _ = std::fs::remove_dir_all(&tmp_dir);
    }
}
