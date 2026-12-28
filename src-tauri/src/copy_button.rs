//! Optional one-to-one binding for the game's item copy command.
use std::time::{Duration, Instant};

pub fn button_code(name: &str) -> Option<u16> {
    match name {
        "Mouse4" => Some(5),
        "Mouse5" => Some(6),
        "F2" | "F3" | "F4" | "F5" | "F6" | "F7" | "F9" | "F10" | "F11" | "F12" => {
            Some(0x70 + name[1..].parse::<u16>().ok()? - 1)
        }
        _ => None,
    }
}

// Read only after a new copy. A held key, delayed update, or unrelated
// clipboard change must never score the same press twice.
#[derive(Default)]
pub struct CopyGate {
    held: bool,
    previous: Option<u32>,
    last_read: Option<u32>,
    pending: Option<(Instant, u32)>,
}

impl CopyGate {
    pub fn poll(
        &mut self,
        now: Instant,
        down: bool,
        game: bool,
        sequence: u32,
        mapped: Option<(Instant, u32)>,
    ) -> bool {
        let pressed = down && !self.held;
        self.held = down;
        let before = self.previous.replace(sequence);
        if !game {
            self.pending = None;
            return false;
        }
        if let Some(copy) = mapped {
            self.pending = Some(copy);
        } else if pressed {
            self.pending = before.map(|seq| (now, seq));
        }
        if let Some((at, old)) = self.pending {
            if now.saturating_duration_since(at) > Duration::from_millis(350) {
                self.pending = None;
            } else if old != 0 && sequence != 0 && sequence != old && before == Some(sequence) {
                // EmptyClipboard and SetClipboardData can each advance the
                // sequence. Wait one tick for it to settle before the sole read.
                self.pending = None;
                // Native polling and the binding can observe the same copy.
                return self.last_read.replace(sequence) != Some(sequence);
            }
        }
        false
    }

    pub fn needs_focus_check(&self, down: bool) -> bool {
        (down && !self.held) || self.pending.is_some()
    }
}

// Only swallow repeats and releases if we replaced the corresponding down.
// A modified key (e.g. Alt+F4) passes through for the entire press.
#[derive(Clone, Copy, Default)]
struct Press {
    held: bool,
    consumed: bool,
}

impl Press {
    fn handle(&mut self, down: bool, send: impl FnOnce() -> bool) -> bool {
        if down && !self.held {
            self.consumed = send();
        }
        let block = self.consumed;
        self.held = down;
        if !down {
            self.consumed = false;
        }
        block
    }
}

#[cfg(windows)]
pub use windows_binding::{refresh, take_copy};

