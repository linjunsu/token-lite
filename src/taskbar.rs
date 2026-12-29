//! Native Windows 11 taskbar monitor widgets embedded directly inside a taskbar: a usage strip and a
//! battery strip, each placed and hidden on its own. Both can be dragged from the main taskbar
//! (`Shell_TrayWnd`) onto another display's (`Shell_SecondaryTrayWnd`).
//! Supports customizable items, ring vs 2-row compact telemetry layout, anchor/offset/drag positioning,
//! and preset/custom colors. Zero extra WebView2 process, 0% idle CPU.

#[cfg(any(windows, test))]
mod details;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TaskbarConfig {
    pub enabled: bool,
    pub style: String, // "rings" | "compact"
    pub show_claude: bool,
    pub show_codex: bool,
    pub show_antigravity: bool,
    pub show_today_cost: bool,
    pub show_today_tokens: bool,
    pub show_speed: bool,
    pub show_keyboard: bool,
    pub show_mouse: bool,
    pub anchor: String, // "right" | "left" | "custom"
    pub offset_x: i32,  // logical px horizontal fine adjustment
    pub custom_x: Option<i32>,
    /// Display whose taskbar the strip was dropped on; None = the main one.
    pub screen: Option<String>,
    /// Same two for the battery strip, which is on as long as it has a device to show.
    pub battery_x: Option<i32>,
    pub battery_screen: Option<String>,
    pub theme: String, // "brand" | "neon" | "mono" | "warm" | "custom"
    pub text_color: String,
    pub accent_color: String,
    pub font_scale: String,   // "sm" | "md" | "lg"
    pub quota_window: String, // "weekly" | "five_hour" | "min"
}

impl Default for TaskbarConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            style: "rings".to_string(),
            show_claude: true,
            show_codex: true,
            show_antigravity: true,
            show_today_cost: false,
            show_today_tokens: false,
            show_speed: false,
            show_keyboard: false,
            show_mouse: false,
            anchor: "right".to_string(),
            offset_x: 0,
            custom_x: None,
            screen: None,
            battery_x: None,
            battery_screen: None,
            theme: "brand".to_string(),
            text_color: "#EEF2F8".to_string(),
            accent_color: "#7EA5FF".to_string(),
            font_scale: "md".to_string(),
            quota_window: "weekly".to_string(),
        }
    }
}

impl TaskbarConfig {
    pub fn sanitized(mut self) -> Self {
        if self.style != "rings" && self.style != "compact" {
            self.style = "rings".to_string();
        }
        if self.anchor != "right" && self.anchor != "left" && self.anchor != "custom" {
            self.anchor = "right".to_string();
        }
        if !matches!(
            self.theme.as_str(),
            "brand" | "neon" | "mono" | "warm" | "custom"
        ) {
            self.theme = "brand".to_string();
        }
        if !matches!(self.font_scale.as_str(), "sm" | "md" | "lg") {
            self.font_scale = "md".to_string();
        }
        if !matches!(self.quota_window.as_str(), "weekly" | "five_hour" | "min") {
            self.quota_window = "weekly".to_string();
        }
        self.offset_x = self.offset_x.clamp(-800, 800);
        if !is_hex_color(&self.text_color) {
            self.text_color = "#EEF2F8".to_string();
        }
        if !is_hex_color(&self.accent_color) {
            self.accent_color = "#7EA5FF".to_string();
        }
        // Keep at least one item selected so the strip is never blank.
        if !self.show_claude
            && !self.show_codex
            && !self.show_antigravity
            && !self.show_today_cost
            && !self.show_today_tokens
            && !self.show_speed
        {
            self.show_antigravity = true;
        }
        self
    }

    pub fn load(conn: &rusqlite::Connection) -> Self {
        crate::db::get_meta(conn, "taskbar_config")
            .and_then(|s| serde_json::from_str::<Self>(&s).ok())
            .unwrap_or_default()
            .sanitized()
    }

    pub fn save(&self, conn: &rusqlite::Connection) -> anyhow::Result<()> {
        let txt = serde_json::to_string(self)?;
        crate::db::set_meta(conn, "taskbar_config", &txt)
    }

    pub fn apply_patch(&mut self, patch: &serde_json::Value) {
        let Some(obj) = patch.as_object() else {
            return;
        };
        if let Some(v) = obj.get("enabled").and_then(|x| x.as_bool()) {
            self.enabled = v;
        }
        if let Some(v) = obj.get("style").and_then(|x| x.as_str()) {
            self.style = v.to_string();
        }
        if let Some(v) = obj.get("show_claude").and_then(|x| x.as_bool()) {
            self.show_claude = v;
        }
        if let Some(v) = obj.get("show_codex").and_then(|x| x.as_bool()) {
            self.show_codex = v;
        }
        if let Some(v) = obj.get("show_antigravity").and_then(|x| x.as_bool()) {
            self.show_antigravity = v;
        }
        if let Some(v) = obj.get("show_today_cost").and_then(|x| x.as_bool()) {
            self.show_today_cost = v;
        }
        if let Some(v) = obj.get("show_today_tokens").and_then(|x| x.as_bool()) {
            self.show_today_tokens = v;
        }
        if let Some(v) = obj.get("show_speed").and_then(|x| x.as_bool()) {
            self.show_speed = v;
        }
        if let Some(v) = obj.get("show_keyboard").and_then(|x| x.as_bool()) {
            self.show_keyboard = v;
        }
        if let Some(v) = obj.get("show_mouse").and_then(|x| x.as_bool()) {
            self.show_mouse = v;
        }
        if let Some(v) = obj.get("anchor").and_then(|x| x.as_str()) {
            self.anchor = v.to_string();
        }
        if let Some(v) = obj.get("offset_x").and_then(|x| x.as_i64()) {
            self.offset_x = v as i32;
        }
        if let Some(v) = obj.get("custom_x") {
            if v.is_null() {
                self.custom_x = None;
            } else if let Some(n) = v.as_i64() {
                self.custom_x = Some(n as i32);
            }
        }
        if let Some(v) = obj.get("battery_x") {
            if v.is_null() {
                self.battery_x = None;
            } else if let Some(n) = v.as_i64() {
                self.battery_x = Some(n as i32);
            }
        }
        if let Some(v) = obj.get("theme").and_then(|x| x.as_str()) {
            self.theme = v.to_string();
        }
        if let Some(v) = obj.get("text_color").and_then(|x| x.as_str()) {
            self.text_color = v.to_string();
        }
        if let Some(v) = obj.get("accent_color").and_then(|x| x.as_str()) {
            self.accent_color = v.to_string();
        }
        if let Some(v) = obj.get("font_scale").and_then(|x| x.as_str()) {
            self.font_scale = v.to_string();
        }
        if let Some(v) = obj.get("quota_window").and_then(|x| x.as_str()) {
            self.quota_window = v.to_string();
        }
        *self = self.clone().sanitized();
    }
}

/// A taskbar and the display it is on.
#[cfg(any(windows, test))]
#[derive(Debug, Clone, PartialEq)]
struct Tray {
    hwnd: isize,
    screen: String,
}

/// The taskbar the strip belongs on (`trays` lists the main one first), and whether that is only a
/// stand-in because the display it was dropped on is unplugged.
#[cfg(any(windows, test))]
fn home_tray<'a>(trays: &'a [Tray], saved: Option<&str>) -> Option<(&'a Tray, bool)> {
    let home = trays.iter().find(|t| Some(t.screen.as_str()) == saved);
    home.map(|t| (t, false))
        .or_else(|| trays.first().map(|t| (t, saved.is_some())))
}

/// (x, min_x, max_x) in physical px of a strip `w` wide on a taskbar whose tray / clock begins at
/// `free_right`. A stand-in taskbar gets the default spot: the saved one was meant for another display.
#[cfg(any(windows, test))]
fn strip_x(cfg: &TaskbarConfig, free_right: i32, scale: f64, w: i32, stand_in: bool) -> (i32, i32, i32) {
    let pad = (10.0 * scale).round() as i32;
    let min_x = pad;
    let max_x = (free_right - w - pad).max(min_x);
    let offset_px = (cfg.offset_x as f64 * scale).round() as i32;
    let x = match cfg.anchor.as_str() {
        _ if stand_in => max_x,
        // Place cleanly on the left taskbar area (default near x=160 logical if room)
        "left" => (160.0 * scale).round() as i32 + offset_px,
        "custom" => cfg.custom_x.unwrap_or(max_x) + offset_px,
        _ => max_x + offset_px,
    };
    (x.clamp(min_x, max_x), min_x, max_x)
}

/// Same for the battery strip: where it was dropped, otherwise beside the tray / clock, or next to
/// the usage strip (`other`: x and width) when that one is already there.
#[cfg(any(windows, test))]
fn battery_x(
    saved: Option<i32>,
    free_right: i32,
    scale: f64,
    w: i32,
    other: Option<(i32, i32)>,
) -> (i32, i32, i32) {
    let pad = (10.0 * scale).round() as i32;
    let min_x = pad;
    let max_x = (free_right - w - pad).max(min_x);
    let x = saved.unwrap_or_else(|| match other {
        Some((x, other_w)) if x < max_x + w && max_x < x + other_w => x - w - pad,
        _ => max_x,
    });
    (x.clamp(min_x, max_x), min_x, max_x)
}

fn is_hex_color(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 7 && b[0] == b'#' && b[1..].iter().all(|c| c.is_ascii_hexdigit())
}

fn min_finite<I: Iterator<Item = f64>>(it: I) -> Option<f64> {
    it.filter(|v| v.is_finite())
        .fold(None, |acc: Option<f64>, v| Some(acc.map_or(v, |m| m.min(v))))
        .map(|v| v.clamp(0.0, 100.0))
}

fn is_weekly_label(label: &str) -> bool {
    let low = label.to_ascii_lowercase();
    label.contains("7 天") || low.contains("weekly") || low.contains("7d")
}

fn is_five_hour_label(label: &str) -> bool {
    let low = label.to_ascii_lowercase();
    label.contains("5 小时") || low.contains("5h") || low.contains("session")
}

fn scoped_windows(p: &crate::db::ProviderLimits) -> Vec<&crate::db::LimitWindow> {
    if p.provider == "antigravity" {
        let gemini: Vec<_> = p
            .windows
            .iter()
            .filter(|w| w.label.to_ascii_lowercase().contains("gemini"))
            .collect();
        if !gemini.is_empty() {
            return gemini;
        }
    }
    if p.provider == "claude" {
        // A single model's own limit ("Fable · 7 天") says nothing about the rest of the plan.
        let shared: Vec<_> = p.windows.iter().filter(|w| !w.label.contains(" · ")).collect();
        if !shared.is_empty() {
            return shared;
        }
    }
    p.windows.iter().collect()
}

/// Select the displayed quota percentage for a provider according to user mode:
/// - For `antigravity`, scopes strictly to the `Gemini` pool when present so lower
///   `Claude and GPT models` buckets do not override the Agy ring/menu bar percentage.
/// - `"weekly"` (default): lowest 7-day weekly window, falling back to lowest scoped window.
/// - `"five_hour"`: lowest 5-hour window, falling back to lowest scoped window.
/// - `"min"`: lowest across all scoped active windows.
pub fn pick_provider_quota(p: &crate::db::ProviderLimits, mode: &str) -> Option<f64> {
    if p.status != "ok" || p.windows.is_empty() {
        return None;
    }
    let wins = scoped_windows(p);
    let preferred = match mode {
        "five_hour" => min_finite(
            wins.iter()
                .filter(|w| is_five_hour_label(&w.label))
                .map(|w| w.remaining_pct),
        ),
        "min" => None,
        _ => min_finite(
            wins.iter()
                .filter(|w| is_weekly_label(&w.label))
                .map(|w| w.remaining_pct),
        ),
    };
    preferred.or_else(|| min_finite(wins.iter().map(|w| w.remaining_pct)))
}

