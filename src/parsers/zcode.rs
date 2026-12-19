//! ZCode SQLite reader (~/.zcode/cli/db/db.sqlite, strictly read-only).
//! Verified schema facts:
//! - input_tokens INCLUDES cache_read_input_tokens (+ cache_creation_input_tokens).
//! - output_tokens INCLUDES reasoning_tokens.
//! - Only ~24.4 MB model_usage table is queried; skipped entirely if db+wal fingerprint matches.
//! - Pure decode speed uses ONLY completed rows with 0 < ttft < duration_ms and output_tokens > 0.

use super::{db_wal_fingerprint, open_sqlite_ro, save_file_cursor, ClientScanStats};
use crate::db::{self, CallRecord, SessionPatch};
use crate::pricing::PricingTable;
use anyhow::Result;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Default, Serialize, Deserialize)]
struct ZcodeState {
    fingerprint: String,
    last_watermark_ms: i64,
}

pub fn scan(conn: &Connection, pricing: &PricingTable, home: &Path) -> Result<ClientScanStats> {
    let db_path = home.join(".zcode").join("cli").join("db").join("db.sqlite");
    scan_db(conn, pricing, &db_path)
}

pub fn sync_metadata(conn: &Connection, home: &Path) {
    let db_path = home.join(".zcode").join("cli").join("db").join("db.sqlite");
    if !db_path.is_file() {
        return;
    }
    let Ok(ro) = open_sqlite_ro(&db_path) else {
        return;
    };
    let Ok(mut stmt) = ro.prepare(
        "SELECT id, parent_id, COALESCE(title, '') FROM session WHERE parent_id IS NOT NULL AND parent_id != ''",
    ) else {
        return;
    };
    let Ok(rows) = stmt.query_map([], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?))
    }) else {
        return;
    };
    for (sid, pid, title) in rows.flatten() {
        let _ = db::upsert_session(
            conn,
            &SessionPatch {
                client: "zcode".into(),
                session_id: sid,
                title: (!title.trim().is_empty()).then_some(title),
                parent_session_id: Some(pid),
                is_subagent: Some(true),
                ..Default::default()
            },
        );
    }
}