#[cfg(windows)]
mod windows_binding {
    use crate::win_overlay::{clipboard_sequence, verified_game_foreground};
    use std::{cell::Cell, ptr::null_mut, sync::Mutex, time::Instant};
    use windows_sys::Win32::UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*};

    // The Tauri main thread owns the Windows message loop and the optional
    // filter. Only the chosen button is handled, with no logging of input.
    thread_local! {
        static FILTER: Cell<HHOOK> = const { Cell::new(std::ptr::null_mut()) };
        static BUTTON: Cell<u16> = const { Cell::new(0) };
        static TARGET: Cell<isize> = const { Cell::new(0) };
        static PRESS: Cell<super::Press> = Cell::new(super::Press::default());
    }
    static COPY: Mutex<Option<(Instant, u32)>> = Mutex::new(None);

    pub fn take_copy() -> Option<(Instant, u32)> {
        COPY.lock().ok()?.take()
    }

    pub fn refresh(app: &tauri::AppHandle, last: &mut (isize, u16), button: u16) {
        let window = if button == 0 {
            0
        } else {
            unsafe { GetForegroundWindow() as isize }
        };
        if *last == (window, button) {
            return;
        }
        *last = (window, button);
        let app_handle = app.clone();
        let _ = app.run_on_main_thread(move || unsafe {
            let previous = FILTER.replace(null_mut());
            if !previous.is_null() {
                UnhookWindowsHookEx(previous);
            }
            BUTTON.set(0);
            if window == 0
                || window != GetForegroundWindow() as isize
                || !verified_game_foreground()
            {
                return;
            }
            TARGET.set(window);
            BUTTON.set(button);
            PRESS.set(super::Press {
                held: GetAsyncKeyState(button as i32) < 0,
                consumed: false,
            });
            let kind = if button == VK_XBUTTON1 || button == VK_XBUTTON2 {
                WH_MOUSE_LL
            } else {
                WH_KEYBOARD_LL
            };
            let hook = SetWindowsHookExW(kind, Some(handle_button), null_mut(), 0);
            if hook.is_null() {
                use tauri::Emitter;
                let _ =
                    app_handle.emit("copy-button-error", "Shortcut unavailable. Use Ctrl+Alt+C.");
            }
            FILTER.set(hook);
        });
    }

    unsafe extern "system" fn handle_button(code: i32, msg: usize, data: isize) -> isize {
        if code >= 0 && data != 0 {
            let key = BUTTON.get();
            let matches = match msg as u32 {
                WM_XBUTTONDOWN | WM_XBUTTONUP => {
                    let event = &*(data as *const MSLLHOOKSTRUCT);
                    event.flags & LLMHF_INJECTED == 0 && (event.mouseData >> 16) + 4 == key as u32
                }
                WM_KEYDOWN | WM_KEYUP | WM_SYSKEYDOWN | WM_SYSKEYUP => {
                    let event = &*(data as *const KBDLLHOOKSTRUCT);
                    event.vkCode == key as u32 && event.flags & LLKHF_INJECTED == 0
                }
                _ => false,
            };
            if matches {
                let down = matches!(msg as u32, WM_KEYDOWN | WM_SYSKEYDOWN | WM_XBUTTONDOWN);
                let mut press = PRESS.get();
                let focused = TARGET.get() == GetForegroundWindow() as isize;
                let block = press.handle(down, || {
                    focused && verified_game_foreground() && send_copy()
                });
                PRESS.set(press);
                if focused && block {
                    return 1;
                }
            }
        }
        CallNextHookEx(null_mut(), code, msg, data)
    }

    // Only called synchronously on the selected physical press. No retries,
    // timers, arbitrary input sequences, or simulated release of a user's keys.
    unsafe fn send_copy() -> bool {
        if [VK_CONTROL, VK_MENU, VK_SHIFT, VK_LWIN, VK_RWIN, VK_C]
            .iter()
            .any(|&vk| GetAsyncKeyState(vk as i32) < 0)
        {
            return false;
        }
        let key = |vk, flags| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: 0,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        };
        let chord = [
            key(VK_CONTROL, 0),
            key(VK_MENU, 0),
            key(VK_C, 0),
            key(VK_C, KEYEVENTF_KEYUP),
            key(VK_MENU, KEYEVENTF_KEYUP),
            key(VK_CONTROL, KEYEVENTF_KEYUP),
        ];
        let before = (Instant::now(), clipboard_sequence());
        if TARGET.get() != GetForegroundWindow() as isize {
            return false;
        }
        let sent = SendInput(
            chord.len() as u32,
            chord.as_ptr(),
            std::mem::size_of::<INPUT>() as i32,
        );
        // If Windows accepted only part of the batch, release only modifiers
        // pressed by this binding. Never issue a second copy attempt.
        if sent > 0 && sent < chord.len() as u32 {
            let from = match sent {
                1 | 5 => 5,
                2 | 4 => 4,
                _ => 3,
            };
            let releases = &chord[from..];
            SendInput(
                releases.len() as u32,
                releases.as_ptr(),
                std::mem::size_of::<INPUT>() as i32,
            );
        }
        if sent == chord.len() as u32 {
            if let Ok(mut pending) = COPY.lock() {
                *pending = Some(before);
            }
        }
        sent != 0
    }
}

