//! Native Windows 11 taskbar monitor widget embedded directly inside `Shell_TrayWnd` and, per the
//! `screens` setting, the `Shell_SecondaryTrayWnd` of every other display (one strip per taskbar).
//! Supports customizable items, ring vs 2-row compact telemetry layout, anchor/offset/drag positioning,
//! and preset/custom colors. Zero extra WebView2 process, 0% idle CPU.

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
    pub anchor: String, // "right" | "left" | "custom"
    pub offset_x: i32,  // logical px horizontal fine adjustment
    pub custom_x: Option<i32>,
    pub screens: String, // "primary" | "secondary" | "all"
    /// Where the strip was dragged to on a secondary taskbar (physical px); None mirrors the main one.
    pub secondary_x: Option<i32>,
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
            anchor: "right".to_string(),
            offset_x: 0,
            custom_x: None,
            screens: "primary".to_string(),
            secondary_x: None,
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
        if !matches!(self.screens.as_str(), "primary" | "secondary" | "all") {
            self.screens = "primary".to_string();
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
        if let Some(v) = obj.get("screens").and_then(|x| x.as_str()) {
            self.screens = v.to_string();
        }
        if let Some(v) = obj.get("secondary_x") {
            if v.is_null() {
                self.secondary_x = None;
            } else if let Some(n) = v.as_i64() {
                self.secondary_x = Some(n as i32);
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

/// Taskbars that should carry a strip. Without a second taskbar the main one always does, so
/// unplugging a display never makes the strip disappear.
#[cfg(any(windows, test))]
fn pick_trays(screens: &str, primary: Option<isize>, secondary: &[isize]) -> Vec<isize> {
    match screens {
        "secondary" if !secondary.is_empty() => secondary.to_vec(),
        "all" => primary.into_iter().chain(secondary.iter().copied()).collect(),
        _ => primary.into_iter().collect(),
    }
}

/// One taskbar in physical px; `free_right` is where its tray / clock begins.
#[cfg(any(windows, test))]
struct TrayGeom {
    is_primary: bool,
    free_right: i32,
    scale: f64,
    primary_scale: f64,
}

/// (x, min_x, max_x) of a strip `w` px wide.
#[cfg(any(windows, test))]
fn strip_x(cfg: &TaskbarConfig, g: &TrayGeom, w: i32) -> (i32, i32, i32) {
    let pad = (10.0 * g.scale).round() as i32;
    let min_x = pad;
    let max_x = (g.free_right - w - pad).max(min_x);
    let offset_px = (cfg.offset_x as f64 * g.scale).round() as i32;
    let x = match cfg.secondary_x.filter(|_| !g.is_primary) {
        Some(dragged) => dragged,
        None => {
            let base = match cfg.anchor.as_str() {
                // Place cleanly on the left taskbar area (default near x=160 logical if room)
                "left" => (160.0 * g.scale).round() as i32,
                "custom" if g.is_primary => cfg.custom_x.unwrap_or(max_x),
                "custom" => cfg.custom_x.map_or(max_x, |x| {
                    (x as f64 / g.primary_scale * g.scale).round() as i32
                }),
                _ => max_x,
            };
            base + offset_px
        }
    };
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
    use super::{pick_trays, strip_x, TaskbarConfig, TrayGeom};
    use crate::db::{self, TraySummary};
    use image::imageops::FilterType;
    use std::ffi::c_void;
    use std::path::{Path, PathBuf};
    use std::ptr::{null, null_mut};
    use std::sync::Arc;

    const BRAND_CLAUDE_PNG: &[u8] = include_bytes!("../assets/brand_claude.png");
    const BRAND_CODEX_PNG: &[u8] = include_bytes!("../assets/brand_codex.png");
    const BRAND_AG_PNG: &[u8] = include_bytes!("../assets/brand_antigravity.png");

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
        fn GdipSetTextRenderingHint(graphics: *mut c_void, hint: i32) -> i32;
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
        fn GdipCreateFontFamilyFromName(
            name: *const u16,
            collection: *mut c_void,
            family: *mut *mut c_void,
        ) -> i32;
        fn GdipDeleteFontFamily(family: *mut c_void) -> i32;
        fn GdipCreateFont(
            family: *mut c_void,
            em_size: f32,
            style: i32,
            unit: i32,
            font: *mut *mut c_void,
        ) -> i32;
        fn GdipDeleteFont(font: *mut c_void) -> i32;
        fn GdipCreateStringFormat(
            format_attributes: i32,
            language: u16,
            format: *mut *mut c_void,
        ) -> i32;
        fn GdipSetStringFormatAlign(format: *mut c_void, align: i32) -> i32;
        fn GdipSetStringFormatLineAlign(format: *mut c_void, align: i32) -> i32;
        fn GdipDeleteStringFormat(format: *mut c_void) -> i32;
        fn GdipDrawString(
            graphics: *mut c_void,
            string: *const u16,
            length: i32,
            font: *mut c_void,
            layout_rect: *const RectF,
            format: *mut c_void,
            brush: *mut c_void,
        ) -> i32;
    }

    const WS_POPUP: u32 = 0x8000_0000;
    const WS_CHILD: u32 = 0x4000_0000;
    const WS_VISIBLE: u32 = 0x1000_0000;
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
    const FONT_STYLE_REGULAR: i32 = 0;
    const FONT_STYLE_BOLD: i32 = 1;
    const LINE_CAP_ROUND: i32 = 2;
    const TME_LEAVE: u32 = 0x0000_0002;

    const WM_LBUTTONDOWN: u32 = 0x0201;
    const WM_LBUTTONUP: u32 = 0x0202;
    const WM_MOUSEMOVE: u32 = 0x0200;
    const WM_MOUSELEAVE: u32 = 0x02A3;
    const WM_RBUTTONUP: u32 = 0x0205;
    const WM_CAPTURECHANGED: u32 = 0x0215;
    const WM_NULL: u32 = 0x0000;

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
    const CMD_HIDE_TASKBAR: i32 = 106;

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

    #[derive(Clone, Copy, Default, PartialEq)]
    pub struct TaskbarMetrics {
        pub claude: Option<f64>,
        pub codex: Option<f64>,
        pub antigravity: Option<f64>,
        pub today_cost_usd: f64,
        pub today_tokens: u64,
        pub today_pure_tok_s: Option<f64>,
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

    pub struct TaskbarCallbacks {
        pub on_show: Arc<dyn Fn() + Send + Sync>,
        pub on_refresh: Arc<dyn Fn() + Send + Sync>,
        pub on_toggle_dock: Arc<dyn Fn() + Send + Sync>,
        pub on_config_changed: Arc<dyn Fn(TaskbarConfig) + Send + Sync>,
    }

    /// Clock area of a secondary taskbar, which has no `TrayNotifyWnd` to measure (logical px).
    const SECONDARY_CLOCK_W: f64 = 130.0;

    fn primary_tray() -> Option<isize> {
        let cls = wide("Shell_TrayWnd");
        Some(unsafe { FindWindowW(cls.as_ptr(), null()) }).filter(|h| *h != 0)
    }

    fn secondary_trays() -> Vec<isize> {
        let cls = wide("Shell_SecondaryTrayWnd");
        let next = |after: isize| {
            Some(unsafe { FindWindowExW(0, after, cls.as_ptr(), null()) }).filter(|h| *h != 0)
        };
        std::iter::successors(next(0), |h| next(*h)).collect()
    }

    fn tray_scale(tray: isize) -> f64 {
        let dpi = unsafe { GetDpiForWindow(tray) };
        if dpi >= 96 { dpi as f64 / 96.0 } else { 1.0 }
    }

    struct InnerState {
        hwnd: isize,
        tray_hwnd: isize,
        is_primary: bool,
        /// Inside `TrackPopupMenu`, whose nested message loop must not free or move this strip.
        menu_open: bool,
        painted: bool,
        db_path: PathBuf,
        usd_to_cny: f64,
        callbacks: Arc<TaskbarCallbacks>,
        config: TaskbarConfig,
        hovered: bool,
        tracking_mouse: bool,
        dragging: bool,
        drag_moved: bool,
        drag_start_cursor_x: i32,
        drag_start_x: i32,
        x: i32,
        w: i32,
        h: i32,
        scale: f64,
        data: TaskbarMetrics,
        mask_size: u32,
        masks: [BrandMask; 3],
    }

    impl InnerState {
        fn active_items(&self) -> Vec<DisplayItem> {
            let mut out = Vec::with_capacity(6);
            if self.config.show_claude {
                out.push(DisplayItem::Quota {
                    brand_idx: 0,
                    short_label: "Claude",
                    pct: self.data.claude,
                    brand_col_dark: (224, 139, 102),
                    brand_col_light: (201, 104, 68),
                });
            }
            if self.config.show_codex {
                out.push(DisplayItem::Quota {
                    brand_idx: 1,
                    short_label: "Codex",
                    pct: self.data.codex,
                    brand_col_dark: (226, 232, 240),
                    brand_col_light: (24, 30, 41),
                });
            }
            if self.config.show_antigravity {
                out.push(DisplayItem::Quota {
                    brand_idx: 2,
                    short_label: "Agy",
                    pct: self.data.antigravity,
                    brand_col_dark: (92, 155, 255),
                    brand_col_light: (37, 99, 235),
                });
            }
            if self.config.show_today_cost {
                out.push(DisplayItem::Stat {
                    label: "今日",
                    value: fmt_cny(self.data.today_cost_usd, self.usd_to_cny),
                });
            }
            if self.config.show_today_tokens {
                out.push(DisplayItem::Stat {
                    label: "用量",
                    value: fmt_tok(self.data.today_tokens),
                });
            }
            if self.config.show_speed {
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
            match self.config.font_scale.as_str() {
                "sm" => 0.88,
                "lg" => 1.12,
                _ => 1.0,
            }
        }

        fn compute_logical_width(&self) -> f64 {
            let items = self.active_items();
            let fm = self.font_mult() as f64;
            if self.config.style == "compact" {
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
                        DisplayItem::Quota { .. } => 56.0 * fm.clamp(0.92, 1.12),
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
                self.masks = [
                    BrandMask::decode(BRAND_CLAUDE_PNG, sz),
                    BrandMask::decode(BRAND_CODEX_PNG, sz),
                    BrandMask::decode(BRAND_AG_PNG, sz),
                ];
            }
        }

        fn compute_bounds_and_x(&self) -> (i32, i32, i32) {
            let mut tray_rc = Rect::default();
            unsafe {
                let _ = GetWindowRect(self.tray_hwnd, &mut tray_rc);
            }
            let tray_w = (tray_rc.right - tray_rc.left).max(800);
            let cls_notify = wide("TrayNotifyWnd");
            let notify_hwnd =
                unsafe { FindWindowExW(self.tray_hwnd, 0, cls_notify.as_ptr(), null()) };
            let mut nr = Rect::default();
            let free_right = if notify_hwnd != 0 && unsafe { GetWindowRect(notify_hwnd, &mut nr) } != 0
            {
                (nr.left - tray_rc.left).max(self.w + 16)
            } else if self.is_primary {
                tray_w - 300
            } else {
                tray_w - (SECONDARY_CLOCK_W * self.scale).round() as i32
            };
            let geom = TrayGeom {
                is_primary: self.is_primary,
                free_right,
                scale: self.scale,
                primary_scale: primary_tray().map_or(self.scale, tray_scale),
            };
            strip_x(&self.config, &geom, self.w)
        }

        fn layout_and_reposition(&mut self) {
            let mut tray_rc = Rect::default();
            unsafe {
                let _ = GetWindowRect(self.tray_hwnd, &mut tray_rc);
            }
            self.scale = tray_scale(self.tray_hwnd);
            self.h = (tray_rc.bottom - tray_rc.top).clamp(32, 128);
            self.w = (self.compute_logical_width() * self.scale).round() as i32;

            let (x, _, _) = self.compute_bounds_and_x();
            self.x = x;

            let flags = SWP_NOACTIVATE | SWP_SHOWWINDOW;
            unsafe {
                let _ = SetWindowPos(self.hwnd, HWND_TOP, self.x, 0, self.w, self.h, flags);
            }
        }

        fn save_dragged_position(&mut self) {
            if self.is_primary {
                self.config.anchor = "custom".to_string();
                self.config.offset_x = 0;
                self.config.custom_x = Some(self.x);
            } else {
                self.config.secondary_x = Some(self.x);
            }
            self.persist_config();
        }

        fn render(&mut self) {
            if !self.config.enabled || self.hwnd == 0 || self.w <= 0 || self.h <= 0 {
                return;
            }
            let w = self.w;
            let h = self.h;
            let scale = self.scale as f32;
            let fm = self.font_mult();
            let light = is_light_taskbar();
            let pal = ThemePalette::for_config(&self.config);
            let items = self.active_items();
            let icon_px = if self.config.style == "compact" {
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
                std::ptr::write_bytes(bits_ptr.cast::<u8>(), 0, byte_len);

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
                    let _ = GdipSetTextRenderingHint(gfx, 3);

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

                    let fam_name = wide("Segoe UI");
                    let mut family: *mut c_void = null_mut();
                    let _ = GdipCreateFontFamilyFromName(fam_name.as_ptr(), null_mut(), &mut family);
                    let mut fmt_left: *mut c_void = null_mut();
                    let mut fmt_right: *mut c_void = null_mut();
                    let mut fmt_center: *mut c_void = null_mut();
                    let _ = GdipCreateStringFormat(0, 0, &mut fmt_left);
                    let _ = GdipCreateStringFormat(0, 0, &mut fmt_right);
                    let _ = GdipCreateStringFormat(0, 0, &mut fmt_center);
                    if !fmt_left.is_null() {
                        let _ = GdipSetStringFormatAlign(fmt_left, 0);
                        let _ = GdipSetStringFormatLineAlign(fmt_left, 1);
                    }
                    if !fmt_right.is_null() {
                        let _ = GdipSetStringFormatAlign(fmt_right, 2);
                        let _ = GdipSetStringFormatLineAlign(fmt_right, 1);
                    }
                    if !fmt_center.is_null() {
                        let _ = GdipSetStringFormatAlign(fmt_center, 1);
                        let _ = GdipSetStringFormatLineAlign(fmt_center, 1);
                    }

                    let mut icon_draws: Vec<(usize, i32, i32, u8, u8, u8)> = Vec::new();

                    if self.config.style == "compact" {
                        // 2-row compact telemetry columns
                        let mut font_lbl: *mut c_void = null_mut();
                        let mut font_val: *mut c_void = null_mut();
                        if !family.is_null() {
                            let _ = GdipCreateFont(
                                family,
                                11.2 * scale * fm,
                                FONT_STYLE_REGULAR,
                                UNIT_PIXEL,
                                &mut font_lbl,
                            );
                            let _ = GdipCreateFont(
                                family,
                                11.4 * scale * fm,
                                FONT_STYLE_BOLD,
                                UNIT_PIXEL,
                                &mut font_val,
                            );
                        }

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

                            if !font_lbl.is_null() && !fmt_left.is_null() {
                                let wlbl = wide(label);
                                let lrc = RectF {
                                    x: label_x,
                                    y: ry,
                                    w: (col_w - (label_x - cx) - 24.0 * scale).max(26.0),
                                    h: row_h,
                                };
                                let mut br: *mut c_void = null_mut();
                                if GdipCreateSolidFill(base_lbl, &mut br) == 0 {
                                    let _ = GdipDrawString(
                                        gfx,
                                        wlbl.as_ptr(),
                                        (wlbl.len() - 1) as i32,
                                        font_lbl,
                                        &lrc,
                                        fmt_left,
                                        br,
                                    );
                                    let _ = GdipDeleteBrush(br);
                                }
                            }
                            if !font_val.is_null() && !fmt_right.is_null() {
                                let wval = wide(&value);
                                let vrc = RectF {
                                    x: cx + col_w * 0.42,
                                    y: ry,
                                    w: col_w * 0.58,
                                    h: row_h,
                                };
                                let mut br: *mut c_void = null_mut();
                                if GdipCreateSolidFill(val_col, &mut br) == 0 {
                                    let _ = GdipDrawString(
                                        gfx,
                                        wval.as_ptr(),
                                        (wval.len() - 1) as i32,
                                        font_val,
                                        &vrc,
                                        fmt_right,
                                        br,
                                    );
                                    let _ = GdipDeleteBrush(br);
                                }
                            }
                        }

                        if !font_lbl.is_null() {
                            let _ = GdipDeleteFont(font_lbl);
                        }
                        if !font_val.is_null() {
                            let _ = GdipDeleteFont(font_val);
                        }
                    } else {
                        // Brand-ring horizontal layout
                        let mut font_pct: *mut c_void = null_mut();
                        let mut font_sub: *mut c_void = null_mut();
                        if !family.is_null() {
                            let _ = GdipCreateFont(
                                family,
                                12.0 * scale * fm,
                                FONT_STYLE_BOLD,
                                UNIT_PIXEL,
                                &mut font_pct,
                            );
                            let _ = GdipCreateFont(
                                family,
                                9.6 * scale * fm,
                                FONT_STYLE_REGULAR,
                                UNIT_PIXEL,
                                &mut font_sub,
                            );
                        }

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
                        let unit_w = 56.0 * scale * fm.clamp(0.92, 1.12);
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

                                    if !font_pct.is_null() && !fmt_left.is_null() {
                                        let label = match pct {
                                            Some(p) => format!("{}%", p.round() as i32),
                                            None => "—".to_string(),
                                        };
                                        let wtxt = wide(&label);
                                        let tx = rx + ring_d + 4.0 * scale;
                                        let layout = RectF {
                                            x: tx,
                                            y: 0.0,
                                            w: (cur_x + unit_w - tx + 6.0 * scale).max(24.0),
                                            h: h as f32,
                                        };
                                        let mut tbr: *mut c_void = null_mut();
                                        if GdipCreateSolidFill(text_col, &mut tbr) == 0 {
                                            let _ = GdipDrawString(
                                                gfx,
                                                wtxt.as_ptr(),
                                                (wtxt.len() - 1) as i32,
                                                font_pct,
                                                &layout,
                                                fmt_left,
                                                tbr,
                                            );
                                            let _ = GdipDeleteBrush(tbr);
                                        }
                                    }
                                    cur_x += unit_w + gap_x;
                                }
                                DisplayItem::Stat { label, value } => {
                                    let lbl_col =
                                        if light { pal.label_light } else { pal.label_dark };
                                    let val_col =
                                        if light { pal.val_light } else { pal.val_dark };
                                    let top_h = (h as f32) * 0.42;
                                    if !font_sub.is_null() && !fmt_center.is_null() {
                                        let wlbl = wide(label);
                                        let lrc = RectF {
                                            x: cur_x,
                                            y: 4.0 * scale,
                                            w: stat_w,
                                            h: top_h,
                                        };
                                        let mut br: *mut c_void = null_mut();
                                        if GdipCreateSolidFill(lbl_col, &mut br) == 0 {
                                            let _ = GdipDrawString(
                                                gfx,
                                                wlbl.as_ptr(),
                                                (wlbl.len() - 1) as i32,
                                                font_sub,
                                                &lrc,
                                                fmt_center,
                                                br,
                                            );
                                            let _ = GdipDeleteBrush(br);
                                        }
                                    }
                                    if !font_pct.is_null() && !fmt_center.is_null() {
                                        let wval = wide(value);
                                        let vrc = RectF {
                                            x: cur_x,
                                            y: top_h + 1.0 * scale,
                                            w: stat_w,
                                            h: (h as f32) - top_h - 4.0 * scale,
                                        };
                                        let mut br: *mut c_void = null_mut();
                                        if GdipCreateSolidFill(val_col, &mut br) == 0 {
                                            let _ = GdipDrawString(
                                                gfx,
                                                wval.as_ptr(),
                                                (wval.len() - 1) as i32,
                                                font_pct,
                                                &vrc,
                                                fmt_center,
                                                br,
                                            );
                                            let _ = GdipDeleteBrush(br);
                                        }
                                    }
                                    cur_x += stat_w + gap_x;
                                }
                            }
                        }

                        if !font_pct.is_null() {
                            let _ = GdipDeleteFont(font_pct);
                        }
                        if !font_sub.is_null() {
                            let _ = GdipDeleteFont(font_sub);
                        }
                    }

                    if !fmt_left.is_null() {
                        let _ = GdipDeleteStringFormat(fmt_left);
                    }
                    if !fmt_right.is_null() {
                        let _ = GdipDeleteStringFormat(fmt_right);
                    }
                    if !fmt_center.is_null() {
                        let _ = GdipDeleteStringFormat(fmt_center);
                    }
                    if !family.is_null() {
                        let _ = GdipDeleteFontFamily(family);
                    }
                    let _ = GdipDeleteGraphics(gfx);
                    let _ = GdipDisposeImage(gbmp);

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

        fn persist_config(&self) {
            if let Ok(conn) = db::open_db(&self.db_path) {
                let _ = self.config.save(&conn);
            }
            (self.callbacks.on_config_changed)(self.config.clone());
        }

        fn show_context_menu(&mut self) {
            unsafe {
                let menu = CreatePopupMenu();
                if menu == 0 {
                    return;
                }
                let s_show = wide("打开主窗口 / 设置");
                let s_ref = wide("立即刷新额度");
                let s_style = wide(if self.config.style == "compact" {
                    "切回图标圆环样式"
                } else {
                    "切为双行紧凑样式"
                });
                let s_dock = wide("显示/隐藏边缘条");
                let s_reset = wide("恢复默认位置");
                let s_hide = wide("隐藏任务栏显示");
                let _ = AppendMenuW(menu, MF_STRING, CMD_SHOW as usize, s_show.as_ptr());
                let _ = AppendMenuW(menu, MF_STRING, CMD_REFRESH as usize, s_ref.as_ptr());
                let _ = AppendMenuW(menu, MF_SEPARATOR, 0, null());
                let _ = AppendMenuW(menu, MF_STRING, CMD_TOGGLE_STYLE as usize, s_style.as_ptr());
                let _ = AppendMenuW(menu, MF_STRING, CMD_TOGGLE_DOCK as usize, s_dock.as_ptr());
                let _ = AppendMenuW(menu, MF_STRING, CMD_RESET_POS as usize, s_reset.as_ptr());
                let _ = AppendMenuW(menu, MF_STRING, CMD_HIDE_TASKBAR as usize, s_hide.as_ptr());

                let mut pt = Point::default();
                let _ = GetCursorPos(&mut pt);
                let _ = SetForegroundWindow(self.hwnd);
                self.menu_open = true;
                let cmd = TrackPopupMenu(
                    menu,
                    TPM_RIGHTBUTTON | TPM_RETURNCMD | TPM_NONOTIFY,
                    pt.x,
                    pt.y,
                    0,
                    self.hwnd,
                    null(),
                );
                self.menu_open = false;
                let _ = PostMessageW(self.hwnd, WM_NULL, 0, 0);
                let _ = DestroyMenu(menu);

                match cmd {
                    CMD_SHOW => (self.callbacks.on_show)(),
                    CMD_REFRESH => (self.callbacks.on_refresh)(),
                    CMD_TOGGLE_STYLE => {
                        self.config.style = if self.config.style == "compact" {
                            "rings".to_string()
                        } else {
                            "compact".to_string()
                        };
                        self.persist_config();
                        self.layout_and_reposition();
                        self.render();
                    }
                    CMD_TOGGLE_DOCK => (self.callbacks.on_toggle_dock)(),
                    CMD_RESET_POS => {
                        if self.is_primary {
                            self.config.anchor = "right".to_string();
                            self.config.offset_x = 0;
                            self.config.custom_x = None;
                        } else {
                            self.config.secondary_x = None;
                        }
                        self.persist_config();
                        self.layout_and_reposition();
                        self.render();
                    }
                    CMD_HIDE_TASKBAR => {
                        self.config.enabled = false;
                        self.persist_config();
                        let _ = ShowWindow(self.hwnd, SW_HIDE);
                    }
                    _ => {}
                }
            }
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
                    st.render();
                }
                if st.dragging {
                    let mut pt = Point::default();
                    let _ = GetCursorPos(&mut pt);
                    let dx = pt.x - st.drag_start_cursor_x;
                    if !st.drag_moved && dx.abs() > 4 {
                        st.drag_moved = true;
                    }
                    if st.drag_moved {
                        let (_, min_x, max_x) = st.compute_bounds_and_x();
                        let next_x = (st.drag_start_x + dx).clamp(min_x, max_x);
                        if next_x != st.x {
                            st.x = next_x;
                            let _ = SetWindowPos(
                                hwnd,
                                HWND_TOP,
                                st.x,
                                0,
                                st.w,
                                st.h,
                                SWP_NOACTIVATE,
                            );
                        }
                    }
                }
                0
            }
            WM_MOUSELEAVE => {
                st.tracking_mouse = false;
                if st.hovered {
                    st.hovered = false;
                    st.render();
                }
                0
            }
            WM_LBUTTONDOWN => {
                let mut pt = Point::default();
                let _ = GetCursorPos(&mut pt);
                st.dragging = true;
                st.drag_moved = false;
                st.drag_start_cursor_x = pt.x;
                st.drag_start_x = st.x;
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
                        (st.callbacks.on_show)();
                    }
                }
                0
            }
            WM_CAPTURECHANGED => {
                if st.dragging {
                    if st.drag_moved {
                        st.save_dragged_position();
                    }
                    st.dragging = false;
                    st.drag_moved = false;
                }
                0
            }
            WM_RBUTTONUP => {
                st.show_context_menu();
                0
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }

    /// The strip on one taskbar. Owns its window, which keeps a pointer to `state`: hence the box.
    struct Strip {
        state: Box<InnerState>,
    }

    impl Strip {
        /// Creates the strip's window inside `tray_hwnd`; the caller lays it out and paints it.
        fn open(
            tray_hwnd: isize,
            is_primary: bool,
            db_path: &Path,
            usd_to_cny: f64,
            callbacks: Arc<TaskbarCallbacks>,
            config: TaskbarConfig,
            data: TaskbarMetrics,
        ) -> Option<Self> {
            unsafe {
                let hinst = GetModuleHandleW(null());
                let cls_name = wide("TokenLiteTaskbarMonitor");
                let wtitle = wide("Token Lite");
                let hwnd = CreateWindowExW(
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
                    hinst,
                    null_mut(),
                );
                if hwnd == 0 {
                    return None;
                }
                let child_style = WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS;
                let _ = SetWindowLongPtrW(hwnd, GWL_STYLE, child_style as isize);
                let _ = SetParent(hwnd, tray_hwnd);

                let mut state = Box::new(InnerState {
                    hwnd,
                    tray_hwnd,
                    is_primary,
                    menu_open: false,
                    painted: false,
                    db_path: db_path.to_path_buf(),
                    usd_to_cny,
                    callbacks,
                    config,
                    hovered: false,
                    tracking_mouse: false,
                    dragging: false,
                    drag_moved: false,
                    drag_start_cursor_x: 0,
                    drag_start_x: 0,
                    x: 0,
                    w: 200,
                    h: 48,
                    scale: 1.0,
                    data,
                    mask_size: 0,
                    masks: [
                        BrandMask::decode(BRAND_CLAUDE_PNG, 16),
                        BrandMask::decode(BRAND_CODEX_PNG, 16),
                        BrandMask::decode(BRAND_AG_PNG, 16),
                    ],
                });
                let ptr: *mut InnerState = &mut *state;
                let _ = SetWindowLongPtrW(hwnd, GWLP_USERDATA, ptr as isize);
                Some(Self { state })
            }
        }

        /// Windows destroys the strip together with its taskbar (display unplugged, Explorer restart).
        fn is_alive(&self) -> bool {
            let hwnd = self.state.hwnd;
            unsafe { IsWindow(hwnd) != 0 && GetParent(hwnd) == self.state.tray_hwnd }
        }
    }

    impl Drop for Strip {
        fn drop(&mut self) {
            let hwnd = self.state.hwnd;
            unsafe {
                if IsWindow(hwnd) != 0 {
                    let _ = SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                    let _ = DestroyWindow(hwnd);
                }
            }
        }
    }

    pub struct TaskbarWidget {
        gdip_token: usize,
        db_path: PathBuf,
        usd_to_cny: f64,
        callbacks: Arc<TaskbarCallbacks>,
        config: TaskbarConfig,
        data: TaskbarMetrics,
        strips: Vec<Strip>,
    }

    impl TaskbarWidget {
        pub fn create(
            db_path: &Path,
            usd_to_cny: f64,
            initial_config: TaskbarConfig,
            initial_data: TaskbarMetrics,
            callbacks: TaskbarCallbacks,
        ) -> Option<Self> {
            let mut token: usize = 0;
            unsafe {
                let input = GdiplusStartupInput {
                    gdiplus_version: 1,
                    debug_event_callback: null(),
                    suppress_background_thread: 0,
                    suppress_external_codecs: 0,
                };
                if GdiplusStartup(&mut token, &input, null_mut()) != 0 {
                    return None;
                }

                let cls_name = wide("TokenLiteTaskbarMonitor");
                let wc = WndClassExW {
                    cb_size: std::mem::size_of::<WndClassExW>() as u32,
                    style: CS_HREDRAW | CS_VREDRAW,
                    lpfn_wnd_proc: wnd_proc,
                    cb_cls_extra: 0,
                    cb_wnd_extra: 0,
                    h_instance: GetModuleHandleW(null()),
                    h_icon: 0,
                    h_cursor: LoadCursorW(0, IDC_ARROW as *const u16),
                    hbr_background: 0,
                    lpsz_menu_name: null(),
                    lpsz_class_name: cls_name.as_ptr(),
                    h_icon_sm: 0,
                };
                let _ = RegisterClassExW(&wc);
            }
            let mut widget = Self {
                gdip_token: token,
                db_path: db_path.to_path_buf(),
                usd_to_cny,
                callbacks: Arc::new(callbacks),
                config: initial_config.sanitized(),
                data: initial_data,
                strips: Vec::new(),
            };
            widget.refresh();
            Some(widget)
        }

        pub fn apply_config(&mut self, cfg: TaskbarConfig) {
            self.config = cfg.sanitized();
            self.refresh();
        }

        pub fn update_data(&mut self, data: TaskbarMetrics) {
            self.data = data;
            self.refresh();
        }

        pub fn sync_position(&mut self) {
            self.refresh();
        }

        /// Matches strips to the taskbars that exist right now, then moves / repaints what changed.
        fn refresh(&mut self) {
            let primary = primary_tray();
            let wanted = if self.config.enabled {
                pick_trays(&self.config.screens, primary, &secondary_trays())
            } else {
                Vec::new()
            };
            self.strips.retain(|s| {
                let st = &s.state;
                st.menu_open || (s.is_alive() && (st.dragging || wanted.contains(&st.tray_hwnd)))
            });
            for tray in wanted {
                if self.strips.iter().any(|s| s.state.tray_hwnd == tray) {
                    continue;
                }
                self.strips.extend(Strip::open(
                    tray,
                    primary == Some(tray),
                    &self.db_path,
                    self.usd_to_cny,
                    self.callbacks.clone(),
                    self.config.clone(),
                    self.data,
                ));
            }
            let idle = self.strips.iter_mut().map(|s| &mut s.state);
            for s in idle.filter(|s| !s.menu_open && !s.dragging) {
                let before = (s.x, s.w, s.h);
                let changed = !s.painted || s.config != self.config || s.data != self.data;
                s.config = self.config.clone();
                s.data = self.data;
                s.layout_and_reposition();
                if changed || before != (s.x, s.w, s.h) {
                    s.render();
                    s.painted = true;
                }
            }
        }
    }

    impl Drop for TaskbarWidget {
        fn drop(&mut self) {
            self.strips.clear();
            unsafe {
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
    use super::{pick_provider_quota, pick_trays, strip_x, TaskbarConfig, TrayGeom};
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
    fn a_strip_is_always_visible_whatever_displays_are_plugged_in() {
        const MAIN: isize = 1;
        for (screens, others, want) in [
            ("primary", vec![], vec![MAIN]),
            ("primary", vec![2, 3], vec![MAIN]),
            ("secondary", vec![], vec![MAIN]),
            ("secondary", vec![2, 3], vec![2, 3]),
            ("all", vec![], vec![MAIN]),
            ("all", vec![2, 3], vec![MAIN, 2, 3]),
        ] {
            assert_eq!(pick_trays(screens, Some(MAIN), &others), want, "{screens} {others:?}");
        }
        // Explorer restarting: nothing to attach to yet, and no crash.
        assert!(pick_trays("all", None, &[]).is_empty());
    }

    #[test]
    fn dragging_one_screen_never_moves_the_other() {
        // 2560px main taskbar at 150%, 1920px second taskbar at 100%.
        let main = TrayGeom { is_primary: true, free_right: 1934, scale: 1.5, primary_scale: 1.5 };
        let second = TrayGeom { is_primary: false, free_right: 1790, scale: 1.0, primary_scale: 1.5 };
        let mut cfg = TaskbarConfig::default();
        assert_eq!(strip_x(&cfg, &main, 330).0, 1934 - 330 - 15);
        assert_eq!(strip_x(&cfg, &second, 220).0, 1790 - 220 - 10);

        // Main dragged: the second screen mirrors it at the same visual distance.
        cfg.apply_patch(&json!({ "anchor": "custom", "custom_x": 450, "screens": "all" }));
        assert_eq!(strip_x(&cfg, &main, 330).0, 450);
        assert_eq!(strip_x(&cfg, &second, 220).0, 300);

        // Second dragged: it keeps its own spot, main stays, and nudging main no longer moves it.
        cfg.apply_patch(&json!({ "secondary_x": 900 }));
        assert_eq!(strip_x(&cfg, &main, 330).0, 450);
        assert_eq!(strip_x(&cfg, &second, 220).0, 900);
        cfg.apply_patch(&json!({ "offset_x": 40 }));
        assert_eq!(strip_x(&cfg, &main, 330).0, 450 + 60);
        assert_eq!(strip_x(&cfg, &second, 220).0, 900);

        // A spot beyond a narrower display is pulled back in; reset follows the main screen again.
        cfg.apply_patch(&json!({ "secondary_x": 5000 }));
        assert_eq!(strip_x(&cfg, &second, 220).0, 1790 - 220 - 10);
        cfg.apply_patch(&json!({ "anchor": "right", "offset_x": 0, "custom_x": null, "secondary_x": null }));
        assert_eq!(strip_x(&cfg, &second, 220).0, 1790 - 220 - 10);
    }

    #[test]
    fn settings_saved_before_multi_screen_support_still_load() {
        let old = r#"{"enabled":true,"style":"rings","anchor":"custom","custom_x":440,"font_scale":"lg"}"#;
        let cfg = serde_json::from_str::<TaskbarConfig>(old).unwrap().sanitized();
        assert_eq!((cfg.custom_x, cfg.screens.as_str(), cfg.secondary_x), (Some(440), "primary", None));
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
    }

    #[test]
    fn format_menubar_title_honors_enabled_items_and_quota_window() {
        let tray = crate::db::TraySummary {
            today_cost_usd: 25.0,
            today_tokens: 12_500_000,
            today_pure_tok_s: Some(218.4),
            quota_window: "weekly".to_string(),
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
