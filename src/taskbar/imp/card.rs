//! The card that opens above a strip while the pointer rests on it: a small click-through table.

use super::super::details::Group;
use super::text::{self, Align, Face, Line};
use super::*;
use crate::fade::{Fade, Timing};

const CLASS: &str = "TokenLiteStripCard";
const WS_EX_TOPMOST: u32 = 0x0000_0008;
const WS_EX_TRANSPARENT: u32 = 0x0000_0020;
const WS_EX_TOOLWINDOW: u32 = 0x0000_0080;
const WS_EX_NOACTIVATE: u32 = 0x0800_0000;
const HWND_TOPMOST: isize = -1;

// Logical px.
const FONT: f32 = 12.0;
const PAD_X: f32 = 11.0;
const PAD_Y: f32 = 7.0;
const ICON: f32 = 14.0;
const ICON_GAP: f32 = 8.0;
const COL_GAP: f32 = 12.0;
const ROW_H: f32 = 20.0;
const GROUP_GAP: f32 = 5.0;
/// Between card and taskbar, and to the edges of the display.
const MARGIN: f64 = 8.0;

/// A bitmap in memory, selected into its own device context.
struct Surface {
    size: (i32, i32),
    dc: isize,
    dib: isize,
    old: isize,
    bits: *mut u8,
}

impl Surface {
    fn new(w: i32, h: i32) -> Option<Self> {
        let info = BitmapInfo {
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
        unsafe {
            let dc = CreateCompatibleDC(0);
            let mut bits: *mut c_void = null_mut();
            let dib = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, 0, 0);
            if dib == 0 || bits.is_null() {
                let _ = DeleteDC(dc);
                return None;
            }
            let old = SelectObject(dc, dib);
            Some(Self { size: (w, h), dc, dib, old, bits: bits.cast() })
        }
    }

    /// Premultiplied BGRA.
    fn pixels(&mut self) -> &mut [u8] {
        let len = (self.size.0 * self.size.1 * 4) as usize;
        unsafe { std::slice::from_raw_parts_mut(self.bits, len) }
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            let _ = SelectObject(self.dc, self.old);
            let _ = DeleteObject(self.dib);
            let _ = DeleteDC(self.dc);
        }
    }
}

/// Same steps as the rings: red below 15 %, amber below 40 %.
fn low_color(pct: f64, light: bool) -> Option<u32> {
    let (r, g, b) = match (pct, light) {
        (p, true) if p < 15.0 => (198, 46, 46),
        (p, false) if p < 15.0 => (255, 140, 134),
        (p, true) if p < 40.0 => (162, 92, 10),
        (p, false) if p < 40.0 => (242, 206, 146),
        _ => return None,
    };
    Some(argb(255, r, g, b))
}

