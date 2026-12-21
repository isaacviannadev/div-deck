//! Executes key actions. Keyboard/media events go through enigo on a dedicated thread so a
//! slow action never blocks the serial reader.

use crate::config::{Action, MediaKey};
use enigo::{Button, Direction, Enigo, Key, Keyboard, Mouse, Settings};
use std::{cell::RefCell, process::Command, sync::{mpsc, OnceLock}, thread, time::Duration};

/// Bundle id of the app in front (kept by lib's watcher), for media routing.
pub static FRONT_APP: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

pub enum Job {
    Run(Action),
}

/// Needed to reach the main thread: on recent macOS the keyboard-layout lookups that enigo does
/// (TSMGetInputSourceProperty) abort the app when called from any other thread.
static APP: OnceLock<tauri::AppHandle> = OnceLock::new();

thread_local! {
    static ENIGO: RefCell<Option<Enigo>> = const { RefCell::new(None) };
}

pub fn spawn_worker(app: tauri::AppHandle) -> mpsc::Sender<Job> {
    let _ = APP.set(app);
    let (tx, rx) = mpsc::channel::<Job>();
    thread::Builder::new()
        .name("divdeck-actions".into())
        .spawn(move || {
            for job in rx {
                let Job::Run(action) = job;
                if let Err(e) = run_at(&action, 0) {
                    eprintln!("[divdeck] action failed: {e}");
                }
            }
        })
        .expect("spawn action worker");
    tx
}

fn with_enigo<F>(f: F) -> Result<(), String>
where
    F: FnOnce(&mut Enigo) -> Result<(), String>,
{
    ENIGO.with(|cell| {
        let mut slot = cell.borrow_mut();
        if slot.is_none() {
            let settings = Settings { open_prompt_to_get_permissions: true, ..Settings::default() };
            *slot = Some(Enigo::new(&settings).map_err(|e| e.to_string())?);
        }
        f(slot.as_mut().unwrap())
    })
}

/// Run a keyboard/media operation. macOS: on the main thread (waits for it), elsewhere: right here.
fn kb<F>(f: F) -> Result<(), String>
where
    F: FnOnce(&mut Enigo) -> Result<(), String> + Send + 'static,
{
    #[cfg(target_os = "macos")]
    {
        let app = APP.get().ok_or("app not ready")?;
        let (tx, rx) = mpsc::channel();
        app.run_on_main_thread(move || {
            let _ = tx.send(with_enigo(f));
        })
        .map_err(|e| e.to_string())?;
        rx.recv_timeout(Duration::from_secs(5)).map_err(|_| "keyboard timed out".to_string())?
    }
    #[cfg(not(target_os = "macos"))]
    {
        with_enigo(f)
    }
}

/// Gap between the steps of a sequence, so apps keep up with synthetic input.
const STEP_GAP: Duration = Duration::from_millis(60);

