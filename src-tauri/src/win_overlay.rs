//! Windows Win32 GGG ToS-safe overlay plumbing:
//! - Non-focus-stealing overlay (`WS_EX_NOACTIVATE`) + click-through (`WS_EX_TRANSPARENT`) toggle
//! - Foreground window gating to Path of Exile 2 executables / window title
//! - Smart cursor-adjacent overlay positioning that avoids covering PoE2 tooltips & stays on monitor
//! - Single-shot `Ctrl+Alt+C` send with full previous clipboard preservation & restoration
//! - Zero memory reading, zero graphics hooks, zero gameplay automation.

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct ScreenPoint {
    pub x: i32,
    pub y: i32,
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct WorkRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

/// Pure positioning helper (also unit-tested cross-platform): places the overlay card
/// beside the hovered item tooltip without covering the cursor or leaving the monitor work area.
/// Scales tooltip clearance proportionally to monitor height so it works on 1080p, 1440p,
/// 21:9/32:9 ultrawide, and 4K + Windows DPI scaling, including negative multi-monitor coordinates.
pub fn compute_smart_overlay_position(
    cursor: ScreenPoint,
    work: WorkRect,
    overlay_w: i32,
    overlay_h: i32,
) -> ScreenPoint {
    let mon_h = (work.bottom - work.top).max(600);
    let margin = ((mon_h as f64) * 0.022).round().clamp(16.0, 48.0) as i32;
    // PoE2 tooltips scale vertically with screen height (~28% of height gives clean clearance across 1080p/1440p/4K)
    let tooltip_clearance = ((mon_h as f64) * 0.28).round().clamp(240.0, 560.0) as i32;

    // Prefer right of cursor if there is room; otherwise flip to the left side
    let right_x = cursor.x + tooltip_clearance;
    let left_x = cursor.x - overlay_w - tooltip_clearance;
    let mut x = if right_x + overlay_w <= work.right - margin {
        right_x
    } else if left_x >= work.left + margin {
        left_x
    } else if cursor.x < (work.left + work.right) / 2 {
        work.right - overlay_w - margin
    } else {
        work.left + margin
    };

    let mut y = cursor.y - overlay_h / 3;
    let max_x = (work.right - overlay_w - margin).max(work.left + margin);
    let max_y = (work.bottom - overlay_h - margin).max(work.top + margin);
    x = x.clamp(work.left + margin, max_x);
    y = y.clamp(work.top + margin, max_y);

    ScreenPoint { x, y }
}

/// Place the overlay outside a known tooltip screen rectangle `avoid` (used by Hover OCR so the
/// overlay never covers the tooltip it just read), falling back to cursor-adjacent placement.
pub fn compute_smart_overlay_position_avoiding_rect(
    cursor: ScreenPoint,
    work: WorkRect,
    avoid: WorkRect,
    overlay_w: i32,
    overlay_h: i32,
) -> ScreenPoint {
    let mon_h = (work.bottom - work.top).max(600);
    let margin = ((mon_h as f64) * 0.018).round().clamp(14.0, 40.0) as i32;
    let gap = 30;
    let max_x = (work.right - overlay_w - margin).max(work.left + margin);
    let max_y = (work.bottom - overlay_h - margin).max(work.top + margin);

    let preferred_y = avoid.top.clamp(work.top + margin, max_y);
    let candidates = [
        // 1. Directly to the left of the tooltip
        ScreenPoint {
            x: avoid.left - overlay_w - gap,
            y: preferred_y,
        },
        // 2. Directly to the right of the tooltip
        ScreenPoint {
            x: avoid.right + gap,
            y: preferred_y,
        },
        // 3. Directly below the tooltip (aligned with tooltip left edge)
        ScreenPoint {
            x: avoid.left.clamp(work.left + margin, max_x),
            y: avoid.bottom + gap,
        },
        // 4. Directly above the tooltip
        ScreenPoint {
            x: avoid.left.clamp(work.left + margin, max_x),
            y: avoid.top - overlay_h - gap,
        },
    ];

    for c in candidates {
        let fits_x = c.x >= work.left + margin && c.x + overlay_w <= work.right - margin;
        let fits_y = c.y >= work.top + margin && c.y + overlay_h <= work.bottom - margin;
        if fits_x && fits_y {
            let overlaps_avoid = c.x < avoid.right
                && c.x + overlay_w > avoid.left
                && c.y < avoid.bottom
                && c.y + overlay_h > avoid.top;
            if !overlaps_avoid {
                return c;
            }
        }
    }

    compute_smart_overlay_position(cursor, work, overlay_w, overlay_h)
}

/// Decide whether unpinned mouse-move auto-dismiss should hide the overlay card.
/// NEVER hides when the cursor is over the overlay (with 40 px margin), or while the user is
/// gliding the cursor along the direct corridor from the hovered item (`anchor`) to `overlay_rect`
/// so clicking Pin, Mark as Equipped, Craft Plan, or Trade2 always works effortlessly.
pub fn should_auto_dismiss_overlay(
    anchor: ScreenPoint,
    cur: ScreenPoint,
    overlay_rect: Option<WorkRect>,
    max_dist: i32,
) -> bool {
    let md = max_dist.max(100) as f64;
    let dx_a = (cur.x - anchor.x) as f64;
    let dy_a = (cur.y - anchor.y) as f64;
    if dx_a * dx_a + dy_a * dy_a <= md * md {
        return false;
    }

    let Some(r) = overlay_rect else {
        return true;
    };

    // 1. Cursor inside or within 45 px margin of the overlay window -> keep open
    let pad = 45;
    if cur.x >= r.left - pad
        && cur.x <= r.right + pad
        && cur.y >= r.top - pad
        && cur.y <= r.bottom + pad
    {
        return false;
    }

    // 2. Cursor traveling along the corridor from `anchor` toward the closest point on `overlay_rect`
    let target_x = anchor.x.clamp(r.left, r.right) as f64;
    let target_y = anchor.y.clamp(r.top, r.bottom) as f64;
    let ax = anchor.x as f64;
    let ay = anchor.y as f64;
    let vx = target_x - ax;
    let vy = target_y - ay;
    let seg_len_sq = vx * vx + vy * vy;
    if seg_len_sq > 1.0 {
        let t = (((cur.x as f64 - ax) * vx + (cur.y as f64 - ay) * vy) / seg_len_sq).clamp(0.0, 1.0);
        let proj_x = ax + t * vx;
        let proj_y = ay + t * vy;
        let px = cur.x as f64 - proj_x;
        let py = cur.y as f64 - proj_y;
        let corridor_half_w = md.max(150.0);
        if px * px + py * py <= corridor_half_w * corridor_half_w {
            return false;
        }
    }

    true
}

/// Compute a monitor-clamped capture rectangle biased upward around `cursor` for Passive Hover OCR.
/// PoE2 inventory, stash, Ritual, and vendor tooltips normally open ABOVE the hovered item,
/// while top-of-screen slots open below, so biasing 70% upward captures the full tooltip + header.
pub fn compute_ocr_capture_rect(cursor: ScreenPoint, mon: WorkRect) -> (i32, i32, i32, i32) {
    let mon_w = (mon.right - mon.left).max(640);
    let mon_h = (mon.bottom - mon.top).max(480);
    let cap_w = ((mon_h as f64) * 0.92).round().clamp(760.0, 1920.0) as i32;
    let cap_h = ((mon_h as f64) * 0.88).round().clamp(680.0, 1920.0) as i32;
    let cap_w = cap_w.min(mon_w);
    let cap_h = cap_h.min(mon_h);

    let max_x = (mon.right - cap_w).max(mon.left);
    let max_y = (mon.bottom - cap_h).max(mon.top);
    let cap_x = (cursor.x - cap_w / 2).clamp(mon.left, max_x);
    let cap_y = (cursor.y - (cap_h * 72) / 100).clamp(mon.top, max_y);
    (cap_x, cap_y, cap_w, cap_h)
}

/// Check if an executable filename or window title belongs to Path of Exile 2.
pub fn is_poe2_process_or_title(exe_name: &str, window_title: &str) -> bool {
    let exe = exe_name.trim().to_ascii_lowercase();
    if matches!(
        exe.as_str(),
        "pathofexilesteam.exe"
            | "pathofexile.exe"
            | "pathofexile_x64.exe"
            | "pathofexile_x64steam.exe"
            | "pathofexile_kg.exe"
            | "pathofexile_x64_kg.exe"
    ) {
        return true;
    }
    let title = window_title.trim().to_ascii_lowercase();
    title == "path of exile 2" || title.starts_with("path of exile 2 ")
}

#[cfg(windows)]
mod imp {
    use super::{compute_smart_overlay_position, is_poe2_process_or_title, ScreenPoint, WorkRect};
    use std::ffi::OsString;
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use std::ptr::{copy_nonoverlapping, null, null_mut};
    use std::thread;
    use std::time::{Duration, Instant};

    use windows_sys::Win32::Foundation::{CloseHandle, HWND, POINT, RECT};
    use windows_sys::Win32::Graphics::Dwm::DwmFlush;
    use windows_sys::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    };
    use windows_sys::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData,
    };
    use windows_sys::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
    use windows_sys::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, ReleaseCapture, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT,
        KEYEVENTF_KEYUP, VK_CONTROL, VK_LMENU, VK_MENU, VK_XBUTTON1, VK_XBUTTON2,
    };
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetCursorPos, GetForegroundWindow, GetWindowLongPtrW, GetWindowRect, GetWindowTextW,
        GetWindowThreadProcessId, IsWindowVisible, SendMessageW, SetWindowDisplayAffinity,
        SetWindowLongPtrW, SetWindowPos, ShowWindow, GWL_EXSTYLE, HTCAPTION, HWND_TOPMOST,
        SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SW_HIDE, SW_SHOWNORMAL,
        WDA_EXCLUDEFROMCAPTURE, WDA_NONE, WM_NCLBUTTONDOWN, WS_EX_NOACTIVATE, WS_EX_TRANSPARENT,
    };

    const CF_UNICODETEXT: u32 = 13;

    pub fn apply_no_activate_style(hwnd_raw: isize, enable: bool) {
        unsafe {
            let hwnd = hwnd_raw as HWND;
            let mut ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            if enable {
                ex |= WS_EX_NOACTIVATE as isize;
            } else {
                ex &= !(WS_EX_NOACTIVATE as isize);
                ex &= !(WS_EX_TRANSPARENT as isize);
            }
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex);
            SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }

    pub fn set_click_through(hwnd_raw: isize, click_through: bool) {
        unsafe {
            let hwnd = hwnd_raw as HWND;
            let mut ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            if click_through {
                ex |= (WS_EX_TRANSPARENT | WS_EX_NOACTIVATE) as isize;
            } else {
                ex &= !(WS_EX_TRANSPARENT as isize);
            }
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex);
        }
    }

    pub fn show_window_no_activate(hwnd_raw: isize, x: i32, y: i32) {
        unsafe {
            let hwnd = hwnd_raw as HWND;
            SetWindowPos(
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

    /// Show the overlay in place without moving it (used when Pin is enabled).
    pub fn show_window_no_activate_in_place(hwnd_raw: isize) {
        unsafe {
            let hwnd = hwnd_raw as HWND;
            SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        }
    }

    /// Hide the overlay directly via Win32 `ShowWindow(SW_HIDE)` so it always hides even if
    /// `show_window_no_activate` previously showed it outside tao's cached visibility flag.
    pub fn hide_window_native(hwnd_raw: isize) {
        unsafe {
            ShowWindow(hwnd_raw as HWND, SW_HIDE);
        }
    }

    pub fn is_window_visible_native(hwnd_raw: isize) -> bool {
        unsafe { IsWindowVisible(hwnd_raw as HWND) != 0 }
    }

    /// Temporarily exclude our own overlay window from DWM screen capture (`WDA_EXCLUDEFROMCAPTURE`)
    /// ONLY for the ~15 ms Hover OCR `BitBlt` grab, then immediately restore `WDA_NONE` via RAII Drop.
    /// Zero visual flicker on the monitor, pure unobstructed PoE2 pixels for Hover OCR, and
    /// Windows Snipping Tool / PrintScreen screenshots continue capturing the overlay normally.
    pub fn with_window_excluded_from_capture<T, F: FnOnce() -> T>(
        hwnd_raw: Option<isize>,
        f: F,
    ) -> (T, bool) {
        struct AffinityReset(HWND);
        impl Drop for AffinityReset {
            fn drop(&mut self) {
                unsafe {
                    SetWindowDisplayAffinity(self.0, WDA_NONE);
                }
            }
        }

        let mut _guard = None;
        let mut excluded = false;
        if let Some(h) = hwnd_raw {
            if is_window_visible_native(h) {
                let hwnd = h as HWND;
                let ok = unsafe { SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE) != 0 };
                if ok {
                    _guard = Some(AffinityReset(hwnd));
                    excluded = true;
                    // Flush 2 DWM frames (~12-16 ms) so the capture surface omits the overlay cleanly
                    unsafe {
                        let _ = DwmFlush();
                        let _ = DwmFlush();
                    }
                }
            }
        }
        let res = f();
        drop(_guard);
        (res, excluded)
    }

    pub fn get_cursor_pos() -> ScreenPoint {
        unsafe {
            let mut pt = POINT { x: 0, y: 0 };
            if GetCursorPos(&mut pt) != 0 {
                ScreenPoint { x: pt.x, y: pt.y }
            } else {
                ScreenPoint::default()
            }
        }
    }

    pub fn get_active_monitor_bounds(cursor: ScreenPoint) -> (WorkRect, WorkRect) {
        unsafe {
            let hmon = MonitorFromPoint(POINT { x: cursor.x, y: cursor.y }, MONITOR_DEFAULTTONEAREST);
            let mut mi: MONITORINFO = std::mem::zeroed();
            mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
            if !hmon.is_null() && GetMonitorInfoW(hmon, &mut mi) != 0 {
                let work = WorkRect {
                    left: mi.rcWork.left,
                    top: mi.rcWork.top,
                    right: mi.rcWork.right,
                    bottom: mi.rcWork.bottom,
                };
                let full = WorkRect {
                    left: mi.rcMonitor.left,
                    top: mi.rcMonitor.top,
                    right: mi.rcMonitor.right,
                    bottom: mi.rcMonitor.bottom,
                };
                return (work, full);
            }
        }
        let fb = WorkRect {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        };
        (fb, fb)
    }

    pub fn get_window_rect(hwnd_raw: isize) -> Option<WorkRect> {
        unsafe {
            let mut r = RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            if GetWindowRect(hwnd_raw as HWND, &mut r) != 0 && r.right > r.left && r.bottom > r.top {
                Some(WorkRect {
                    left: r.left,
                    top: r.top,
                    right: r.right,
                    bottom: r.bottom,
                })
            } else {
                None
            }
        }
    }

    pub fn get_window_physical_size(hwnd_raw: isize, fallback_w: i32, fallback_h: i32) -> (i32, i32) {
        unsafe {
            let mut r = RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            if GetWindowRect(hwnd_raw as HWND, &mut r) != 0 {
                let w = r.right - r.left;
                let h = r.bottom - r.top;
                if w >= 200 && h >= 150 {
                    return (w, h);
                }
            }
        }
        (fallback_w, fallback_h)
    }

    pub fn smart_position_near_cursor(overlay_w: i32, overlay_h: i32) -> ScreenPoint {
        let cursor = get_cursor_pos();
        let (work, _) = get_active_monitor_bounds(cursor);
        compute_smart_overlay_position(cursor, work, overlay_w, overlay_h)
    }

    pub fn smart_position_for_window(hwnd_raw: isize, fallback_w: i32, fallback_h: i32) -> ScreenPoint {
        let (w, h) = get_window_physical_size(hwnd_raw, fallback_w, fallback_h);
        smart_position_near_cursor(w, h)
    }

    pub fn smart_position_for_window_avoiding(
        hwnd_raw: isize,
        avoid: Option<WorkRect>,
        fallback_w: i32,
        fallback_h: i32,
    ) -> ScreenPoint {
        let (w, h) = get_window_physical_size(hwnd_raw, fallback_w, fallback_h);
        let cursor = get_cursor_pos();
        let (work, _) = get_active_monitor_bounds(cursor);
        if let Some(av) = avoid {
            super::compute_smart_overlay_position_avoiding_rect(cursor, work, av, w, h)
        } else {
            compute_smart_overlay_position(cursor, work, w, h)
        }
    }

    pub fn is_poe2_foreground() -> bool {
        unsafe {
            let hwnd = GetForegroundWindow();
            if hwnd.is_null() {
                return false;
            }
            let mut title_buf = [0u16; 256];
            let tlen = GetWindowTextW(hwnd, title_buf.as_mut_ptr(), title_buf.len() as i32);
            let title = if tlen > 0 {
                OsString::from_wide(&title_buf[..tlen as usize])
                    .to_string_lossy()
                    .to_string()
            } else {
                String::new()
            };

            let mut pid: u32 = 0;
            GetWindowThreadProcessId(hwnd, &mut pid);
            let mut exe_name = String::new();
            if pid != 0 {
                let proc_h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
                if !proc_h.is_null() {
                    let mut path_buf = [0u16; 512];
                    let mut len = path_buf.len() as u32;
                    if QueryFullProcessImageNameW(proc_h, 0, path_buf.as_mut_ptr(), &mut len) != 0
                        && len > 0
                    {
                        let full = OsString::from_wide(&path_buf[..len as usize])
                            .to_string_lossy()
                            .to_string();
                        if let Some(base) = std::path::Path::new(&full)
                            .file_name()
                            .and_then(|s| s.to_str())
                        {
                            exe_name = base.to_string();
                        }
                    }
                    CloseHandle(proc_h);
                }
            }
            is_poe2_process_or_title(&exe_name, &title)
        }
    }

    pub fn read_clipboard_text() -> Option<String> {
        unsafe {
            for _ in 0..8 {
                if OpenClipboard(null_mut()) != 0 {
                    let h = GetClipboardData(CF_UNICODETEXT);
                    let mut out = None;
                    if !h.is_null() {
                        let ptr = GlobalLock(h) as *const u16;
                        if !ptr.is_null() {
                            let mut len = 0usize;
                            while *ptr.add(len) != 0 {
                                len += 1;
                            }
                            let slice = std::slice::from_raw_parts(ptr, len);
                            out = Some(String::from_utf16_lossy(slice));
                            GlobalUnlock(h);
                        }
                    }
                    CloseClipboard();
                    return out;
                }
                thread::sleep(Duration::from_millis(8));
            }
        }
        None
    }

    pub fn write_clipboard_text(text: &str) -> bool {
        let wide: Vec<u16> = OsString::from(text)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let bytes = wide.len() * std::mem::size_of::<u16>();
        unsafe {
            for _ in 0..8 {
                if OpenClipboard(null_mut()) != 0 {
                    EmptyClipboard();
                    let hmem = GlobalAlloc(GMEM_MOVEABLE, bytes);
                    let mut ok = false;
                    if !hmem.is_null() {
                        let dst = GlobalLock(hmem) as *mut u16;
                        if !dst.is_null() {
                            copy_nonoverlapping(wide.as_ptr(), dst, wide.len());
                            GlobalUnlock(hmem);
                            if !SetClipboardData(CF_UNICODETEXT, hmem).is_null() {
                                ok = true;
                            }
                        }
                    }
                    CloseClipboard();
                    return ok;
                }
                thread::sleep(Duration::from_millis(8));
            }
        }
        false
    }

    fn key_input(vk: u16, key_up: bool) -> INPUT {
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: 0,
                    dwFlags: if key_up { KEYEVENTF_KEYUP } else { 0 },
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        }
    }

    /// Send a single `Ctrl+Alt+C` to PoE2, read the copied item text, and restore the user's
    /// previous clipboard contents cleanly.
    pub fn capture_item_via_ctrl_alt_c() -> Result<String, String> {
        let prev_clip = read_clipboard_text();
        let sentinel = "__POE_ENGINE_OVERLAY_CAPTURE__";
        let _ = write_clipboard_text(sentinel);

        // Give the user's hotkey release (e.g. Alt+E) a brief settle window, then send Ctrl+Alt+C
        thread::sleep(Duration::from_millis(25));
        unsafe {
            const VK_C: u16 = 0x43;
            let seq = [
                key_input(VK_CONTROL, false),
                key_input(VK_MENU, false),
                key_input(VK_C, false),
                key_input(VK_C, true),
                key_input(VK_MENU, true),
                key_input(VK_LMENU, true),
                key_input(VK_CONTROL, true),
            ];
            SendInput(
                seq.len() as u32,
                seq.as_ptr(),
                std::mem::size_of::<INPUT>() as i32,
            );
        }

        let start = Instant::now();
        let mut captured: Option<String> = None;
        while start.elapsed() < Duration::from_millis(220) {
            thread::sleep(Duration::from_millis(16));
            if let Some(txt) = read_clipboard_text() {
                if txt != sentinel
                    && (txt.contains("Rarity:") || txt.contains("Item Class:") || txt.contains("--------"))
                {
                    captured = Some(txt);
                    break;
                }
            }
        }

        // Always restore the user's previous clipboard text
        if let Some(prev) = prev_clip {
            let _ = write_clipboard_text(&prev);
        }

        captured.ok_or_else(|| {
            "No PoE2 item copied. Hover over an item in Path of Exile 2 and press your check hotkey."
                .to_string()
        })
    }

    pub fn start_native_window_drag(hwnd_raw: isize) {
        unsafe {
            ReleaseCapture();
            SendMessageW(hwnd_raw as HWND, WM_NCLBUTTONDOWN, HTCAPTION as usize, 0);
        }
    }

    pub fn is_mouse_side_button_down(which: &str) -> bool {
        let vk = match which {
            "Mouse4" | "mouse4" => VK_XBUTTON1 as i32,
            "Mouse5" | "mouse5" => VK_XBUTTON2 as i32,
            _ => return false,
        };
        unsafe { (GetAsyncKeyState(vk) as u16 & 0x8000) != 0 }
    }

    pub fn open_url_in_browser(url: &str) -> Result<(), String> {
        if !(url.starts_with("https://") || url.starts_with("http://")) {
            return Err("Only http/https URLs can be opened.".to_string());
        }
        let op: Vec<u16> = OsString::from("open")
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let target: Vec<u16> = OsString::from(url)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        unsafe {
            let res = ShellExecuteW(
                null_mut(),
                op.as_ptr(),
                target.as_ptr(),
                null(),
                null(),
                SW_SHOWNORMAL,
            );
            if (res as isize) <= 32 {
                return Err("Failed to open URL in system browser.".to_string());
            }
        }
        Ok(())
    }
}

