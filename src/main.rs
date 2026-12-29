//! Token Lite: lightweight local-first desktop usage & quota monitor.
//! Strictly read-only on all user AI logs; stores its own SQLite ledger in %LOCALAPPDATA%\token-lite\.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod db;
#[cfg(windows)]
mod fade;
mod limits;
mod parsers;
mod peripherals;
mod pricing;
mod proto;
mod server;
mod taskbar;
mod updater;

use anyhow::Result;
use rusqlite::Connection;
use serde_json::json;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tao::dpi::LogicalSize;
#[cfg(target_os = "macos")]
use tao::dpi::LogicalPosition;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder};
#[cfg(target_os = "macos")]
use tao::platform::macos::WindowBuilderExtMacOS;
#[cfg(windows)]
use tao::platform::windows::WindowBuilderExtWindows;
use tao::window::{Icon, ResizeDirection, WindowBuilder};

mod dock_common {
    use crate::db;
    use std::path::Path;

    pub const DOCK_VERT_W: f64 = 54.0;
    pub const DOCK_VERT_H: f64 = 206.0;
    pub const DOCK_FLOAT_W: f64 = 54.0;
    pub const DOCK_FLOAT_H: f64 = 190.0;
    pub const DOCK_TOP_W: f64 = 224.0;
    pub const DOCK_TOP_H: f64 = 42.0;

    pub fn logical_size_for_side(side: &str) -> (f64, f64) {
        match side {
            "top" => (DOCK_TOP_W, DOCK_TOP_H),
            "float" => (DOCK_FLOAT_W, DOCK_FLOAT_H),
            _ => (DOCK_VERT_W, DOCK_VERT_H),
        }
    }

    #[derive(Clone, Copy, Default)]
    pub struct DragState {
        pub active: bool,
        pub grab_rx: f64,
        pub grab_ry: f64,
        pub last_mode: &'static str,
    }

    pub fn load_saved_side(db_path: &Path) -> &'static str {
        match db::open_db(db_path)
            .ok()
            .and_then(|c| db::get_meta(&c, "dock_side"))
            .as_deref()
        {
            Some("left") => "left",
            Some("top") => "top",
            _ => "right",
        }
    }

    pub fn parse_ipc_coords(body: &str, prefix: &str) -> Option<Option<(i32, i32)>> {
        if body == prefix {
            return Some(None);
        }
        let rest = body.strip_prefix(prefix)?.strip_prefix(':')?;
        let (xs, ys) = rest.split_once(',')?;
        let x = xs.trim().parse::<i32>().ok()?;
        let y = ys.trim().parse::<i32>().ok()?;
        Some(Some((x, y)))
    }
}

#[cfg(windows)]
mod win_dock {
    use crate::db;
    use crate::dock_common::{load_saved_side, logical_size_for_side, DragState};
    use std::path::Path;
    use tao::platform::windows::WindowExtWindows;

    #[repr(C)]
    #[derive(Debug, Clone, Copy, Default, PartialEq)]
    pub struct Rect {
        pub left: i32,
        pub top: i32,
        pub right: i32,
        pub bottom: i32,
    }

    /// One display: its device name (`\\.\DISPLAY2`), usable area in physical px and DPI scale.
    #[derive(Debug, Clone, Default, PartialEq)]
    pub struct Screen {
        pub name: String,
        pub work: Rect,
        pub scale: f64,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct Point {
        x: i32,
        y: i32,
    }

    #[repr(C)]
    #[derive(Default)]
    struct MonitorInfoEx {
        cb_size: u32,
        rc_monitor: Rect,
        rc_work: Rect,
        dw_flags: u32,
        sz_device: [u16; 32],
    }

    type MonitorEnumProc = unsafe extern "system" fn(isize, isize, *mut Rect, isize) -> i32;

    #[link(name = "shcore")]
    extern "system" {
        fn GetDpiForMonitor(hmon: isize, kind: i32, dpi_x: *mut u32, dpi_y: *mut u32) -> i32;
    }

    #[link(name = "dwmapi")]
    extern "system" {
        fn DwmSetWindowAttribute(
            hwnd: isize,
            attr: u32,
            val: *const std::ffi::c_void,
            size: u32,
        ) -> i32;
    }

    #[link(name = "user32")]
    extern "system" {
        fn GetWindowRect(hwnd: isize, rect: *mut Rect) -> i32;
        fn SetWindowPos(
            hwnd: isize,
            insert_after: isize,
            x: i32,
            y: i32,
            cx: i32,
            cy: i32,
            flags: u32,
        ) -> i32;
        fn MonitorFromWindow(hwnd: isize, flags: u32) -> isize;
        fn MonitorFromPoint(pt: Point, flags: u32) -> isize;
        fn EnumDisplayMonitors(hdc: isize, clip: *const Rect, f: MonitorEnumProc, data: isize)
            -> i32;
        fn GetMonitorInfoW(hmon: isize, info: *mut MonitorInfoEx) -> i32;
        fn GetCursorPos(pt: *mut Point) -> i32;
        fn GetAsyncKeyState(vkey: i32) -> i16;
    }

    const HWND_TOPMOST: isize = -1;
    const SWP_NOACTIVATE: u32 = 0x0010;
    const SWP_SHOWWINDOW: u32 = 0x0040;
    const SWP_NOSIZE: u32 = 0x0001;
    const MONITOR_DEFAULTTOPRIMARY: u32 = 1;
    const MONITOR_DEFAULTTONEAREST: u32 = 2;
    const VK_LBUTTON: i32 = 0x01;
    const MDT_EFFECTIVE_DPI: i32 = 0;
    const DWMWA_USE_IMMERSIVE_DARK_MODE: u32 = 20;
    const DWMWA_WINDOW_CORNER_PREFERENCE: u32 = 33;
    const DWMWA_BORDER_COLOR: u32 = 34;
    const DWMWCP_DONOTROUND: u32 = 1;
    const DWMWCP_ROUND: u32 = 2;
    const DWMWA_COLOR_NONE: u32 = 0xFFFF_FFFE;

    fn screen_info(hmon: isize) -> Screen {
        let mut info = MonitorInfoEx {
            cb_size: std::mem::size_of::<MonitorInfoEx>() as u32,
            ..Default::default()
        };
        let (mut dpi, mut dpi_y) = (96u32, 96u32);
        unsafe {
            if hmon == 0 || GetMonitorInfoW(hmon, &mut info) == 0 {
                info.rc_work = Rect {
                    left: 0,
                    top: 0,
                    right: 1920,
                    bottom: 1040,
                };
            }
            let _ = GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dpi, &mut dpi_y);
        }
        let len = info.sz_device.iter().position(|c| *c == 0).unwrap_or(32);
        Screen {
            name: String::from_utf16_lossy(&info.sz_device[..len]),
            work: info.rc_work,
            scale: dpi.max(96) as f64 / 96.0,
        }
    }

