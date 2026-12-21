//! Per-key runtime state: toggle keys (on/off), tap vs hold, and live keys (clock, timers, CPU…).

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// How long a press must last to count as "hold".
pub const HOLD: Duration = Duration::from_millis(450);

/// A pomodoro: 25 min of focus.
const POMODORO: Duration = Duration::from_secs(25 * 60);

// ------------------------------------------------------------------ toggles

static TOGGLED: Mutex<Option<HashSet<(String, u8)>>> = Mutex::new(None);

/// Is this profile's key in its "on" state?
pub fn is_on(profile: &str, key: u8) -> bool {
    TOGGLED.lock().unwrap().as_ref().is_some_and(|s| s.contains(&(profile.to_string(), key)))
}

/// Flip it; returns the new state.
pub fn flip(profile: &str, key: u8) -> bool {
    let mut g = TOGGLED.lock().unwrap();
    let s = g.get_or_insert_with(HashSet::new);
    let k = (profile.to_string(), key);
    if s.remove(&k) {
        false
    } else {
        s.insert(k);
        true
    }
}

// ------------------------------------------------------------------ tap / hold

/// Presses waiting to become a tap (released before HOLD) or a hold: (deck, key) -> pressed at.
static PRESSES: Mutex<Option<HashMap<(String, u8), Instant>>> = Mutex::new(None);

pub fn press(deck: &str, key: u8) -> Instant {
    let at = Instant::now();
    PRESSES.lock().unwrap().get_or_insert_with(HashMap::new).insert((deck.to_string(), key), at);
    at
}

/// Released: true = a tap (the hold hadn't fired yet).
pub fn release(deck: &str, key: u8) -> bool {
    PRESSES.lock().unwrap().get_or_insert_with(HashMap::new).remove(&(deck.to_string(), key)).is_some()
}

/// The hold timer fired: true if this same press is still down (it becomes a hold, the release
/// then does nothing).
pub fn held(deck: &str, key: u8, at: Instant) -> bool {
    let mut g = PRESSES.lock().unwrap();
    let m = g.get_or_insert_with(HashMap::new);
    let k = (deck.to_string(), key);
    if m.get(&k) == Some(&at) {
        m.remove(&k);
        true
    } else {
        false
    }
}

// ------------------------------------------------------------------ live keys

#[derive(Default, Clone, Copy)]
struct Clock {
    since: Option<Instant>, // running since
    acc: Duration,          // before that
}
impl Clock {
    fn elapsed(&self) -> Duration {
        self.acc + self.since.map(|s| s.elapsed()).unwrap_or_default()
    }
}

static TIMERS: Mutex<Option<HashMap<(String, u8), Clock>>> = Mutex::new(None);

/// Tap on a timer / pomodoro: start or pause.
pub fn timer_tap(profile: &str, key: u8) {
    let mut g = TIMERS.lock().unwrap();
    let c = g.get_or_insert_with(HashMap::new).entry((profile.to_string(), key)).or_default();
    match c.since.take() {
        Some(s) => c.acc += s.elapsed(),
        None => c.since = Some(Instant::now()),
    }
}

/// Hold on a timer / pomodoro: back to zero, stopped.
pub fn timer_reset(profile: &str, key: u8) {
    TIMERS.lock().unwrap().get_or_insert_with(HashMap::new).remove(&(profile.to_string(), key));
}

fn timer(profile: &str, key: u8) -> Clock {
    TIMERS.lock().unwrap().get_or_insert_with(HashMap::new).get(&(profile.to_string(), key)).copied().unwrap_or_default()
}

fn mmss(d: Duration) -> String {
    let s = d.as_secs();
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{:02}:{:02}", s / 60, s % 60)
    }
}

static SYS: Mutex<Option<sysinfo::System>> = Mutex::new(None);
static VOLUME: Mutex<Option<(Instant, String)>> = Mutex::new(None);

/// Called about once a second by the live-keys clock: CPU needs two samples apart.
pub fn sample() {
    let mut g = SYS.lock().unwrap();
    let s = g.get_or_insert_with(sysinfo::System::new);
    s.refresh_cpu_usage();
    s.refresh_memory();
}

#[cfg(target_os = "macos")]
fn volume_now() -> String {
    // "output volume" is 0-100; muted shows as such (every 2 s at most: osascript costs ~30 ms)
    let mut g = VOLUME.lock().unwrap();
    if let Some((at, v)) = g.as_ref() {
        if at.elapsed() < Duration::from_secs(2) {
            return v.clone();
        }
    }
    let out = std::process::Command::new("/usr/bin/osascript")
        .args(["-e", "set s to get volume settings", "-e", "if output muted of s then return \"mudo\"", "-e", "return (output volume of s as text) & \"%\""])
        .output();
    let v = out.ok().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).filter(|v| !v.is_empty()).unwrap_or_else(|| "--".into());
    *g = Some((Instant::now(), v.clone()));
    v
}
#[cfg(not(target_os = "macos"))]
fn volume_now() -> String {
    let _ = &VOLUME;
    "--".into()
}

