//! What the card says that opens while the pointer rests on a taskbar strip.

use super::TaskbarConfig;
use crate::db::{LimitWindow, ProviderLimits};
use crate::peripherals::{Kind, Link, Peripheral};
use chrono::{DateTime, Datelike, TimeZone};

#[derive(Debug, PartialEq)]
pub struct Group {
    /// Index into the strip's ring icons.
    pub icon: usize,
    pub rows: Vec<Row>,
    /// Only when something is off: no data, a failed query, old numbers.
    pub note: Option<String>,
}

#[derive(Debug, PartialEq)]
pub struct Row {
    pub label: String,
    pub pct: Option<f64>,
    pub text: String,
}

const MINUTE: i64 = 60_000;
const HOUR: i64 = 60 * MINUTE;
const DAY: i64 = 24 * HOUR;
/// Numbers older than this say so.
const STALE: i64 = 10 * MINUTE;

/// `now` is in the time zone to show times in.
pub fn usage<Tz: TimeZone>(
    cfg: &TaskbarConfig,
    limits: &[ProviderLimits],
    now: &DateTime<Tz>,
) -> Vec<Group> {
    [
        (cfg.show_claude, "claude", "Claude"),
        (cfg.show_codex, "codex", "Codex"),
        (cfg.show_antigravity, "antigravity", "Agy"),
    ]
    .into_iter()
    .enumerate()
    .filter(|(_, (show, ..))| *show)
    .map(|(icon, (_, key, name))| match limits.iter().find(|p| p.provider == key) {
        None => Group { icon, rows: Vec::new(), note: Some(format!("{name} 还没读到额度")) },
        Some(p) => Group {
            icon,
            rows: quota_rows(name, &p.windows, now),
            note: p.message.clone().or_else(|| age(p.updated_at_ms, now).map(|a| a + "更新")),
        },
    })
    .collect()
}

pub fn battery<Tz: TimeZone>(
    cfg: &TaskbarConfig,
    items: &[Peripheral],
    now: &DateTime<Tz>,
) -> Vec<Group> {
    [
        (cfg.show_keyboard, Kind::Keyboard, 3, "键盘"),
        (cfg.show_mouse, Kind::Mouse, 4, "鼠标"),
    ]
    .into_iter()
    .filter(|(show, ..)| *show)
    .map(|(_, kind, icon, name)| {
        let row = match items.iter().find(|p| p.kind == kind) {
            None => Row { label: name.to_string(), pct: None, text: "没有检测到".to_string() },
            Some(p) => {
                let state = match (p.charging, p.link) {
                    (true, _) => "正在充电",
                    (_, Link::Wireless) => "已连接",
                    (_, Link::Bluetooth) => "蓝牙已连接",
                    (_, Link::Asleep) => "休眠中",
                    (_, Link::Wired) => "插线使用中",
                    (_, Link::Absent) => "未连接",
                };
                let old = p.updated_at_ms.and_then(|t| age(t, now));
                Row {
                    label: p.name.clone(),
                    pct: p.pct.map(f64::from),
                    text: old.map_or_else(|| state.to_string(), |a| format!("{state} · {a}")),
                }
            }
        };
        Group { icon, rows: vec![row], note: None }
    })
    .collect()
}

/// Rows pool by pool in the order the provider lists them, the week first like on the strip.
fn quota_rows<Tz: TimeZone>(
    name: &str,
    windows: &[LimitWindow],
    now: &DateTime<Tz>,
) -> Vec<Row> {
    let pool = |w: &LimitWindow| w.label.rsplit_once(" · ").map(|(p, _)| p.to_string());
    let first = |w: &LimitWindow| windows.iter().position(|o| pool(o) == pool(w));
    let mut sorted: Vec<&LimitWindow> = windows.iter().collect();
    sorted.sort_by_key(|w| (first(w), super::is_five_hour_label(&w.label)));
    sorted
        .into_iter()
        .map(|w| Row {
            label: short_label(name, &w.label),
            pct: Some(w.remaining_pct),
            text: match w.reset_at_ms {
                Some(at) => reset(at, now),
                None if w.used_pct == 0.0 => "还没用过".to_string(),
                None => String::new(),
            },
        })
        .collect()
}

/// Every row says whose it is: its own pool or model, otherwise the provider.
fn short_label(name: &str, label: &str) -> String {
    let full = if label.contains(" · ") { label.to_string() } else { format!("{name} {label}") };
    full
        .replace("Claude and GPT models", "Claude/GPT")
        .replace("Gemini Models", "Gemini")
        .replace(" · ", " ")
        .replace("窗口", "")
}

/// How long ago, once that is worth knowing.
fn age<Tz: TimeZone>(at_ms: i64, now: &DateTime<Tz>) -> Option<String> {
    match now.timestamp_millis() - at_ms {
        d if d < STALE => None,
        d if d < HOUR => Some(format!("{} 分钟前", d / MINUTE)),
        d if d < DAY => Some(format!("{} 小时前", d / HOUR)),
        d => Some(format!("{} 天前", d / DAY)),
    }
}

