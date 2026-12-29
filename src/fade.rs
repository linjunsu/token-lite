//! Shows and hides windows with an in-place fade (Windows only). A fade runs on its own thread for
//! as long as it lasts, so nothing ticks while the window just sits there.

use std::cell::Cell;
use std::ffi::c_void;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const MAIN_WINDOW: Timing = Timing { show_ms: 180, hide_ms: 140 };
/// The main window counts as in view when at least this much of it is not behind other windows, so
/// a small always-on-top widget over it does not stop a click from hiding it.
const IN_VIEW: f64 = 0.75;

/// How long going all the way takes.
#[derive(Clone, Copy)]
pub struct Timing {
    pub show_ms: u64,
    pub hide_ms: u64,
}

struct State {
    alpha: u8,
    /// Number of the latest fade; an older one stops as soon as it sees a newer number.
    run: u64,
}

/// Opacity of one window. A fade starts from wherever the last one got to, so changing one's mind
/// half way neither jumps nor waits.
#[derive(Clone)]
pub struct Fade {
    state: Arc<Mutex<State>>,
    timing: Timing,
}

/// Showing starts fast and settles gently, hiding starts gently and leaves fast.
fn alpha_at(from: u8, target: u8, elapsed: Duration, full: Duration) -> u8 {
    let way = f64::from(target) - f64::from(from);
    let time = full.as_secs_f64() * way.abs() / 255.0;
    if elapsed.as_secs_f64() >= time {
        return target;
    }
    let t = elapsed.as_secs_f64() / time;
    let done = if way > 0.0 { 1.0 - (1.0 - t).powi(3) } else { t * t };
    (f64::from(from) + way * done).round() as u8
}

impl Fade {
    pub fn new(alpha: u8, timing: Timing) -> Self {
        Self {
            state: Arc::new(Mutex::new(State { alpha, run: 0 })),
            timing,
        }
    }

    pub fn alpha(&self) -> u8 {
        self.state.lock().unwrap().alpha
    }

    /// Stops a running fade and continues from `alpha`.
    fn restart_at(&self, alpha: u8) {
        let mut s = self.state.lock().unwrap();
        s.run += 1;
        s.alpha = alpha;
    }

    pub fn is_latest(&self, run: u64) -> bool {
        self.state.lock().unwrap().run == run
    }

    /// Fades to `target`, taking over from a fade still running. `set` applies one opacity and must
    /// not wait for the window's thread; `done` gets the number of this fade once it has arrived.
    pub fn to(
        &self,
        target: u8,
        set: impl Fn(u8) + Send + 'static,
        done: impl FnOnce(u64) + Send + 'static,
    ) {
        self.to_animated(target, animations_on(), set, done);
    }

    fn to_animated(
        &self,
        target: u8,
        animate: bool,
        set: impl Fn(u8) + Send + 'static,
        done: impl FnOnce(u64) + Send + 'static,
    ) {
        let (run, from) = {
            let mut s = self.state.lock().unwrap();
            s.run += 1;
            (s.run, s.alpha)
        };
        let state = self.state.clone();
        let ms = if target > from { self.timing.show_ms } else { self.timing.hide_ms };
        let full = if animate { Duration::from_millis(ms) } else { Duration::ZERO };
        std::thread::spawn(move || {
            // Counts from the first frame on screen, not from the work of bringing the window up.
            let mut start = None;
            loop {
                let gone = start.map_or(Duration::ZERO, |s: Instant| s.elapsed());
                let alpha = alpha_at(from, target, gone, full);
                {
                    let mut s = state.lock().unwrap();
                    if s.run != run {
                        return;
                    }
                    s.alpha = alpha;
                    set(alpha);
                }
                if alpha == target {
                    break;
                }
                next_frame();
                start.get_or_insert_with(Instant::now);
            }
            done(run);
        });
    }
}

const GWL_EXSTYLE: i32 = -20;
const WS_EX_LAYERED: isize = 0x0008_0000;
const LWA_ALPHA: u32 = 2;
const SW_HIDE: i32 = 0;
const SW_SHOW: i32 = 5;
const WM_SYSCOMMAND: u32 = 0x0112;
const SC_RESTORE: usize = 0xF120;
const GA_ROOT: u32 = 2;
const MONITOR_DEFAULTTONULL: u32 = 0;
const SPI_GETCLIENTAREAANIMATION: u32 = 0x1042;
const DWMWA_TRANSITIONS_FORCEDISABLED: u32 = 3;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Point {
    x: i32,
    y: i32,
}

