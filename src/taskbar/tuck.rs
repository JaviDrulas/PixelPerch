//! Carries out the docks' hiding (see `hide`): reads the windows on each
//! screen, slides docks in and out, and watches the pointer while one is
//! out over a window.

use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, Ordering};

use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromWindow};
use windows::Win32::UI::Input::KeyboardAndMouse::{INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_KEYUP, SendInput, VK_ESCAPE};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GWL_STYLE, GetCursorPos, GetSystemMetrics, GetWindowLongW, GetWindowRect, IsIconic, IsWindowArranged, IsWindowVisible, IsZoomed, KillTimer, SM_CXSCREEN,
    SM_CYSCREEN, SetTimer, WS_CAPTION, WS_THICKFRAME,
};
use windows::core::BOOL;

use super::hide::{Cover, Hiding, Place, Seen, cover_of};
use super::{Host, winwatch};
use crate::layout::RectI;
use crate::{log, monitors};

/// The pointer has rested against a tucked dock's edge.
pub(super) const TIMER_EDGE: usize = 3;
/// Looks whether the pointer has left a dock that is out over a window.
pub(super) const TIMER_AWAY: usize = 4;
/// How long the pointer must push before the dock comes (a pointer only
/// passing along the edge doesn't call it).
const EDGE_MS: u32 = 120;
const AWAY_MS: u32 = 250;

/// The desktop (there are small helper windows of its class too).
fn is_whole_desktop(hwnd: HWND) -> bool {
    let mut r = RECT::default();
    unsafe {
        IsWindowVisible(hwnd).as_bool()
            && monitors::is_desktop(&winwatch::class_of(hwnd))
            && GetWindowRect(hwnd, &mut r).is_ok()
            && r.right - r.left >= GetSystemMetrics(SM_CXSCREEN)
            && r.bottom - r.top >= GetSystemMetrics(SM_CYSCREEN)
    }
}

fn pointer_in(r: RectI) -> bool {
    let mut p = POINT::default();
    let ok = unsafe { GetCursorPos(&mut p) }.is_ok();
    ok && p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom
}

/// `wanted` windows that are on screen and the desktop, the front one first.
fn in_front_order(wanted: &HashSet<isize>) -> Vec<HWND> {
    struct Walk<'a>(&'a HashSet<isize>, Vec<HWND>);
    unsafe extern "system" fn each(hwnd: HWND, lp: LPARAM) -> BOOL {
        // SAFETY: lp is the &mut Walk passed below, alive for the call.
        let walk = unsafe { &mut *(lp.0 as *mut Walk) };
        let on_screen = if walk.0.contains(&(hwnd.0 as isize)) { !unsafe { IsIconic(hwnd) }.as_bool() } else { is_whole_desktop(hwnd) };
        if on_screen {
            walk.1.push(hwnd);
        }
        BOOL(1)
    }
    let mut walk = Walk(wanted, Vec::new());
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut walk as *mut Walk as isize));
    }
    walk.1
}

/// The screen of the Start menu, search or notification centre, when one of
/// them is the front window (all are `Windows.UI.Core.CoreWindow`). Windows
/// shows its own taskbar with them, even over a fullscreen game.
fn shell_screen() -> Option<String> {
    let front = HWND(winwatch::foreground()? as *mut _);
    (winwatch::class_of(front) == "Windows.UI.Core.CoreWindow").then(|| see(front).map(|(id, _)| id)).flatten()
}

/// Closes the Start menu, search or notification centre if one is in front.
/// They sit in a band above every topmost window, so the previews and menus
/// the click is about to open would land under them; and the dock never takes
/// the focus, so they don't notice the click and stay. Windows refuses
/// SetForegroundWindow over them (tried 13/12, also with AttachThreadInput),
/// so they get the Esc key, which they take as "close": it goes to the front
/// window, and it is only sent when that window is one of them.
pub(super) fn dismiss_shell() {
    let Some(front) = winwatch::foreground() else { return };
    let class = winwatch::class_of(HWND(front as *mut _));
    if class != "Windows.UI.Core.CoreWindow" {
        trace(&format!("click: front is {class}, nothing to close"));
        return;
    }
    let key = |flags| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VK_ESCAPE, wScan: 0, dwFlags: flags, time: 0, dwExtraInfo: 0 } },
    };
    let sent = unsafe { SendInput(&[key(KEYBD_EVENT_FLAGS(0)), key(KEYEVENTF_KEYUP)], size_of::<INPUT>() as i32) };
    DISMISSED_AT.store(now_ms(), Ordering::Relaxed);
    trace(&format!("click: Start in front, Esc sent ({sent} keys)"));
}

static DISMISSED_AT: AtomicU64 = AtomicU64::new(0);

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// Whether the Start menu, search or notification centre is the front window.
pub(super) fn shell_in_front() -> bool {
    winwatch::foreground().is_some_and(|h| winwatch::class_of(HWND(h as *mut _)) == "Windows.UI.Core.CoreWindow")
}

/// Whether previews or menus opened now would land under Start: it is in
/// front and no click just told it to close (it fades out for a moment, and
/// what the click opens shows as it goes).
pub(super) fn shell_covers() -> bool {
    shell_in_front() && now_ms().saturating_sub(DISMISSED_AT.load(Ordering::Relaxed)) > 1500
}

/// TEMPORARY (13/12): what a click with Start open does, to %TEMP%\pixelperch-shell.log,
/// while the fix is tried by hand. Remove once it works.
pub(super) fn trace(msg: &str) {
    use std::io::Write;
    log::debug(msg);
    let path = std::env::temp_dir().join("pixelperch-shell.log");
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
        let _ = writeln!(f, "{t} {msg}");
    }
}