    fn screen_at(pt: Point) -> Screen {
        screen_info(unsafe { MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST) })
    }

    pub fn screen_of_window(hwnd: isize) -> Screen {
        screen_info(unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) })
    }

    pub fn screen_name_at(x: i32, y: i32) -> String {
        screen_at(Point { x, y }).name
    }

    /// Every connected display; comparing two results tells whether the desktop layout changed.
    pub fn screens() -> Vec<Screen> {
        unsafe extern "system" fn collect(hmon: isize, _: isize, _: *mut Rect, out: isize) -> i32 {
            (*(out as *mut Vec<Screen>)).push(screen_info(hmon));
            1
        }
        let mut out: Vec<Screen> = Vec::new();
        let data = &mut out as *mut Vec<Screen> as isize;
        unsafe {
            let _ = EnumDisplayMonitors(0, std::ptr::null(), collect, data);
        }
        out
    }

    /// Moves and sizes the window. Entering a display with another DPI makes the window library
    /// rescale it mid-move, so repeat until the requested rectangle sticks.
    fn set_rect(hwnd: isize, (x, y, w, h): (i32, i32, i32, i32), flags: u32) {
        let want = Rect {
            left: x,
            top: y,
            right: x + w,
            bottom: y + h,
        };
        for _ in 0..3 {
            let mut got = Rect::default();
            unsafe {
                let _ = SetWindowPos(hwnd, HWND_TOPMOST, x, y, w, h, SWP_NOACTIVATE | flags);
                if GetWindowRect(hwnd, &mut got) == 0 || got == want {
                    return;
                }
            }
        }
    }

    pub fn apply_main_frame(window: &tao::window::Window) {
        let hwnd = window.hwnd();
        let light_val: u32 = 0;
        let round: u32 = DWMWCP_ROUND;
        // Subtle warm border matching --line (#d6d5d1 in COLORREF 0x00BBGGRR)
        let border_color: u32 = 0x00D1_D5D6;
        unsafe {
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                (&light_val as *const u32).cast(),
                4,
            );
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                (&round as *const u32).cast(),
                4,
            );
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_BORDER_COLOR,
                (&border_color as *const u32).cast(),
                4,
            );
        }
    }

    pub fn apply_transparent_frame(window: &tao::window::Window) {
        let hwnd = window.hwnd();
        let dark_val: u32 = 1;
        let no_round: u32 = DWMWCP_DONOTROUND;
        let no_border: u32 = DWMWA_COLOR_NONE;
        unsafe {
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                (&dark_val as *const u32).cast(),
                4,
            );
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                (&no_round as *const u32).cast(),
                4,
            );
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_BORDER_COLOR,
                (&no_border as *const u32).cast(),
                4,
            );
        }
    }

    /// Puts the dock back where it was last dropped. While that display is unplugged it stays on the
    /// main one, without forgetting its home. Does not change whether the dock is shown.
    pub fn place_saved(window: &tao::window::Window, db_path: &Path) -> &'static str {
        let saved = db::open_db(db_path)
            .ok()
            .and_then(|conn| db::get_meta(&conn, "dock_screen"));
        let Screen { work, scale, .. } = screens()
            .into_iter()
            .find(|s| Some(&s.name) == saved.as_ref())
            .unwrap_or_else(|| {
                screen_info(unsafe { MonitorFromPoint(Point::default(), MONITOR_DEFAULTTOPRIMARY) })
            });
        let side = load_saved_side(db_path);
        let ratio = db::open_db(db_path)
            .ok()
            .and_then(|conn| {
                db::get_meta(&conn, "dock_pos_ratio")
                    .or_else(|| db::get_meta(&conn, "dock_y_ratio"))
            })
            .and_then(|v| v.parse::<f64>().ok())
            .unwrap_or(if side == "top" { 0.5 } else { 0.42 })
            .clamp(0.0, 1.0);
        let (lw, lh) = logical_size_for_side(side);
        let phys_w = (lw * scale).round() as i32;
        let phys_h = (lh * scale).round() as i32;
        let pad = (10.0 * scale).round() as i32;
        let (x, y) = if side == "top" {
            let min_x = work.left + pad;
            let max_x = (work.right - phys_w - pad).max(min_x);
            let tx = (min_x as f64 + ((max_x - min_x) as f64) * ratio)
                .round()
                .clamp(min_x as f64, max_x as f64) as i32;
            (tx, work.top)
        } else {
            let tx = if side == "left" {
                work.left
            } else {
                (work.right - phys_w).max(work.left)
            };
            let min_y = work.top + pad;
            let max_y = (work.bottom - phys_h - pad).max(min_y);
            let ty = (min_y as f64 + ((max_y - min_y) as f64) * ratio)
                .round()
                .clamp(min_y as f64, max_y as f64) as i32;
            (tx, ty)
        };
        set_rect(window.hwnd(), (x, y, phys_w, phys_h), 0);
        side
    }

    pub fn move_to(window: &tao::window::Window, x: i32, y: i32) {
        let hwnd = window.hwnd();
        unsafe {
            let _ = SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                x,
                y,
                0,
                0,
                SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        }
    }

    pub fn snap_to_nearest_edge(window: &tao::window::Window, db_path: &Path) -> &'static str {
        let hwnd = window.hwnd();
        let mut rect = Rect::default();
        unsafe {
            if GetWindowRect(hwnd, &mut rect) == 0 {
                return "right";
            }
        }
        let Screen { name, work, scale } = screen_of_window(hwnd);
        let pad = (10.0 * scale).round() as i32;
        let center_x = (rect.left + rect.right) / 2;
        let center_y = (rect.top + rect.bottom) / 2;
        let d_left = (center_x - work.left).max(0);
        let d_right = (work.right - center_x).max(0);
        let d_top = (center_y - work.top).max(0);

        let side: &'static str = if d_top <= d_left && d_top <= d_right {
            "top"
        } else if d_left <= d_right {
            "left"
        } else {
            "right"
        };

        let (lw, lh) = logical_size_for_side(side);
        let target_w = (lw * scale).round() as i32;
        let target_h = (lh * scale).round() as i32;
        let (target_x, target_y, ratio) = if side == "top" {
            let min_x = work.left + pad;
            let max_x = (work.right - target_w - pad).max(min_x);
            let tx = (center_x - target_w / 2).clamp(min_x, max_x);
            let span = (max_x - min_x).max(1) as f64;
            (tx, work.top, ((tx - min_x) as f64 / span).clamp(0.0, 1.0))
        } else {
            let tx = if side == "left" {
                work.left
            } else {
                (work.right - target_w).max(work.left)
            };
            let min_y = work.top + pad;
            let max_y = (work.bottom - target_h - pad).max(min_y);
            let ty = (center_y - target_h / 2).clamp(min_y, max_y);
            let span = (max_y - min_y).max(1) as f64;
            (tx, ty, ((ty - min_y) as f64 / span).clamp(0.0, 1.0))
        };

        set_rect(hwnd, (target_x, target_y, target_w, target_h), SWP_SHOWWINDOW);
        if let Ok(conn) = db::open_db(db_path) {
            let _ = db::set_meta(&conn, "dock_screen", &name);
            let _ = db::set_meta(&conn, "dock_side", side);
            let _ = db::set_meta(&conn, "dock_pos_ratio", &format!("{ratio:.4}"));
        }
        side
    }

    pub fn drag_begin(window: &tao::window::Window, current_side: &'static str) -> DragState {
        let hwnd = window.hwnd();
        let mut rect = Rect::default();
        let mut pt = Point::default();
        unsafe {
            let _ = GetWindowRect(hwnd, &mut rect);
            let _ = GetCursorPos(&mut pt);
        }
        let w = (rect.right - rect.left).max(1) as f64;
        let h = (rect.bottom - rect.top).max(1) as f64;
        let rx = ((pt.x - rect.left) as f64 / w).clamp(0.2, 0.8);
        let ry = ((pt.y - rect.top) as f64 / h).clamp(0.2, 0.8);
        DragState {
            active: true,
            grab_rx: rx,
            grab_ry: ry,
            last_mode: current_side,
        }
    }

    /// Updates window position and live edge orientation while dragging.
    /// Returns `Some(mode)` when active (with current visual mode `"left"|"right"|"top"|"float"`),
    /// or `None` if the mouse button was released and caller should finish snapping.
    pub fn drag_step(
        window: &tao::window::Window,
        drag: &mut DragState,
        override_pt: Option<(i32, i32)>,
    ) -> Option<&'static str> {
        let hwnd = window.hwnd();
        let pt = if let Some((x, y)) = override_pt {
            Point { x, y }
        } else {
            unsafe {
                let pressed = (GetAsyncKeyState(VK_LBUTTON) as u16 & 0x8000) != 0;
                if !pressed {
                    drag.active = false;
                    return None;
                }
                let mut p = Point::default();
                let _ = GetCursorPos(&mut p);
                p
            }
        };

        // The display under the cursor, not the one the dock is on: otherwise it can never leave.
        let Screen { work, scale, .. } = screen_at(pt);
        let side_zone = (150.0 * scale).round() as i32;
        let top_zone = (130.0 * scale).round() as i32;

        let d_left = (pt.x - work.left).max(0);
        let d_right = (work.right - pt.x).max(0);
        let d_top = (pt.y - work.top).max(0);

        let mode: &'static str = if d_top <= top_zone && d_top <= d_left && d_top <= d_right {
            "top"
        } else if d_left <= side_zone && d_left <= d_right {
            "left"
        } else if d_right <= side_zone {
            "right"
        } else {
            "float"
        };

        let (lw, lh) = logical_size_for_side(mode);
        let target_w = (lw * scale).round() as i32;
        let target_h = (lh * scale).round() as i32;

        // Keep cursor smoothly anchored when morphing between horizontal top notch and vertical pill.
        let (rx, ry) = if (drag.last_mode == "top") != (mode == "top") {
            (0.5, 0.5)
        } else {
            (drag.grab_rx, drag.grab_ry)
        };
        let raw_x = pt.x - (target_w as f64 * rx).round() as i32;
        let raw_y = pt.y - (target_h as f64 * ry).round() as i32;

        let target_x = raw_x.clamp(work.left, (work.right - target_w).max(work.left));
        let target_y = raw_y.clamp(work.top, (work.bottom - target_h).max(work.top));
        drag.last_mode = mode;

        set_rect(hwnd, (target_x, target_y, target_w, target_h), SWP_SHOWWINDOW);
        Some(mode)
    }
}

#[cfg(not(windows))]
mod mac_dock {
    use crate::db;
    use crate::dock_common::{load_saved_side, logical_size_for_side, DragState};
    use std::path::Path;
    use tao::dpi::{LogicalSize, PhysicalPosition};

    #[derive(Clone, Copy)]
    struct WorkArea {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
        scale: f64,
    }

    fn work_area_for_window(window: &tao::window::Window) -> WorkArea {
        let scale = window.scale_factor();
        let top_inset = if cfg!(target_os = "macos") {
            (28.0 * scale).round() as i32
        } else {
            0
        };
        if let Some(mon) = window.current_monitor().or_else(|| window.primary_monitor()) {
            let pos = mon.position();
            let sz = mon.size();
            return WorkArea {
                left: pos.x,
                top: pos.y + top_inset,
                right: pos.x + sz.width as i32,
                bottom: pos.y + sz.height as i32,
                scale: mon.scale_factor(),
            };
        }
        WorkArea {
            left: 0,
            top: top_inset,
            right: (1440.0 * scale).round() as i32,
            bottom: (900.0 * scale).round() as i32,
            scale,
        }
    }