fn fmt_menubar_tokens(n: u64) -> String {
    if n >= 1_000_000_000 {
        format!("{:.1}B", n as f64 / 1e9)
    } else if n >= 1_000_000 {
        format!("{:.1}M", n as f64 / 1e6)
    } else if n >= 1_000 {
        format!("{:.0}K", n as f64 / 1e3)
    } else {
        n.to_string()
    }
}

/// Formats a compact, glanceable native macOS top Menu Bar status string honoring `TaskbarConfig`.
/// Returns an empty string when `cfg.enabled` is false (icon-only menu bar item).
pub fn format_menubar_title(
    cfg: &TaskbarConfig,
    tray: &crate::db::TraySummary,
    usd_to_cny: f64,
) -> String {
    if !cfg.enabled {
        return String::new();
    }
    let find_pct = |prov: &str| -> Option<f64> {
        tray.limits
            .iter()
            .find(|p| p.provider == prov)
            .and_then(|p| pick_provider_quota(p, &cfg.quota_window))
    };
    let mut parts = Vec::new();
    if cfg.show_claude {
        let v = find_pct("claude")
            .map(|p| format!("{:.0}%", p.round()))
            .unwrap_or_else(|| "—".to_string());
        parts.push(format!("Claude {v}"));
    }
    if cfg.show_codex {
        let v = find_pct("codex")
            .map(|p| format!("{:.0}%", p.round()))
            .unwrap_or_else(|| "—".to_string());
        parts.push(format!("Codex {v}"));
    }
    if cfg.show_antigravity {
        let v = find_pct("antigravity")
            .map(|p| format!("{:.0}%", p.round()))
            .unwrap_or_else(|| "—".to_string());
        parts.push(format!("Agy {v}"));
    }
    if cfg.show_today_cost {
        let cny = tray.today_cost_usd * usd_to_cny;
        if cny >= 100.0 {
            parts.push(format!("¥{cny:.0}"));
        } else {
            parts.push(format!("¥{cny:.1}"));
        }
    }
    if cfg.show_today_tokens {
        parts.push(fmt_menubar_tokens(tray.today_tokens));
    }
    if cfg.show_speed {
        let v = tray
            .today_pure_tok_s
            .map(|s| format!("{:.0}t/s", s.round()))
            .unwrap_or_else(|| "—".to_string());
        parts.push(v);
    }
    if parts.is_empty() {
        String::new()
    } else {
        format!(" {}", parts.join(" · "))
    }
}

#[cfg(windows)]
mod imp {
    mod card;
    mod text;

    use super::{battery_x, details, home_tray, strip_x, TaskbarConfig, Tray};
    use crate::db::{self, TraySummary};
    use crate::peripherals::{pct_of, Kind};
    use std::cell::RefCell;
    use std::rc::Rc;
    use crate::win_dock;
    use image::imageops::FilterType;
    use std::ffi::c_void;
    use std::path::{Path, PathBuf};
    use std::ptr::{null, null_mut};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    const BRAND_CLAUDE_PNG: &[u8] = include_bytes!("../assets/brand_claude.png");
    const BRAND_CODEX_PNG: &[u8] = include_bytes!("../assets/brand_codex.png");
    const BRAND_AG_PNG: &[u8] = include_bytes!("../assets/brand_antigravity.png");
    const KEYBOARD_PNG: &[u8] = include_bytes!("../assets/device_keyboard.png");
    const MOUSE_PNG: &[u8] = include_bytes!("../assets/device_mouse.png");
    /// Indexed by `DisplayItem::Quota::brand_idx`.
    const RING_ICONS: [&[u8]; 5] =
        [BRAND_CLAUDE_PNG, BRAND_CODEX_PNG, BRAND_AG_PNG, KEYBOARD_PNG, MOUSE_PNG];

    type Rgb = (u8, u8, u8);