fn run_at(action: &Action, depth: u8) -> Result<(), String> {
    match action {
        Action::None | Action::SwitchProfile { .. } | Action::Agent { .. } | Action::Live { .. } | Action::Folder { .. } => Ok(()), // handled by the caller
        Action::OpenApp { path, name } => open_app(path, name),
        Action::OpenUrl { url } => open_url(url),
        Action::Shell { command, powershell } => shell(command, *powershell),
        Action::System { id } => system(id),
        Action::Webhook { url, method, body, token } => webhook(url, method, body, token),
        Action::Wait { ms } => {
            thread::sleep(Duration::from_millis((*ms).min(10_000) as u64));
            Ok(())
        }
        Action::Sequence { steps, exact } => {
            if depth > 2 {
                return Err("sequence nested too deep".into());
            }
            for (i, step) in steps.iter().enumerate() {
                if i > 0 && !*exact && !matches!(step, Action::Wait { .. }) {
                    thread::sleep(STEP_GAP);
                }
                run_at(step, depth + 1)?;
            }
            Ok(())
        }
        Action::Key { key, hold_ms, repeat, gap_ms } => {
            let k = parse_key(key).or_else(|| parse_mod(key)).ok_or_else(|| format!("unknown key '{key}'"))?;
            let n = (*repeat).clamp(1, 50);
            for i in 0..n {
                if i > 0 {
                    thread::sleep(Duration::from_millis((*gap_ms).min(5_000) as u64));
                }
                kb(move |e| e.key(k, Direction::Press).map_err(|e| e.to_string()))?;
                thread::sleep(Duration::from_millis((*hold_ms).clamp(1, 2_000) as u64));
                kb(move |e| e.key(k, Direction::Release).map_err(|e| e.to_string()))?;
            }
            Ok(())
        }
        Action::KeyEvent { key, down } => {
            let k = parse_key(key).or_else(|| parse_mod(key)).ok_or_else(|| format!("unknown key '{key}'"))?;
            let d = if *down { Direction::Press } else { Direction::Release };
            kb(move |e| e.key(k, d).map_err(|e| e.to_string()))
        }
        Action::Mouse { button, down } => {
            let b = match button.as_str() {
                "right" => Button::Right,
                "middle" => Button::Middle,
                _ => Button::Left,
            };
            let d = match down {
                None => Direction::Click,
                Some(true) => Direction::Press,
                Some(false) => Direction::Release,
            };
            kb(move |e| e.button(b, d).map_err(|e| e.to_string()))
        }
        Action::ChangeHost { targets, host, devices } => {
            crate::logi::change_host(Action::host_plan(targets, *host, devices)).map(|_| ())
        }
        Action::TypeText { text, submit } => {
            if !text.is_empty() {
                let t = text.clone();
                kb(move |e| e.text(&t).map_err(|e| e.to_string()))?;
            }
            if *submit {
                thread::sleep(Duration::from_millis(40));
                kb(|e| e.key(Key::Return, Direction::Click).map_err(|e| e.to_string()))?;
            }
            Ok(())
        }
        Action::Media { key } => {
            #[cfg(target_os = "macos")]
            if let Some(player) = media_player(*key) {
                return player_command(player, *key);
            }
            let k = match key {
                MediaKey::PlayPause => Key::MediaPlayPause,
                MediaKey::Next => Key::MediaNextTrack,
                MediaKey::Previous => Key::MediaPrevTrack,
                MediaKey::VolumeUp => Key::VolumeUp,
                MediaKey::VolumeDown => Key::VolumeDown,
                MediaKey::Mute => Key::VolumeMute,
            };
            kb(move |e| e.key(k, Direction::Click).map_err(|e| e.to_string()))
        }
        Action::Shortcut { mods, key, win, mac } => {
            // this system's own version of the shortcut, if the key has one
            let own = if cfg!(windows) { win.as_ref() } else { mac.as_ref() };
            let (mods, key) = match own.filter(|k| !k.key.is_empty()) {
                Some(k) => (&k.mods, &k.key),
                None => (mods, key),
            };
            #[cfg(target_os = "macos")]
            if let Some(r) = mac_system_shortcut(mods, key) {
                return r;
            }
            chord(mods, key)
        }
    }
}

/// A key with modifiers held (in order, released in reverse).
fn chord(mods: &[String], key: &str) -> Result<(), String> {
    let main = parse_key(key).ok_or_else(|| format!("unknown key '{key}'"))?;
    let mods: Vec<Key> = mods.iter().filter_map(|m| parse_mod(m)).collect();
    kb(move |e| {
        for m in &mods {
            e.key(*m, Direction::Press).map_err(|e| e.to_string())?;
        }
        let res = e.key(main, Direction::Click).map_err(|e| e.to_string());
        for m in mods.iter().rev() {
            let _ = e.key(*m, Direction::Release);
        }
        res
    })
}

/// macOS sends play/pause/next to the last "Now Playing" app and, with none, opens Music. When
/// Spotify is the one in use (in front, or running while Music isn't), talk to it directly.
#[cfg(target_os = "macos")]
fn media_player(key: MediaKey) -> Option<&'static str> {
    if !matches!(key, MediaKey::PlayPause | MediaKey::Next | MediaKey::Previous) {
        return None; // volume stays system-wide
    }
    let running = |name: &str| Command::new("/usr/bin/pgrep").args(["-xq", name]).status().is_ok_and(|s| s.success());
    let front = FRONT_APP.lock().unwrap().clone().unwrap_or_default();
    if front == "com.spotify.client" {
        return Some("Spotify");
    }
    if front == "com.apple.Music" {
        return None;
    }
    if running("Spotify") && !running("Music") {
        return Some("Spotify");
    }
    None
}