    pub fn place_initial(window: &tao::window::Window, db_path: &Path) -> &'static str {
        let work = work_area_for_window(window);
        let side = load_saved_side(db_path);
        let ratio = db::open_db(db_path)
            .ok()
            .and_then(|conn| {
                db::get_meta(&conn, "dock_pos_ratio")
                    .or_else(|| db::get_meta(&conn, "dock_y_ratio"))
            })
            .and_then(|v| v.parse::<f64>().ok())
            .unwrap_or(if side == "top" { 0.5 } else { 0.42 })
            .clamp(0.0, 1.0);
        let (lw, lh) = logical_size_for_side(side);
        let phys_w = (lw * work.scale).round() as i32;
        let phys_h = (lh * work.scale).round() as i32;
        let pad = (10.0 * work.scale).round() as i32;
        let (x, y) = if side == "top" {
            let min_x = work.left + pad;
            let max_x = (work.right - phys_w - pad).max(min_x);
            let tx = (min_x as f64 + ((max_x - min_x) as f64) * ratio)
                .round()
                .clamp(min_x as f64, max_x as f64) as i32;
            (tx, work.top)
        } else {
            let tx = if side == "left" {
                work.left
            } else {
                (work.right - phys_w).max(work.left)
            };
            let min_y = work.top + pad;
            let max_y = (work.bottom - phys_h - pad).max(min_y);
            let ty = (min_y as f64 + ((max_y - min_y) as f64) * ratio)
                .round()
                .clamp(min_y as f64, max_y as f64) as i32;
            (tx, ty)
        };
        window.set_inner_size(LogicalSize::new(lw, lh));
        window.set_outer_position(PhysicalPosition::new(x, y));
        side
    }

    pub fn move_to(window: &tao::window::Window, x: i32, y: i32) {
        window.set_outer_position(PhysicalPosition::new(x, y));
    }

    pub fn drag_begin(
        window: &tao::window::Window,
        current_side: &'static str,
        screen_logical: Option<(i32, i32)>,
    ) -> DragState {
        let scale = window.scale_factor();
        let (rx, ry) = if let (Some((sx, sy)), Ok(pos)) = (screen_logical, window.outer_position())
        {
            let sz = window.outer_size();
            let px = (sx as f64 * scale).round() as i32;
            let py = (sy as f64 * scale).round() as i32;
            let w = (sz.width.max(1)) as f64;
            let h = (sz.height.max(1)) as f64;
            (
                ((px - pos.x) as f64 / w).clamp(0.2, 0.8),
                ((py - pos.y) as f64 / h).clamp(0.2, 0.8),
            )
        } else {
            (0.5, 0.5)
        };
        DragState {
            active: true,
            grab_rx: rx,
            grab_ry: ry,
            last_mode: current_side,
        }
    }

    pub fn drag_step(
        window: &tao::window::Window,
        drag: &mut DragState,
        screen_logical: Option<(i32, i32)>,
    ) -> Option<&'static str> {
        let (sx, sy) = screen_logical?;
        let work = work_area_for_window(window);
        let px = (sx as f64 * work.scale).round() as i32;
        let py = (sy as f64 * work.scale).round() as i32;
        let side_zone = (150.0 * work.scale).round() as i32;
        let top_zone = (130.0 * work.scale).round() as i32;

        let d_left = (px - work.left).max(0);
        let d_right = (work.right - px).max(0);
        let d_top = (py - work.top).max(0);

        let mode: &'static str = if d_top <= top_zone && d_top <= d_left && d_top <= d_right {
            "top"
        } else if d_left <= side_zone && d_left <= d_right {
            "left"
        } else if d_right <= side_zone {
            "right"
        } else {
            "float"
        };

        let (lw, lh) = logical_size_for_side(mode);
        let target_w = (lw * work.scale).round() as i32;
        let target_h = (lh * work.scale).round() as i32;
        let (rx, ry) = if (drag.last_mode == "top") != (mode == "top") {
            (0.5, 0.5)
        } else {
            (drag.grab_rx, drag.grab_ry)
        };
        let raw_x = px - (target_w as f64 * rx).round() as i32;
        let raw_y = py - (target_h as f64 * ry).round() as i32;
        let tx = raw_x.clamp(work.left, (work.right - target_w).max(work.left));
        let ty = raw_y.clamp(work.top, (work.bottom - target_h).max(work.top));
        if drag.last_mode != mode {
            window.set_inner_size(LogicalSize::new(lw, lh));
        }
        drag.last_mode = mode;
        window.set_outer_position(PhysicalPosition::new(tx, ty));
        Some(mode)
    }

    pub fn snap_to_nearest_edge(window: &tao::window::Window, db_path: &Path) -> &'static str {
        let Ok(pos) = window.outer_position() else {
            return "right";
        };
        let sz = window.outer_size();
        let work = work_area_for_window(window);
        let pad = (10.0 * work.scale).round() as i32;
        let center_x = pos.x + (sz.width as i32) / 2;
        let center_y = pos.y + (sz.height as i32) / 2;
        let d_left = (center_x - work.left).max(0);
        let d_right = (work.right - center_x).max(0);
        let d_top = (center_y - work.top).max(0);

        let side: &'static str = if d_top <= d_left && d_top <= d_right {
            "top"
        } else if d_left <= d_right {
            "left"
        } else {
            "right"
        };

        let (lw, lh) = logical_size_for_side(side);
        let target_w = (lw * work.scale).round() as i32;
        let target_h = (lh * work.scale).round() as i32;
        let (tx, ty, ratio) = if side == "top" {
            let min_x = work.left + pad;
            let max_x = (work.right - target_w - pad).max(min_x);
            let tx = (center_x - target_w / 2).clamp(min_x, max_x);
            let span = (max_x - min_x).max(1) as f64;
            (tx, work.top, ((tx - min_x) as f64 / span).clamp(0.0, 1.0))
        } else {
            let tx = if side == "left" {
                work.left
            } else {
                (work.right - target_w).max(work.left)
            };
            let min_y = work.top + pad;
            let max_y = (work.bottom - target_h - pad).max(min_y);
            let ty = (center_y - target_h / 2).clamp(min_y, max_y);
            let span = (max_y - min_y).max(1) as f64;
            (tx, ty, ((ty - min_y) as f64 / span).clamp(0.0, 1.0))
        };

        window.set_inner_size(LogicalSize::new(lw, lh));
        window.set_outer_position(PhysicalPosition::new(tx, ty));
        if let Ok(conn) = db::open_db(db_path) {
            let _ = db::set_meta(&conn, "dock_side", side);
            let _ = db::set_meta(&conn, "dock_pos_ratio", &format!("{ratio:.4}"));
        }
        side
    }
}
use tray_icon::menu::{Menu, MenuEvent, MenuItem};
use tray_icon::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
#[cfg(windows)]
use wry::{ScrollBarStyle, WebViewBuilderExtWindows};
use wry::{WebContext, WebViewBuilder};

const DEFAULT_PORT: u16 = 47821;
const USD_TO_CNY: f64 = 7.2;

const INDEX_HTML: &str = include_str!("../ui/index.html");
const STYLES_CSS: &str = include_str!("../ui/styles.css");
const APP_JS: &str = include_str!("../ui/app.js");
const DOCK_HTML: &str = include_str!("../ui/dock.html");
const ICON_PNG: &[u8] = include_bytes!("../assets/icon.png");

fn load_icon_rgba() -> Option<(Vec<u8>, u32, u32)> {
    let img = image::load_from_memory(ICON_PNG).ok()?.to_rgba8();
    let (w, h) = img.dimensions();
    Some((img.into_raw(), w, h))
}

#[derive(Debug)]
enum UserEvent {
    Show,
    #[cfg(windows)]
    ToggleMain,
    #[cfg(windows)]
    MainFaded(u64),
    WinDrag,
    WinResizeNorth,
    WinMinimize,
    WinToggleMax,
    WinClose,
    ToggleDock,
    DockDragBegin(Option<(i32, i32)>),
    DockDragMove(Option<(i32, i32)>),
    DockDragEnd,
    SnapDock,
    MoveDock(i32, i32),
    PreviewDock(i32, i32),
    UpdateTaskbarData,
    ApplyTaskbarConfig(taskbar::TaskbarConfig),
    #[cfg(windows)]
    NotifyUiTaskbarSync,
    NotifyUiUpdate,
    SyncTaskbarPos,
    ToggleTaskbar,
    UpdateTray(String),
    Menu(MenuEvent),
    Tray(TrayIconEvent),
    Quit,
}

struct CliArgs {
    scan_only: bool,
    fetch_limits: bool,
    no_gui: bool,
    no_scan: bool,
    after_update: bool,
    data_dir: Option<PathBuf>,
    port: u16,
    out_path: Option<PathBuf>,
}

fn parse_args() -> CliArgs {
    let mut out = CliArgs {
        scan_only: false,
        fetch_limits: false,
        no_gui: false,
        no_scan: false,
        after_update: false,
        data_dir: None,
        port: DEFAULT_PORT,
        out_path: None,
    };
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--scan-only" => out.scan_only = true,
            "--fetch-limits" => out.fetch_limits = true,
            "--no-gui" => out.no_gui = true,
            "--no-scan" => out.no_scan = true,
            "--after-update" => out.after_update = true,
            "--data-dir" => {
                if let Some(v) = args.next() {
                    out.data_dir = Some(PathBuf::from(v));
                }
            }
            "--port" => {
                if let Some(v) = args.next() {
                    if let Ok(p) = v.parse() {
                        out.port = p;
                    }
                }
            }
            "--out" => {
                if let Some(v) = args.next() {
                    out.out_path = Some(PathBuf::from(v));
                }
            }
            _ => {}
        }
    }
    out
}

fn default_data_dir() -> PathBuf {
    #[cfg(windows)]
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        return PathBuf::from(local).join("token-lite");
    }
    #[cfg(target_os = "macos")]
    if let Some(home) = parsers::home_dir() {
        return home
            .join("Library")
            .join("Application Support")
            .join("token-lite");
    }
    if let Some(xdg) = std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()) {
        return PathBuf::from(xdg).join("token-lite");
    }
    if let Some(home) = parsers::home_dir() {
        home.join(".token-lite")
    } else {
        PathBuf::from(".token-lite")
    }
}

struct AppState {
    db_path: PathBuf,
    scanning: AtomicBool,
    limits_refreshing: AtomicBool,
    update_checking: AtomicBool,
    update_applying: AtomicBool,
    dock_visible: AtomicBool,
    dock_side: Mutex<&'static str>,
    taskbar_config: Mutex<taskbar::TaskbarConfig>,
    peripherals: Arc<peripherals::Monitor>,
    update_state: Mutex<updater::UpdateStatus>,
    last_error: Mutex<Option<String>>,
    last_stats: Mutex<Option<parsers::ScanStats>>,
    notify_show: Arc<dyn Fn() + Send + Sync>,
    notify_toggle_dock: Arc<dyn Fn() + Send + Sync>,
    notify_dock_snap: Arc<dyn Fn() + Send + Sync>,
    notify_dock_move: Arc<dyn Fn(i32, i32) + Send + Sync>,
    notify_dock_preview: Arc<dyn Fn(i32, i32) + Send + Sync>,
    notify_taskbar_data: Arc<dyn Fn() + Send + Sync>,
    notify_taskbar_config: Arc<dyn Fn(taskbar::TaskbarConfig) + Send + Sync>,
    notify_toggle_taskbar: Arc<dyn Fn() + Send + Sync>,
    notify_update_ui: Arc<dyn Fn() + Send + Sync>,
    notify_tray: Arc<dyn Fn(String) + Send + Sync>,
    notify_quit: Arc<dyn Fn() + Send + Sync>,
}