#[repr(C)]
#[derive(Default)]
struct Rect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[link(name = "user32")]
extern "system" {
    fn GetWindowLongPtrW(hwnd: isize, index: i32) -> isize;
    fn SetWindowLongPtrW(hwnd: isize, index: i32, value: isize) -> isize;
    fn SetLayeredWindowAttributes(hwnd: isize, key: u32, alpha: u8, flags: u32) -> i32;
    fn ShowWindow(hwnd: isize, cmd: i32) -> i32;
    fn SendMessageW(hwnd: isize, msg: u32, wparam: usize, lparam: isize) -> isize;
    fn IsWindowVisible(hwnd: isize) -> i32;
    fn IsIconic(hwnd: isize) -> i32;
    fn GetWindowRect(hwnd: isize, rect: *mut Rect) -> i32;
    fn WindowFromPoint(pt: Point) -> isize;
    fn GetAncestor(hwnd: isize, flags: u32) -> isize;
    fn MonitorFromPoint(pt: Point, flags: u32) -> isize;
    fn SystemParametersInfoW(action: u32, param: u32, out: *mut c_void, flags: u32) -> i32;
}

#[link(name = "dwmapi")]
extern "system" {
    fn DwmFlush() -> i32;
    fn DwmSetWindowAttribute(hwnd: isize, attr: u32, val: *const c_void, size: u32) -> i32;
}

/// Settings > Accessibility > Visual effects > Animation effects.
fn animations_on() -> bool {
    let mut on = 1i32;
    let out: *mut i32 = &mut on;
    let ok = unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, out.cast(), 0) };
    ok == 0 || on != 0
}

/// Waits until the screen has been composed once more.
fn next_frame() {
    let asked = Instant::now();
    let failed = unsafe { DwmFlush() } != 0;
    if failed || asked.elapsed() < Duration::from_millis(1) {
        std::thread::sleep(Duration::from_millis(8));
    }
}

/// Whether Windows may play its own zooming open / close animation for the window.
fn set_system_animation(hwnd: isize, on: bool) {
    let off = i32::from(!on);
    let val: *const i32 = &off;
    unsafe {
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_TRANSITIONS_FORCEDISABLED, val.cast(), 4);
    }
}

fn set_alpha(hwnd: isize, alpha: u8) {
    unsafe {
        let _ = SetLayeredWindowAttributes(hwnd, 0, alpha, LWA_ALPHA);
    }
}

/// Shows and hides the main window. It goes past tao's `set_visible`, which rewrites the window
/// styles and with them the opacity.
pub struct MainWindow {
    hwnd: isize,
    fade: Fade,
    /// Where it is heading: still true while fading in, already false while fading out.
    open: Cell<bool>,
}

impl MainWindow {
    pub fn new(hwnd: isize) -> Self {
        Self {
            hwnd,
            fade: Fade::new(255, MAIN_WINDOW),
            open: Cell::new(true),
        }
    }

    /// `(on screen, minimized)`
    fn state(&self) -> (bool, bool) {
        unsafe { (IsWindowVisible(self.hwnd) != 0, IsIconic(self.hwnd) != 0) }
    }

