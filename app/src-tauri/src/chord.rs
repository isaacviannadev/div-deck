//! Shortcut capture straight from the keyboard (Windows).
//!
//! The editor's "Clique para gravar" listened to key presses inside the app's window. On Windows the
//! system takes combinations with the Windows key (Win+Shift+S, Win+V, Win+D…) before any window
//! sees them, so they could never be recorded, and Win wasn't a modifier the app knew. Here a
//! low-level keyboard hook reads the combination before the system does and swallows it while it
//! records (so Win+Shift+S doesn't also open the snipping tool), then lets go once every key is up.

use serde::Serialize;

#[derive(Clone, Debug, Serialize)]
pub struct Chord {
    pub mods: Vec<String>, // "win", "ctrl", "alt", "shift"
    pub key: String,       // what actions::parse_key reads: "s", "F5", "Return", "code:44"…
}

#[cfg(windows)]
mod imp {
    use super::Chord;
    use std::sync::{mpsc, Mutex};
    use std::time::Duration;
    use windows_sys::Win32::{
        Foundation::{LPARAM, LRESULT, WPARAM},
        System::{LibraryLoader::GetModuleHandleW, Threading::GetCurrentThreadId},
        UI::{
            Input::KeyboardAndMouse::{MapVirtualKeyW, MAPVK_VK_TO_CHAR},
            WindowsAndMessaging::{
                CallNextHookEx, GetMessageW, PostThreadMessageW, SetWindowsHookExW, UnhookWindowsHookEx,
                KBDLLHOOKSTRUCT, LLKHF_INJECTED, MSG, WH_KEYBOARD_LL, WM_KEYDOWN, WM_KEYUP, WM_QUIT, WM_SYSKEYDOWN,
                WM_SYSKEYUP,
            },
        },
    };

    struct Cap {
        tid: u32,
        held: Vec<u32>,           // keys down now (swallowed)
        mods: Vec<&'static str>,  // modifiers down when the key came
        result: Option<Result<Chord, String>>,
    }
    static CAP: Mutex<Option<Cap>> = Mutex::new(None);

    fn modifier(vk: u32) -> Option<&'static str> {
        Some(match vk {
            0x5B | 0x5C => "win",
            0x10 | 0xA0 | 0xA1 => "shift",
            0x11 | 0xA2 | 0xA3 => "ctrl",
            0x12 | 0xA4 | 0xA5 => "alt",
            _ => return None,
        })
    }

    /// Virtual-key code -> the key names the rest of the app uses (keyFromEvent in ui.tsx).
    fn key_name(vk: u32) -> String {
        match vk {
            0x41..=0x5A | 0x30..=0x39 => char::from_u32(vk).unwrap().to_ascii_lowercase().to_string(),
            0x70..=0x87 => format!("F{}", vk - 0x6F),
            0x25 => "Left".into(),
            0x27 => "Right".into(),
            0x26 => "Up".into(),
            0x28 => "Down".into(),
            0x20 => "Space".into(),
            0x0D => "Return".into(),
            0x09 => "Tab".into(),
            0x1B => "Escape".into(),
            0x08 => "Backspace".into(),
            0x2E => "Delete".into(),
            0x24 => "Home".into(),
            0x23 => "End".into(),
            0x21 => "PageUp".into(),
            0x22 => "PageDown".into(),
            _ => {
                // punctuation on this layout (",", "-", "ç"…), else the raw code (Print Screen = code:44)
                let ch = unsafe { MapVirtualKeyW(vk, MAPVK_VK_TO_CHAR) } & 0x7FFF;
                match char::from_u32(ch) {
                    Some(c) if ch != 0 && !c.is_control() => c.to_lowercase().to_string(),
                    _ => format!("code:{vk}"),
                }
            }
        }
    }

    unsafe extern "system" fn hook(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        if code >= 0 {
            let k = unsafe { &*(lp as *const KBDLLHOOKSTRUCT) };
            if k.flags & LLKHF_INJECTED == 0 {
                if let Ok(mut g) = CAP.lock() {
                    if let Some(c) = g.as_mut() {
                        let vk = k.vkCode;
                        match wp as u32 {
                            WM_KEYDOWN | WM_SYSKEYDOWN => {
                                if !c.held.contains(&vk) {
                                    c.held.push(vk);
                                }
                                if c.result.is_none() {
                                    if let Some(m) = modifier(vk) {
                                        if !c.mods.contains(&m) {
                                            c.mods.push(m);
                                        }
                                    } else if vk == 0x1B && c.mods.is_empty() {
                                        c.result = Some(Err("cancelado".into()));
                                    } else {
                                        let order = ["win", "ctrl", "alt", "shift"];
                                        let mods = order.iter().filter(|m| c.mods.contains(m)).map(|m| m.to_string()).collect();
                                        c.result = Some(Ok(Chord { mods, key: key_name(vk) }));
                                    }
                                }
                            }
                            WM_KEYUP | WM_SYSKEYUP => {
                                c.held.retain(|&h| h != vk);
                                if c.result.is_none() {
                                    if let Some(m) = modifier(vk) {
                                        c.mods.retain(|&x| x != m);
                                    }
                                }
                                if c.result.is_some() && c.held.is_empty() {
                                    unsafe { PostThreadMessageW(c.tid, WM_QUIT, 0, 0) };
                                }
                            }
                            _ => {}
                        }
                        return 1; // swallowed: the system never sees the combination being recorded
                    }
                }
            }
        }
        unsafe { CallNextHookEx(std::ptr::null_mut(), code, wp, lp) }
    }

    pub fn capture(timeout: Duration) -> Result<Chord, String> {
        if CAP.lock().unwrap().is_some() {
            return Err("já está gravando".into());
        }
        let (tx, rx) = mpsc::channel::<u32>();
        let worker = std::thread::spawn(move || unsafe {
            let tid = GetCurrentThreadId();
            *CAP.lock().unwrap() = Some(Cap { tid, held: vec![], mods: vec![], result: None });
            let h = SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook), GetModuleHandleW(std::ptr::null()), 0);
            let _ = tx.send(tid);
            if h.is_null() {
                if let Some(c) = CAP.lock().unwrap().as_mut() {
                    c.result = Some(Err("não foi possível ler o teclado".into()));
                }
                return;
            }
            let mut msg: MSG = std::mem::zeroed();
            while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {}
            UnhookWindowsHookEx(h);
        });
        let tid = rx.recv().map_err(|e| e.to_string())?;
        // done once the combination is in and every key is up again (or after the timeout)
        let start = std::time::Instant::now();
        loop {
            std::thread::sleep(Duration::from_millis(20));
            let done = match CAP.lock().unwrap().as_ref() {
                Some(c) => c.result.is_some() && c.held.is_empty(),
                None => true,
            };
            if done || worker.is_finished() || start.elapsed() > timeout {
                break;
            }
        }
        unsafe { PostThreadMessageW(tid, WM_QUIT, 0, 0) };
        let _ = worker.join();
        let cap = CAP.lock().unwrap().take();
        cap.and_then(|c| c.result).unwrap_or_else(|| Err("nenhuma tecla".into()))
    }
}

#[cfg(windows)]
pub fn capture() -> Result<Chord, String> {
    imp::capture(std::time::Duration::from_secs(10))
}

/// Elsewhere the app's window gets every combination, so the editor reads them itself.
#[cfg(not(windows))]
pub fn capture() -> Result<Chord, String> {
    Err("unsupported".into())
}
