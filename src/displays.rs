//! Where the pane comes out: the display the pointer is on, as each system
//! tells it. And, on macOS, what a window over everything needs there that
//! one elsewhere does not.

use neo::Rect;

/// A display, or the part of it that is NeoCap's to cover.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Place {
    /// In the screen's own pixels, as Windows and X11 tell it.
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    Pixels(Rect),
    /// In the units windows are placed in, as macOS does.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    Points(Rect),
}

impl Place {
    /// In the units windows are placed in, on a window drawn at `scale`.
    pub fn logical(self, scale: f32) -> Rect {
        match self {
            Place::Pixels(r) => logical(r, scale),
            Place::Points(r) => r,
        }
    }
}

/// Part of the desktop in the units windows are placed in, from the
/// screen's own pixels.
pub fn logical(r: Rect, scale: f32) -> Rect {
    let by = scale.max(1.0);
    Rect::new(r.x / by, r.y / by, r.w / by, r.h / by)
}

/// What of `display` a desktop's panels leave clear, `area` being what they
/// leave of the whole desktop. A window put under a panel is pushed clear
/// of it by some window managers, and its foot off the screen with that.
#[cfg_attr(not(all(unix, not(target_os = "macos"))), allow(dead_code))]
fn clear_of_panels(display: Rect, area: Option<Rect>) -> Rect {
    let Some(area) = area else { return display };
    let (x, y) = (display.x.max(area.x), display.y.max(area.y));
    let left = Rect::new(x, y, display.right().min(area.right()) - x, display.bottom().min(area.bottom()) - y);
    if left.w < display.w / 2.0 || left.h < display.h / 2.0 { display } else { left }
}

/// Whether NeoCap still has the keyboard, though told it has gone. Under
/// X11 the keys of a shortcut are taken from every window while they are
/// held, which reads as the keyboard going to something else and coming
/// back; asked who has it, the server knows better.
pub fn still_has_keyboard() -> bool {
    #[cfg(all(unix, not(target_os = "macos")))]
    return keyboard_owner().is_some_and(|pid| pid == std::process::id());
    #[cfg(not(all(unix, not(target_os = "macos"))))]
    false
}

/// The program whose window has the keyboard, under X11.
#[cfg(all(unix, not(target_os = "macos")))]
fn keyboard_owner() -> Option<u32> {
    use x11rb::protocol::xproto::{AtomEnum, ConnectionExt as _};
    let (x, _) = x11rb::connect(None).ok()?;
    let window = x.get_input_focus().ok()?.reply().ok()?.focus;
    let pid = x.intern_atom(true, b"_NET_WM_PID").ok()?.reply().ok()?.atom;
    let said = x.get_property(false, window, pid, AtomEnum::CARDINAL, 0, 1).ok()?.reply().ok()?;
    said.value32()?.next()
}

/// The display the pointer is on: where the pane comes out. `None` where
/// the system does not say, and then it is the display NeoCap's window is on.
#[cfg(windows)]
pub fn under_pointer() -> Option<Place> {
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST};
    use windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos;
    // SAFETY: both structures are written in full by the calls that are
    // given them, and are read only when those say they succeeded.
    unsafe {
        let mut at = POINT { x: 0, y: 0 };
        if GetCursorPos(&mut at) == 0 {
            return None;
        }
        let mut info: MONITORINFO = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(MonitorFromPoint(at, MONITOR_DEFAULTTONEAREST), &mut info) == 0 {
            return None;
        }
        let r = info.rcMonitor;
        Some(Place::Pixels(Rect::new(r.left as f32, r.top as f32, (r.right - r.left) as f32, (r.bottom - r.top) as f32)))
    }
}