impl AppState {
    fn open_conn(&self) -> Result<Connection> {
        db::open_db(&self.db_path)
    }

    fn format_tooltip(&self) -> String {
        let Ok(conn) = self.open_conn() else {
            return "Token Lite".to_string();
        };
        let t = db::query_tray_summary(&conn);
        let cny = t.today_cost_usd * USD_TO_CNY;
        let tok = format_compact_tokens(t.today_tokens);
        format!("Token Lite · 今日 ¥{cny:.2} · {tok} tokens")
    }

    fn trigger_scan(self: &Arc<Self>) -> bool {
        if self.scanning.swap(true, Ordering::SeqCst) {
            return false;
        }
        let st = self.clone();
        std::thread::spawn(move || {
            let res = (|| -> Result<parsers::ScanStats> {
                let mut conn = st.open_conn()?;
                let pricing = pricing::PricingTable::load(&conn)?;
                parsers::run_scan(&mut conn, &pricing)
            })();
            match res {
                Ok(stats) => {
                    *st.last_stats.lock().unwrap() = Some(stats);
                    *st.last_error.lock().unwrap() = None;
                }
                Err(err) => {
                    *st.last_error.lock().unwrap() = Some(err.to_string());
                }
            }
            st.scanning.store(false, Ordering::SeqCst);
            let tip = st.format_tooltip();
            (st.notify_tray)(tip);
            (st.notify_taskbar_data)();
        });
        true
    }

    fn trigger_limits_refresh(self: &Arc<Self>, manual: bool) -> bool {
        if self.limits_refreshing.swap(true, Ordering::SeqCst) {
            return false;
        }
        let st = self.clone();
        std::thread::spawn(move || {
            if let Ok(conn) = st.open_conn() {
                limits::refresh(&conn, manual);
            }
            st.limits_refreshing.store(false, Ordering::SeqCst);
            (st.notify_taskbar_data)();
        });
        true
    }

    fn trigger_update_check(self: &Arc<Self>, manual: bool) -> bool {
        if self.update_applying.load(Ordering::SeqCst) {
            return false;
        }
        if self.update_checking.swap(true, Ordering::SeqCst) {
            return false;
        }
        if manual {
            let mut u = self.update_state.lock().unwrap();
            u.status = "checking".to_string();
            u.message = None;
            u.ignored_version = None;
            if let Ok(conn) = self.open_conn() {
                let _ = db::set_meta(&conn, "ignored_update_version", "");
            }
            drop(u);
            (self.notify_update_ui)();
        }
        let st = self.clone();
        std::thread::spawn(move || {
            let res = updater::fetch_latest_release(None);
            let now = updater::now_ms();
            let mut u = st.update_state.lock().unwrap();
            u.checked_at_ms = Some(now);
            match res {
                Ok(info) => {
                    u.latest_version = Some(info.version.clone());
                    u.release_url = Some(info.release_url);
                    u.download_url = Some(info.download_url);
                    u.checksum_url = Some(info.checksum_url);
                    u.release_notes = Some(info.release_notes);
                    u.published_at = info.published_at;
                    u.asset_size = info.asset_size;
                    u.message = None;
                    if updater::is_newer_version(&u.current_version, &info.version) {
                        u.status = "available".to_string();
                    } else {
                        u.status = "up_to_date".to_string();
                    }
                }
                Err(err) => {
                    if manual {
                        u.status = "error".to_string();
                        u.message = Some(err.to_string());
                    } else if u.status == "checking" {
                        u.status = "idle".to_string();
                    }
                }
            }
            drop(u);
            st.update_checking.store(false, Ordering::SeqCst);
            (st.notify_update_ui)();
        });
        true
    }

    fn trigger_update_apply(self: &Arc<Self>) -> Result<(), String> {
        let (dl_url, cs_url, can_self) = {
            let u = self.update_state.lock().unwrap();
            if u.status != "available" && u.status != "error" {
                return Err("当前没有可安装的更新".to_string());
            }
            let Some(dl) = u.download_url.clone() else {
                return Err("缺少新版下载地址".to_string());
            };
            let Some(cs) = u.checksum_url.clone() else {
                return Err("缺少 SHA-256 校验文件地址".to_string());
            };
            (dl, cs, u.can_self_update)
        };
        if !can_self {
            return Err("当前程序目录无写入权限，请点击前往下载页手动替换".to_string());
        }
        if self.update_applying.swap(true, Ordering::SeqCst) {
            return Err("正在更新中，请稍候".to_string());
        }
        {
            let mut u = self.update_state.lock().unwrap();
            u.status = "downloading".to_string();
            u.message = None;
        }
        (self.notify_update_ui)();

        let st = self.clone();
        std::thread::spawn(move || {
            let res = (|| -> Result<()> {
                let exe_path = std::env::current_exe()?;
                let (staged_new, _) = updater::staged_paths_for(&exe_path);
                updater::download_and_verify(&dl_url, &cs_url, &staged_new)?;
                {
                    let mut u = st.update_state.lock().unwrap();
                    u.status = "applying".to_string();
                }
                (st.notify_update_ui)();
                updater::swap_binary_atomically(&exe_path, &staged_new)?;
                {
                    let mut u = st.update_state.lock().unwrap();
                    u.status = "restarting".to_string();
                }
                (st.notify_update_ui)();
                updater::spawn_updated_exe(&exe_path)?;
                Ok(())
            })();

            match res {
                Ok(()) => {
                    std::thread::sleep(Duration::from_millis(250));
                    (st.notify_quit)();
                }
                Err(err) => {
                    {
                        let mut u = st.update_state.lock().unwrap();
                        u.status = "error".to_string();
                        u.message = Some(err.to_string());
                    }
                    st.update_applying.store(false, Ordering::SeqCst);
                    (st.notify_update_ui)();
                }
            }
        });
        Ok(())
    }
}

/// Starts watching keyboard and mouse levels; `notify` runs after a change has been saved.
fn watch_peripherals(
    db_path: &Path,
    notify: impl Fn() + Send + Sync + 'static,
) -> Arc<peripherals::Monitor> {
    let known = db::open_db(db_path)
        .map(|conn| peripherals::load(&conn))
        .unwrap_or_default();
    let path = db_path.to_path_buf();
    let monitor = Arc::new(peripherals::Monitor::new(
        known,
        Box::new(move |items| {
            if let Ok(conn) = db::open_db(&path) {
                let _ = peripherals::save(&conn, items);
            }
            notify();
        }),
    ));
    #[cfg(windows)]
    monitor.start();
    monitor
}

fn format_compact_tokens(n: u64) -> String {
    if n >= 1_000_000_000 {
        format!("{:.2}B", n as f64 / 1e9)
    } else if n >= 1_000_000 {
        format!("{:.2}M", n as f64 / 1e6)
    } else if n >= 1_000 {
        format!("{:.1}K", n as f64 / 1e3)
    } else {
        n.to_string()
    }
}