#[cfg(not(windows))]
pub fn take_copy() -> Option<(Instant, u32)> {
    None
}
#[cfg(not(windows))]
pub fn refresh(_: &tauri::AppHandle, _: &mut (isize, u16), _: u16) {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        models::OverlaySettings, ocr_shortcut, validate_buttons, win_overlay::is_copy_target,
    };

    #[test]
    fn f3_by_default_and_no_ocr_registration() {
        for s in [
            OverlaySettings::default(),
            serde_json::from_str("{}").unwrap(),
        ] {
            assert!(s.check_game_copies);
            assert_eq!(s.copy_button, "F3");
            assert_eq!(button_code(&s.copy_button), Some(0x72));
            assert!(!s.ocr_enabled);
            assert_eq!(ocr_shortcut(&s).unwrap(), None);
        }
        for saved in ["", "F4", "Mouse5"] {
            let settings: OverlaySettings = serde_json::from_value(
                serde_json::json!({ "copyButton": saved })
            ).unwrap();
            assert_eq!(settings.copy_button, saved);
        }
        let mut s: OverlaySettings =
            serde_json::from_str(r#"{"checkGameCopies":false,"checkHotkey":"Alt+E"}"#).unwrap();
        assert!(!s.check_game_copies && !s.ocr_enabled);
        s.check_game_copies = true;
        s.copy_button = "F3".into();
        s.ocr_enabled = true;
        assert!(validate_buttons(&s).is_ok());
        for key in ["F3", "Ctrl+C", "Alt+Control+C"] {
            s.check_hotkey = key.into();
            assert!(validate_buttons(&s).is_err());
        }
        s.check_hotkey.clear();
        s.copy_button = "Mouse4".into();
        assert!(validate_buttons(&s).is_err());
        s.mouse_hotkey = "Mouse5".into();
        assert!(validate_buttons(&s).is_ok());
        s.copy_button = "P".into();
        assert!(validate_buttons(&s).is_err());
    }

    #[test]
    fn only_a_foreground_game_can_receive_a_binding() {
        assert!(is_copy_target("PathOfExileSteam.exe", "Path of Exile 2"));
        assert!(!is_copy_target("chrome.exe", "Path of Exile 2"));
        assert!(!is_copy_target("PathOfExile.exe", "Path of Exile"));
        assert!(!is_copy_target("", "Path of Exile 2"));
    }

    #[test]
    fn repeat_and_release_never_send_copy() {
        let mut press = Press::default();
        for consumed in [true, false, true] {
            assert_eq!(press.handle(true, || consumed), consumed);
            for _ in 0..10 {
                assert_eq!(press.handle(true, || panic!("repeat")), consumed);
            }
            assert_eq!(press.handle(false, || panic!("release")), consumed);
        }
    }

    #[test]
    fn copy_is_fresh_and_consumed_once() {
        let mut g = CopyGate::default();
        let now = Instant::now();
        assert!(!g.poll(now, false, true, 1, None));
        assert!(!g.poll(now, true, true, 2, None));
        assert!(g.poll(now, true, true, 2, None));
        assert!(!g.poll(now, true, true, 2, Some((now, 1))));
        assert!(!g.poll(now, true, true, 3, None));
        assert!(!g.poll(now, false, true, 4, None));
        assert!(!g.poll(now, true, true, 4, None));
        assert!(!g.poll(now, false, true, 5, None));
        assert!(g.poll(now, false, true, 5, None));
        assert!(!g.poll(now, true, false, 6, None));
        assert!(!g.poll(now, false, true, 7, None));
        assert!(!g.poll(now, false, true, 8, Some((now, 7))));
        assert!(g.poll(now, false, true, 8, None));
        assert!(!g.poll(now, false, true, 9, None));
        assert!(!g.poll(now, false, true, 9, Some((now, 9))));
        assert!(!g.poll(now + Duration::from_secs(1), false, true, 10, None));
    }

    #[test]
    fn successive_items_wait_for_the_completed_copy_and_ignore_focus_loss() {
        let mut gate = CopyGate::default();
        let mut time = Instant::now();
        let mut tick = |down, focused, seq| {
            time += Duration::from_millis(12);
            gate.poll(time, down, focused, seq, None)
        };
        assert!(!tick(false, true, 10));
        for seq in [12, 14, 16] {
            assert!(!tick(true, true, seq - 1)); // clipboard emptied
            assert!(!tick(false, true, seq)); // game finishes writing after key-up
            assert!(tick(false, true, seq));
            assert!(!tick(false, true, seq));
        }
        assert!(!tick(true, true, 17));
        assert!(!tick(false, false, 17));
        assert!(!tick(false, true, 17));
    }
}