    /// Makes the window follow `alpha`; on its own thread only, as changing styles sends messages.
    fn layer(&self, alpha: u8) {
        unsafe {
            let ex = GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE);
            if ex & WS_EX_LAYERED == 0 {
                let _ = SetWindowLongPtrW(self.hwnd, GWL_EXSTYLE, ex | WS_EX_LAYERED);
            }
        }
        set_alpha(self.hwnd, alpha);
    }

    /// Fades in from hidden or minimized. The caller gives it the focus.
    pub fn show(&self) {
        let (visible, minimized) = self.state();
        self.open.set(true);
        if visible && !minimized && self.fade.alpha() == 255 {
            return;
        }
        if !visible || minimized {
            self.fade.restart_at(0);
            self.layer(0);
            set_system_animation(self.hwnd, false);
            unsafe {
                if !visible {
                    let _ = ShowWindow(self.hwnd, SW_SHOW);
                }
                if minimized {
                    let _ = SendMessageW(self.hwnd, WM_SYSCOMMAND, SC_RESTORE, 0);
                }
            }
        }
        let hwnd = self.hwnd;
        self.fade.to(
            255,
            move |a| set_alpha(hwnd, a),
            move |_| set_system_animation(hwnd, true),
        );
    }

    /// Fades out; `done` must bring its number to `finish_hide` on the window's thread.
    pub fn hide(&self, done: impl FnOnce(u64) + Send + 'static) {
        let (visible, minimized) = self.state();
        self.open.set(false);
        if !visible || minimized {
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
            return;
        }
        self.layer(self.fade.alpha());
        set_system_animation(self.hwnd, false);
        let hwnd = self.hwnd;
        self.fade.to(0, move |a| set_alpha(hwnd, a), done);
    }

    /// Takes the faded-out window off screen, unless it was asked back in the meantime.
    pub fn finish_hide(&self, run: u64) {
        if !self.open.get() && self.fade.is_latest(run) {
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
        }
    }

    /// What a click on the strip should do: put away a window that is in view, otherwise bring it up.
    pub fn click_hides(&self) -> bool {
        let (visible, minimized) = self.state();
        self.open.get() && visible && !minimized && self.share_in_view() >= IN_VIEW
    }

    /// How much of the on-screen part of the window is not covered by other windows.
    fn share_in_view(&self) -> f64 {
        const STEPS: i32 = 12;
        let mut rc = Rect::default();
        if unsafe { GetWindowRect(self.hwnd, &mut rc) } == 0 {
            return 0.0;
        }
        let (mut on_screen, mut ours) = (0u32, 0u32);
        for i in 0..STEPS * STEPS {
            let at = |lo: i32, hi: i32, k: i32| lo + (hi - lo) * (2 * k + 1) / (2 * STEPS);
            let pt = Point {
                x: at(rc.left, rc.right, i % STEPS),
                y: at(rc.top, rc.bottom, i / STEPS),
            };
            unsafe {
                if MonitorFromPoint(pt, MONITOR_DEFAULTTONULL) != 0 {
                    on_screen += 1;
                    ours += u32::from(GetAncestor(WindowFromPoint(pt), GA_ROOT) == self.hwnd);
                }
            }
        }
        f64::from(ours) / f64::from(on_screen.max(1))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    const MS: fn(u64) -> Duration = Duration::from_millis;

    #[test]
    fn opacity_moves_one_way_and_arrives_on_time() {
        for (from, target) in [(0, 255), (255, 0)] {
            let all: Vec<u8> = (0..=180).map(|t| alpha_at(from, target, MS(t), MS(180))).collect();
            assert_eq!((all[0], all[180]), (from, target));
            assert!(all.windows(2).all(|w| if target > from { w[0] <= w[1] } else { w[0] >= w[1] }));
            assert!(all[179].abs_diff(target) <= 3, "no jump at the end");
        }
        // Turning back half way takes half the time.
        assert_eq!(alpha_at(128, 0, MS(91), MS(180)), 0);
        assert_ne!(alpha_at(128, 0, MS(80), MS(180)), 0);
        assert_eq!(alpha_at(0, 255, MS(0), MS(0)), 255, "animations switched off");
        assert_eq!(alpha_at(255, 255, MS(0), MS(180)), 255);
    }

    #[test]
    fn a_new_fade_takes_over_where_the_old_one_was() {
        let fade = Fade::new(255, Timing { show_ms: 400, hide_ms: 400 });
        let (log, seen) = mpsc::channel();
        let (started_tx, started_rx) = mpsc::channel();
        let (l1, l2) = (log.clone(), log.clone());
        let (d1, d2) = (log.clone(), log);
        fade.to_animated(
            0,
            true,
            move |a| {
                let _ = started_tx.send(());
                l1.send(("out", a)).unwrap();
            },
            move |_| d1.send(("out done", 0)).unwrap(),
        );
        started_rx.recv_timeout(MS(1000)).unwrap();
        std::thread::sleep(MS(80));
        fade.to_animated(255, true, move |a| l2.send(("in", a)).unwrap(), move |_| d2.send(("in done", 0)).unwrap());
        let all: Vec<(&str, u8)> = seen.iter().collect();
        assert!(!all.iter().any(|e| e.0 == "out done"), "a replaced fade must not hide the window");
        assert_eq!(all.last(), Some(&("in done", 0)));
        let turn = all.iter().position(|e| e.0 == "in").unwrap();
        assert!(all[turn..].iter().all(|e| e.0 != "out"), "the old fade kept drawing");
        if turn > 0 {
            assert!(all[turn].1.abs_diff(all[turn - 1].1) <= 60, "jumped: {:?}", &all[turn - 1..=turn]);
        }
        assert_eq!(fade.alpha(), 255);
        assert!(fade.is_latest(2) && !fade.is_latest(1));
    }
}
