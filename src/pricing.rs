//! Offline pricing lookup reading existing local tokscale cache files without network fetch on startup.

use anyhow::Result;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct ModelPrice {
    pub input_per_token: f64,
    pub output_per_token: f64,
    pub cache_read_per_token: f64,
    pub cache_write_per_token: f64,
}

impl ModelPrice {
    pub fn calc(self, input: u64, output: u64, cache_read: u64, cache_write: u64) -> f64 {
        (input as f64) * self.input_per_token
            + (output as f64) * self.output_per_token
            + (cache_read as f64) * self.cache_read_per_token
            + (cache_write as f64) * self.cache_write_per_token
    }
}

#[derive(Debug, Default)]
pub struct PricingTable {
    map: HashMap<String, ModelPrice>,
}

fn cache_files() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Ok(appdata) = std::env::var("APPDATA") {
        if !appdata.is_empty() {
            dirs.push(PathBuf::from(appdata).join("tokscale").join("cache"));
        }
    }
    if let Some(home) = crate::parsers::home_dir() {
        dirs.push(home.join(".config").join("tokscale").join("cache"));
        dirs.push(home.join("Library").join("Caches").join("tokscale"));
        dirs.push(home.join(".cache").join("tokscale"));
    }
    let names = [
        "pricing-litellm.json",
        "pricing-models-dev.json",
        "pricing-openrouter.json",
    ];
    let mut out = Vec::new();
    for dir in dirs {
        for name in names {
            let p = dir.join(name);
            if p.exists() {
                out.push(p);
            }
        }
        if !out.is_empty() {
            break;
        }
    }
    out
}

fn files_fingerprint(paths: &[PathBuf]) -> String {
    paths
        .iter()
        .map(|p| {
            let meta = fs::metadata(p).ok();
            let size = meta.as_ref().map(|m| m.len()).unwrap_or(0);
            let mtime = meta
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs())
                .unwrap_or(0);
            format!("{}:{size}:{mtime}", p.file_name().unwrap_or_default().to_string_lossy())
        })
        .collect::<Vec<_>>()
        .join("|")
}

fn normalize_model_key(raw: &str) -> String {
    let s = raw.trim().to_ascii_lowercase();
    let s = s.strip_suffix("[1m]").unwrap_or(&s);
    s.rsplit('/').next().unwrap_or(s).to_string()
}

fn parse_entry(v: &serde_json::Value) -> Option<ModelPrice> {
    let input = v.get("input_cost_per_token")?.as_f64()?;
    let output = v.get("output_cost_per_token").and_then(|x| x.as_f64()).unwrap_or(0.0);
    if !input.is_finite() || !output.is_finite() || (input <= 0.0 && output <= 0.0) {
        return None;
    }
    let cache_read = v
        .get("cache_read_input_token_cost")
        .and_then(|x| x.as_f64())
        .filter(|x| x.is_finite() && *x >= 0.0)
        .unwrap_or(input * 0.1);
    let cache_write = v
        .get("cache_creation_input_token_cost")
        .and_then(|x| x.as_f64())
        .filter(|x| x.is_finite() && *x >= 0.0)
        .unwrap_or(input * 1.25);
    Some(ModelPrice {
        input_per_token: input,
        output_per_token: output,
        cache_read_per_token: cache_read,
        cache_write_per_token: cache_write,
    })
}

fn seed_fallbacks(map: &mut HashMap<String, ModelPrice>) {
    let defaults: &[(&str, f64, f64, f64, f64)] = &[
        // Fallback per-token USD rates for common models if absent from cache.
        ("claude-opus-4", 15e-6, 75e-6, 1.5e-6, 18.75e-6),
        ("claude-sonnet-4", 3e-6, 15e-6, 0.3e-6, 3.75e-6),
        ("claude-haiku-4", 1e-6, 5e-6, 0.1e-6, 1.25e-6),
        ("deepseek-v4", 0.28e-6, 0.42e-6, 0.028e-6, 0.28e-6),
        ("deepseek-chat", 0.27e-6, 1.1e-6, 0.07e-6, 0.27e-6),
        ("deepseek-reasoner", 0.55e-6, 2.19e-6, 0.14e-6, 0.55e-6),
        ("gpt-5", 1.25e-6, 10e-6, 0.125e-6, 1.25e-6),
        ("gemini-2.5-pro", 1.25e-6, 10e-6, 0.3125e-6, 1.25e-6),
        ("gemini-2.5-flash", 0.3e-6, 2.5e-6, 0.075e-6, 0.3e-6),
    ];
    for &(name, inp, out, cr, cw) in defaults {
        map.entry(name.to_string()).or_insert(ModelPrice {
            input_per_token: inp,
            output_per_token: out,
            cache_read_per_token: cr,
            cache_write_per_token: cw,
        });
    }
}