pub fn scan_db(conn: &Connection, pricing: &PricingTable, db_path: &Path) -> Result<ClientScanStats> {
    let mut stats = ClientScanStats::default();
    if !db_path.is_file() {
        return Ok(stats);
    }
    stats.files_total = 1;
    let Some((agg_size, agg_mtime, fp)) = db_wal_fingerprint(db_path) else {
        return Ok(stats);
    };
    let path_str = db_path.to_string_lossy().into_owned();
    let prev_state = if let Some(cur) = db::load_cursor(conn, &path_str) {
        let st = serde_json::from_str::<ZcodeState>(&cur.state_json).unwrap_or_default();
        if st.fingerprint == fp {
            stats.files_skipped = 1;
            return Ok(stats);
        }
        st
    } else {
        ZcodeState::default()
    };

    stats.files_scanned = 1;
    // 5-minute overlap catches slow requests that were still in_progress during the previous scan;
    // INSERT OR IGNORE by zcode:{id} prevents double counting.
    let since_ms = prev_state.last_watermark_ms.saturating_sub(300_000);
    let ro = open_sqlite_ro(db_path)?;

    let mut stmt = ro.prepare(
        "SELECT
           m.id, m.session_id, COALESCE(m.model_id, ''), m.started_at, m.completed_at,
           COALESCE(m.duration_ms, 0), COALESCE(m.time_to_first_token_ms, 0),
           COALESCE(m.input_tokens, 0), COALESCE(m.output_tokens, 0),
           COALESCE(m.reasoning_tokens, 0),
           COALESCE(m.cache_read_input_tokens, 0),
           COALESCE(m.cache_creation_input_tokens, 0),
           s.title, s.directory, s.time_created, s.time_updated, s.parent_id
         FROM model_usage m
         LEFT JOIN session s ON s.id = m.session_id
         WHERE m.status = 'completed'
           AND COALESCE(m.completed_at, m.started_at, 0) >= ?1
         ORDER BY COALESCE(m.completed_at, m.started_at, 0) ASC",
    )?;

    let mut max_watermark = prev_state.last_watermark_ms;
    let rows = stmt.query_map(params![since_ms], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, Option<i64>>(3)?,
            r.get::<_, Option<i64>>(4)?,
            r.get::<_, i64>(5)?,
            r.get::<_, i64>(6)?,
            r.get::<_, i64>(7)?,
            r.get::<_, i64>(8)?,
            r.get::<_, i64>(9)?,
            r.get::<_, i64>(10)?,
            r.get::<_, i64>(11)?,
            r.get::<_, Option<String>>(12)?,
            r.get::<_, Option<String>>(13)?,
            r.get::<_, Option<i64>>(14)?,
            r.get::<_, Option<i64>>(15)?,
            r.get::<_, Option<String>>(16)?,
        ))
    })?;

    for row in rows.flatten() {
        let (
            id,
            session_id,
            model_raw,
            started_at,
            completed_at,
            dur_ms,
            ttft_ms_raw,
            in_raw,
            out_raw,
            reas_raw,
            cr_raw,
            cw_raw,
            title,
            directory,
            s_created,
            s_updated,
            parent_id,
        ) = row;

        let ts_ms = completed_at.or(started_at).unwrap_or(agg_mtime);
        if ts_ms > max_watermark {
            max_watermark = ts_ms;
        }

        let in_total = in_raw.max(0) as u64;
        let out_total = out_raw.max(0) as u64;
        let reasoning = reas_raw.max(0) as u64;
        let cache_read = cr_raw.max(0) as u64;
        let cache_write = cw_raw.max(0) as u64;
        let non_cached = in_total.saturating_sub(cache_read.saturating_add(cache_write));
        if non_cached == 0 && cache_read == 0 && cache_write == 0 && out_total == 0 {
            continue;
        }

        let model = if model_raw.trim().is_empty() {
            "zcode-unknown".to_string()
        } else {
            model_raw.trim().to_string()
        };
        let dur = dur_ms.max(0) as u64;
        let ttft = ttft_ms_raw.max(0) as u64;
        let (e2e_ms, e2e_out) = if dur > 0 && out_total > 0 {
            (dur, out_total)
        } else {
            (0, 0)
        };
        let (has_stream, st_ms, st_out, clean_ttft) = if ttft > 0 && dur > ttft && out_total > 0 {
            (true, dur - ttft, out_total, ttft)
        } else {
            (false, 0, 0, 0)
        };

        let cost = pricing.cost_usd(&model, non_cached, out_total, cache_read, cache_write);
        let rec = CallRecord {
            call_key: format!("zcode:{id}"),
            client: "zcode".into(),
            session_id: session_id.clone(),
            day: db::local_day_from_ms(ts_ms),
            ts_ms,
            model: model.clone(),
            input_tokens: non_cached,
            output_tokens: out_total,
            reasoning_tokens: reasoning,
            cache_read_tokens: cache_read,
            cache_write_tokens: cache_write,
            cost_usd: cost,
            e2e_duration_ms: e2e_ms,
            e2e_output_tokens: e2e_out,
            stream_duration_ms: st_ms,
            stream_output_tokens: st_out,
            ttft_ms: clean_ttft,
            has_stream_timing: has_stream,
        };
        if db::insert_call_ignore(conn, &rec).is_ok() {
            stats.calls_emitted += 1;
        }

        let proj = directory.as_deref().and_then(db::normalize_project);
        let _ = db::upsert_session(
            conn,
            &SessionPatch {
                client: "zcode".into(),
                session_id,
                title: title.filter(|t| !t.trim().is_empty()),
                project_id: proj.as_ref().map(|(pid, _)| pid.clone()),
                project_label: proj.as_ref().map(|(_, pl)| pl.clone()),
                last_model: Some(model),
                started_at_ms: s_created.or(started_at),
                last_used_at_ms: s_updated.or(Some(ts_ms)),
                parent_session_id: parent_id.clone().filter(|s| !s.trim().is_empty()),
                is_subagent: parent_id.as_deref().is_some_and(|s| !s.trim().is_empty()).then_some(true),
                ..Default::default()
            },
        );
    }

    let next_state = serde_json::to_string(&ZcodeState {
        fingerprint: fp,
        last_watermark_ms: max_watermark,
    })
    .unwrap_or_else(|_| "{}".into());
    save_file_cursor(conn, &path_str, agg_size, agg_mtime, 0, String::new(), next_state);
    Ok(stats)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subtracts_cached_and_excludes_missing_ttft_from_pure_speed() {
        let tmp = std::env::temp_dir().join(format!("tl_zcode_{}.sqlite", std::process::id()));
        let _ = std::fs::remove_file(&tmp);
        {
            let src = Connection::open(&tmp).unwrap();
            src.execute_batch(
                "CREATE TABLE session (id TEXT, title TEXT, directory TEXT, time_created INTEGER, time_updated INTEGER, parent_id TEXT);
                 CREATE TABLE model_usage (
                   id TEXT, session_id TEXT, model_id TEXT, started_at INTEGER, completed_at INTEGER,
                   duration_ms INTEGER, time_to_first_token_ms INTEGER,
                   input_tokens INTEGER, output_tokens INTEGER, reasoning_tokens INTEGER,
                   cache_read_input_tokens INTEGER, cache_creation_input_tokens INTEGER, status TEXT
                 );
                 INSERT INTO session VALUES ('s1','ZCode 标题','C:\\ljs\\proj',1000,9000,NULL);
                 INSERT INTO model_usage VALUES ('u1','s1','deepseek-chat',1000,5000,4000,2000,5000,400,100,4500,0,'completed');
                 INSERT INTO model_usage VALUES ('u2','s1','deepseek-chat',2000,8000,6000,0,1000,600,0,800,0,'completed');
                 INSERT INTO model_usage VALUES ('u3','s1','deepseek-chat',3000,0,1000,500,1000,100,0,0,0,'pending');",
            )
            .unwrap();
        }

        let mut conn = db::open_db(Path::new(":memory:")).unwrap();
        let pricing = PricingTable::from_files(&[]);
        scan_db(&conn, &pricing, &tmp).unwrap();
        db::sync_rollups(&mut conn).unwrap();

        let ov = db::query_overview(&conn, "all").unwrap();
        assert_eq!(ov.call_count, 2); // pending row skipped
        assert_eq!(ov.input_tokens, 700); // (5000-4500) + (1000-800)
        assert_eq!(ov.cache_read_tokens, 5300);
        assert_eq!(ov.output_tokens, 1000);
        // Pure speed only from u1: 400 / 2.0s = 200 tok/s (u2 has ttft=0 so NOT mixed in!)
        assert!((ov.speed.pure_tok_s.unwrap() - 200.0).abs() < 0.01);
        assert_eq!(ov.speed.stream_samples, 1);
        // E2E speed from u1+u2: 1000 / 10.0s = 100 tok/s
        assert!((ov.speed.e2e_tok_s.unwrap() - 100.0).abs() < 0.01);

        // Second scan skips untouched DB completely.
        let s2 = scan_db(&conn, &pricing, &tmp).unwrap();
        assert_eq!(s2.files_skipped, 1);
        let _ = std::fs::remove_file(&tmp);
    }
}