#[cfg(target_os = "macos")]
fn player_command(app: &str, key: MediaKey) -> Result<(), String> {
    let verb = match key {
        MediaKey::PlayPause => "playpause",
        MediaKey::Next => "next track",
        MediaKey::Previous => "previous track",
        _ => return Ok(()),
    };
    let ok = Command::new("/usr/bin/osascript")
        .args(["-e", &format!("tell application \"{app}\" to {verb}")])
        .status()
        .map_err(|e| e.to_string())?
        .success();
    if ok { Ok(()) } else { Err(format!("{app} did not accept '{verb}' (Automation permission?)")) }
}

fn spawn(cmd: &str, args: &[&str]) -> Result<(), String> {
    let mut c = Command::new(cmd);
    c.args(args);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW: no console flashing
    }
    c.spawn().map(|_| ()).map_err(|e| e.to_string())
}

#[cfg(not(windows))]
fn open_app(path: &str, _name: &str) -> Result<(), String> {
    spawn("open", &["-a", path])
}
#[cfg(not(windows))]
fn open_url(url: &str) -> Result<(), String> {
    spawn("open", &[url])
}
#[cfg(not(windows))]
fn shell(command: &str, _powershell: bool) -> Result<(), String> {
    spawn("/bin/zsh", &["-lc", command])
}

#[cfg(windows)]
fn open_app(path: &str, name: &str) -> Result<(), String> {
    // path is a Start-menu .lnk or an .exe; built-in presets only carry the app name,
    // so look that up among the Start-menu shortcuts.
    // Store apps: "shell:AppsFolder\\<AppID>"
    if path.starts_with("shell:") || std::path::Path::new(path).exists() {
        return spawn("explorer.exe", &[path]);
    }
    let want = name.to_lowercase();
    let apps = crate::apps::list();
    let hit = apps.iter().find(|a| a.name.to_lowercase() == want)
        .or_else(|| apps.iter().find(|a| a.name.to_lowercase().contains(&want)));
    match hit {
        Some(a) => spawn("explorer.exe", &[&a.path]),
        None => Err(format!("app '{name}' not found in the Start menu")),
    }
}
#[cfg(windows)]
fn open_url(url: &str) -> Result<(), String> {
    spawn("rundll32.exe", &["url.dll,FileProtocolHandler", url])
}
#[cfg(windows)]
fn shell(command: &str, powershell: bool) -> Result<(), String> {
    if powershell {
        return spawn("powershell.exe", &["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", command]);
    }
    spawn("cmd.exe", &["/C", command])
}

/// macOS only obeys some of its own shortcuts from the real keyboard (screenshots, Mission Control,
/// switching desktops): a recorded ⌘⇧4 sent as a synthetic key does nothing. Those go the direct way.
#[cfg(target_os = "macos")]
fn mac_system_shortcut(mods: &[String], key: &str) -> Option<Result<(), String>> {
    let has = |m: &str| mods.iter().any(|x| x == m);
    let only = |want: &[&str]| want.iter().all(|m| has(m)) && mods.len() == want.len();
    let keys = |script: &str| spawn("/usr/bin/osascript", &["-e", &format!("tell application \"System Events\" to {script}")]);
    Some(match key {
        // ⌘⇧3 whole screen, ⌘⇧4 a selection (+⌃: to the clipboard), ⌘⇧5 the toolbar
        "3" if only(&["cmd", "shift"]) => spawn("/usr/sbin/screencapture", &[&desktop_shot()]),
        "3" if only(&["cmd", "shift", "ctrl"]) => spawn("/usr/sbin/screencapture", &["-c"]),
        "4" if only(&["cmd", "shift"]) => spawn("/usr/sbin/screencapture", &["-i", &desktop_shot()]),
        "4" if only(&["cmd", "shift", "ctrl"]) => spawn("/usr/sbin/screencapture", &["-i", "-c"]),
        "5" if only(&["cmd", "shift"]) => spawn("/usr/bin/open", &["-a", "Screenshot"]),
        "Up" if only(&["ctrl"]) => spawn("/usr/bin/open", &["-a", "Mission Control"]),
        "Right" if only(&["ctrl"]) => keys("key code 124 using control down"),
        "Left" if only(&["ctrl"]) => keys("key code 123 using control down"),
        _ => return None,
    })
}