impl PricingTable {
    /// Loads compact prices cached inside token-lite.sqlite, only re-parsing the
    /// multi-MB tokscale cache JSON when its file fingerprint changed.
    pub fn load(conn: &Connection) -> Result<Self> {
        let paths = cache_files();
        let fp = files_fingerprint(&paths);
        let saved_fp: Option<String> = conn
            .query_row("SELECT value FROM meta WHERE key = 'pricing_fp'", [], |r| r.get(0))
            .ok();
        if saved_fp.as_deref() == Some(fp.as_str()) && !fp.is_empty() {
            if let Ok(json) = conn.query_row("SELECT value FROM meta WHERE key = 'pricing_map'", [], |r| r.get::<_, String>(0)) {
                if let Ok(map) = serde_json::from_str::<HashMap<String, ModelPrice>>(&json) {
                    if !map.is_empty() {
                        return Ok(Self { map });
                    }
                }
            }
        }
        let table = Self::from_files(&paths);
        if let Ok(serialized) = serde_json::to_string(&table.map) {
            let _ = conn.execute(
                "INSERT INTO meta (key, value) VALUES ('pricing_fp', ?1) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![fp],
            );
            let _ = conn.execute(
                "INSERT INTO meta (key, value) VALUES ('pricing_map', ?1) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![serialized],
            );
        }
        Ok(table)
    }

    pub fn from_files(paths: &[PathBuf]) -> Self {
        let mut map = HashMap::new();
        for path in paths {
            Self::ingest_file(&mut map, path);
        }
        seed_fallbacks(&mut map);
        Self { map }
    }

    fn ingest_file(map: &mut HashMap<String, ModelPrice>, path: &Path) {
        let Ok(raw) = fs::read_to_string(path) else {
            return;
        };
        let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) else {
            return;
        };
        let Some(data) = val.get("data").and_then(|d| d.as_object()) else {
            return;
        };
        for (k, v) in data {
            let Some(price) = parse_entry(v) else {
                continue;
            };
            let exact = k.trim().to_ascii_lowercase();
            map.entry(exact).or_insert(price);
            let norm = normalize_model_key(k);
            map.entry(norm).or_insert(price);
        }
    }

    pub fn lookup(&self, model: &str) -> Option<ModelPrice> {
        let exact = model.trim().to_ascii_lowercase();
        if exact.is_empty() || exact == "<synthetic>" {
            return None;
        }
        if let Some(p) = self.map.get(&exact) {
            return Some(*p);
        }
        let norm = normalize_model_key(&exact);
        if let Some(p) = self.map.get(&norm) {
            return Some(*p);
        }
        // Strip trailing date stamp like -20250929 or -1214.
        let mut candidate = norm.as_str();
        while let Some((head, tail)) = candidate.rsplit_once('-') {
            if tail.chars().all(|c| c.is_ascii_digit()) && (tail.len() == 4 || tail.len() == 8) {
                candidate = head;
                if let Some(p) = self.map.get(candidate) {
                    return Some(*p);
                }
            } else {
                break;
            }
        }
        // Longest prefix match against known model keys.
        let mut best: Option<(usize, ModelPrice)> = None;
        for (k, p) in &self.map {
            if k.len() >= 8 && (norm.starts_with(k.as_str()) || k.starts_with(norm.as_str())) {
                let len = k.len().min(norm.len());
                if best.is_none_or(|(bl, _)| len > bl) {
                    best = Some((len, *p));
                }
            }
        }
        best.map(|(_, p)| p)
    }

    pub fn cost_usd(
        &self,
        model: &str,
        input: u64,
        output: u64,
        cache_read: u64,
        cache_write: u64,
    ) -> f64 {
        self.lookup(model)
            .map(|p| p.calc(input, output, cache_read, cache_write))
            .unwrap_or(0.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_exact_and_date_stripped_models() {
        let mut map = HashMap::new();
        map.insert(
            "deepseek-v4.1-flash".to_string(),
            ModelPrice {
                input_per_token: 1e-6,
                output_per_token: 2e-6,
                cache_read_per_token: 0.1e-6,
                cache_write_per_token: 1e-6,
            },
        );
        let t = PricingTable { map };
        let cost = t.cost_usd("tencent/deepseek-v4.1-flash-1214", 1000, 500, 2000, 0);
        assert!((cost - 0.0022).abs() < 1e-9);
    }
}