    /// Their colour on a dark and on a light taskbar.
    const RING_RGB: [(Rgb, Rgb); 5] = [
        ((224, 139, 102), (201, 104, 68)),
        ((226, 232, 240), (24, 30, 41)),
        ((92, 155, 255), (37, 99, 235)),
        ((95, 190, 150), (32, 132, 104)),
        ((95, 190, 150), (32, 132, 104)),
    ];

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct Rect {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct Point {
        x: i32,
        y: i32,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct Size {
        cx: i32,
        cy: i32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct BlendFunction {
        blend_op: u8,
        blend_flags: u8,
        source_constant_alpha: u8,
        alpha_format: u8,
    }

    #[repr(C)]
    struct BitmapInfoHeader {
        bi_size: u32,
        bi_width: i32,
        bi_height: i32,
        bi_planes: u16,
        bi_bit_count: u16,
        bi_compression: u32,
        bi_size_image: u32,
        bi_x_pels_per_meter: i32,
        bi_y_pels_per_meter: i32,
        bi_clr_used: u32,
        bi_clr_important: u32,
    }

    #[repr(C)]
    struct BitmapInfo {
        header: BitmapInfoHeader,
        colors: [u32; 1],
    }

    #[repr(C)]
    struct WndClassExW {
        cb_size: u32,
        style: u32,
        lpfn_wnd_proc: unsafe extern "system" fn(isize, u32, usize, isize) -> isize,
        cb_cls_extra: i32,
        cb_wnd_extra: i32,
        h_instance: isize,
        h_icon: isize,
        h_cursor: isize,
        hbr_background: isize,
        lpsz_menu_name: *const u16,
        lpsz_class_name: *const u16,
        h_icon_sm: isize,
    }

    #[repr(C)]
    struct TrackMouseEvent {
        cb_size: u32,
        dw_flags: u32,
        hwnd_track: isize,
        dw_hover_time: u32,
    }

    #[repr(C)]
    struct GdiplusStartupInput {
        gdiplus_version: u32,
        debug_event_callback: *const c_void,
        suppress_background_thread: i32,
        suppress_external_codecs: i32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct RectF {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
    }

    #[link(name = "user32")]
    extern "system" {
        fn FindWindowW(class_name: *const u16, window_name: *const u16) -> isize;
        fn FindWindowExW(
            parent: isize,
            child_after: isize,
            class_name: *const u16,
            window_name: *const u16,
        ) -> isize;
        fn RegisterClassExW(wc: *const WndClassExW) -> u16;
        fn CreateWindowExW(
            ex_style: u32,
            class_name: *const u16,
            window_name: *const u16,
            style: u32,
            x: i32,
            y: i32,
            w: i32,
            h: i32,
            parent: isize,
            menu: isize,
            instance: isize,
            param: *mut c_void,
        ) -> isize;
        fn DefWindowProcW(hwnd: isize, msg: u32, wparam: usize, lparam: isize) -> isize;
        fn ShowWindow(hwnd: isize, cmd: i32) -> i32;
        fn SetWindowPos(
            hwnd: isize,
            insert_after: isize,
            x: i32,
            y: i32,
            cx: i32,
            cy: i32,
            flags: u32,
        ) -> i32;
        fn GetWindowRect(hwnd: isize, rect: *mut Rect) -> i32;
        fn GetParent(hwnd: isize) -> isize;
        fn SetParent(child: isize, new_parent: isize) -> isize;
        fn GetWindowLongPtrW(hwnd: isize, idx: i32) -> isize;
        fn SetWindowLongPtrW(hwnd: isize, idx: i32, val: isize) -> isize;
        fn LoadCursorW(instance: isize, cursor_name: *const u16) -> isize;
        fn GetDC(hwnd: isize) -> isize;
        fn ReleaseDC(hwnd: isize, hdc: isize) -> i32;
        fn UpdateLayeredWindow(
            hwnd: isize,
            hdc_dst: isize,
            ppt_dst: *const Point,
            psize: *const Size,
            hdc_src: isize,
            ppt_src: *const Point,
            cr_key: u32,
            pblend: *const BlendFunction,
            dw_flags: u32,
        ) -> i32;
        fn GetDpiForWindow(hwnd: isize) -> u32;
        fn IsWindow(hwnd: isize) -> i32;
        fn SetTimer(hwnd: isize, id: usize, ms: u32, f: *const c_void) -> usize;
        fn KillTimer(hwnd: isize, id: usize) -> i32;
        fn SetCapture(hwnd: isize) -> isize;
        fn ReleaseCapture() -> i32;
        fn GetCursorPos(pt: *mut Point) -> i32;
        fn TrackMouseEvent(tme: *mut TrackMouseEvent) -> i32;
        fn CreatePopupMenu() -> isize;
        fn AppendMenuW(menu: isize, flags: u32, id_new_item: usize, new_item: *const u16) -> i32;
        fn TrackPopupMenu(
            menu: isize,
            flags: u32,
            x: i32,
            y: i32,
            reserved: i32,
            hwnd: isize,
            rect: *const Rect,
        ) -> i32;
        fn DestroyMenu(menu: isize) -> i32;
        fn SetForegroundWindow(hwnd: isize) -> i32;
        fn PostMessageW(hwnd: isize, msg: u32, wparam: usize, lparam: isize) -> i32;
        fn DestroyWindow(hwnd: isize) -> i32;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GetModuleHandleW(name: *const u16) -> isize;
    }

    #[link(name = "gdi32")]
    extern "system" {
        fn CreateCompatibleDC(hdc: isize) -> isize;
        fn DeleteDC(hdc: isize) -> i32;
        fn CreateDIBSection(
            hdc: isize,
            pbmi: *const BitmapInfo,
            usage: u32,
            ppv_bits: *mut *mut c_void,
            h_section: isize,
            offset: u32,
        ) -> isize;
        fn SelectObject(hdc: isize, obj: isize) -> isize;
        fn DeleteObject(obj: isize) -> i32;
    }

    #[link(name = "advapi32")]
    extern "system" {
        fn RegGetValueW(
            hkey: isize,
            sub_key: *const u16,
            value: *const u16,
            flags: u32,
            pdw_type: *mut u32,
            pv_data: *mut c_void,
            pcb_data: *mut u32,
        ) -> i32;
    }

    #[link(name = "gdiplus")]
    extern "system" {
        fn GdiplusStartup(
            token: *mut usize,
            input: *const GdiplusStartupInput,
            output: *mut c_void,
        ) -> i32;
        fn GdiplusShutdown(token: usize);
        fn GdipCreateBitmapFromScan0(
            width: i32,
            height: i32,
            stride: i32,
            format: i32,
            scan0: *mut u8,
            bitmap: *mut *mut c_void,
        ) -> i32;
        fn GdipGetImageGraphicsContext(image: *mut c_void, graphics: *mut *mut c_void) -> i32;
        fn GdipDeleteGraphics(graphics: *mut c_void) -> i32;
        fn GdipDisposeImage(image: *mut c_void) -> i32;
        fn GdipSetSmoothingMode(graphics: *mut c_void, mode: i32) -> i32;
        fn GdipSetPixelOffsetMode(graphics: *mut c_void, mode: i32) -> i32;
        fn GdipCreateSolidFill(color: u32, brush: *mut *mut c_void) -> i32;
        fn GdipDeleteBrush(brush: *mut c_void) -> i32;
        fn GdipCreatePen1(color: u32, width: f32, unit: i32, pen: *mut *mut c_void) -> i32;
        fn GdipSetPenLineCap197819(
            pen: *mut c_void,
            start_cap: i32,
            end_cap: i32,
            dash_cap: i32,
        ) -> i32;
        fn GdipDeletePen(pen: *mut c_void) -> i32;
        fn GdipDrawEllipse(
            graphics: *mut c_void,
            pen: *mut c_void,
            x: f32,
            y: f32,
            w: f32,
            h: f32,
        ) -> i32;
        fn GdipDrawArc(
            graphics: *mut c_void,
            pen: *mut c_void,
            x: f32,
            y: f32,
            w: f32,
            h: f32,
            start_angle: f32,
            sweep_angle: f32,
        ) -> i32;
        fn GdipCreatePath(fill_mode: i32, path: *mut *mut c_void) -> i32;
        fn GdipDeletePath(path: *mut c_void) -> i32;
        fn GdipAddPathArc(
            path: *mut c_void,
            x: f32,
            y: f32,
            w: f32,
            h: f32,
            start_angle: f32,
            sweep_angle: f32,
        ) -> i32;
        fn GdipClosePathFigure(path: *mut c_void) -> i32;
        fn GdipFillPath(graphics: *mut c_void, brush: *mut c_void, path: *mut c_void) -> i32;
    }

    const WS_POPUP: u32 = 0x8000_0000;
    const WS_CHILD: u32 = 0x4000_0000;
    const WS_CLIPSIBLINGS: u32 = 0x0400_0000;
    const WS_EX_LAYERED: u32 = 0x0008_0000;
    const WS_EX_NOPARENTNOTIFY: u32 = 0x0000_0004;
    const CS_HREDRAW: u32 = 0x0002;
    const CS_VREDRAW: u32 = 0x0001;
    const GWL_STYLE: i32 = -16;
    const GWLP_USERDATA: i32 = -21;
    const IDC_ARROW: usize = 32512;
    const HWND_TOP: isize = 0;
    const SW_HIDE: i32 = 0;
    const SWP_NOACTIVATE: u32 = 0x0010;
    const SWP_SHOWWINDOW: u32 = 0x0040;
    const ULW_ALPHA: u32 = 0x0000_0002;
    const AC_SRC_OVER: u8 = 0;
    const AC_SRC_ALPHA: u8 = 1;
    const BI_RGB: u32 = 0;
    const DIB_RGB_COLORS: u32 = 0;
    const PIXEL_FORMAT_32BPP_PARGB: i32 = 0x000E_200B;
    const UNIT_PIXEL: i32 = 2;
    const LINE_CAP_ROUND: i32 = 2;
    const TME_LEAVE: u32 = 0x0000_0002;

    const WM_LBUTTONDOWN: u32 = 0x0201;
    const WM_LBUTTONUP: u32 = 0x0202;
    const WM_MOUSEMOVE: u32 = 0x0200;
    const WM_MOUSELEAVE: u32 = 0x02A3;
    const WM_RBUTTONUP: u32 = 0x0205;
    const WM_CAPTURECHANGED: u32 = 0x0215;
    const WM_NULL: u32 = 0x0000;
    const WM_TIMER: u32 = 0x0113;
    const WM_MOUSEACTIVATE: u32 = 0x0021;
    const MA_NOACTIVATE: isize = 3;
    /// Own message: the card has faded out (wparam = number of that fade).
    const WM_CARD_GONE: u32 = 0x8001;
    const HOVER_TIMER: usize = 1;
    const HOVER_MS: u32 = 350;

    const MF_STRING: u32 = 0x0000_0000;
    const MF_SEPARATOR: u32 = 0x0000_0800;
    const TPM_RIGHTBUTTON: u32 = 0x0002;
    const TPM_RETURNCMD: u32 = 0x0100;
    const TPM_NONOTIFY: u32 = 0x0080;

    const CMD_SHOW: i32 = 101;
    const CMD_REFRESH: i32 = 102;
    const CMD_TOGGLE_STYLE: i32 = 103;
    const CMD_TOGGLE_DOCK: i32 = 104;
    const CMD_RESET_POS: i32 = 105;
    const CMD_HIDE_STRIP: i32 = 106;

    const HKEY_CURRENT_USER: isize = 0x8000_0001u32 as isize;
    const RRF_RT_REG_DWORD: u32 = 0x0000_0010;

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn argb(a: u8, r: u8, g: u8, b: u8) -> u32 {
        ((a as u32) << 24) | ((r as u32) << 16) | ((g as u32) << 8) | (b as u32)
    }

    fn parse_hex_rgb(hex: &str, fallback: (u8, u8, u8)) -> (u8, u8, u8) {
        let s = hex.trim_start_matches('#');
        if s.len() != 6 {
            return fallback;
        }
        let r = u8::from_str_radix(&s[0..2], 16).unwrap_or(fallback.0);
        let g = u8::from_str_radix(&s[2..4], 16).unwrap_or(fallback.1);
        let b = u8::from_str_radix(&s[4..6], 16).unwrap_or(fallback.2);
        (r, g, b)
    }

    fn is_light_taskbar() -> bool {
        let sub = wide(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
        let val = wide("SystemUsesLightTheme");
        let mut data: u32 = 0;
        let mut size: u32 = 4;
        let rc = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                sub.as_ptr(),
                val.as_ptr(),
                RRF_RT_REG_DWORD,
                null_mut(),
                (&mut data as *mut u32).cast(),
                &mut size,
            )
        };
        rc == 0 && data != 0
    }

    fn fmt_cny(usd: f64, rate: f64) -> String {
        let cny = usd * rate;
        if cny >= 100.0 {
            format!("¥{:.0}", cny)
        } else {
            format!("¥{:.1}", cny)
        }
    }

    fn fmt_tok(n: u64) -> String {
        if n >= 1_000_000_000 {
            format!("{:.1}B", n as f64 / 1e9)
        } else if n >= 1_000_000 {
            format!("{:.1}M", n as f64 / 1e6)
        } else if n >= 1_000 {
            format!("{:.0}K", n as f64 / 1e3)
        } else {
            n.to_string()
        }
    }

    struct BrandMask {
        size: u32,
        alpha: Vec<u8>,
    }

    impl BrandMask {
        fn decode(png: &[u8], target: u32) -> Self {
            let img = image::load_from_memory(png)
                .map(|i| i.resize_exact(target, target, FilterType::Lanczos3).to_rgba8())
                .unwrap_or_else(|_| image::RgbaImage::new(target, target));
            let alpha = img.pixels().map(|p| p[3]).collect();
            Self {
                size: target,
                alpha,
            }
        }
    }

    fn blend_mask_pargb(
        dib: &mut [u8],
        dib_size: (i32, i32),
        mask: &BrandMask,
        dst: (i32, i32),
        rgb: (u8, u8, u8),
    ) {
        let (dib_w, dib_h) = dib_size;
        let (dst_x, dst_y) = dst;
        let (r, g, b) = rgb;
        let sz = mask.size as i32;
        for my in 0..sz {
            let y = dst_y + my;
            if y < 0 || y >= dib_h {
                continue;
            }
            for mx in 0..sz {
                let x = dst_x + mx;
                if x < 0 || x >= dib_w {
                    continue;
                }
                let sa = mask.alpha[(my * sz + mx) as usize] as u32;
                if sa == 0 {
                    continue;
                }
                let idx = ((y * dib_w + x) * 4) as usize;
                let inv = 255 - sa;
                let sb = (b as u32 * sa + 127) / 255;
                let sg = (g as u32 * sa + 127) / 255;
                let sr = (r as u32 * sa + 127) / 255;
                dib[idx] = (sb + (dib[idx] as u32 * inv + 127) / 255).min(255) as u8;
                dib[idx + 1] = (sg + (dib[idx + 1] as u32 * inv + 127) / 255).min(255) as u8;
                dib[idx + 2] = (sr + (dib[idx + 2] as u32 * inv + 127) / 255).min(255) as u8;
                dib[idx + 3] = (sa + (dib[idx + 3] as u32 * inv + 127) / 255).min(255) as u8;
            }
        }
    }

    /// Ring plus reading, before font scaling; "100%" has a digit more than the rest.
    fn ring_width(pct: Option<f64>) -> f64 {
        if pct.is_some_and(|p| p.round() >= 100.0) {
            63.0
        } else {
            56.0
        }
    }

    #[derive(Clone, Copy, Default, PartialEq)]
    pub struct TaskbarMetrics {
        pub claude: Option<f64>,
        pub codex: Option<f64>,
        pub antigravity: Option<f64>,
        pub today_cost_usd: f64,
        pub today_tokens: u64,
        pub today_pure_tok_s: Option<f64>,
        pub keyboard: Option<f64>,
        pub mouse: Option<f64>,
    }

    impl TaskbarMetrics {
        pub fn from_tray(t: &TraySummary, quota_window: &str) -> Self {
            let pick = |key: &str| -> Option<f64> {
                let p = t.limits.iter().find(|x| x.provider == key)?;
                super::pick_provider_quota(p, quota_window)
            };
            Self {
                claude: pick("claude"),
                codex: pick("codex"),
                antigravity: pick("antigravity"),
                today_cost_usd: t.today_cost_usd,
                today_tokens: t.today_tokens,
                today_pure_tok_s: t.today_pure_tok_s,
                keyboard: pct_of(&t.peripherals, Kind::Keyboard),
                mouse: pct_of(&t.peripherals, Kind::Mouse),
            }
        }
    }

    enum DisplayItem {
        Quota {
            brand_idx: usize,
            short_label: &'static str,
            pct: Option<f64>,
            brand_col_dark: (u8, u8, u8),
            brand_col_light: (u8, u8, u8),
        },
        Stat {
            label: &'static str,
            value: String,
        },
    }

    struct ThemePalette {
        label_dark: u32,
        label_light: u32,
        val_dark: u32,
        val_light: u32,
        col2_dark: u32,
        col2_light: u32,
        muted_dark: u32,
        muted_light: u32,
        use_brand_arcs: bool,
        custom_arc: u32,
        icon_dark: (u8, u8, u8),
        icon_light: (u8, u8, u8),
    }

    impl ThemePalette {
        fn for_config(cfg: &TaskbarConfig) -> Self {
            match cfg.theme.as_str() {
                "neon" => Self {
                    label_dark: argb(255, 68, 206, 245),
                    label_light: argb(255, 16, 118, 165),
                    val_dark: argb(255, 104, 224, 255),
                    val_light: argb(255, 12, 104, 150),
                    col2_dark: argb(255, 164, 156, 255),
                    col2_light: argb(255, 96, 82, 204),
                    muted_dark: argb(255, 124, 146, 168),
                    muted_light: argb(255, 118, 128, 142),
                    use_brand_arcs: false,
                    custom_arc: argb(255, 72, 210, 248),
                    icon_dark: (110, 222, 255),
                    icon_light: (16, 118, 165),
                },
                "mono" => Self {
                    label_dark: argb(255, 198, 206, 218),
                    label_light: argb(255, 62, 72, 86),
                    val_dark: argb(255, 246, 249, 253),
                    val_light: argb(255, 20, 26, 34),
                    col2_dark: argb(255, 226, 232, 242),
                    col2_light: argb(255, 36, 44, 56),
                    muted_dark: argb(255, 128, 138, 152),
                    muted_light: argb(255, 130, 140, 154),
                    use_brand_arcs: false,
                    custom_arc: argb(255, 226, 232, 242),
                    icon_dark: (242, 246, 252),
                    icon_light: (24, 30, 40),
                },
                "warm" => Self {
                    label_dark: argb(255, 232, 194, 138),
                    label_light: argb(255, 146, 92, 24),
                    val_dark: argb(255, 252, 224, 174),
                    val_light: argb(255, 128, 76, 14),
                    col2_dark: argb(255, 244, 172, 128),
                    col2_light: argb(255, 166, 82, 42),
                    muted_dark: argb(255, 148, 136, 122),
                    muted_light: argb(255, 138, 126, 112),
                    use_brand_arcs: false,
                    custom_arc: argb(255, 240, 186, 108),
                    icon_dark: (248, 218, 168),
                    icon_light: (146, 92, 24),
                },
                "custom" => {
                    let (tr, tg, tb) = parse_hex_rgb(&cfg.text_color, (238, 242, 248));
                    let (ar, ag, ab) = parse_hex_rgb(&cfg.accent_color, (126, 165, 255));
                    Self {
                        label_dark: argb(255, tr, tg, tb),
                        label_light: argb(255, tr, tg, tb),
                        val_dark: argb(255, ar, ag, ab),
                        val_light: argb(255, ar, ag, ab),
                        col2_dark: argb(255, ar, ag, ab),
                        col2_light: argb(255, ar, ag, ab),
                        muted_dark: argb(200, tr, tg, tb),
                        muted_light: argb(200, tr, tg, tb),
                        use_brand_arcs: false,
                        custom_arc: argb(255, ar, ag, ab),
                        icon_dark: (tr, tg, tb),
                        icon_light: (tr, tg, tb),
                    }
                }
                _ => Self {
                    label_dark: argb(255, 182, 192, 208),
                    label_light: argb(255, 74, 84, 98),
                    val_dark: argb(255, 238, 242, 248),
                    val_light: argb(255, 27, 34, 46),
                    col2_dark: argb(255, 148, 182, 255),
                    col2_light: argb(255, 44, 92, 197),
                    muted_dark: argb(255, 128, 138, 152),
                    muted_light: argb(255, 122, 132, 146),
                    use_brand_arcs: true,
                    custom_arc: argb(255, 126, 165, 255),
                    icon_dark: (236, 241, 248),
                    icon_light: (30, 38, 50),
                },
            }
        }
    }

    #[derive(Clone)]
    pub struct TaskbarCallbacks {
        pub on_show: Arc<dyn Fn() + Send + Sync>,
        pub on_toggle_main: Arc<dyn Fn() + Send + Sync>,
        pub on_refresh: Arc<dyn Fn() + Send + Sync>,
        pub on_toggle_dock: Arc<dyn Fn() + Send + Sync>,
        pub on_config_changed: Arc<dyn Fn(TaskbarConfig) + Send + Sync>,
    }

    /// Clock area of another display's taskbar, which has no `TrayNotifyWnd` to measure (logical px).
    const SECONDARY_CLOCK_W: f64 = 130.0;

    /// Set while a call below re-enters `wnd_proc` or the event loop (popup menu, changing taskbar):
    /// nested code must neither move the strip nor take a lost capture for the end of a drag.
    static BUSY: AtomicBool = AtomicBool::new(false);

    /// Every taskbar, main one first. Empty while Explorer restarts.
    fn trays() -> Vec<Tray> {
        let main = wide("Shell_TrayWnd");
        let other = wide("Shell_SecondaryTrayWnd");
        let found = |h: isize| Some(h).filter(|h| *h != 0);
        let next = |after: isize| found(unsafe { FindWindowExW(0, after, other.as_ptr(), null()) });
        found(unsafe { FindWindowW(main.as_ptr(), null()) })
            .into_iter()
            .chain(std::iter::successors(next(0), |h| next(*h)))
            .map(|hwnd| Tray {
                hwnd,
                screen: win_dock::screen_of_window(hwnd).name,
            })
            .collect()
    }

    #[derive(Clone, Copy, PartialEq)]
    enum Strip {
        Usage,
        Battery,
    }

    struct InnerState {
        strip: Strip,
        /// Taskbar, x and width of the other strip, for the battery strip to keep clear of.
        other: Option<(isize, i32, i32)>,
        hwnd: isize,
        tray_hwnd: isize,
        stand_in: bool,
        db_path: PathBuf,
        usd_to_cny: f64,
        callbacks: TaskbarCallbacks,
        /// One copy for both strips, so neither saves over what the other just changed.
        config: Rc<RefCell<TaskbarConfig>>,
        card: card::Card,
        hovered: bool,
        tracking_mouse: bool,
        dragging: bool,
        drag_moved: bool,
        drag_start_cursor_x: i32,
        /// Where inside the strip it was grabbed (logical px, so it survives a change of DPI).
        grab: f64,
        x: i32,
        w: i32,
        h: i32,
        scale: f64,
        data: TaskbarMetrics,
        mask_size: u32,
        masks: [BrandMask; RING_ICONS.len()],
    }

    impl InnerState {
        fn visible(&self) -> bool {
            let cfg = self.config.borrow();
            match self.strip {
                Strip::Usage => cfg.enabled,
                Strip::Battery => cfg.show_keyboard || cfg.show_mouse,
            }
        }

        fn active_items(&self) -> Vec<DisplayItem> {
            match self.strip {
                Strip::Usage => self.usage_items(),
                Strip::Battery => self.battery_items(),
            }
        }

        fn battery_items(&self) -> Vec<DisplayItem> {
            let cfg = self.config.borrow();
            [
                (cfg.show_keyboard, 3, "键盘", self.data.keyboard),
                (cfg.show_mouse, 4, "鼠标", self.data.mouse),
            ]
            .into_iter()
            .filter(|(show, ..)| *show)
            .map(|(_, brand_idx, short_label, pct)| DisplayItem::Quota {
                brand_idx,
                short_label,
                pct,
                brand_col_dark: RING_RGB[brand_idx].0,
                brand_col_light: RING_RGB[brand_idx].1,
            })
            .collect()
        }

        fn usage_items(&self) -> Vec<DisplayItem> {
            let cfg = self.config.borrow();
            let mut out = Vec::with_capacity(6);
            if cfg.show_claude {
                out.push(DisplayItem::Quota {
                    brand_idx: 0,
                    short_label: "Claude",
                    pct: self.data.claude,
                    brand_col_dark: RING_RGB[0].0,
                    brand_col_light: RING_RGB[0].1,
                });
            }
            if cfg.show_codex {
                out.push(DisplayItem::Quota {
                    brand_idx: 1,
                    short_label: "Codex",
                    pct: self.data.codex,
                    brand_col_dark: RING_RGB[1].0,
                    brand_col_light: RING_RGB[1].1,
                });
            }
            if cfg.show_antigravity {
                out.push(DisplayItem::Quota {
                    brand_idx: 2,
                    short_label: "Agy",
                    pct: self.data.antigravity,
                    brand_col_dark: RING_RGB[2].0,
                    brand_col_light: RING_RGB[2].1,
                });
            }
            if cfg.show_today_cost {
                out.push(DisplayItem::Stat {
                    label: "今日",
                    value: fmt_cny(self.data.today_cost_usd, self.usd_to_cny),
                });
            }
            if cfg.show_today_tokens {
                out.push(DisplayItem::Stat {
                    label: "用量",
                    value: fmt_tok(self.data.today_tokens),
                });
            }
            if cfg.show_speed {
                let v = self
                    .data
                    .today_pure_tok_s
                    .map(|s| format!("{}t/s", s.round() as i32))
                    .unwrap_or_else(|| "—".to_string());
                out.push(DisplayItem::Stat {
                    label: "吐字",
                    value: v,
                });
            }
            out
        }

        fn font_mult(&self) -> f32 {
            match self.config.borrow().font_scale.as_str() {
                "sm" => 0.88,
                "lg" => 1.12,
                _ => 1.0,
            }
        }

        fn compute_logical_width(&self) -> f64 {
            let items = self.active_items();
            let fm = self.font_mult() as f64;
            if self.config.borrow().style == "compact" {
                let cols = items.len().div_ceil(2).max(1) as f64;
                let col_w = 104.0 * fm.clamp(0.92, 1.12);
                16.0 + cols * col_w + (cols - 1.0) * 10.0
            } else {
                let mut total = 16.0;
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        total += 8.0;
                    }
                    total += match item {
                        DisplayItem::Quota { pct, .. } => ring_width(*pct) * fm.clamp(0.92, 1.12),
                        DisplayItem::Stat { .. } => 58.0 * fm.clamp(0.92, 1.12),
                    };
                }
                total.clamp(68.0, 520.0)
            }
        }

        fn ensure_masks(&mut self, icon_px: u32) {
            let sz = icon_px.clamp(10, 48);
            if self.mask_size != sz {
                self.mask_size = sz;
                self.masks = RING_ICONS.map(|png| BrandMask::decode(png, sz));
            }
        }

        fn tray_rect(&self) -> Rect {
            let mut rc = Rect::default();
            unsafe {
                let _ = GetWindowRect(self.tray_hwnd, &mut rc);
            }
            rc
        }

        fn compute_bounds_and_x(&self) -> (i32, i32, i32) {
            let tray_rc = self.tray_rect();
            let tray_w = (tray_rc.right - tray_rc.left).max(800);
            let cls_notify = wide("TrayNotifyWnd");
            let notify_hwnd =
                unsafe { FindWindowExW(self.tray_hwnd, 0, cls_notify.as_ptr(), null()) };
            let mut nr = Rect::default();
            let free_right = if notify_hwnd != 0 && unsafe { GetWindowRect(notify_hwnd, &mut nr) } != 0
            {
                (nr.left - tray_rc.left).max(self.w + 16)
            } else {
                tray_w - (SECONDARY_CLOCK_W * self.scale).round() as i32
            };
            let cfg = self.config.borrow();
            match self.strip {
                Strip::Usage => strip_x(&cfg, free_right, self.scale, self.w, self.stand_in),
                Strip::Battery => battery_x(
                    cfg.battery_x.filter(|_| !self.stand_in),
                    free_right,
                    self.scale,
                    self.w,
                    self.other.filter(|o| o.0 == self.tray_hwnd).map(|o| (o.1, o.2)),
                ),
            }
        }

        /// Puts the strip into `tray` and takes on that taskbar's DPI and height.
        fn attach(&mut self, tray: isize) {
            self.tray_hwnd = tray;
            if unsafe { GetParent(self.hwnd) } != tray {
                BUSY.store(true, Ordering::SeqCst);
                unsafe {
                    let _ = SetParent(self.hwnd, tray);
                }
                BUSY.store(false, Ordering::SeqCst);
            }
            let tray_rc = self.tray_rect();
            let dpi = unsafe { GetDpiForWindow(tray) };
            self.scale = if dpi >= 96 { dpi as f64 / 96.0 } else { 1.0 };
            self.h = (tray_rc.bottom - tray_rc.top).clamp(32, 128);
            self.w = (self.compute_logical_width() * self.scale).round() as i32;
        }

        /// Returns whether the strip has a taskbar to live on.
        fn layout_and_reposition(&mut self) -> bool {
            let trays = trays();
            let home = {
                let cfg = self.config.borrow();
                match self.strip {
                    Strip::Usage => cfg.screen.clone(),
                    Strip::Battery => cfg.battery_screen.clone(),
                }
            };
            let Some((tray, stand_in)) = home_tray(&trays, home.as_deref()) else {
                return false;
            };
            // Windows destroys the strip together with its taskbar (display unplugged, Explorer restart).
            if unsafe { IsWindow(self.hwnd) } == 0 {
                self.dragging = false;
                self.close_card();
                self.hovered = false;
                self.tracking_mouse = false;
                if !self.create_window() {
                    return false;
                }
            }
            self.stand_in = stand_in;
            self.attach(tray.hwnd);
            let (x, _, _) = self.compute_bounds_and_x();
            self.x = x;

            let flags = if self.visible() {
                SWP_NOACTIVATE | SWP_SHOWWINDOW
            } else {
                SWP_NOACTIVATE
            };
            unsafe {
                let _ = SetWindowPos(self.hwnd, HWND_TOP, self.x, 0, self.w, self.h, flags);
            }
            true
        }

        /// Follows the cursor along the taskbar of whichever display it is on.
        fn drag_to(&mut self, pt: Point) {
            if !self.drag_moved && (pt.x - self.drag_start_cursor_x).abs() <= 4 {
                return;
            }
            self.drag_moved = true;
            let screen = win_dock::screen_name_at(pt.x, pt.y);
            let hop = trays()
                .into_iter()
                .find(|t| t.screen == screen && t.hwnd != self.tray_hwnd);
            if let Some(tray) = &hop {
                self.stand_in = false;
                self.attach(tray.hwnd);
                unsafe {
                    let _ = SetCapture(self.hwnd);
                }
            }
            let (_, min_x, max_x) = self.compute_bounds_and_x();
            let left = self.tray_rect().left + (self.grab * self.scale).round() as i32;
            let next_x = (pt.x - left).clamp(min_x, max_x);
            if next_x != self.x || hop.is_some() {
                self.x = next_x;
                unsafe {
                    let _ =
                        SetWindowPos(self.hwnd, HWND_TOP, self.x, 0, self.w, self.h, SWP_NOACTIVATE);
                }
            }
            if hop.is_some() {
                self.render();
            }
        }

        fn save_dragged_position(&mut self) {
            let screen = Some(win_dock::screen_of_window(self.tray_hwnd).name);
            {
                let mut cfg = self.config.borrow_mut();
                match self.strip {
                    Strip::Usage => {
                        cfg.anchor = "custom".to_string();
                        cfg.offset_x = 0;
                        cfg.custom_x = Some(self.x);
                        cfg.screen = screen;
                    }
                    Strip::Battery => {
                        cfg.battery_x = Some(self.x);
                        cfg.battery_screen = screen;
                    }
                }
            }
            self.stand_in = false;
            self.persist_config();
        }

        fn render(&mut self) {
            if !self.visible() || self.hwnd == 0 || self.w <= 0 || self.h <= 0 {
                return;
            }
            let w = self.w;
            let h = self.h;
            let scale = self.scale as f32;
            let fm = self.font_mult();
            let light = is_light_taskbar();
            let pal = ThemePalette::for_config(&self.config.borrow());
            let items = self.active_items();
            let icon_px = if self.config.borrow().style == "compact" {
                (10.5 * scale * fm).round().clamp(9.0, 22.0) as u32
            } else {
                (12.0 * scale).round().max(10.0) as u32
            };
            self.ensure_masks(icon_px);

            unsafe {
                let screen_dc = GetDC(0);
                let mem_dc = CreateCompatibleDC(screen_dc);
                let bmi = BitmapInfo {
                    header: BitmapInfoHeader {
                        bi_size: std::mem::size_of::<BitmapInfoHeader>() as u32,
                        bi_width: w,
                        bi_height: -h,
                        bi_planes: 1,
                        bi_bit_count: 32,
                        bi_compression: BI_RGB,
                        bi_size_image: 0,
                        bi_x_pels_per_meter: 0,
                        bi_y_pels_per_meter: 0,
                        bi_clr_used: 0,
                        bi_clr_important: 0,
                    },
                    colors: [0],
                };
                let mut bits_ptr: *mut c_void = null_mut();
                let dib = CreateDIBSection(mem_dc, &bmi, DIB_RGB_COLORS, &mut bits_ptr, 0, 0);
                if dib == 0 || bits_ptr.is_null() {
                    let _ = DeleteDC(mem_dc);
                    let _ = ReleaseDC(0, screen_dc);
                    return;
                }
                let old_obj = SelectObject(mem_dc, dib);
                let byte_len = (w * h * 4) as usize;
                // Clicks fall through fully transparent pixels, so the gaps get an invisible trace of black.
                std::slice::from_raw_parts_mut(bits_ptr.cast::<u8>(), byte_len)
                    .as_chunks_mut::<4>()
                    .0
                    .iter_mut()
                    .for_each(|px| *px = [0, 0, 0, 1]);

                let mut gbmp: *mut c_void = null_mut();
                let mut gfx: *mut c_void = null_mut();
                if GdipCreateBitmapFromScan0(
                    w,
                    h,
                    w * 4,
                    PIXEL_FORMAT_32BPP_PARGB,
                    bits_ptr.cast::<u8>(),
                    &mut gbmp,
                ) == 0
                    && GdipGetImageGraphicsContext(gbmp, &mut gfx) == 0
                {
                    let _ = GdipSetSmoothingMode(gfx, 4);
                    let _ = GdipSetPixelOffsetMode(gfx, 4);

                    if self.hovered || self.dragging {
                        let pad_y = (4.0 * scale).round();
                        let pad_x = (2.0 * scale).round();
                        let rw = (w as f32) - pad_x * 2.0;
                        let rh = (h as f32) - pad_y * 2.0;
                        let rad = (6.0 * scale).min(rh * 0.45);
                        let mut path: *mut c_void = null_mut();
                        if GdipCreatePath(0, &mut path) == 0 {
                            let d = rad * 2.0;
                            let _ = GdipAddPathArc(path, pad_x, pad_y, d, d, 180.0, 90.0);
                            let _ = GdipAddPathArc(path, pad_x + rw - d, pad_y, d, d, 270.0, 90.0);
                            let _ =
                                GdipAddPathArc(path, pad_x + rw - d, pad_y + rh - d, d, d, 0.0, 90.0);
                            let _ = GdipAddPathArc(path, pad_x, pad_y + rh - d, d, d, 90.0, 90.0);
                            let _ = GdipClosePathFigure(path);
                            let fill_col = if light {
                                argb(18, 0, 0, 0)
                            } else {
                                argb(24, 255, 255, 255)
                            };
                            let mut br: *mut c_void = null_mut();
                            if GdipCreateSolidFill(fill_col, &mut br) == 0 {
                                let _ = GdipFillPath(gfx, br, path);
                                let _ = GdipDeleteBrush(br);
                            }
                            let _ = GdipDeletePath(path);
                        }
                    }

                    let mut icon_draws: Vec<(usize, i32, i32, u8, u8, u8)> = Vec::new();
                    let mut lines: Vec<text::Line> = Vec::new();

                    if self.config.borrow().style == "compact" {
                        // 2-row compact telemetry columns
                        let face_lbl = text::Face { px: 11.2 * scale * fm, bold: false };
                        let face_val = text::Face { px: 11.4 * scale * fm, bold: true };

                        let pad_x = 8.0 * scale;
                        let col_gap = 10.0 * scale;
                        let cols = items.len().div_ceil(2).max(1);
                        let col_w = ((w as f32) - pad_x * 2.0 - col_gap * ((cols - 1) as f32))
                            / (cols as f32);
                        let row_h = (h as f32 - 10.0 * scale) * 0.5;
                        let top_y = 5.0 * scale;

                        for (idx, item) in items.iter().enumerate() {
                            let col = idx / 2;
                            let row = idx % 2;
                            let cx = pad_x + (col as f32) * (col_w + col_gap);
                            let ry = top_y + (row as f32) * row_h;

                            let base_lbl = if col % 2 == 1 {
                                if light { pal.col2_light } else { pal.col2_dark }
                            } else if light {
                                pal.label_light
                            } else {
                                pal.label_dark
                            };

                            let (label, value, val_col, compact_icon) = match item {
                                DisplayItem::Quota {
                                    brand_idx,
                                    short_label,
                                    pct,
                                    brand_col_dark,
                                    brand_col_light,
                                } => {
                                    let vc = match pct {
                                        None => {
                                            if light { pal.muted_light } else { pal.muted_dark }
                                        }
                                        Some(p) if *p < 15.0 => {
                                            if light {
                                                argb(255, 198, 46, 46)
                                            } else {
                                                argb(255, 255, 140, 134)
                                            }
                                        }
                                        Some(p) if *p < 40.0 => {
                                            if light {
                                                argb(255, 170, 96, 12)
                                            } else {
                                                argb(255, 245, 204, 134)
                                            }
                                        }
                                        Some(_) => {
                                            if pal.use_brand_arcs {
                                                let c = if light {
                                                    *brand_col_light
                                                } else {
                                                    *brand_col_dark
                                                };
                                                argb(255, c.0, c.1, c.2)
                                            } else if col % 2 == 1 {
                                                if light { pal.col2_light } else { pal.col2_dark }
                                            } else if light {
                                                pal.val_light
                                            } else {
                                                pal.val_dark
                                            }
                                        }
                                    };
                                    let ic_rgb = if pal.use_brand_arcs {
                                        if light { *brand_col_light } else { *brand_col_dark }
                                    } else {
                                        (
                                            ((base_lbl >> 16) & 0xff) as u8,
                                            ((base_lbl >> 8) & 0xff) as u8,
                                            (base_lbl & 0xff) as u8,
                                        )
                                    };
                                    let v = match pct {
                                        Some(p) => format!("{}%", p.round() as i32),
                                        None => "—".to_string(),
                                    };
                                    (*short_label, v, vc, Some((*brand_idx, ic_rgb)))
                                }
                                DisplayItem::Stat { label, value } => {
                                    let vc = if col % 2 == 1 {
                                        if light { pal.col2_light } else { pal.col2_dark }
                                    } else if light {
                                        pal.val_light
                                    } else {
                                        pal.val_dark
                                    };
                                    (*label, value.clone(), vc, None)
                                }
                            };

                            let label_x = if let Some((bidx, (ir, ig, ib))) = compact_icon {
                                let ix = cx.round() as i32;
                                let iy = (ry + (row_h - icon_px as f32) * 0.5).round() as i32;
                                icon_draws.push((bidx, ix, iy, ir, ig, ib));
                                cx + (icon_px as f32) + 4.0 * scale
                            } else {
                                cx
                            };

                            let text_x = label_x + face_lbl.px / 6.0;
                            lines.push(text::Line {
                                text: label.to_string(),
                                face: face_lbl,
                                color: base_lbl,
                                at: RectF { x: text_x, y: ry, w: col_w, h: row_h },
                                align: text::Align::Left,
                            });
                            lines.push(text::Line {
                                text: value,
                                face: face_val,
                                color: val_col,
                                at: RectF { x: cx, y: ry, w: col_w - face_val.px / 6.0, h: row_h },
                                align: text::Align::Right,
                            });
                        }
                    } else {
                        // Brand-ring horizontal layout
                        let face_pct = text::Face { px: 12.0 * scale * fm, bold: true };
                        let face_sub = text::Face { px: 9.6 * scale * fm, bold: false };

                        let pad_x = 8.0 * scale;
                        let gap_x = 8.0 * scale;
                        let ring_d = 23.0 * scale;
                        let stroke = 2.4 * scale;
                        let cy = (h as f32) * 0.5;
                        let ring_y = cy - ring_d * 0.5;
                        let track_col = if light {
                            argb(44, 20, 32, 52)
                        } else {
                            argb(72, 165, 182, 208)
                        };

                        let mut cur_x = pad_x;
                        let stat_w = 58.0 * scale * fm.clamp(0.92, 1.12);

                        for item in &items {
                            match item {
                                DisplayItem::Quota {
                                    brand_idx,
                                    pct,
                                    brand_col_dark,
                                    brand_col_light,
                                    ..
                                } => {
                                    let unit_w =
                                        ring_width(*pct) as f32 * scale * fm.clamp(0.92, 1.12);
                                    let rx = cur_x + 1.0 * scale;
                                    let mut tpen: *mut c_void = null_mut();
                                    if GdipCreatePen1(track_col, stroke, UNIT_PIXEL, &mut tpen) == 0
                                    {
                                        let _ =
                                            GdipDrawEllipse(gfx, tpen, rx, ring_y, ring_d, ring_d);
                                        let _ = GdipDeletePen(tpen);
                                    }

                                    let brand_arc = if pal.use_brand_arcs {
                                        let c = if light {
                                            *brand_col_light
                                        } else {
                                            *brand_col_dark
                                        };
                                        argb(255, c.0, c.1, c.2)
                                    } else {
                                        pal.custom_arc
                                    };

                                    let (arc_col, text_col, icon_rgb) = match pct {
                                        None => (
                                            track_col,
                                            if light { pal.muted_light } else { pal.muted_dark },
                                            if light { (130, 138, 150) } else { (120, 130, 144) },
                                        ),
                                        Some(p) if *p < 15.0 => (
                                            if light {
                                                argb(255, 202, 54, 54)
                                            } else {
                                                argb(255, 240, 128, 124)
                                            },
                                            if light {
                                                argb(255, 196, 46, 46)
                                            } else {
                                                argb(255, 255, 168, 162)
                                            },
                                            if light { pal.icon_light } else { pal.icon_dark },
                                        ),
                                        Some(p) if *p < 40.0 => (
                                            if light {
                                                argb(255, 180, 105, 14)
                                            } else {
                                                argb(255, 224, 179, 110)
                                            },
                                            if light {
                                                argb(255, 162, 92, 10)
                                            } else {
                                                argb(255, 242, 206, 146)
                                            },
                                            if light { pal.icon_light } else { pal.icon_dark },
                                        ),
                                        Some(_) => (
                                            brand_arc,
                                            if light { pal.val_light } else { pal.val_dark },
                                            if light { pal.icon_light } else { pal.icon_dark },
                                        ),
                                    };

                                    if let Some(p) = pct {
                                        if *p > 0.0 {
                                            let sweep = ((*p / 100.0) * 360.0) as f32;
                                            let mut apen: *mut c_void = null_mut();
                                            if GdipCreatePen1(
                                                arc_col, stroke, UNIT_PIXEL, &mut apen,
                                            ) == 0
                                            {
                                                let _ = GdipSetPenLineCap197819(
                                                    apen,
                                                    LINE_CAP_ROUND,
                                                    LINE_CAP_ROUND,
                                                    0,
                                                );
                                                let _ = GdipDrawArc(
                                                    gfx, apen, rx, ring_y, ring_d, ring_d, -90.0,
                                                    sweep,
                                                );
                                                let _ = GdipDeletePen(apen);
                                            }
                                        }
                                    }

                                    let ic_x =
                                        (rx + (ring_d - icon_px as f32) * 0.5).round() as i32;
                                    let ic_y =
                                        (ring_y + (ring_d - icon_px as f32) * 0.5).round() as i32;
                                    icon_draws.push((
                                        *brand_idx, ic_x, ic_y, icon_rgb.0, icon_rgb.1, icon_rgb.2,
                                    ));

                                    let tx = rx + ring_d + 4.0 * scale + face_pct.px / 6.0;
                                    lines.push(text::Line {
                                        text: match pct {
                                            Some(p) => format!("{}%", p.round() as i32),
                                            None => "—".to_string(),
                                        },
                                        face: face_pct,
                                        color: text_col,
                                        at: RectF { x: tx, y: 0.0, w: unit_w, h: h as f32 },
                                        align: text::Align::Left,
                                    });
                                    cur_x += unit_w + gap_x;
                                }
                                DisplayItem::Stat { label, value } => {
                                    let lbl_col =
                                        if light { pal.label_light } else { pal.label_dark };
                                    let val_col =
                                        if light { pal.val_light } else { pal.val_dark };
                                    let top_h = (h as f32) * 0.42;
                                    let (lbl_y, val_y) = (4.0 * scale, top_h + 1.0 * scale);
                                    let val_h = (h as f32) - top_h - 4.0 * scale;
                                    for (text, face, color, y, h) in [
                                        (label.to_string(), face_sub, lbl_col, lbl_y, top_h),
                                        (value.clone(), face_pct, val_col, val_y, val_h),
                                    ] {
                                        lines.push(text::Line {
                                            text,
                                            face,
                                            color,
                                            at: RectF { x: cur_x, y, w: stat_w, h },
                                            align: text::Align::Center,
                                        });
                                    }
                                    cur_x += stat_w + gap_x;
                                }
                            }
                        }
                    }

                    let _ = GdipDeleteGraphics(gfx);
                    let _ = GdipDisposeImage(gbmp);
                    let _ = text::draw(mem_dc, (w, h), |f| lines.iter().try_for_each(|l| f.line(l)));

                    if !icon_draws.is_empty() {
                        let slice = std::slice::from_raw_parts_mut(bits_ptr.cast::<u8>(), byte_len);
                        for (idx, ix, iy, r, g, b) in icon_draws {
                            blend_mask_pargb(slice, (w, h), &self.masks[idx], (ix, iy), (r, g, b));
                        }
                    }
                } else {
                    if !gfx.is_null() {
                        let _ = GdipDeleteGraphics(gfx);
                    }
                    if !gbmp.is_null() {
                        let _ = GdipDisposeImage(gbmp);
                    }
                }

                let src_pt = Point { x: 0, y: 0 };
                let size = Size { cx: w, cy: h };
                let blend = BlendFunction {
                    blend_op: AC_SRC_OVER,
                    blend_flags: 0,
                    source_constant_alpha: 255,
                    alpha_format: AC_SRC_ALPHA,
                };
                let ok = UpdateLayeredWindow(
                    self.hwnd,
                    screen_dc,
                    null(),
                    &size,
                    mem_dc,
                    &src_pt,
                    0,
                    &blend,
                    ULW_ALPHA,
                );
                if ok == 0 {
                    let dst_pt = Point { x: self.x, y: 0 };
                    let _ = UpdateLayeredWindow(
                        self.hwnd,
                        screen_dc,
                        &dst_pt,
                        &size,
                        mem_dc,
                        &src_pt,
                        0,
                        &blend,
                        ULW_ALPHA,
                    );
                }

                let _ = SelectObject(mem_dc, old_obj);
                let _ = DeleteObject(dib);
                let _ = DeleteDC(mem_dc);
                let _ = ReleaseDC(0, screen_dc);
            }
        }

        /// Opens the card with the details behind this strip, or brings an open one up to date.
        fn open_card(&mut self) {
            let Ok(conn) = db::open_db(&self.db_path) else {
                return;
            };
            let now = chrono::Local::now();
            let groups = {
                let cfg = self.config.borrow();
                match self.strip {
                    Strip::Usage => details::usage(&cfg, &db::load_limits(&conn), &now),
                    Strip::Battery => details::battery(&cfg, &crate::peripherals::load(&conn), &now),
                }
            };
            if groups.is_empty() {
                return;
            }
            self.card.show(self.hwnd, &groups, self.scale);
        }

        fn close_card(&mut self) {
            let hwnd = self.hwnd;
            unsafe {
                let _ = KillTimer(hwnd, HOVER_TIMER);
            }
            self.card.hide(move |run| unsafe {
                let _ = PostMessageW(hwnd, WM_CARD_GONE, run as usize, 0);
            });
        }

        fn persist_config(&self) {
            let cfg = self.config.borrow().clone();
            if let Ok(conn) = db::open_db(&self.db_path) {
                let _ = cfg.save(&conn);
            }
            (self.callbacks.on_config_changed)(cfg);
        }

        fn show_context_menu(&mut self) {
            unsafe {
                let menu = CreatePopupMenu();
                if menu == 0 {
                    return;
                }
                let s_show = wide("打开主窗口 / 设置");
                let s_ref = wide("立即刷新额度");
                let s_style = wide(if self.config.borrow().style == "compact" {
                    "切回图标圆环样式"
                } else {
                    "切为双行紧凑样式"
                });
                let s_dock = wide("显示/隐藏边缘条");
                let s_reset = wide("恢复默认位置");
                let usage = self.strip == Strip::Usage;
                let s_hide = wide(if usage { "隐藏任务栏显示" } else { "隐藏电量显示" });
                let _ = AppendMenuW(menu, MF_STRING, CMD_SHOW as usize, s_show.as_ptr());
                if usage {
                    let _ = AppendMenuW(menu, MF_STRING, CMD_REFRESH as usize, s_ref.as_ptr());
                }
                let _ = AppendMenuW(menu, MF_SEPARATOR, 0, null());
                if usage {
                    let _ =
                        AppendMenuW(menu, MF_STRING, CMD_TOGGLE_STYLE as usize, s_style.as_ptr());
                    let _ = AppendMenuW(menu, MF_STRING, CMD_TOGGLE_DOCK as usize, s_dock.as_ptr());
                }
                let _ = AppendMenuW(menu, MF_STRING, CMD_RESET_POS as usize, s_reset.as_ptr());
                let _ = AppendMenuW(menu, MF_STRING, CMD_HIDE_STRIP as usize, s_hide.as_ptr());

                let mut pt = Point::default();
                let _ = GetCursorPos(&mut pt);
                let _ = SetForegroundWindow(self.hwnd);
                BUSY.store(true, Ordering::SeqCst);
                let cmd = TrackPopupMenu(
                    menu,
                    TPM_RIGHTBUTTON | TPM_RETURNCMD | TPM_NONOTIFY,
                    pt.x,
                    pt.y,
                    0,
                    self.hwnd,
                    null(),
                );
                BUSY.store(false, Ordering::SeqCst);
                let _ = PostMessageW(self.hwnd, WM_NULL, 0, 0);
                let _ = DestroyMenu(menu);

                match cmd {
                    CMD_SHOW => (self.callbacks.on_show)(),
                    CMD_REFRESH => (self.callbacks.on_refresh)(),
                    CMD_TOGGLE_STYLE => {
                        {
                            let mut cfg = self.config.borrow_mut();
                            let next = if cfg.style == "compact" { "rings" } else { "compact" };
                            cfg.style = next.to_string();
                        }
                        self.persist_config();
                        self.layout_and_reposition();
                        self.render();
                    }
                    CMD_TOGGLE_DOCK => (self.callbacks.on_toggle_dock)(),
                    CMD_RESET_POS => {
                        {
                            let mut cfg = self.config.borrow_mut();
                            if usage {
                                cfg.anchor = "right".to_string();
                                cfg.offset_x = 0;
                                cfg.custom_x = None;
                            } else {
                                cfg.battery_x = None;
                            }
                        }
                        self.persist_config();
                        self.layout_and_reposition();
                        self.render();
                    }
                    CMD_HIDE_STRIP => {
                        {
                            let mut cfg = self.config.borrow_mut();
                            if usage {
                                cfg.enabled = false;
                            } else {
                                cfg.show_keyboard = false;
                                cfg.show_mouse = false;
                            }
                        }
                        self.persist_config();
                        let _ = ShowWindow(self.hwnd, SW_HIDE);
                    }
                    _ => {}
                }
            }
        }
    }

    impl InnerState {
        /// Taskbar, x and width while on screen.
        fn occupied(&self) -> Option<(isize, i32, i32)> {
            let shown = self.visible() && unsafe { IsWindow(self.hwnd) } != 0;
            shown.then_some((self.tray_hwnd, self.x, self.w))
        }

        /// Repaints when asked to, or when the strip moved, changed size or had to be recreated.
        fn refresh(&mut self, repaint: bool) {
            let alive = unsafe { IsWindow(self.hwnd) } != 0;
            if !self.visible() {
                self.close_card();
                if alive {
                    unsafe {
                        let _ = ShowWindow(self.hwnd, SW_HIDE);
                    }
                }
                return;
            }
            if BUSY.load(Ordering::SeqCst) || (alive && self.dragging) {
                return;
            }
            let before = (self.hwnd, self.tray_hwnd, self.x, self.w, self.h);
            if self.layout_and_reposition()
                && (repaint || before != (self.hwnd, self.tray_hwnd, self.x, self.w, self.h))
            {
                self.render();
            }
            if self.card.is_open() {
                self.open_card();
            }
        }

        /// The window keeps a pointer to this state, which stays boxed inside `TaskbarWidget`.
        fn create_window(&mut self) -> bool {
            let cls_name = wide("TokenLiteTaskbarMonitor");
            let wtitle = wide("Token Lite");
            unsafe {
                self.hwnd = CreateWindowExW(
                    WS_EX_LAYERED | WS_EX_NOPARENTNOTIFY,
                    cls_name.as_ptr(),
                    wtitle.as_ptr(),
                    WS_POPUP | WS_CLIPSIBLINGS,
                    0,
                    0,
                    200,
                    48,
                    0,
                    0,
                    GetModuleHandleW(null()),
                    null_mut(),
                );
                if self.hwnd == 0 {
                    return false;
                }
                let _ = SetWindowLongPtrW(self.hwnd, GWL_STYLE, (WS_CHILD | WS_CLIPSIBLINGS) as isize);
                let ptr: *mut Self = self;
                let _ = SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, ptr as isize);
            }
            true
        }
    }