/// Where ⌘⇧3 / ⌘⇧4 put the picture: the Desktop, named like macOS does.
#[cfg(target_os = "macos")]
fn desktop_shot() -> String {
    let home = std::env::var("HOME").unwrap_or_default();
    let now = chrono::Local::now();
    format!("{home}/Desktop/Captura de Tela {}.png", now.format("%Y-%m-%d às %H.%M.%S"))
}

/// The system actions, each the way its OS does it.
fn system(id: &str) -> Result<(), String> {
    let s = |v: &[&str]| v.iter().map(|m| m.to_string()).collect::<Vec<_>>();
    #[cfg(windows)]
    {
        match id {
            "screenshot" => chord(&s(&["win", "shift"]), "s"),
            "lock" => {
                // Win+L can't be sent as keys: Windows only locks for the real keyboard
                use windows_sys::Win32::System::Shutdown::LockWorkStation;
                if unsafe { LockWorkStation() } != 0 { Ok(()) } else { Err("lock failed".into()) }
            }
            "desktop" => chord(&s(&["win"]), "d"),
            "clipboard" => chord(&s(&["win"]), "v"),
            "emoji" => chord(&s(&["win"]), "."),
            "desktopNext" => chord(&s(&["win", "ctrl"]), "Right"),
            "desktopPrev" => chord(&s(&["win", "ctrl"]), "Left"),
            "overview" => chord(&s(&["win"]), "Tab"),
            _ => Err(format!("unknown system action '{id}'")),
        }
    }
    // macOS takes its own shortcuts (⌘⇧5, ⌃→, ⌃⌘Q…) only from the real keyboard, not from synthetic
    // key events: open the system's own app, or have System Events press the keys
    #[cfg(not(windows))]
    {
        let _ = s;
        let keys = |script: &str| spawn("/usr/bin/osascript", &["-e", &format!("tell application \"System Events\" to {script}")]);
        match id {
            "screenshot" => spawn("/usr/bin/open", &["-a", "Screenshot"]),
            "lock" => keys("keystroke \"q\" using {control down, command down}"),
            "desktop" => spawn("/System/Applications/Mission Control.app/Contents/MacOS/Mission Control", &["1"]),
            "clipboard" => Err("o macOS não tem histórico da área de transferência".into()),
            "emoji" => keys("key code 49 using {control down, command down}"),
            "desktopNext" => keys("key code 124 using control down"),
            "desktopPrev" => keys("key code 123 using control down"),
            "overview" => spawn("/usr/bin/open", &["-a", "Mission Control"]),
            _ => Err(format!("unknown system action '{id}'")),
        }
    }
}

/// A webhook / Home Assistant call. Runs on the actions thread, so a slow server only delays the
/// next action of this deck; 8 s at most.
fn webhook(url: &str, method: &str, body: &str, token: &str) -> Result<(), String> {
    let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(8)).build();
    let mut req = if method.eq_ignore_ascii_case("GET") { agent.get(url) } else { agent.post(url) };
    if !token.is_empty() {
        req = req.set("Authorization", &format!("Bearer {token}"));
    }
    let res = if method.eq_ignore_ascii_case("GET") {
        req.call()
    } else {
        let t = body.trim_start();
        let ct = if t.starts_with('{') || t.starts_with('[') { "application/json" } else { "text/plain" };
        req.set("Content-Type", ct).send_string(body)
    };
    match res {
        Ok(_) => Ok(()),
        Err(ureq::Error::Status(code, _)) => Err(format!("webhook: HTTP {code}")),
        Err(e) => Err(format!("webhook: {e}")),
    }
}

fn parse_mod(m: &str) -> Option<Key> {
    Some(match m {
        // profiles are written with macOS modifiers; on Windows ⌘ maps to Ctrl
        "cmd" if cfg!(windows) => Key::Control,
        "cmd" => Key::Meta,
        "ctrl" | "Control" => Key::Control,
        "alt" | "Alt" => Key::Alt,
        "shift" | "Shift" => Key::Shift,
        "Meta" | "win" => Key::Meta,   // "win": the Windows key, recorded on Windows
        _ => return None,
    })
}

