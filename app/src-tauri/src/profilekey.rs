//! The MX's profile key (top-left by default):
//! - tap: next profile (the heads-up shows its keys for ~2 s);
//! - hold: the heads-up shows the keys of the profile on the deck, for as long as it is held;
//! - hold + another key: jumps to a profile. The other 14 keys stand for the profiles in their
//!   list order (the heads-up shows which key is which while the profile key is held).
//! The profile key never runs the action the profile has on it.

use crate::{peek, AppState};
use std::{
    collections::HashMap,
    sync::Mutex,
    time::{Duration, Instant},
};
use tauri::{AppHandle, Manager};

const HOLD: Duration = Duration::from_millis(350);

struct Held {
    since: Instant,
    /// another key was pressed while holding: releasing doesn't switch to the next profile
    used: bool,
}

static HELD: Mutex<Option<HashMap<String, Held>>> = Mutex::new(None);

fn with_held<T>(f: impl FnOnce(&mut HashMap<String, Held>) -> T) -> T {
    let mut g = HELD.lock().unwrap();
    f(g.get_or_insert_with(HashMap::new))
}

/// Profiles reachable while holding the key: other key position -> profile id.
pub fn picker(app: &AppHandle, deck: &str) -> Vec<(u8, String)> {
    let st = app.state::<AppState>();
    let cfg = st.config.lock().unwrap();
    let Some(pk) = cfg.deck(deck).and_then(|d| d.profile_key()) else { return vec![] };
    (0..15u8).filter(|&k| k != pk).zip(cfg.profiles.iter().filter(|p| p.parent.is_none())).map(|(k, p)| (k, p.id.clone())).collect()
}

/// Returns true when the key event was used here (the normal key action must not run).
pub fn on_key(app: &AppHandle, deck: &str, key: u8, down: bool) -> bool {
    let st = app.state::<AppState>();
    let pk = st.config.lock().unwrap().deck(deck).and_then(|d| d.profile_key());
    let Some(pk) = pk else { return false };
    let holding = with_held(|h| h.contains_key(deck));
    if key == pk || holding {
        crate::log(format!("key {key} {} (profile key {pk}, held {holding})", if down { "down" } else { "up" }));
    }

    if key == pk {
        if down {
            let since = Instant::now();
            with_held(|h| h.insert(deck.to_string(), Held { since, used: false }));
            let (app, deck) = (app.clone(), deck.to_string());
            std::thread::spawn(move || {
                std::thread::sleep(HOLD);
                let held = |used_ok: bool| with_held(|h| h.get(&deck).is_some_and(|x| x.since == since && (used_ok || !x.used)));
                if !held(false) {
                    return;
                }
                show_hold(&app, &deck);
                // the release can land while the map is being shown (its hide then comes first and
                // the map would stay up): watch until the key is let go, then hide the map unless
                // something else showed or hid the heads-up meanwhile
                let turn = peek::hud_turn();
                while held(true) {
                    std::thread::sleep(Duration::from_millis(120));
                }
                if peek::hud_turn() == turn {
                    peek::hide_hud(&app);
                }
            });
        } else if let Some(h) = with_held(|h| h.remove(deck)) {
            if h.used {
                // a profile was picked: its keys stay on screen for a moment
                if let Some(p) = active(app, deck) {
                    peek::show_hud(app, deck, &p, false);
                }
            } else if h.since.elapsed() < HOLD {
                next_profile(app, deck);
            } else {
                peek::hide_hud(app);
            }
        }
        return true;
    }

    if holding {
        if down {
            with_held(|h| if let Some(x) = h.get_mut(deck) { x.used = true });
            let pick = picker(app, deck).into_iter().find(|(k, _)| *k == key);
            crate::log(format!("profile key held + key {key} -> {:?}", pick.as_ref().map(|p| &p.1)));
            if let Some((_, id)) = pick {
                crate::set_active(app, deck, &id, true);
                show_hold(app, deck);
            }
        }
        return true; // while the profile key is held, keys choose profiles and do nothing else
    }
    false
}

fn active(app: &AppHandle, deck: &str) -> Option<String> {
    let st = app.state::<AppState>();
    let a = st.active.lock().unwrap().get(deck).cloned();
    a
}

fn show_hold(app: &AppHandle, deck: &str) {
    if let Some(p) = active(app, deck) {
        peek::show_hud(app, deck, &p, true);
    }
}

fn next_profile(app: &AppHandle, deck: &str) {
    let next = {
        let st = app.state::<AppState>();
        let cfg = st.config.lock().unwrap();
        let cur = st.active.lock().unwrap().get(deck).cloned().unwrap_or_default();
        // folders aren't in the cycle (from inside one, the next is after its parent)
        let top: Vec<&crate::config::Profile> = cfg.profiles.iter().filter(|p| p.parent.is_none()).collect();
        let cur = cfg.profile(&cur).and_then(|p| p.parent.clone()).unwrap_or(cur);
        let i = top.iter().position(|p| p.id == cur).map(|i| i + 1).unwrap_or(0);
        top.get(i % top.len().max(1)).map(|p| p.id.clone())
    };
    if let Some(id) = next {
        crate::set_active(app, deck, &id, true); // set_active shows the heads-up (MX)
    }
}