fn handle_request(st: &Arc<AppState>, req: &server::Request) -> server::Response {
    match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/") | ("GET", "/index.html") => {
            server::Response::text(200, "text/html; charset=utf-8", INDEX_HTML.as_bytes())
        }
        ("GET", "/styles.css") => {
            server::Response::text(200, "text/css; charset=utf-8", STYLES_CSS.as_bytes())
        }
        ("GET", "/app.js") => server::Response::text(
            200,
            "application/javascript; charset=utf-8",
            APP_JS.as_bytes(),
        ),
        ("GET", "/dock") => {
            server::Response::text(200, "text/html; charset=utf-8", DOCK_HTML.as_bytes())
        }
        ("GET", "/icon.png") => server::Response::text(200, "image/png", ICON_PNG),
        ("GET", "/api/status") => {
            let err = st.last_error.lock().unwrap().clone();
            let stats = st.last_stats.lock().unwrap().clone();
            let tb_enabled = st.taskbar_config.lock().unwrap().enabled;
            server::Response::json(&json!({
                "version": updater::CURRENT_VERSION,
                "platform": if cfg!(target_os = "macos") {
                    "macos"
                } else if cfg!(windows) {
                    "windows"
                } else {
                    "linux"
                },
                "scanning": st.scanning.load(Ordering::SeqCst),
                "limits_refreshing": st.limits_refreshing.load(Ordering::SeqCst),
                "dock_visible": st.dock_visible.load(Ordering::SeqCst),
                "taskbar_enabled": tb_enabled,
                "usd_to_cny": USD_TO_CNY,
                "last_error": err,
                "last_stats": stats,
            }))
        }
        ("GET", "/api/overview") => {
            let period = req
                .query
                .get("period")
                .map(String::as_str)
                .unwrap_or("today");
            match st
                .open_conn()
                .and_then(|conn| db::query_overview(&conn, period))
            {
                Ok(ov) => server::Response::json(&ov),
                Err(e) => server::Response::err(500, &e.to_string()),
            }
        }
        ("GET", "/api/sessions") => {
            let period = req.query.get("period").map(String::as_str).unwrap_or("all");
            let client = req.query.get("client").map(String::as_str).unwrap_or("all");
            let q = req.query.get("q").map(String::as_str).unwrap_or("");
            let sort = req
                .query
                .get("sort")
                .map(String::as_str)
                .unwrap_or("recent");
            let page = req
                .query
                .get("page")
                .and_then(|s| s.parse().ok())
                .unwrap_or(1);
            let page_size = req
                .query
                .get("page_size")
                .and_then(|s| s.parse().ok())
                .unwrap_or(50);
            let include_subagents = req
                .query
                .get("include_subagents")
                .is_some_and(|v| v == "1" || v == "true");
            match st.open_conn().and_then(|conn| {
                db::query_sessions(
                    &conn,
                    &db::SessionQuery {
                        period,
                        client_filter: client,
                        query: q,
                        sort,
                        page,
                        page_size,
                        include_subagents,
                    },
                )
            }) {
                Ok(res) => server::Response::json(&res),
                Err(e) => server::Response::err(500, &e.to_string()),
            }
        }
        ("GET", "/api/session/children") => {
            let client = req.query.get("client").map(String::as_str).unwrap_or("");
            let sid = req.query.get("session_id").map(String::as_str).unwrap_or("");
            let period = req.query.get("period").map(String::as_str).unwrap_or("all");
            match st
                .open_conn()
                .and_then(|conn| db::query_session_children(&conn, client, sid, period))
            {
                Ok(items) => server::Response::json(&json!({ "items": items })),
                Err(e) => server::Response::err(500, &e.to_string()),
            }
        }
        ("GET", "/api/projects") => {
            let period = req.query.get("period").map(String::as_str).unwrap_or("all");
            match st
                .open_conn()
                .and_then(|conn| db::query_projects(&conn, period))
            {
                Ok(items) => server::Response::json(&json!({ "period": period, "items": items })),
                Err(e) => server::Response::err(500, &e.to_string()),
            }
        }
        ("GET", "/api/limits") => match st.open_conn() {
            Ok(conn) => server::Response::json(&json!({
                "items": db::load_limits(&conn),
                "refreshing": st.limits_refreshing.load(Ordering::SeqCst),
            })),
            Err(e) => server::Response::err(500, &e.to_string()),
        },
        ("GET", "/api/tray") => match st.open_conn() {
            Ok(conn) => {
                let mut summary = db::query_tray_summary(&conn);
                summary.quota_window = st.taskbar_config.lock().unwrap().quota_window.clone();
                server::Response::json(&summary)
            }
            Err(e) => server::Response::err(500, &e.to_string()),
        },
        ("GET", "/api/peripherals") => {
            #[cfg(windows)]
            if req.query.contains_key("fresh") {
                st.peripherals.poll(Duration::from_secs(4));
            }
            server::Response::json(&json!({ "items": st.peripherals.snapshot() }))
        }
        ("POST", "/api/refresh") => {
            let started = st.trigger_scan();
            server::Response::json(&json!({
                "started": started,
                "scanning": st.scanning.load(Ordering::SeqCst),
            }))
        }
        ("POST", "/api/limits/refresh") => {
            let started = st.trigger_limits_refresh(true);
            server::Response::json(&json!({
                "started": started,
                "refreshing": st.limits_refreshing.load(Ordering::SeqCst),
            }))
        }
        ("GET", "/api/taskbar/config") => {
            let cfg = st.taskbar_config.lock().unwrap().clone();
            server::Response::json(&cfg)
        }
        ("POST", "/api/taskbar/config") => {
            match serde_json::from_slice::<serde_json::Value>(&req.body) {
                Ok(patch) => {
                    let cfg = {
                        let mut cur = st.taskbar_config.lock().unwrap();
                        cur.apply_patch(&patch);
                        cur.clone()
                    };
                    if let Ok(conn) = st.open_conn() {
                        let _ = cfg.save(&conn);
                    }
                    (st.notify_taskbar_config)(cfg.clone());
                    server::Response::json(&cfg)
                }
                Err(e) => server::Response::err(400, &format!("invalid config: {e}")),
            }
        }
        ("POST", "/api/taskbar/toggle") => {
            (st.notify_toggle_taskbar)();
            let cur = !st.taskbar_config.lock().unwrap().enabled;
            server::Response::json(&json!({ "ok": true, "enabled": cur }))
        }
        ("GET", "/api/dock/side") => {
            let side = *st.dock_side.lock().unwrap();
            server::Response::json(&json!({ "side": side }))
        }
        ("POST", "/api/dock/toggle") => {
            (st.notify_toggle_dock)();
            server::Response::json(&json!({ "ok": true }))
        }
        ("POST", "/api/dock/snap") => {
            (st.notify_dock_snap)();
            server::Response::json(&json!({ "ok": true }))
        }
        ("POST", "/api/dock/move") => {
            let x = req.query.get("x").and_then(|s| s.parse::<i32>().ok());
            let y = req.query.get("y").and_then(|s| s.parse::<i32>().ok());
            if let (Some(px), Some(py)) = (x, y) {
                (st.notify_dock_move)(px, py);
                server::Response::json(&json!({ "ok": true, "x": px, "y": py }))
            } else {
                server::Response::err(400, "missing x/y")
            }
        }
        ("POST", "/api/dock/preview") => {
            let x = req.query.get("x").and_then(|s| s.parse::<i32>().ok());
            let y = req.query.get("y").and_then(|s| s.parse::<i32>().ok());
            if let (Some(px), Some(py)) = (x, y) {
                (st.notify_dock_preview)(px, py);
                server::Response::json(&json!({ "ok": true, "x": px, "y": py }))
            } else {
                server::Response::err(400, "missing x/y")
            }
        }
        ("GET", "/api/update/status") => {
            let u = st.update_state.lock().unwrap().clone();
            server::Response::json(&u)
        }
        ("POST", "/api/update/check") => {
            let started = st.trigger_update_check(true);
            let u = st.update_state.lock().unwrap().clone();
            server::Response::json(&json!({ "started": started, "update": u }))
        }
        ("POST", "/api/update/apply") => match st.trigger_update_apply() {
            Ok(()) => {
                let u = st.update_state.lock().unwrap().clone();
                server::Response::json(&json!({ "ok": true, "update": u }))
            }
            Err(msg) => server::Response::err(400, &msg),
        },
        ("POST", "/api/update/ignore") => {
            let mut u = st.update_state.lock().unwrap();
            if let Some(v) = u.latest_version.clone() {
                u.ignored_version = Some(v.clone());
                if let Ok(conn) = st.open_conn() {
                    let _ = db::set_meta(&conn, "ignored_update_version", &v);
                }
            }
            let snap = u.clone();
            drop(u);
            server::Response::json(&snap)
        }
        ("POST", "/api/update/open") => {
            let url = st
                .update_state
                .lock()
                .unwrap()
                .release_url
                .clone()
                .unwrap_or_else(|| "https://github.com/linjunsu/token-lite/releases".to_string());
            match updater::open_release_url(&url) {
                Ok(()) => server::Response::json(&json!({ "ok": true })),
                Err(e) => server::Response::err(400, &e.to_string()),
            }
        }
        ("POST", "/api/show") => {
            (st.notify_show)();
            server::Response::json(&json!({ "ok": true }))
        }
        ("POST", "/api/quit") => {
            (st.notify_quit)();
            server::Response::json(&json!({ "ok": true }))
        }
        _ => server::Response::err(404, "not found"),
    }
}

fn ask_existing_to_show(port: u16) {
    let addr = format!("127.0.0.1:{port}");
    if let Ok(parsed) = addr.parse() {
        if let Ok(mut s) = TcpStream::connect_timeout(&parsed, Duration::from_secs(2)) {
            let _ = s.set_read_timeout(Some(Duration::from_secs(2)));
            let _ = s.write_all(
                b"POST /api/show HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}",
            );
            let mut buf = [0u8; 256];
            let _ = s.read(&mut buf);
        }
    }
}

fn write_json_output(out_path: Option<&Path>, payload: &serde_json::Value) {
    let text = serde_json::to_string_pretty(payload).unwrap_or_else(|_| "{}".into());
    if let Some(p) = out_path {
        if let Some(parent) = p.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::write(p, &text);
    } else {
        println!("{text}");
    }
}

fn bind_single_instance(port: u16, wait_for_old: bool) -> Option<TcpListener> {
    let attempts = if wait_for_old { 30 } else { 1 };
    for idx in 0..attempts {
        if let Ok(l) = TcpListener::bind(("127.0.0.1", port)) {
            return Some(l);
        }
        if idx + 1 < attempts {
            std::thread::sleep(Duration::from_millis(200));
        }
    }
    None
}