fn paint(groups: &[Group], scale: f32, light: bool) -> Option<Surface> {
    let s = |v: f32| (v * scale).round();
    let face = Face { px: FONT * scale, bold: false };
    let (back, edge, ink, soft) = if light {
        (argb(255, 249, 249, 250), argb(255, 208, 211, 216), argb(255, 27, 29, 33), argb(255, 84, 91, 102))
    } else {
        (argb(255, 43, 44, 48), argb(255, 74, 76, 82), argb(255, 245, 246, 248), argb(255, 184, 190, 199))
    };
    let pct_text = |p: Option<f64>| p.map_or_else(|| "—".to_string(), |p| format!("{}%", p.round()));
    let rows = || groups.iter().flat_map(|g| &g.rows);
    let widest = |all: &mut dyn Iterator<Item = f32>| all.fold(0.0, f32::max);
    let label_w = widest(&mut rows().map(|r| text::width(&r.label, face)));
    let pct_w = widest(&mut rows().map(|r| text::width(&pct_text(r.pct), face)));
    let text_w = widest(&mut rows().map(|r| text::width(&r.text, face)));
    let note_w = widest(&mut groups.iter().flat_map(|g| &g.note).map(|n| text::width(n, face)));
    let table_w = if rows().next().is_some() { label_w + pct_w + text_w + s(COL_GAP) * 2.0 } else { 0.0 };
    let left = s(PAD_X) + s(ICON) + s(ICON_GAP);
    let lines = groups.iter().map(|g| g.rows.len() + usize::from(g.note.is_some())).sum::<usize>();
    let gaps = s(GROUP_GAP) * groups.len().saturating_sub(1) as f32;
    let (w, h) = (left + table_w.max(note_w) + s(PAD_X), s(ROW_H) * lines as f32 + gaps + s(PAD_Y) * 2.0);

    let mut out = Vec::new();
    let mut icons = Vec::new();
    let mut y = s(PAD_Y);
    for g in groups {
        icons.push((g.icon, s(PAD_X) as i32, (y + (s(ROW_H) - s(ICON)) * 0.5).round() as i32));
        let mut put = |text: String, color, x: f32, w: f32, y: f32, align| {
            let at = RectF { x, y, w, h: s(ROW_H) };
            out.push(Line { text, face, color, at, align });
        };
        for r in &g.rows {
            let pct_x = left + label_w + s(COL_GAP);
            let pct_ink = r.pct.and_then(|p| low_color(p, light)).unwrap_or(ink);
            put(r.label.clone(), soft, left, label_w, y, Align::Left);
            put(pct_text(r.pct), pct_ink, pct_x, pct_w, y, Align::Right);
            put(r.text.clone(), soft, pct_x + pct_w + s(COL_GAP), text_w, y, Align::Left);
            y += s(ROW_H);
        }
        if let Some(note) = &g.note {
            put(note.clone(), soft, left, note_w, y, Align::Left);
            y += s(ROW_H);
        }
        y += s(GROUP_GAP);
    }

    let mut surface = Surface::new(w as i32, h as i32)?;
    let hair = scale.round().max(1.0);
    text::draw(surface.dc, surface.size, |f| {
        f.round_rect(RectF { x: 0.0, y: 0.0, w, h }, s(8.0), edge)?;
        let inside = RectF { x: hair, y: hair, w: w - hair * 2.0, h: h - hair * 2.0 };
        f.round_rect(inside, s(8.0) - hair, back)?;
        out.iter().try_for_each(|line| f.line(line))
    })
    .ok()?;
    let (size, rgb) = (surface.size, if light { (46, 52, 62) } else { (236, 239, 244) });
    for (icon, x, y) in icons {
        let mask = BrandMask::decode(RING_ICONS[icon], s(ICON) as u32);
        blend_mask_pargb(surface.pixels(), size, &mask, (x, y), rgb);
    }
    Some(surface)
}

unsafe extern "system" fn card_proc(hwnd: isize, msg: u32, wparam: usize, lparam: isize) -> isize {
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

fn create_window() -> isize {
    let class = wide(CLASS);
    unsafe {
        let hinst = GetModuleHandleW(null());
        let wc = WndClassExW {
            cb_size: std::mem::size_of::<WndClassExW>() as u32,
            style: 0,
            lpfn_wnd_proc: card_proc,
            cb_cls_extra: 0,
            cb_wnd_extra: 0,
            h_instance: hinst,
            h_icon: 0,
            h_cursor: LoadCursorW(0, IDC_ARROW as *const u16),
            hbr_background: 0,
            lpsz_menu_name: null(),
            lpsz_class_name: class.as_ptr(),
            h_icon_sm: 0,
        };
        let _ = RegisterClassExW(&wc);
        CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST,
            class.as_ptr(),
            class.as_ptr(),
            WS_POPUP,
            0,
            0,
            1,
            1,
            0,
            0,
            hinst,
            null_mut(),
        )
    }
}

fn blend_with(alpha: u8) -> BlendFunction {
    BlendFunction {
        blend_op: AC_SRC_OVER,
        blend_flags: 0,
        source_constant_alpha: alpha,
        alpha_format: AC_SRC_ALPHA,
    }
}

/// Changes only the opacity; what was painted stays.
fn set_alpha(hwnd: isize, alpha: u8) {
    let blend = blend_with(alpha);
    unsafe {
        let _ = UpdateLayeredWindow(hwnd, 0, null(), null(), 0, null(), 0, &blend, ULW_ALPHA);
    }
}

pub struct Card {
    hwnd: isize,
    fade: Fade,
    open: bool,
}