    unsafe extern "system" fn wnd_proc(
        hwnd: isize,
        msg: u32,
        wparam: usize,
        lparam: isize,
    ) -> isize {
        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut InnerState;
        if ptr.is_null() {
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
        let st = &mut *ptr;
        match msg {
            WM_MOUSEMOVE => {
                if !st.tracking_mouse {
                    let mut tme = TrackMouseEvent {
                        cb_size: std::mem::size_of::<TrackMouseEvent>() as u32,
                        dw_flags: TME_LEAVE,
                        hwnd_track: hwnd,
                        dw_hover_time: 0,
                    };
                    let _ = TrackMouseEvent(&mut tme);
                    st.tracking_mouse = true;
                }
                if !st.hovered {
                    st.hovered = true;
                    let _ = SetTimer(hwnd, HOVER_TIMER, HOVER_MS, null());
                    st.render();
                }
                if st.dragging {
                    let mut pt = Point::default();
                    let _ = GetCursorPos(&mut pt);
                    st.drag_to(pt);
                }
                0
            }
            WM_TIMER if wparam == HOVER_TIMER => {
                let _ = KillTimer(hwnd, HOVER_TIMER);
                if st.hovered && !st.dragging {
                    st.open_card();
                }
                0
            }
            WM_CARD_GONE => {
                st.card.finish_hide(wparam as u64);
                0
            }
            // Keeps the window in use active, so it still has the focus once the main window is gone.
            WM_MOUSEACTIVATE => MA_NOACTIVATE,
            WM_MOUSELEAVE => {
                st.tracking_mouse = false;
                st.close_card();
                if st.hovered {
                    st.hovered = false;
                    st.render();
                }
                0
            }
            WM_LBUTTONDOWN => {
                st.close_card();
                let mut pt = Point::default();
                let _ = GetCursorPos(&mut pt);
                st.dragging = true;
                st.drag_moved = false;
                st.drag_start_cursor_x = pt.x;
                st.grab = (pt.x - st.tray_rect().left - st.x) as f64 / st.scale;
                let _ = SetCapture(hwnd);
                0
            }
            WM_LBUTTONUP => {
                let was_dragging = st.dragging;
                let moved = st.drag_moved;
                st.dragging = false;
                st.drag_moved = false;
                let _ = ReleaseCapture();
                if was_dragging {
                    if moved {
                        st.save_dragged_position();
                    } else {
                        (st.callbacks.on_toggle_main)();
                    }
                }
                0
            }
            WM_CAPTURECHANGED => {
                // Capturing again after a hop reports the strip itself as the new owner: still dragging.
                if st.dragging && lparam != hwnd && !BUSY.load(Ordering::SeqCst) {
                    if st.drag_moved {
                        st.save_dragged_position();
                    }
                    st.dragging = false;
                    st.drag_moved = false;
                }
                0
            }
            WM_RBUTTONUP => {
                st.close_card();
                st.show_context_menu();
                0
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }

    /// The two strips, usage first. Boxed: each window keeps a pointer to its own state.
    pub struct TaskbarWidget {
        gdip_token: usize,
        config: Rc<RefCell<TaskbarConfig>>,
        strips: [Box<InnerState>; 2],
    }

    impl TaskbarWidget {
        pub fn create(
            db_path: &Path,
            usd_to_cny: f64,
            initial_config: TaskbarConfig,
            initial_data: TaskbarMetrics,
            callbacks: TaskbarCallbacks,
        ) -> Option<Self> {
            unsafe {
                let mut token: usize = 0;
                let input = GdiplusStartupInput {
                    gdiplus_version: 1,
                    debug_event_callback: null(),
                    suppress_background_thread: 0,
                    suppress_external_codecs: 0,
                };
                if GdiplusStartup(&mut token, &input, null_mut()) != 0 {
                    return None;
                }

                let hinst = GetModuleHandleW(null());
                let cls_name = wide("TokenLiteTaskbarMonitor");
                let wc = WndClassExW {
                    cb_size: std::mem::size_of::<WndClassExW>() as u32,
                    style: CS_HREDRAW | CS_VREDRAW,
                    lpfn_wnd_proc: wnd_proc,
                    cb_cls_extra: 0,
                    cb_wnd_extra: 0,
                    h_instance: hinst,
                    h_icon: 0,
                    h_cursor: LoadCursorW(0, IDC_ARROW as *const u16),
                    hbr_background: 0,
                    lpsz_menu_name: null(),
                    lpsz_class_name: cls_name.as_ptr(),
                    h_icon_sm: 0,
                };
                let _ = RegisterClassExW(&wc);

                let config = Rc::new(RefCell::new(initial_config.sanitized()));
                let strips = [Strip::Usage, Strip::Battery].map(|strip| {
                    Box::new(InnerState {
                        strip,
                        other: None,
                        hwnd: 0,
                        tray_hwnd: 0,
                        stand_in: false,
                        db_path: db_path.to_path_buf(),
                        usd_to_cny,
                        callbacks: callbacks.clone(),
                        config: config.clone(),
                        card: card::Card::new(),
                        hovered: false,
                        tracking_mouse: false,
                        dragging: false,
                        drag_moved: false,
                        drag_start_cursor_x: 0,
                        grab: 0.0,
                        x: 0,
                        w: 200,
                        h: 48,
                        scale: 1.0,
                        data: initial_data,
                        mask_size: 0,
                        masks: RING_ICONS.map(|png| BrandMask::decode(png, 16)),
                    })
                });

                let mut widget = Self {
                    gdip_token: token,
                    config,
                    strips,
                };
                widget.refresh(true);
                Some(widget)
            }
        }

        pub fn apply_config(&mut self, cfg: TaskbarConfig) {
            *self.config.borrow_mut() = cfg.sanitized();
            self.refresh(true);
        }

        pub fn update_data(&mut self, data: TaskbarMetrics) {
            let changed = self.strips[0].data != data;
            for st in &mut self.strips {
                st.data = data;
            }
            self.refresh(changed);
        }

        pub fn sync_position(&mut self) {
            self.refresh(false);
        }

        /// After one strip was dragged or changed from its menu, brings the other one in line.
        pub fn config_changed(&mut self) {
            self.refresh(true);
        }

        fn refresh(&mut self, repaint: bool) {
            let [usage, battery] = &mut self.strips;
            usage.refresh(repaint);
            battery.other = usage.occupied();
            battery.refresh(repaint);
        }
    }

    impl Drop for TaskbarWidget {
        fn drop(&mut self) {
            unsafe {
                for st in &mut self.strips {
                    st.card.destroy();
                    if IsWindow(st.hwnd) != 0 {
                        let _ = SetWindowLongPtrW(st.hwnd, GWLP_USERDATA, 0);
                        let _ = DestroyWindow(st.hwnd);
                    }
                }
                if self.gdip_token != 0 {
                    GdiplusShutdown(self.gdip_token);
                }
            }
        }
    }
}

#[cfg(windows)]
pub use imp::{TaskbarCallbacks, TaskbarMetrics, TaskbarWidget};

#[cfg(test)]
mod tests {
    use super::{battery_x, home_tray, pick_provider_quota, strip_x, TaskbarConfig, Tray};
    use crate::db::{LimitWindow, ProviderLimits};
    use serde_json::json;

    #[test]
    fn partial_theme_patch_preserves_custom_dragged_position() {
        let mut cfg = TaskbarConfig {
            anchor: "custom".to_string(),
            custom_x: Some(1350),
            offset_x: 20,
            theme: "brand".to_string(),
            ..TaskbarConfig::default()
        };
        cfg.apply_patch(&json!({ "theme": "neon", "quota_window": "five_hour" }));
        assert_eq!(cfg.theme, "neon");
        assert_eq!(cfg.quota_window, "five_hour");
        assert_eq!(cfg.anchor, "custom");
        assert_eq!(cfg.custom_x, Some(1350));
        assert_eq!(cfg.offset_x, 20);
    }

    #[test]
    fn strip_lives_on_the_display_it_was_dropped_on_or_the_main_one() {
        let tray = |hwnd: isize, screen: &str| Tray { hwnd, screen: screen.into() };
        let both = [tray(1, "D1"), tray(2, "D2")];
        let home = |trays: &[Tray], saved| home_tray(trays, saved).map(|(t, s)| (t.hwnd, s));
        assert_eq!(home(&both, None), Some((1, false)));
        assert_eq!(home(&both, Some("D1")), Some((1, false)));
        assert_eq!(home(&both, Some("D2")), Some((2, false)));
        // Its display is unplugged: stand in on the main one, and go back once it returns.
        assert_eq!(home(&both[..1], Some("D2")), Some((1, true)));
        // Explorer restarting: nothing to attach to yet, and no crash.
        assert_eq!(home(&[], Some("D2")), None);
    }

    #[test]
    fn dropped_position_is_used_only_on_its_own_display_and_kept_in_bounds() {
        let mut cfg = TaskbarConfig::default();
        assert_eq!(strip_x(&cfg, 1934, 1.5, 330, false), (1589, 15, 1589));
        cfg.apply_patch(&json!({ "anchor": "custom", "custom_x": 466 }));
        assert_eq!(strip_x(&cfg, 1934, 1.5, 330, false).0, 466);
        assert_eq!(strip_x(&cfg, 1934, 1.5, 330, true).0, 1589, "stand-in uses the default spot");
        cfg.apply_patch(&json!({ "offset_x": 40 }));
        assert_eq!(strip_x(&cfg, 1934, 1.5, 330, false).0, 526);
        cfg.apply_patch(&json!({ "offset_x": 0, "custom_x": 5000 }));
        assert_eq!(strip_x(&cfg, 1790, 1.0, 220, false).0, 1560);
    }

    #[test]
    fn settings_saved_before_multi_screen_support_still_load() {
        let old = r#"{"enabled":true,"style":"rings","anchor":"custom","custom_x":440,"font_scale":"lg"}"#;
        let cfg = serde_json::from_str::<TaskbarConfig>(old).unwrap().sanitized();
        assert_eq!((cfg.custom_x, cfg.screen), (Some(440), None));
    }

    #[test]
    fn pick_provider_quota_respects_weekly_vs_five_hour_and_fallback() {
        let ag = ProviderLimits {
            provider: "antigravity".into(),
            source: "cli".into(),
            status: "ok".into(),
            message: None,
            updated_at_ms: 0,
            windows: vec![
                LimitWindow {
                    label: "Gemini Models · 7 天".into(),
                    remaining_pct: 67.8,
                    used_pct: 32.2,
                    reset_at_ms: None,
                },
                LimitWindow {
                    label: "Gemini Models · 5 小时".into(),
                    remaining_pct: 64.6,
                    used_pct: 35.4,
                    reset_at_ms: None,
                },
                LimitWindow {
                    label: "Claude and GPT models · 7 天".into(),
                    remaining_pct: 99.8,
                    used_pct: 0.2,
                    reset_at_ms: None,
                },
            ],
        };
        assert_eq!(pick_provider_quota(&ag, "weekly"), Some(67.8));
        assert_eq!(pick_provider_quota(&ag, "five_hour"), Some(64.6));
        assert_eq!(pick_provider_quota(&ag, "min"), Some(64.6));

        // Regression: Antigravity summary quota must track the Gemini pool only,
        // never pulled down by lower Claude/GPT buckets in any window mode.
        let ag_lower_claude = ProviderLimits {
            provider: "antigravity".into(),
            source: "cli".into(),
            status: "ok".into(),
            message: None,
            updated_at_ms: 0,
            windows: vec![
                LimitWindow {
                    label: "Gemini Models · 7 天".into(),
                    remaining_pct: 100.0,
                    used_pct: 0.0,
                    reset_at_ms: None,
                },
                LimitWindow {
                    label: "Gemini Models · 5 小时".into(),
                    remaining_pct: 99.8,
                    used_pct: 0.2,
                    reset_at_ms: None,
                },
                LimitWindow {
                    label: "Claude and GPT models · 7 天".into(),
                    remaining_pct: 31.3,
                    used_pct: 68.7,
                    reset_at_ms: None,
                },
                LimitWindow {
                    label: "Claude and GPT models · 5 小时".into(),
                    remaining_pct: 5.0,
                    used_pct: 95.0,
                    reset_at_ms: None,
                },
            ],
        };
        assert_eq!(pick_provider_quota(&ag_lower_claude, "weekly"), Some(100.0));
        assert_eq!(pick_provider_quota(&ag_lower_claude, "five_hour"), Some(99.8));
        assert_eq!(pick_provider_quota(&ag_lower_claude, "min"), Some(99.8));

        // Variant: Gemini only has 7d while Claude/GPT has 5h; five_hour fallback stays in Gemini.
        let ag_gemini_weekly_only = ProviderLimits {
            provider: "antigravity".into(),
            source: "cli".into(),
            status: "ok".into(),
            message: None,
            updated_at_ms: 0,
            windows: vec![
                LimitWindow {
                    label: "Gemini Models · 7 天".into(),
                    remaining_pct: 80.0,
                    used_pct: 20.0,
                    reset_at_ms: None,
                },
                LimitWindow {
                    label: "Claude and GPT models · 5 小时".into(),
                    remaining_pct: 10.0,
                    used_pct: 90.0,
                    reset_at_ms: None,
                },
            ],
        };
        assert_eq!(
            pick_provider_quota(&ag_gemini_weekly_only, "five_hour"),
            Some(80.0)
        );

        // Fallback: if Antigravity ever returns windows without a Gemini group label, still pick cleanly.
        let ag_no_group_prefix = ProviderLimits {
            provider: "antigravity".into(),
            source: "cli".into(),
            status: "ok".into(),
            message: None,
            updated_at_ms: 0,
            windows: vec![
                LimitWindow {
                    label: "7 天".into(),
                    remaining_pct: 75.0,
                    used_pct: 25.0,
                    reset_at_ms: None,
                },
                LimitWindow {
                    label: "5 小时".into(),
                    remaining_pct: 90.0,
                    used_pct: 10.0,
                    reset_at_ms: None,
                },
            ],
        };
        assert_eq!(
            pick_provider_quota(&ag_no_group_prefix, "weekly"),
            Some(75.0)
        );
        assert_eq!(
            pick_provider_quota(&ag_no_group_prefix, "five_hour"),
            Some(90.0)
        );

        let codex_weekly_only = ProviderLimits {
            provider: "codex".into(),
            source: "oauth".into(),
            status: "ok".into(),
            message: None,
            updated_at_ms: 0,
            windows: vec![LimitWindow {
                label: "7 天窗口".into(),
                remaining_pct: 6.0,
                used_pct: 94.0,
                reset_at_ms: None,
            }],
        };
        assert_eq!(pick_provider_quota(&codex_weekly_only, "five_hour"), Some(6.0));

        // Fable used up: the rest of the plan still works, so the ring must not say 0 %.
        let window = |label: &str, remaining_pct: f64| LimitWindow {
            label: label.into(),
            remaining_pct,
            used_pct: 100.0 - remaining_pct,
            reset_at_ms: None,
        };
        let claude = ProviderLimits {
            provider: "claude".into(),
            windows: vec![window("7 天窗口", 79.0), window("Fable · 7 天", 0.0)],
            ..codex_weekly_only
        };
        for mode in ["weekly", "five_hour", "min"] {
            assert_eq!(pick_provider_quota(&claude, mode), Some(79.0), "{mode}");
        }
    }

    #[test]
    fn battery_strip_sits_by_the_clock_clear_of_the_usage_strip() {
        // Tray begins at 2000, the strip is 200 wide, 10 px of padding.
        assert_eq!(battery_x(None, 2000, 1.0, 200, None), (1790, 10, 1790));
        assert_eq!(battery_x(None, 2000, 1.0, 200, Some((400, 300))).0, 1790, "out of the way");
        assert_eq!(battery_x(None, 2000, 1.0, 200, Some((1690, 300))).0, 1480, "steps left of it");
        assert_eq!(battery_x(None, 2000, 1.0, 200, Some((1490, 300))).0, 1790, "only touching");
        assert_eq!(battery_x(None, 2000, 1.0, 200, Some((1491, 300))).0, 1281, "1 px of overlap");
        // Dropped somewhere: stays there, even on top of the other strip, but inside the taskbar.
        assert_eq!(battery_x(Some(1700), 2000, 1.0, 200, Some((1690, 300))).0, 1700);
        assert_eq!(battery_x(Some(5000), 2000, 1.0, 200, None).0, 1790);
        assert_eq!(battery_x(None, 300, 1.0, 200, Some((20, 250))).0, 10, "no room to step aside");
    }

    #[test]
    fn strips_keep_their_own_place_and_switch() {
        let mut cfg: TaskbarConfig =
            serde_json::from_str(r#"{"custom_x":425,"anchor":"custom","show_mouse":true}"#).unwrap();
        assert_eq!((cfg.battery_x, cfg.battery_screen.as_deref()), (None, None), "older config");
        cfg.apply_patch(&serde_json::json!({ "battery_x": 900 }));
        assert_eq!((cfg.custom_x, cfg.battery_x), (Some(425), Some(900)));
        cfg.apply_patch(&serde_json::json!({ "enabled": false }));
        assert!(cfg.show_mouse, "hiding the usage strip leaves the battery strip");
        cfg.apply_patch(&serde_json::json!({ "battery_x": null, "show_mouse": false }));
        assert_eq!((cfg.custom_x, cfg.battery_x, cfg.enabled), (Some(425), None, false));
    }

    #[test]
    fn format_menubar_title_honors_enabled_items_and_quota_window() {
        let tray = crate::db::TraySummary {
            today_cost_usd: 25.0,
            today_tokens: 12_500_000,
            today_pure_tok_s: Some(218.4),
            quota_window: "weekly".to_string(),
            peripherals: Vec::new(),
            limits: vec![
                ProviderLimits {
                    provider: "codex".into(),
                    source: "oauth".into(),
                    status: "ok".into(),
                    message: None,
                    updated_at_ms: 0,
                    windows: vec![LimitWindow {
                        label: "7 天窗口".into(),
                        remaining_pct: 64.0,
                        used_pct: 36.0,
                        reset_at_ms: None,
                    }],
                },
                ProviderLimits {
                    provider: "antigravity".into(),
                    source: "cli".into(),
                    status: "ok".into(),
                    message: None,
                    updated_at_ms: 0,
                    windows: vec![
                        LimitWindow {
                            label: "Gemini Models · 7 天".into(),
                            remaining_pct: 70.0,
                            used_pct: 30.0,
                            reset_at_ms: None,
                        },
                        LimitWindow {
                            label: "Gemini Models · 5 小时".into(),
                            remaining_pct: 55.0,
                            used_pct: 45.0,
                            reset_at_ms: None,
                        },
                        LimitWindow {
                            label: "Claude and GPT models · 7 天".into(),
                            remaining_pct: 31.3,
                            used_pct: 68.7,
                            reset_at_ms: None,
                        },
                    ],
                },
            ],
        };
        let mut cfg = TaskbarConfig {
            enabled: true,
            show_claude: false,
            show_codex: true,
            show_antigravity: true,
            show_today_cost: true,
            show_today_tokens: false,
            show_speed: false,
            quota_window: "weekly".into(),
            ..TaskbarConfig::default()
        };
        assert_eq!(
            super::format_menubar_title(&cfg, &tray, 7.2),
            " Codex 64% · Agy 70% · ¥180"
        );
        cfg.quota_window = "five_hour".into();
        assert_eq!(
            super::format_menubar_title(&cfg, &tray, 7.2),
            " Codex 64% · Agy 55% · ¥180"
        );
        cfg.enabled = false;
        assert_eq!(super::format_menubar_title(&cfg, &tray, 7.2), "");
    }
}