/// Forget the cached volume (after the key muted / unmuted).
pub fn volume_changed() {
    *VOLUME.lock().unwrap() = None;
}


const MO: [&str; 12] = ["jan", "fev", "mar", "abr", "mai", "jun", "jul", "ago", "set", "out", "nov", "dez"];

/// What a live key shows now: (big text, colour override "rrggbb" or "").
pub fn live_text(source: &str, profile: &str, key: u8) -> (String, &'static str) {
    use chrono::{Datelike, Timelike};
    let now = chrono::Local::now();
    match source {
        "clock" => (format!("{:02}:{:02}", now.hour(), now.minute()), ""),
        "date" => (format!("{} {}", now.day(), MO[now.month0() as usize]), ""),
        "timer" => {
            let c = timer(profile, key);
            (mmss(c.elapsed()), if c.since.is_some() { "30d158" } else { "" })
        }
        "pomodoro" => {
            let c = timer(profile, key);
            let e = c.elapsed();
            if e >= POMODORO {
                ("Pausa!".into(), "ff9f0a")
            } else {
                (mmss(POMODORO - e), if c.since.is_some() { "ff453a" } else { "" })
            }
        }
        "cpu" => {
            let g = SYS.lock().unwrap();
            let v = g.as_ref().map(|s| s.global_cpu_usage()).unwrap_or(0.0);
            (format!("{:.0}%", v), "")
        }
        "ram" => {
            let g = SYS.lock().unwrap();
            let v = g.as_ref().map(|s| if s.total_memory() > 0 { s.used_memory() as f64 * 100.0 / s.total_memory() as f64 } else { 0.0 }).unwrap_or(0.0);
            (format!("{:.0}%", v), "")
        }
        "volume" => (volume_now(), ""),
        _ => ("?".into(), ""),
    }
}

/// The name shown under a live key when it has none.
pub fn live_name(source: &str) -> &'static str {
    match source {
        "clock" => "Hora",
        "date" => "Data",
        "timer" => "Cronometro",
        "pomodoro" => "Pomodoro",
        "cpu" => "CPU",
        "ram" => "Memoria",
        "volume" => "Volume",
        _ => "",
    }
}

/// Tap on a live key: what it does.
pub fn live_tap(source: &str, profile: &str, key: u8) -> Option<crate::config::Action> {
    match source {
        "timer" | "pomodoro" => {
            timer_tap(profile, key);
            None
        }
        "volume" => {
            volume_changed();
            Some(crate::config::Action::Media { key: crate::config::MediaKey::Mute })
        }
        _ => None,
    }
}

/// Hold on a live key.
pub fn live_hold(source: &str, profile: &str, key: u8) {
    if matches!(source, "timer" | "pomodoro") {
        timer_reset(profile, key);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Action, KeyConfig};

    #[test]
    fn new_key_options_round_trip() {
        let json = r#"{"label":"Mudo","color":"30d158","action":{"type":"media","key":"mute"},
            "hold":{"type":"system","id":"lock"},
            "toggle":{"action":{"type":"webhook","url":"http://ha.local:8123/api/services/light/toggle","method":"POST","body":"{\"entity_id\":\"light.sala\"}","token":"x"},"label":"Com som","color":"ff453a"}}"#;
        let k: KeyConfig = serde_json::from_str(json).unwrap();
        assert!(matches!(k.hold, Some(Action::System { .. })));
        let back: KeyConfig = serde_json::from_str(&serde_json::to_string(&k).unwrap()).unwrap();
        assert_eq!(k, back);
        let s: Action = serde_json::from_str(r#"{"type":"shortcut","mods":["cmd","shift"],"key":"4","win":{"mods":["win","shift"],"key":"s"}}"#).unwrap();
        assert!(matches!(s, Action::Shortcut { win: Some(_), mac: None, .. }));
        // old configs (no new fields) still load
        let old: Action = serde_json::from_str(r#"{"type":"shell","command":"ls"}"#).unwrap();
        assert_eq!(old, Action::Shell { command: "ls".into(), powershell: false });
        let w: Action = serde_json::from_str(r#"{"type":"webhook","url":"https://x"}"#).unwrap();
        assert!(matches!(w, Action::Webhook { ref method, .. } if method == "POST"));
    }

    #[test]
    fn timers_and_toggles() {
        assert!(!is_on("p", 3));
        assert!(flip("p", 3));
        assert!(is_on("p", 3));
        assert!(!flip("p", 3));
        assert_eq!(live_text("timer", "p", 1).0, "00:00");
        assert_eq!(live_text("pomodoro", "p", 2).0, "25:00");
        timer_tap("p", 1);
        std::thread::sleep(Duration::from_millis(1100));
        assert_eq!(live_text("timer", "p", 1).0, "00:01");
        assert_eq!(live_text("timer", "p", 1).1, "30d158");
        timer_reset("p", 1);
        assert_eq!(live_text("timer", "p", 1).0, "00:00");
        // tap vs hold
        let at = press("d", 0);
        assert!(release("d", 0));
        let at2 = press("d", 0);
        assert!(at2 >= at);
        assert!(held("d", 0, at2));
        assert!(!release("d", 0));
    }
}