fn main() {
    updater::cleanup_old_binary();
    let args = parse_args();
    let data_dir = args.data_dir.unwrap_or_else(default_data_dir);
    let _ = std::fs::create_dir_all(&data_dir);
    let db_path = data_dir.join("token-lite.sqlite");

    if args.scan_only {
        let mut conn = db::open_db(&db_path).expect("无法打开本地数据库");
        let pricing = pricing::PricingTable::load(&conn).expect("加载价目缓存失败");
        let stats = parsers::run_scan(&mut conn, &pricing).expect("扫描失败");
        let ov_all = db::query_overview(&conn, "all").expect("汇总失败");
        let ov_today = db::query_overview(&conn, "today").expect("今日汇总失败");
        let payload = json!({
            "db_path": db_path.to_string_lossy(),
            "scan": stats,
            "today": {
                "tokens": ov_today.total_tokens,
                "cost_usd": ov_today.cost_usd,
                "calls": ov_today.call_count,
                "sessions": ov_today.session_count,
                "speed": ov_today.speed,
            },
            "all": {
                "tokens": ov_all.total_tokens,
                "cost_usd": ov_all.cost_usd,
                "calls": ov_all.call_count,
                "sessions": ov_all.session_count,
                "cache_hit_pct": ov_all.cache_hit_pct,
                "speed": ov_all.speed,
                "clients": ov_all.clients,
            }
        });
        write_json_output(args.out_path.as_deref(), &payload);
        return;
    }

    if args.fetch_limits {
        let conn = db::open_db(&db_path).expect("无法打开本地数据库");
        let items = limits::refresh(&conn, true);
        write_json_output(args.out_path.as_deref(), &json!({ "limits": items }));
        return;
    }

    let listener = match bind_single_instance(args.port, args.after_update) {
        Some(l) => l,
        None => {
            if !args.no_gui {
                ask_existing_to_show(args.port);
            }
            return;
        }
    };

    if args.no_gui {
        let init_tb = db::open_db(&db_path)
            .ok()
            .map(|c| taskbar::TaskbarConfig::load(&c))
            .unwrap_or_default();
        if let Ok(mut conn) = db::open_db(&db_path) {
            let _ = db::sync_rollups(&mut conn);
        }
        let st = Arc::new(AppState {
            peripherals: watch_peripherals(&db_path, || {}),
            db_path,
            scanning: AtomicBool::new(false),
            limits_refreshing: AtomicBool::new(false),
            update_checking: AtomicBool::new(false),
            update_applying: AtomicBool::new(false),
            dock_visible: AtomicBool::new(false),
            dock_side: Mutex::new("right"),
            taskbar_config: Mutex::new(init_tb),
            update_state: Mutex::new(updater::UpdateStatus::initial(None)),
            last_error: Mutex::new(None),
            last_stats: Mutex::new(None),
            notify_show: Arc::new(|| {}),
            notify_toggle_dock: Arc::new(|| {}),
            notify_dock_snap: Arc::new(|| {}),
            notify_dock_move: Arc::new(|_, _| {}),
            notify_dock_preview: Arc::new(|_, _| {}),
            notify_taskbar_data: Arc::new(|| {}),
            notify_taskbar_config: Arc::new(|_| {}),
            notify_toggle_taskbar: Arc::new(|| {}),
            notify_update_ui: Arc::new(|| {}),
            notify_tray: Arc::new(|_| {}),
            notify_quit: Arc::new(|| std::process::exit(0)),
        });
        if !args.no_scan {
            st.trigger_scan();
            st.trigger_limits_refresh(false);
        }
        let h_st = st.clone();
        let handler = Arc::new(move |req: &server::Request| handle_request(&h_st, req));
        server::serve(listener, handler);
        return;
    }

    let event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();

    let (init_dock_visible, init_tb_cfg, init_ignored_ver) = db::open_db(&db_path)
        .ok()
        .map(|conn| {
            let dv = db::get_meta(&conn, "dock_visible")
                .map(|v| v != "0")
                .unwrap_or(true);
            let tb = taskbar::TaskbarConfig::load(&conn);
            let ig = db::get_meta(&conn, "ignored_update_version").filter(|s| !s.is_empty());
            (dv, tb, ig)
        })
        .unwrap_or_else(|| (true, taskbar::TaskbarConfig::default(), None));

    let p_show = proxy.clone();
    let p_dock = proxy.clone();
    let p_snap = proxy.clone();
    let p_move = proxy.clone();
    let p_preview = proxy.clone();
    let p_tb_data = proxy.clone();
    let p_tb_periph = proxy.clone();
    let p_tb_cfg = proxy.clone();
    let p_tb_tog = proxy.clone();
    let p_upd_ui = proxy.clone();
    let p_tray = proxy.clone();
    let p_quit = proxy.clone();
    let state = Arc::new(AppState {
        peripherals: watch_peripherals(&db_path, move || {
            let _ = p_tb_periph.send_event(UserEvent::UpdateTaskbarData);
        }),
        db_path,
        scanning: AtomicBool::new(false),
        limits_refreshing: AtomicBool::new(false),
        update_checking: AtomicBool::new(false),
        update_applying: AtomicBool::new(false),
        dock_visible: AtomicBool::new(init_dock_visible),
        dock_side: Mutex::new("right"),
        taskbar_config: Mutex::new(init_tb_cfg.clone()),
        update_state: Mutex::new(updater::UpdateStatus::initial(init_ignored_ver)),
        last_error: Mutex::new(None),
        last_stats: Mutex::new(None),
        notify_show: Arc::new(move || {
            let _ = p_show.send_event(UserEvent::Show);
        }),
        notify_toggle_dock: Arc::new(move || {
            let _ = p_dock.send_event(UserEvent::ToggleDock);
        }),
        notify_dock_snap: Arc::new(move || {
            let _ = p_snap.send_event(UserEvent::SnapDock);
        }),
        notify_dock_move: Arc::new(move |x, y| {
            let _ = p_move.send_event(UserEvent::MoveDock(x, y));
        }),
        notify_dock_preview: Arc::new(move |x, y| {
            let _ = p_preview.send_event(UserEvent::PreviewDock(x, y));
        }),
        notify_taskbar_data: Arc::new(move || {
            let _ = p_tb_data.send_event(UserEvent::UpdateTaskbarData);
        }),
        notify_taskbar_config: Arc::new(move |cfg| {
            let _ = p_tb_cfg.send_event(UserEvent::ApplyTaskbarConfig(cfg));
        }),
        notify_toggle_taskbar: Arc::new(move || {
            let _ = p_tb_tog.send_event(UserEvent::ToggleTaskbar);
        }),
        notify_update_ui: Arc::new(move || {
            let _ = p_upd_ui.send_event(UserEvent::NotifyUiUpdate);
        }),
        notify_tray: Arc::new(move |tip| {
            let _ = p_tray.send_event(UserEvent::UpdateTray(tip));
        }),
        notify_quit: Arc::new(move || {
            let _ = p_quit.send_event(UserEvent::Quit);
        }),
    });

    // Ensure DB & rollups exist immediately so UI can render cached data without blocking.
    if let Ok(mut conn) = state.open_conn() {
        let _ = db::sync_rollups(&mut conn);
    }

    // Background HTTP server on 127.0.0.1
    let srv_state = state.clone();
    std::thread::spawn(move || {
        let handler = Arc::new(move |req: &server::Request| handle_request(&srv_state, req));
        server::serve(listener, handler);
    });

    // Initial scan & quota fetch (non-blocking)
    if !args.no_scan {
        state.trigger_scan();
        state.trigger_limits_refresh(false);
    }

    // Periodic incremental scan every 60s
    let scan_loop_state = state.clone();
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_secs(60));
        scan_loop_state.trigger_scan();
    });

    // Periodic quota refresh every 60s; limits::refresh decides when Claude's rate-limited endpoint is due
    let lim_loop_state = state.clone();
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_secs(60));
        lim_loop_state.trigger_limits_refresh(false);
    });

    // Lightweight sync every 15s: taskbar anchor, Explorer restarts, displays plugged in or out
    let p_tb_sync = proxy.clone();
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_secs(15));
        let _ = p_tb_sync.send_event(UserEvent::SyncTaskbarPos);
    });

    // Silent background release check (5s after launch, then every 6 hours; 0% idle CPU)
    let upd_loop_state = state.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(5));
        upd_loop_state.trigger_update_check(false);
        loop {
            std::thread::sleep(Duration::from_secs(6 * 3600));
            upd_loop_state.trigger_update_check(false);
        }
    });

    let (win_icon, tray_icon) = match load_icon_rgba() {
        Some((rgba, iw, ih)) => (
            Icon::from_rgba(rgba.clone(), iw, ih).ok(),
            tray_icon::Icon::from_rgba(rgba, iw, ih).ok(),
        ),
        None => (None, None),
    };

    let mut main_wb = WindowBuilder::new()
        .with_title("Token Lite")
        .with_inner_size(LogicalSize::new(1320.0, 892.0))
        .with_min_inner_size(LogicalSize::new(980.0, 680.0))
        .with_window_icon(win_icon);
    #[cfg(windows)]
    {
        main_wb = main_wb
            .with_decorations(false)
            .with_undecorated_shadow(true);
    }
    #[cfg(target_os = "macos")]
    {
        main_wb = main_wb
            .with_title_hidden(true)
            .with_titlebar_transparent(true)
            .with_fullsize_content_view(true)
            .with_traffic_light_inset(LogicalPosition::new(16.0, 18.0));
    }
    let main_window = main_wb.build(&event_loop).expect("创建主窗口失败");
    #[cfg(windows)]
    win_dock::apply_main_frame(&main_window);
    #[cfg(windows)]
    let main_fade = fade::MainWindow::new(tao::platform::windows::WindowExtWindows::hwnd(&main_window));
    #[cfg(windows)]
    let p_faded = proxy.clone();

    // Flush curved 3-edge dock tab (left/right vertical 54x206, top horizontal notch 224x42; zero blur/animations)
    let init_side = dock_common::load_saved_side(&state.db_path);
    let (dock_w, dock_h) = dock_common::logical_size_for_side(init_side);
    let mut dock_wb = WindowBuilder::new()
        .with_title("")
        .with_inner_size(LogicalSize::new(dock_w, dock_h))
        .with_min_inner_size(LogicalSize::new(36.0, 36.0))
        .with_decorations(false)
        .with_transparent(true)
        .with_resizable(false)
        .with_always_on_top(true);
    #[cfg(windows)]
    {
        dock_wb = dock_wb
            .with_undecorated_shadow(false)
            .with_skip_taskbar(true);
    }
    #[cfg(target_os = "macos")]
    {
        dock_wb = dock_wb.with_has_shadow(false);
    }
    let dock_window = dock_wb.build(&event_loop).expect("创建边缘条窗口失败");
    #[cfg(windows)]
    {
        win_dock::apply_transparent_frame(&dock_window);
        let placed = win_dock::place_saved(&dock_window, &state.db_path);
        *state.dock_side.lock().unwrap() = placed;
        if !init_dock_visible {
            dock_window.set_visible(false);
        }
    }
    #[cfg(not(windows))]
    {
        let placed = mac_dock::place_initial(&dock_window, &state.db_path);
        *state.dock_side.lock().unwrap() = placed;
        if !init_dock_visible {
            dock_window.set_visible(false);
        }
    }

    let mut web_ctx = WebContext::new(Some(data_dir.join("webview")));
    let base_url = format!("http://127.0.0.1:{}", args.port);
    // WebView2 requires identical environment options for controllers sharing one WebContext.
    #[cfg(windows)]
    const WEBVIEW_ARGS: &str = "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection,ElasticOverscroll,OverscrollEffectOnNonRootScrollers";
    let p_main = proxy.clone();
    let mut main_wvb = WebViewBuilder::new_with_web_context(&mut web_ctx)
        .with_devtools(false)
        .with_ipc_handler(move |req| match req.body().as_str() {
            "win_drag" => {
                let _ = p_main.send_event(UserEvent::WinDrag);
            }
            "win_resize_n" => {
                let _ = p_main.send_event(UserEvent::WinResizeNorth);
            }
            "win_min" => {
                let _ = p_main.send_event(UserEvent::WinMinimize);
            }
            "win_max" => {
                let _ = p_main.send_event(UserEvent::WinToggleMax);
            }
            "win_close" => {
                let _ = p_main.send_event(UserEvent::WinClose);
            }
            _ => {}
        })
        .with_url(format!("{base_url}/"));
    #[cfg(windows)]
    {
        main_wvb = main_wvb
            .with_scroll_bar_style(ScrollBarStyle::FluentOverlay)
            .with_default_context_menus(false)
            .with_browser_accelerator_keys(false)
            .with_additional_browser_args(WEBVIEW_ARGS);
    }
    #[cfg(target_os = "macos")]
    {
        main_wvb = main_wvb.with_initialization_script(
            "(function(){var f=function(){if(document.documentElement)document.documentElement.classList.add('platform-macos');};if(document.documentElement)f();else document.addEventListener('DOMContentLoaded',f);})();",
        );
    }
    let main_webview = main_wvb.build(&main_window).expect("创建主网页视图失败");

    let mut dock_ctx = WebContext::new(Some(data_dir.join("webview_dock")));
    let p_ipc = proxy.clone();
    let dock_wvb = WebViewBuilder::new_with_web_context(&mut dock_ctx)
        .with_transparent(true)
        .with_devtools(false)
        .with_ipc_handler(move |req| {
            let body = req.body().as_str();
            if let Some(coords) = dock_common::parse_ipc_coords(body, "drag_begin") {
                let _ = p_ipc.send_event(UserEvent::DockDragBegin(coords));
            } else if let Some(coords) = dock_common::parse_ipc_coords(body, "drag_move") {
                let _ = p_ipc.send_event(UserEvent::DockDragMove(coords));
            } else if body == "drag_end" {
                let _ = p_ipc.send_event(UserEvent::DockDragEnd);
            } else if body == "show" {
                let _ = p_ipc.send_event(UserEvent::Show);
            }
        })
        .with_url(format!("{base_url}/dock"));
    #[cfg(windows)]
    let dock_wvb = dock_wvb
        .with_scroll_bar_style(ScrollBarStyle::FluentOverlay)
        .with_default_context_menus(false)
        .with_browser_accelerator_keys(false)
        .with_additional_browser_args(WEBVIEW_ARGS);
    #[cfg(target_os = "macos")]
    let dock_wvb = dock_wvb.with_background_color((0, 0, 0, 0));
    let dock_webview = match dock_wvb.build(&dock_window) {
        Ok(wv) => {
            #[cfg(target_os = "macos")]
            let _ = wv.set_background_color((0, 0, 0, 0));
            Some(wv)
        }
        Err(err) => {
            let _ = std::fs::write(data_dir.join("dock_err.log"), format!("{err:?}\n"));
            state.dock_visible.store(false, Ordering::SeqCst);
            dock_window.set_visible(false);
            None
        }
    };

    // Native Windows 11 taskbar strip embedded inside a display's taskbar (0% idle CPU, zero WebView2 overhead)
    #[cfg(windows)]
    let mut taskbar_widget = {
        let init_metrics = state
            .open_conn()
            .ok()
            .map(|c| {
                taskbar::TaskbarMetrics::from_tray(
                    &db::query_tray_summary(&c),
                    &init_tb_cfg.quota_window,
                )
            })
            .unwrap_or_default();
        let cb_show = proxy.clone();
        let cb_toggle = proxy.clone();
        let cb_ref = state.clone();
        let cb_dock = proxy.clone();
        let cb_cfg = state.clone();
        let cb_ui = proxy.clone();
        taskbar::TaskbarWidget::create(
            &state.db_path,
            USD_TO_CNY,
            init_tb_cfg.clone(),
            init_metrics,
            taskbar::TaskbarCallbacks {
                on_show: Arc::new(move || {
                    let _ = cb_show.send_event(UserEvent::Show);
                }),
                on_toggle_main: Arc::new(move || {
                    let _ = cb_toggle.send_event(UserEvent::ToggleMain);
                }),
                on_refresh: Arc::new(move || {
                    cb_ref.trigger_scan();
                    cb_ref.trigger_limits_refresh(true);
                }),
                on_toggle_dock: Arc::new(move || {
                    let _ = cb_dock.send_event(UserEvent::ToggleDock);
                }),
                on_config_changed: Arc::new(move |cfg| {
                    *cb_cfg.taskbar_config.lock().unwrap() = cfg;
                    let _ = cb_ui.send_event(UserEvent::NotifyUiTaskbarSync);
                }),
            },
        )
    };

    // System tray (and native macOS Menu Bar live status text via tray.set_title)
    let tray_menu = Menu::new();
    let _ = tray_menu.append(&MenuItem::with_id("show", "打开主窗口", true, None));
    let _ = tray_menu.append(&MenuItem::with_id("dock", "显示/隐藏边缘条", true, None));
    let bar_toggle_label = if cfg!(target_os = "macos") {
        "显示/隐藏菜单栏文字"
    } else {
        "显示/隐藏任务栏小条"
    };
    let _ = tray_menu.append(&MenuItem::with_id("taskbar", bar_toggle_label, true, None));
    let _ = tray_menu.append(&MenuItem::with_id("refresh", "立即刷新", true, None));
    let _ = tray_menu.append(&MenuItem::with_id("check_update", "检查更新", true, None));
    let _ = tray_menu.append(&MenuItem::with_id("quit", "退出", true, None));
    let init_tip = state.format_tooltip();
    let init_menubar_title: Option<String> = if cfg!(target_os = "macos") {
        state.open_conn().ok().map(|conn| {
            let summary = db::query_tray_summary(&conn);
            taskbar::format_menubar_title(&init_tb_cfg, &summary, USD_TO_CNY)
        })
    } else {
        None
    };
    let tray = tray_icon.and_then(|ic| {
        let mut tb = TrayIconBuilder::new()
            .with_menu(Box::new(tray_menu))
            .with_tooltip(&init_tip)
            .with_icon(ic);
        if let Some(ref title) = init_menubar_title {
            tb = tb.with_title(title);
        }
        tb.build().ok()
    });

    let p1 = proxy.clone();
    MenuEvent::set_event_handler(Some(move |e| {
        let _ = p1.send_event(UserEvent::Menu(e));
    }));
    let p2 = proxy.clone();
    TrayIconEvent::set_event_handler(Some(move |e| {
        let _ = p2.send_event(UserEvent::Tray(e));
    }));

    let ev_state = state.clone();
    let mut last_maximized = main_window.is_maximized();
    let mut drag_state = dock_common::DragState::default();
    #[cfg(windows)]
    let mut known_screens = win_dock::screens();
    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        let _keep = (&main_webview, &dock_webview, &web_ctx, &dock_ctx);
        let sync_menubar = || {
            #[cfg(target_os = "macos")]
            if let Some(ref t) = tray {
                if let Ok(conn) = ev_state.open_conn() {
                    let cfg = ev_state.taskbar_config.lock().unwrap().clone();
                    let summary = db::query_tray_summary(&conn);
                    let title = taskbar::format_menubar_title(&cfg, &summary, USD_TO_CNY);
                    t.set_title(Some(title));
                }
            }
        };
        let sync_max_ui = |is_max: bool| {
            let _ = main_webview.evaluate_script(&format!(
                "document.documentElement.classList.toggle('is-maximized',{});",
                if is_max { "true" } else { "false" }
            ));
        };
        let show_main = || {
            #[cfg(windows)]
            main_fade.show();
            #[cfg(not(windows))]
            {
                main_window.set_visible(true);
                main_window.set_minimized(false);
            }
            main_window.set_focus();
            sync_max_ui(main_window.is_maximized());
        };
        let hide_main = || {
            #[cfg(windows)]
            {
                let faded = p_faded.clone();
                main_fade.hide(move |run| {
                    let _ = faded.send_event(UserEvent::MainFaded(run));
                });
            }
            #[cfg(not(windows))]
            main_window.set_visible(false);
        };
        let toggle_dock = || {
            let next = !ev_state.dock_visible.load(Ordering::SeqCst);
            ev_state.dock_visible.store(next, Ordering::SeqCst);
            dock_window.set_visible(next);
            if let Ok(conn) = ev_state.open_conn() {
                let _ = db::set_meta(&conn, "dock_visible", if next { "1" } else { "0" });
            }
        };
        match event {
            Event::WindowEvent {
                window_id,
                event: WindowEvent::Resized(_),
                ..
            } if window_id == main_window.id() => {
                let max_now = main_window.is_maximized();
                if max_now != last_maximized {
                    last_maximized = max_now;
                    sync_max_ui(max_now);
                }
            }
            Event::WindowEvent {
                window_id,
                event: WindowEvent::CloseRequested,
                ..
            } => {
                if window_id == main_window.id() {
                    hide_main();
                } else if window_id == dock_window.id() {
                    ev_state.dock_visible.store(false, Ordering::SeqCst);
                    dock_window.set_visible(false);
                }
            }
            Event::UserEvent(UserEvent::Show) => show_main(),
            #[cfg(windows)]
            Event::UserEvent(UserEvent::ToggleMain) => {
                if main_fade.click_hides() {
                    hide_main();
                } else {
                    show_main();
                }
            }
            #[cfg(windows)]
            Event::UserEvent(UserEvent::MainFaded(run)) => main_fade.finish_hide(run),
            Event::UserEvent(UserEvent::WinDrag) => {
                let _ = main_window.drag_window();
            }
            Event::UserEvent(UserEvent::WinResizeNorth) => {
                if !main_window.is_maximized() {
                    let _ = main_window.drag_resize_window(ResizeDirection::North);
                }
            }
            Event::UserEvent(UserEvent::WinMinimize) => {
                main_window.set_minimized(true);
            }
            Event::UserEvent(UserEvent::WinToggleMax) => {
                let next = !main_window.is_maximized();
                main_window.set_maximized(next);
                last_maximized = next;
                sync_max_ui(next);
            }
            Event::UserEvent(UserEvent::WinClose) => hide_main(),
            Event::UserEvent(UserEvent::ToggleDock) => toggle_dock(),
            Event::UserEvent(UserEvent::DockDragBegin(coords)) => {
                let cur = *ev_state.dock_side.lock().unwrap();
                #[cfg(windows)]
                {
                    let _ = coords;
                    drag_state = win_dock::drag_begin(&dock_window, cur);
                }
                #[cfg(not(windows))]
                {
                    drag_state = mac_dock::drag_begin(&dock_window, cur, coords);
                }
            }
            Event::UserEvent(UserEvent::DockDragMove(coords)) => {
                if drag_state.active {
                    let prev_mode = drag_state.last_mode;
                    #[cfg(windows)]
                    let step = {
                        let _ = coords;
                        win_dock::drag_step(&dock_window, &mut drag_state, None)
                    };
                    #[cfg(not(windows))]
                    let step = mac_dock::drag_step(&dock_window, &mut drag_state, coords);
                    match step {
                        Some(mode) => {
                            if mode != prev_mode {
                                *ev_state.dock_side.lock().unwrap() = mode;
                                if let Some(ref wv) = dock_webview {
                                    let _ = wv.evaluate_script(&format!(
                                        "window.__setDockSide&&window.__setDockSide('{mode}');"
                                    ));
                                }
                            }
                        }
                        None => {
                            #[cfg(windows)]
                            let side = win_dock::snap_to_nearest_edge(&dock_window, &ev_state.db_path);
                            #[cfg(not(windows))]
                            let side = mac_dock::snap_to_nearest_edge(&dock_window, &ev_state.db_path);
                            *ev_state.dock_side.lock().unwrap() = side;
                            if let Some(ref wv) = dock_webview {
                                let _ = wv.evaluate_script(&format!(
                                    "window.__setDockSide&&window.__setDockSide('{side}');"
                                ));
                            }
                        }
                    }
                }
            }
            Event::UserEvent(UserEvent::DockDragEnd) => {
                drag_state.active = false;
                #[cfg(windows)]
                let side = win_dock::snap_to_nearest_edge(&dock_window, &ev_state.db_path);
                #[cfg(not(windows))]
                let side = mac_dock::snap_to_nearest_edge(&dock_window, &ev_state.db_path);
                *ev_state.dock_side.lock().unwrap() = side;
                if let Some(ref wv) = dock_webview {
                    let _ = wv.evaluate_script(&format!(
                        "window.__setDockSide&&window.__setDockSide('{side}');"
                    ));
                }
            }
            Event::UserEvent(UserEvent::SnapDock) => {
                drag_state.active = false;
                #[cfg(windows)]
                let side = win_dock::snap_to_nearest_edge(&dock_window, &ev_state.db_path);
                #[cfg(not(windows))]
                let side = mac_dock::snap_to_nearest_edge(&dock_window, &ev_state.db_path);
                *ev_state.dock_side.lock().unwrap() = side;
                if let Some(ref wv) = dock_webview {
                    let _ = wv.evaluate_script(&format!(
                        "window.__setDockSide&&window.__setDockSide('{side}');"
                    ));
                }
            }
            Event::UserEvent(UserEvent::MoveDock(x, y)) => {
                #[cfg(windows)]
                win_dock::move_to(&dock_window, x, y);
                #[cfg(not(windows))]
                mac_dock::move_to(&dock_window, x, y);
            }
            Event::UserEvent(UserEvent::PreviewDock(x, y)) => {
                drag_state.active = true;
                drag_state.grab_rx = 0.5;
                drag_state.grab_ry = 0.5;
                #[cfg(windows)]
                let step = win_dock::drag_step(&dock_window, &mut drag_state, Some((x, y)));
                #[cfg(not(windows))]
                let step = mac_dock::drag_step(&dock_window, &mut drag_state, Some((x, y)));
                if let Some(mode) = step {
                    *ev_state.dock_side.lock().unwrap() = mode;
                    if let Some(ref wv) = dock_webview {
                        let _ = wv.evaluate_script(&format!(
                            "window.__setDockSide&&window.__setDockSide('{mode}');"
                        ));
                    }
                }
            }
            Event::UserEvent(UserEvent::UpdateTaskbarData) => {
                #[cfg(windows)]
                if let Some(ref mut tb) = taskbar_widget {
                    if let Ok(conn) = ev_state.open_conn() {
                        let qw = ev_state.taskbar_config.lock().unwrap().quota_window.clone();
                        let m =
                            taskbar::TaskbarMetrics::from_tray(&db::query_tray_summary(&conn), &qw);
                        tb.update_data(m);
                    }
                }
                sync_menubar();
                if let Some(ref wv) = dock_webview {
                    let _ = wv.evaluate_script("window.__pullDock&&window.__pullDock();");
                }
            }
            Event::UserEvent(UserEvent::ApplyTaskbarConfig(cfg)) => {
                let qw = cfg.quota_window.clone();
                #[cfg(windows)]
                if let Some(ref mut tb) = taskbar_widget {
                    tb.apply_config(cfg);
                    if let Ok(conn) = ev_state.open_conn() {
                        let m =
                            taskbar::TaskbarMetrics::from_tray(&db::query_tray_summary(&conn), &qw);
                        tb.update_data(m);
                    }
                }
                let _ = qw;
                sync_menubar();
                if let Some(ref wv) = dock_webview {
                    let _ = wv.evaluate_script("window.__pullDock&&window.__pullDock();");
                }
            }
            #[cfg(windows)]
            Event::UserEvent(UserEvent::NotifyUiTaskbarSync) => {
                if let Some(ref mut tb) = taskbar_widget {
                    tb.config_changed();
                }
                let _ = main_webview.evaluate_script(
                    "window.__syncTaskbarConfig&&window.__syncTaskbarConfig();",
                );
            }
            Event::UserEvent(UserEvent::NotifyUiUpdate) => {
                let _ = main_webview.evaluate_script(
                    "window.__syncUpdateStatus&&window.__syncUpdateStatus();",
                );
            }
            Event::UserEvent(UserEvent::SyncTaskbarPos) => {
                #[cfg(windows)]
                {
                    if let Some(ref mut tb) = taskbar_widget {
                        tb.sync_position();
                    }
                    let now = win_dock::screens();
                    if now != known_screens && !drag_state.active {
                        known_screens = now;
                        let side = win_dock::place_saved(&dock_window, &ev_state.db_path);
                        *ev_state.dock_side.lock().unwrap() = side;
                    }
                }
            }
            Event::UserEvent(UserEvent::ToggleTaskbar) => {
                let mut cfg = ev_state.taskbar_config.lock().unwrap().clone();
                cfg.enabled = !cfg.enabled;
                if let Ok(conn) = ev_state.open_conn() {
                    let _ = cfg.save(&conn);
                }
                *ev_state.taskbar_config.lock().unwrap() = cfg.clone();
                #[cfg(windows)]
                if let Some(ref mut tb) = taskbar_widget {
                    tb.apply_config(cfg);
                }
                sync_menubar();
            }
            Event::UserEvent(UserEvent::UpdateTray(tip)) => {
                if let Some(ref t) = tray {
                    let _ = t.set_tooltip(Some(tip));
                }
            }
            Event::UserEvent(UserEvent::Quit) => *control_flow = ControlFlow::Exit,
            Event::UserEvent(UserEvent::Menu(e)) => match e.id.0.as_str() {
                "show" => show_main(),
                "dock" => toggle_dock(),
                "taskbar" => {
                    let mut cfg = ev_state.taskbar_config.lock().unwrap().clone();
                    cfg.enabled = !cfg.enabled;
                    if let Ok(conn) = ev_state.open_conn() {
                        let _ = cfg.save(&conn);
                    }
                    *ev_state.taskbar_config.lock().unwrap() = cfg.clone();
                    #[cfg(windows)]
                    if let Some(ref mut tb) = taskbar_widget {
                        tb.apply_config(cfg);
                    }
                    sync_menubar();
                    let _ = main_webview.evaluate_script(
                        "window.__syncTaskbarConfig&&window.__syncTaskbarConfig();",
                    );
                }
                "refresh" => {
                    ev_state.trigger_scan();
                    ev_state.trigger_limits_refresh(true);
                }
                "check_update" => {
                    show_main();
                    ev_state.trigger_update_check(true);
                }
                "quit" => *control_flow = ControlFlow::Exit,
                _ => {}
            },
            Event::UserEvent(UserEvent::Tray(TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            })) => show_main(),
            _ => {}
        }
    });
}

#[cfg(test)]
mod macos_transparent_tests {
    #[test]
    fn cargo_enables_wry_transparent_feature_for_macos_dock() {
        let cargo_toml = include_str!("../Cargo.toml");
        let has_wry_transparent = cargo_toml
            .lines()
            .any(|l| l.trim_start().starts_with("wry") && l.contains("\"transparent\""));
        assert!(
            has_wry_transparent,
            "wry must enable the `transparent` feature so macOS WKWebView honors drawsBackground=NO"
        );
    }

    #[test]
    fn dock_html_declares_inline_transparent_canvas() {
        let html = include_str!("../ui/dock.html");
        assert!(html.contains("<html lang=\"zh-CN\" style=\"background:transparent\">"));
        assert!(html.contains("<body style=\"background:transparent\">"));
    }
}