impl Card {
    pub fn new() -> Self {
        Self {
            hwnd: 0,
            fade: Fade::new(0, Timing { show_ms: 167, hide_ms: 120 }),
            open: false,
        }
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Opens above the strip window `over`, or repaints if it is open already.
    pub fn show(&mut self, over: isize, groups: &[Group], scale: f64) {
        if self.hwnd == 0 {
            self.hwnd = create_window();
        }
        let Some(surface) = paint(groups, scale as f32, is_light_taskbar()) else {
            return;
        };
        if self.hwnd == 0 {
            return;
        }
        let mut strip = Rect::default();
        unsafe {
            let _ = GetWindowRect(over, &mut strip);
        }
        let work = win_dock::screen_of_window(over).work;
        let margin = (MARGIN * scale).round() as i32;
        let (w, h) = surface.size;
        let max_x = (work.right - w - margin).max(work.left + margin);
        let x = ((strip.left + strip.right - w) / 2).clamp(work.left + margin, max_x);
        let above = strip.top - h - margin;
        let y = if above >= work.top { above } else { strip.bottom + margin };
        let blend = blend_with(self.fade.alpha());
        let (at, dims, origin) = (Point { x, y }, Size { cx: w, cy: h }, Point { x: 0, y: 0 });
        unsafe {
            let _ = UpdateLayeredWindow(
                self.hwnd, 0, &at, &dims, surface.dc, &origin, 0, &blend, ULW_ALPHA,
            );
            let flags = SWP_NOACTIVATE | SWP_SHOWWINDOW;
            let _ = SetWindowPos(self.hwnd, HWND_TOPMOST, x, y, w, h, flags);
        }
        if !self.open {
            self.open = true;
            let hwnd = self.hwnd;
            self.fade.to(255, move |a| set_alpha(hwnd, a), |_| {});
        }
    }

    /// Fades out; `gone` must bring its number to `finish_hide` on the window's thread.
    pub fn hide(&mut self, gone: impl FnOnce(u64) + Send + 'static) {
        if self.open {
            self.open = false;
            let hwnd = self.hwnd;
            self.fade.to(0, move |a| set_alpha(hwnd, a), gone);
        }
    }

    pub fn finish_hide(&self, run: u64) {
        if !self.open && self.fade.is_latest(run) {
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
        }
    }

    pub fn destroy(&mut self) {
        if self.hwnd != 0 {
            unsafe {
                let _ = DestroyWindow(self.hwnd);
            }
            self.hwnd = 0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::details::Row;
    use super::*;

    #[test]
    fn lines_share_a_baseline_with_or_without_chinese() {
        for scale in [1.0f32, 1.25, 1.5, 1.75, 2.0, 2.5] {
            // Lowest row with ink, looking from column `x` on.
            let bottom = |text: &str, x: usize| {
                let mut c = Surface::new(400, 60).unwrap();
                let face = Face { px: FONT * scale, bold: false };
                let at = RectF { x: 0.0, y: 0.0, w: 400.0, h: (ROW_H * scale).round() };
                let line = Line { text: text.into(), face, color: argb(255, 255, 255, 255), at, align: Align::Left };
                text::draw(c.dc, c.size, |f| f.line(&line)).unwrap();
                let px = c.pixels();
                (0..60).rev().find(|y| (x..400).any(|x| px[(y * 400 + x) * 4 + 3] > 120)).unwrap()
            };
            let digits = text::width("重置 ", Face { px: FONT * scale, bold: false }) as usize;
            assert_eq!(bottom("重置 80", digits), bottom("80", 0), "at {scale}");
        }
    }

    #[test]
    fn card_fits_its_text_and_paints_on_both_themes() {
        let row = |label: &str, pct, text: &str| Row { label: label.into(), pct, text: text.into() };
        let groups = |last: &str| {
            vec![
                Group { icon: 0, rows: vec![row("Claude 7 天", Some(80.0), "明天 15:00 重置"), row("Fable 7 天", Some(8.0), "明天 15:00 重置")], note: None },
                Group { icon: 1, rows: vec![row("Codex 7 天", Some(31.0), "周日 16:03 重置")], note: Some("12 分钟前更新".into()) },
                Group { icon: 2, rows: vec![row("Gemini 7 天", Some(41.0), "周五 11:09 重置"), row("Claude/GPT 5 小时", None, last)], note: None },
            ]
        };
        for light in [false, true] {
            let mut c = paint(&groups("还没用过"), 1.5, light).unwrap();
            let (w, h) = c.size;
            let px = c.pixels();
            let at = |x: i32, y: i32| &px[((y * w + x) * 4) as usize..][..4];
            assert_eq!((at(0, 0)[3], at(w / 2, h - 6)[3]), (0, 255), "round corners, solid inside");
            let back = at(w / 2, h - 6)[0];
            let clear = (12..h - 12).all(|y| at(w - 10, y)[0].abs_diff(back) < 30);
            assert!(clear, "text reaches the edge");
            if let Ok(dir) = std::env::var("CARD_PNG_DIR") {
                let rgba: Vec<u8> = px.chunks(4).flat_map(|p| [p[2], p[1], p[0], p[3]]).collect();
                image::save_buffer(format!("{dir}/card-{light}.png"), &rgba, w as u32, h as u32, image::ColorType::Rgba8).unwrap();
            }
            assert!(paint(&groups("12月30日 15:00 重置"), 1.5, light).unwrap().size.0 > w, "grows with its text");
        }
    }
}
