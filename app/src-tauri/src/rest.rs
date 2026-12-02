//! Computer locked or unused: the MX shows its "waiting" wave instead of the profile colours
//! ("Z 1"), and goes back to them on the first input ("Z 0").

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tauri::{AppHandle, Manager};

/// Minutes without keyboard or mouse input before the decks rest.
const IDLE_SECS: f64 = 5.0 * 60.0;

static RESTING: AtomicBool = AtomicBool::new(false);

/// The line every deck should have now (sent on connect too).
pub fn line() -> &'static str {
    if RESTING.load(Ordering::Relaxed) { "Z 1" } else { "Z 0" }
}

pub fn spawn(app: AppHandle) {
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_secs(2));
        // an AI agent waiting for an answer keeps the keys awake: that's when the deck must show it
        let rest = (screen_locked() || idle_secs().is_some_and(|s| s >= IDLE_SECS)) && !crate::agents::needs_you();
        if rest != RESTING.swap(rest, Ordering::Relaxed) {
            crate::log(if rest { "computer locked or idle: decks rest" } else { "computer in use again" });
            let st = app.state::<crate::AppState>();
            for l in st.decks.connected() {
                if l.model == "mx" {
                    st.decks.send(&l.id, line());
                }
            }
        }
    });
}

#[cfg(target_os = "macos")]
fn idle_secs() -> Option<f64> {
    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGEventSourceSecondsSinceLastEventType(state: i32, event_type: u32) -> f64;
    }
    // combined session state, any input event
    Some(unsafe { CGEventSourceSecondsSinceLastEventType(0, u32::MAX) })
}

#[cfg(target_os = "macos")]
fn screen_locked() -> bool {
    use core_foundation::base::TCFType;
    use core_foundation::boolean::CFBoolean;
    use core_foundation::dictionary::CFDictionary;
    use core_foundation::string::CFString;
    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGSessionCopyCurrentDictionary() -> core_foundation::dictionary::CFDictionaryRef;
    }
    let r = unsafe { CGSessionCopyCurrentDictionary() };
    if r.is_null() {
        return false;
    }
    let d: CFDictionary<CFString, core_foundation::base::CFType> = unsafe { CFDictionary::wrap_under_create_rule(r) };
    d.find(CFString::from_static_string("CGSSessionScreenIsLocked"))
        .and_then(|v| v.downcast::<CFBoolean>())
        .is_some_and(|b| b.into())
}

#[cfg(windows)]
fn idle_secs() -> Option<f64> {
    use windows_sys::Win32::System::SystemInformation::GetTickCount;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
    let mut li = LASTINPUTINFO { cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
    if unsafe { GetLastInputInfo(&mut li) } == 0 {
        return None;
    }
    Some(unsafe { GetTickCount() }.wrapping_sub(li.dwTime) as f64 / 1000.0)
}

#[cfg(windows)]
fn screen_locked() -> bool {
    false // the idle time covers it: a locked Windows session gets no input
}

#[cfg(not(any(target_os = "macos", windows)))]
fn idle_secs() -> Option<f64> {
    None
}

#[cfg(not(any(target_os = "macos", windows)))]
fn screen_locked() -> bool {
    false
}