/// When a window resets.
fn reset<Tz: TimeZone>(at_ms: i64, now: &DateTime<Tz>) -> String {
    let at = now.timezone().timestamp_millis_opt(at_ms).single();
    let Some(at) = at.filter(|_| at_ms > now.timestamp_millis()) else {
        return "即将重置".to_string();
    };
    let at = at.naive_local();
    let day = match (at.date() - now.naive_local().date()).num_days() {
        0 => String::new(),
        1 => "明天 ".to_string(),
        2..=6 => {
            let names = ["一", "二", "三", "四", "五", "六", "日"];
            format!("周{} ", names[at.weekday().num_days_from_monday() as usize])
        }
        _ => format!("{}月{}日 ", at.month(), at.day()),
    };
    format!("{day}{} 重置", at.format("%H:%M"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::FixedOffset;

    /// Wednesday 2026-12-23 15:00 in China.
    fn now() -> DateTime<FixedOffset> {
        FixedOffset::east_opt(8 * 3600)
            .unwrap()
            .with_ymd_and_hms(2026, 12, 23, 15, 0, 0)
            .unwrap()
    }

    fn after(ms: i64) -> i64 {
        now().timestamp_millis() + ms
    }

    #[test]
    fn reset_names_the_day_only_when_it_is_not_today() {
        let t = |ms| reset(after(ms), &now());
        assert_eq!(t(-1), "即将重置");
        assert_eq!(t(2 * HOUR + 13 * MINUTE), "17:13 重置");
        assert_eq!(t(9 * HOUR - 1), "23:59 重置");
        assert_eq!(t(9 * HOUR), "明天 00:00 重置");
        assert_eq!(t(DAY), "明天 15:00 重置");
        assert_eq!(t(DAY + 9 * HOUR), "周五 00:00 重置");
        assert_eq!(t(4 * DAY), "周日 15:00 重置");
        assert_eq!(t(7 * DAY), "12月30日 15:00 重置", "not next week's same weekday");
    }

    fn window(label: &str, remaining_pct: f64, reset_at_ms: Option<i64>) -> LimitWindow {
        LimitWindow {
            label: label.into(),
            remaining_pct,
            used_pct: 100.0 - remaining_pct,
            reset_at_ms,
        }
    }

    fn provider(key: &str, message: Option<&str>, windows: Vec<LimitWindow>) -> ProviderLimits {
        ProviderLimits {
            provider: key.into(),
            source: "oauth".into(),
            status: "ok".into(),
            message: message.map(Into::into),
            updated_at_ms: after(-3 * MINUTE),
            windows,
        }
    }

    #[test]
    fn quota_card_lists_every_window_of_the_providers_on_the_strip() {
        let limits = [
            provider(
                "antigravity",
                None,
                vec![
                    window("Gemini Models · 7 天", 42.3, Some(after(2 * DAY))),
                    window("Gemini Models · 5 小时", 79.9, Some(after(HOUR))),
                    window("Claude and GPT models · 7 天", 99.8, Some(after(HOUR))),
                    window("Claude and GPT models · 5 小时", 100.0, None),
                ],
            ),
            provider("claude", Some("额度接口限流"), vec![
                window("5 小时窗口", 10.0, Some(after(HOUR))),
                window("7 天窗口", 80.0, Some(after(DAY))),
                window("Fable · 7 天", 88.8, Some(after(DAY))),
            ]),
        ];
        let cfg = TaskbarConfig::default();
        let groups = usage(&cfg, &limits, &now());
        let heads: Vec<_> = groups.iter().map(|g| (g.icon, g.note.as_deref())).collect();
        assert_eq!(heads, [
            (0, Some("额度接口限流")),
            (1, Some("Codex 还没读到额度")),
            (2, None),
        ]);
        let labels = |g: &Group| g.rows.iter().map(|r| r.label.clone()).collect::<Vec<_>>();
        assert_eq!(labels(&groups[0]), ["Claude 7 天", "Claude 5 小时", "Fable 7 天"]);
        assert!(groups[1].rows.is_empty());
        assert_eq!(labels(&groups[2]), ["Gemini 7 天", "Gemini 5 小时", "Claude/GPT 7 天", "Claude/GPT 5 小时"]);
        assert_eq!(groups[2].rows[3].text, "还没用过");

        let mut old = provider("codex", None, vec![window("7 天窗口", 31.0, None)]);
        let note = |p: &ProviderLimits| usage(&cfg, std::slice::from_ref(p), &now())[1].note.clone();
        assert_eq!(note(&old), None, "fresh numbers need no remark");
        old.updated_at_ms = after(-STALE);
        assert_eq!(note(&old).as_deref(), Some("10 分钟前更新"));

        let only_agy = TaskbarConfig { show_claude: false, show_codex: false, ..cfg };
        assert_eq!(usage(&only_agy, &limits, &now()).len(), 1);
    }

    #[test]
    fn battery_card_tells_a_stale_level_from_a_live_one() {
        let dev = |kind, link, pct, charging| Peripheral {
            kind,
            name: "设备".into(),
            link,
            pct,
            charging,
            updated_at_ms: pct.map(|_| after(-2 * HOUR)),
        };
        let cfg = TaskbarConfig { show_keyboard: true, show_mouse: true, ..TaskbarConfig::default() };
        let groups = battery(&cfg, &[dev(Kind::Mouse, Link::Asleep, Some(90), false)], &now());
        let row = |g: &Group| (g.rows[0].label.clone(), g.rows[0].pct, g.rows[0].text.clone());
        assert_eq!(row(&groups[0]), ("键盘".into(), None, "没有检测到".into()));
        assert_eq!(groups[1].icon, 4);
        assert_eq!(row(&groups[1]), ("设备".into(), Some(90.0), "休眠中 · 2 小时前".into()));
        let one = TaskbarConfig { show_keyboard: true, ..TaskbarConfig::default() };
        let text = |link, pct, charging| {
            let mut d = dev(Kind::Keyboard, link, pct, charging);
            d.updated_at_ms = pct.map(|_| after(-MINUTE));
            battery(&one, &[d], &now()).remove(0).rows.remove(0).text
        };
        assert_eq!(text(Link::Wireless, None, false), "已连接");
        assert_eq!(text(Link::Bluetooth, Some(80), false), "蓝牙已连接");
        assert_eq!(text(Link::Wireless, Some(5), true), "正在充电");
        assert_eq!(text(Link::Wired, Some(5), false), "插线使用中");
    }
}