/// A window and the screen it is on.
fn see(hwnd: HWND) -> Option<(String, Seen)> {
    let mut r = RECT::default();
    unsafe {
        GetWindowRect(hwnd, &mut r).ok()?;
        let screen = monitors::info_for(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST))?;
        let seen = Seen {
            rect: RectI { left: r.left, top: r.top, right: r.right, bottom: r.bottom },
            maximised: IsZoomed(hwnd).as_bool(),
            snapped: IsWindowArranged(hwnd).as_bool(),
            framed: GetWindowLongW(hwnd, GWL_STYLE) as u32 & (WS_THICKFRAME.0 | WS_CAPTION.0) != 0,
            class: winwatch::class_of(hwnd),
        };
        Some((screen.id, seen))
    }
}

impl Host {
    /// The windows changed: docks go or come back as `hide` says.
    pub(super) fn refresh_hiding(&mut self) {
        let wanted: HashSet<isize> = self.tasks.handles().collect();
        let seen: Vec<(isize, String, Seen)> = in_front_order(&wanted).into_iter().filter_map(|h| see(h).map(|(id, s)| (h.0 as isize, id, s))).collect();
        self.note_screens(seen.iter().filter(|(_, _, s)| !monitors::is_desktop(&s.class)).map(|(h, id, _)| (*h, id.clone())).collect());
        let windows: Vec<(String, Seen)> = seen.into_iter().map(|(_, id, s)| (id, s)).collect();
        let shell = shell_screen();
        for i in 0..self.bars.len() {
            let Some(dock) = self.bars[i].dock() else { continue };
            let screen = &self.bars[i].monitor;
            // The desktop is one window over all screens.
            let here: Vec<Seen> = windows.iter().filter(|(id, s)| *id == screen.id || monitors::is_desktop(&s.class)).map(|(_, s)| s.clone()).collect();
            let cover = if shell.as_deref() == Some(screen.id.as_str()) { Cover::Shell } else { cover_of(&here, screen.rect, dock, self.cfg.hiding()) };
            let next = self.bars[i].hiding.set_cover(cover, self.in_use(i));
            self.apply_hiding(i, next);
        }
    }

    /// Where the windows on screen are now. Minimised ones stay with the
    /// screen they were last on.
    fn note_screens(&mut self, now: Vec<(isize, String)>) {
        let mut next = self.screens.clone();
        next.extend(now);
        next.retain(|h, _| self.tasks.window(*h).is_some());
        if next != self.screens {
            self.screens = next;
            if self.apart() {
                self.redraw_all();
            }
        }
    }

    /// The pointer is on dock `i` or still at the edge that called it, or a
    /// menu of it is open.
    fn in_use(&self, i: usize) -> bool {
        let b = &self.bars[i];
        (b.hiding.place() == Place::Out && pointer_in(b.rect))
            || (b.hiding.watching() && pointer_in(b.strip()))
            || self.flyout.as_ref().is_some_and(|f| f.bar == i)
            || self.peek.as_ref().is_some_and(|p| p.bar == i)
    }

    fn apply_hiding(&mut self, i: usize, next: Hiding) {
        let was = std::mem::replace(&mut self.bars[i].hiding, next);
        if was.watching() != next.watching() {
            let hwnd = Some(self.bars[i].hwnd);
            unsafe {
                if next.watching() {
                    SetTimer(hwnd, TIMER_AWAY, AWAY_MS, None);
                } else {
                    let _ = KillTimer(hwnd, TIMER_AWAY);
                }
            }
        }
        if was.place() == next.place() {
            return;
        }
        let done = if next.place() == Place::Out {
            // Drawn before it slides in: it may be out of date.
            let ready = self.bars[i].open_up();
            self.redraw(i);
            ready.and_then(|_| self.bars[i].slide_in())
        } else {
            self.tip.hide();
            self.close_peek();
            self.set_hover(i, None);
            if self.flyout.as_ref().is_some_and(|f| f.bar == i) {
                self.close_flyout();
            }
            self.bars[i].put_away(was.place())
        };
        if let Err(e) = done {
            log::debug(&format!("taskbar hide failed: {e}"));
        }
    }

    /// The pointer touched the window of a tucked dock. The time runs from
    /// the first touch: a hand is never quite still, and starting again with
    /// every move would keep the dock away for as long as it pushes.
    pub(super) fn on_edge_touch(&mut self, i: usize) {
        let b = &mut self.bars[i];
        if !b.edge_touched && b.hiding.place() == Place::Tucked && pointer_in(b.strip()) {
            b.edge_touched = unsafe { SetTimer(Some(b.hwnd), TIMER_EDGE, EDGE_MS, None) } != 0;
        }
    }

    /// Still pushing after a moment: the dock comes.
    pub(super) fn on_edge_timer(&mut self, i: usize) {
        unsafe {
            let _ = KillTimer(Some(self.bars[i].hwnd), TIMER_EDGE);
        }
        self.bars[i].edge_touched = false;
        if pointer_in(self.bars[i].strip()) {
            self.call_out(i);
        }
    }

    /// Brings a tucked dock out over the window.
    pub(super) fn call_out(&mut self, i: usize) {
        let next = self.bars[i].hiding.call();
        self.apply_hiding(i, next);
    }

    pub(super) fn on_away_timer(&mut self, i: usize) {
        let next = self.bars[i].hiding.look(self.in_use(i));
        self.apply_hiding(i, next);
    }
}