/// Under X11, clear of the desktop's panels.
#[cfg(all(unix, not(target_os = "macos")))]
pub fn under_pointer() -> Option<Place> {
    use x11rb::connection::Connection;
    use x11rb::protocol::randr::ConnectionExt as _;
    use x11rb::protocol::xproto::{AtomEnum, ConnectionExt as _};
    let (x, screen) = x11rb::connect(None).ok()?;
    let root = x.setup().roots.get(screen)?.root;
    let at = x.query_pointer(root).ok()?.reply().ok()?;
    let monitors = x.randr_get_monitors(root, true).ok()?.reply().ok()?.monitors;
    let rects: Vec<Rect> = monitors.iter().map(|m| Rect::new(m.x as f32, m.y as f32, m.width as f32, m.height as f32)).collect();
    let on = *rects.iter().find(|r| r.contains(neo::Point::new(at.root_x as f32, at.root_y as f32))).or(rects.first())?;
    // Four numbers for each of the desktop's workspaces.
    let numbers = |name: &str| -> Option<Vec<u32>> {
        let atom = x.intern_atom(true, name.as_bytes()).ok()?.reply().ok()?.atom;
        Some(x.get_property(false, root, atom, AtomEnum::CARDINAL, 0, 256).ok()?.reply().ok()?.value32()?.collect())
    };
    let workspace = numbers("_NET_CURRENT_DESKTOP").and_then(|n| n.first().copied()).unwrap_or(0) as usize;
    let area = numbers("_NET_WORKAREA").and_then(|n| n.chunks_exact(4).nth(workspace).map(|a| Rect::new(a[0] as f32, a[1] as f32, a[2] as f32, a[3] as f32)));
    Some(Place::Pixels(clear_of_panels(on, area)))
}

#[cfg(target_os = "macos")]
unsafe extern "C" {
    fn neo_display_under_pointer(out: *mut f64) -> std::ffi::c_int;
    fn neo_over_everything();
    fn neo_cover_display();
    fn neo_note_front_app();
    fn neo_give_back_front();
}

#[cfg(target_os = "macos")]
pub fn under_pointer() -> Option<Place> {
    let mut r = [0.0f64; 4];
    // SAFETY: `r` has room for the four numbers written; called on the main thread.
    let found = unsafe { neo_display_under_pointer(r.as_mut_ptr()) } != 0;
    found.then(|| Place::Points(Rect::new(r[0] as f32, r[1] as f32, r[2] as f32, r[3] as f32)))
}

/// Puts NeoCap's window over the menu bar and the Dock too, on macOS, where
/// a window kept on top is only over other apps' windows.
pub fn over_everything() {
    #[cfg(target_os = "macos")]
    // SAFETY: AppKit calls with no arguments, on the main thread, where updates run.
    unsafe {
        neo_over_everything();
    }
}

/// Has the pane cover its display again, on macOS, where the system moves a
/// window clear of the menu bar and the Dock.
pub fn cover_display() {
    #[cfg(target_os = "macos")]
    // SAFETY: as in `over_everything`.
    unsafe {
        neo_cover_display();
    }
}

/// Told as NeoCap comes into sight: on macOS, notes the app it comes up over.
pub fn coming_up() {
    over_everything();
    #[cfg(target_os = "macos")]
    // SAFETY: as in `over_everything`.
    unsafe {
        neo_note_front_app();
    }
}

/// Told as NeoCap goes out of sight: on macOS, gives the keyboard back to
/// the app it came up over. Elsewhere the system does.
pub fn going_away() {
    #[cfg(target_os = "macos")]
    // SAFETY: as in `over_everything`.
    unsafe {
        neo_give_back_front();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_desktops_panels_are_left_uncovered() {
        let display = Rect::new(0.0, 0.0, 1280.0, 800.0);
        assert_eq!(clear_of_panels(display, Some(Rect::new(0.0, 27.0, 1280.0, 773.0))), Rect::new(0.0, 27.0, 1280.0, 773.0));
        assert_eq!(clear_of_panels(display, None), display);
        // The desktop tells of one area for all its displays: this one's share of it.
        let second = Rect::new(1280.0, 0.0, 1920.0, 1080.0);
        assert_eq!(clear_of_panels(second, Some(Rect::new(0.0, 27.0, 3200.0, 1053.0))), Rect::new(1280.0, 27.0, 1920.0, 1053.0));
        // Nonsense, or the area of a display that has gone, is not gone by.
        assert_eq!(clear_of_panels(second, Some(Rect::new(0.0, 0.0, 1280.0, 800.0))), second);
    }
}