pub(crate) fn parse_key(k: &str) -> Option<Key> {
    if let Some(code) = k.strip_prefix("code:") {
        return code.parse::<u32>().ok().map(Key::Other); // raw key code (recorded on this OS)
    }
    let mut chars = k.chars();
    if let (Some(c), None) = (chars.next(), chars.next()) {
        return Some(Key::Unicode(c.to_ascii_lowercase()));
    }
    Some(match k {
        "Return" | "Enter" => Key::Return,
        "Space" => Key::Space,
        "Tab" => Key::Tab,
        "Escape" => Key::Escape,
        "Backspace" => Key::Backspace,
        "Delete" => Key::Delete,
        "Left" => Key::LeftArrow,
        "Right" => Key::RightArrow,
        "Up" => Key::UpArrow,
        "Down" => Key::DownArrow,
        "Home" => Key::Home,
        "End" => Key::End,
        "PageUp" => Key::PageUp,
        "PageDown" => Key::PageDown,
        f if f.starts_with('F') => match f[1..].parse::<u8>().ok()? {
            1 => Key::F1,
            2 => Key::F2,
            3 => Key::F3,
            4 => Key::F4,
            5 => Key::F5,
            6 => Key::F6,
            7 => Key::F7,
            8 => Key::F8,
            9 => Key::F9,
            10 => Key::F10,
            11 => Key::F11,
            12 => Key::F12,
            13 => Key::F13,
            14 => Key::F14,
            15 => Key::F15,
            16 => Key::F16,
            17 => Key::F17,
            18 => Key::F18,
            19 => Key::F19,
            20 => Key::F20,
            _ => return None,
        },
        _ => return None,
    })
}

/// Accessibility permission is required to send keystrokes on macOS.
#[cfg(target_os = "macos")]
pub fn accessibility_trusted() -> bool {
    #[link(name = "ApplicationServices", kind = "framework")]
    unsafe extern "C" {
        fn AXIsProcessTrusted() -> bool;
    }
    unsafe { AXIsProcessTrusted() }
}

#[cfg(not(target_os = "macos"))]
pub fn accessibility_trusted() -> bool {
    true
}

/// Ask macOS for the Accessibility permission (system prompt + entry in Settings).
/// `reset` first clears a stale entry: after an update signed differently, the switch can show "on"
/// for the old build while the new one isn't actually trusted.
#[cfg(target_os = "macos")]
pub fn request_accessibility(reset: bool) -> bool {
    use std::ffi::c_void;
    if reset {
        let _ = Command::new("/usr/bin/tccutil").args(["reset", "Accessibility", "com.divtecnologia.divdeck"]).status();
    }
    #[link(name = "ApplicationServices", kind = "framework")]
    unsafe extern "C" {
        static kAXTrustedCheckOptionPrompt: *const c_void;
        fn AXIsProcessTrustedWithOptions(options: *const c_void) -> bool;
    }
    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        static kCFBooleanTrue: *const c_void;
        static kCFTypeDictionaryKeyCallBacks: u8;
        static kCFTypeDictionaryValueCallBacks: u8;
        fn CFDictionaryCreate(alloc: *const c_void, keys: *const *const c_void, values: *const *const c_void, n: isize,
                              kcb: *const c_void, vcb: *const c_void) -> *const c_void;
        fn CFRelease(cf: *const c_void);
    }
    unsafe {
        let keys = [kAXTrustedCheckOptionPrompt];
        let values = [kCFBooleanTrue];
        let dict = CFDictionaryCreate(
            std::ptr::null(), keys.as_ptr(), values.as_ptr(), 1,
            &raw const kCFTypeDictionaryKeyCallBacks as *const c_void, &raw const kCFTypeDictionaryValueCallBacks as *const c_void,
        );
        let ok = AXIsProcessTrustedWithOptions(dict);
        if !dict.is_null() {
            CFRelease(dict);
        }
        ok
    }
}

#[cfg(not(target_os = "macos"))]
pub fn request_accessibility(_reset: bool) -> bool {
    true
}