#[cfg(not(windows))]
mod imp {
    use super::{compute_smart_overlay_position, ScreenPoint, WorkRect};

    pub fn apply_no_activate_style(_hwnd_raw: isize, _enable: bool) {}
    pub fn set_click_through(_hwnd_raw: isize, _click_through: bool) {}
    pub fn show_window_no_activate(_hwnd_raw: isize, _x: i32, _y: i32) {}
    pub fn show_window_no_activate_in_place(_hwnd_raw: isize) {}
    pub fn hide_window_native(_hwnd_raw: isize) {}
    pub fn is_window_visible_native(_hwnd_raw: isize) -> bool { false }
    pub fn with_window_excluded_from_capture<T, F: FnOnce() -> T>(
        _hwnd_raw: Option<isize>,
        f: F,
    ) -> (T, bool) {
        (f(), false)
    }
    pub fn get_cursor_pos() -> ScreenPoint { ScreenPoint { x: 400, y: 300 } }
    pub fn get_active_monitor_bounds(_cursor: ScreenPoint) -> (WorkRect, WorkRect) {
        let r = WorkRect { left: 0, top: 0, right: 1920, bottom: 1080 };
        (r, r)
    }
    pub fn get_window_rect(_hwnd_raw: isize) -> Option<WorkRect> { None }
    pub fn get_window_physical_size(_hwnd_raw: isize, w: i32, h: i32) -> (i32, i32) { (w, h) }
    pub fn smart_position_near_cursor(w: i32, h: i32) -> ScreenPoint {
        compute_smart_overlay_position(
            ScreenPoint { x: 400, y: 300 },
            WorkRect { left: 0, top: 0, right: 1920, bottom: 1080 },
            w,
            h,
        )
    }
    pub fn smart_position_for_window(_hwnd_raw: isize, w: i32, h: i32) -> ScreenPoint {
        smart_position_near_cursor(w, h)
    }
    pub fn smart_position_for_window_avoiding(
        _hwnd_raw: isize,
        _avoid: Option<WorkRect>,
        w: i32,
        h: i32,
    ) -> ScreenPoint {
        smart_position_near_cursor(w, h)
    }
    pub fn is_poe2_foreground() -> bool { false }
    pub fn read_clipboard_text() -> Option<String> { None }
    pub fn capture_item_via_ctrl_alt_c() -> Result<String, String> {
        Err("Ctrl+Alt+C capture is only supported on Windows.".to_string())
    }
    pub fn start_native_window_drag(_hwnd_raw: isize) {}
    pub fn is_mouse_side_button_down(_which: &str) -> bool { false }
    pub fn open_url_in_browser(_url: &str) -> Result<(), String> { Ok(()) }
}

pub use imp::*;
