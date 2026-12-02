//! A quick look at what the deck's keys do, outside the main window:
//! - the menu-bar icon shows the active profile's name; a click opens a small panel ("peek") with
//!   the deck's 15 keys and the profiles to switch to (right-click keeps the menu);
//! - when an MX deck changes profile, a heads-up ("hud") shows the profile and its keys for ~2 s in
//!   a corner of the screen, without taking the focus.
//! Both are hidden webview windows of the same UI (index.html?view=peek / ?view=hud).

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tauri::{
    tray::{MouseButton, MouseButtonState, TrayIconEvent},
    AppHandle, Emitter, Manager, PhysicalPosition, WebviewUrl, WebviewWindowBuilder,
};

const PEEK_W: f64 = 380.0;
const PEEK_H: f64 = 400.0;
const HUD_W: f64 = 300.0;
const HUD_H: f64 = 210.0;
const HUD_H_HOLD: f64 = 330.0;

pub fn create_windows(app: &AppHandle) -> tauri::Result<()> {
    WebviewWindowBuilder::new(app, "peek", WebviewUrl::App("index.html?view=peek".into()))
        .title("DIV Deck")
        .inner_size(PEEK_W, PEEK_H)
        .resizable(false)
        .decorations(false)
        .transparent(true)
        .shadow(true)
        .always_on_top(true)
        .skip_taskbar(true)
        .visible_on_all_workspaces(true)
        .visible(false)
        .build()?;
    WebviewWindowBuilder::new(app, "hud", WebviewUrl::App("index.html?view=hud".into()))
        .title("DIV Deck")
        .inner_size(HUD_W, HUD_H)
        .resizable(false)
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .visible_on_all_workspaces(true)
        .focused(false)
        .focusable(false)
        .visible(false)
        .build()?;
    if let Some(h) = app.get_webview_window("hud") {
        let _ = h.set_ignore_cursor_events(true);
    }
    Ok(())
}

/// Tray icon click: left toggles the peek panel under (or, on Windows, above) the icon.
pub fn on_tray_event(app: &AppHandle, ev: TrayIconEvent) {
    let TrayIconEvent::Click { rect, button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = ev else { return };
    let Some(w) = app.get_webview_window("peek") else { return };
    if w.is_visible().unwrap_or(false) {
        let _ = w.hide();
        return;
    }
    #[cfg(target_os = "macos")]
    {
        // in points, from the pointer (it is on the icon): with mixed displays the tray's physical
        // rectangle can't be mapped back to a screen reliably
        let _ = &rect;
        let Some((cx, cy)) = cursor_points() else { return };
        let Some((mx, my, mw, _mh, _)) = monitor_at(&w, (cx, cy)) else { return };   // below the menu bar
        let x = (cx - PEEK_W / 2.0).clamp(mx + 8.0, mx + mw - PEEK_W - 8.0);
        let y = my + 4.0;
        let _ = w.set_position(tauri::LogicalPosition::new(x, y));
    }
    #[cfg(not(target_os = "macos"))]
    {
        let scale = w.scale_factor().unwrap_or(1.0);
        let pos = rect.position.to_physical::<f64>(scale);
        let size = rect.size.to_physical::<f64>(scale);
        let (pw, ph) = (PEEK_W * scale, PEEK_H * scale);
        let mut x = pos.x + size.width / 2.0 - pw / 2.0;
        let mut y = pos.y + size.height + 6.0 * scale;
        if let Ok(Some(m)) = w.current_monitor().or_else(|_| w.primary_monitor()) {
            let (mx, my) = (m.position().x as f64, m.position().y as f64);
            let (mw, mh) = (m.size().width as f64, m.size().height as f64);
            if pos.y > my + mh / 2.0 {
                y = pos.y - ph - 6.0 * scale; // taskbar at the bottom
            }
            x = x.clamp(mx + 8.0, mx + mw - pw - 8.0);
        }
        let _ = w.set_position(PhysicalPosition::new(x, y));
    }
    let _ = w.emit("peek://open", ());
    let _ = w.show();
    let _ = w.set_focus();
}

static HUD_GEN: AtomicU64 = AtomicU64::new(0);

/// Show the heads-up for `deck` now showing `profile`, then hide it again.
/// `hold`: the MX's profile key is held: the heads-up stays (with the key -> profile map) until
/// hide_hud(); otherwise it hides by itself after ~2 s.
pub fn show_hud(app: &AppHandle, deck: &str, profile: &str, hold: bool) {
    // the main window already shows it (a held profile key still gets its map)
    if !hold && app.get_webview_window("main").is_some_and(|w| w.is_focused().unwrap_or(false) && w.is_visible().unwrap_or(false)) {
        return;
    }
    let Some(w) = app.get_webview_window("hud") else { return };
    let h = if hold { HUD_H_HOLD } else { HUD_H };
    let _ = w.set_size(tauri::LogicalSize::new(HUD_W, h));
    // on the screen you're working on (where the pointer is), else the main one
    place_hud(&w, h);
    let picker: Vec<_> = if hold { crate::profilekey::picker(app, deck) } else { vec![] };
    let _ = w.emit("hud://show", serde_json::json!({ "deck": deck, "profile": profile, "hold": hold, "picker": picker }));
    let _ = w.show();
    let turn = HUD_GEN.fetch_add(1, Ordering::SeqCst) + 1;
    crate::log(format!("hud: show {profile} (hold {hold}, turn {turn})"));
    if !hold {
        let app = app.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(2300));
            hide_after(&app, turn);
        });
    }
}

/// Changes on every show and hide of the heads-up: tells whether it was touched since.
pub fn hud_turn() -> u64 {
    HUD_GEN.load(Ordering::SeqCst)
}

pub fn hide_hud(app: &AppHandle) {
    let turn = HUD_GEN.fetch_add(1, Ordering::SeqCst) + 1;
    hide_after(app, turn);
}

fn hide_after(app: &AppHandle, turn: u64) {
    if HUD_GEN.load(Ordering::SeqCst) != turn {
        return;
    }
    if let Some(w) = app.get_webview_window("hud") {
        let _ = w.emit("hud://hide", ());
        let (app, w) = (app.clone(), w.clone());
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(220)); // let it fade out
            if HUD_GEN.load(Ordering::SeqCst) == turn {
                let r = w.hide();
                crate::log(format!("hud: hidden (turn {turn}, {:?}, visible now {:?})", r.is_ok(), w.is_visible().ok()));
            }
            let _ = app;
        });
    }
}

/// Bottom-right of the monitor under the pointer. macOS works in points (monitor origins come as
/// points x that monitor's scale, so with mixed displays physical pixels don't add up); Windows in pixels.
fn place_hud(w: &tauri::WebviewWindow, hud_h: f64) {
    #[cfg(target_os = "macos")]
    let cursor = cursor_points();
    #[cfg(not(target_os = "macos"))]
    let cursor = w.cursor_position().ok().map(|c| (c.x, c.y));
    let Some((x, y, mw, mh, k)) = cursor.and_then(|c| monitor_at(w, c)).or_else(|| monitor_at(w, (f64::NAN, f64::NAN))) else { return };
    let (hw, hh, margin) = (HUD_W * k, hud_h * k, 24.0 * k);
    let (px, py) = (x + mw - hw - margin, y + mh - hh - margin);
    #[cfg(target_os = "macos")]
    let _ = w.set_position(tauri::LogicalPosition::new(px, py));
    #[cfg(not(target_os = "macos"))]
    let _ = w.set_position(PhysicalPosition::new(px, py));
}

/// The monitor containing point `p` (the first one if none does), as (x, y, w, h, k) in the
/// platform's window space: points on macOS (monitor origins come as points x that monitor's
/// scale, so physical pixels don't add up across mixed displays), pixels elsewhere; k = units per point.
fn monitor_at(w: &tauri::WebviewWindow, p: (f64, f64)) -> Option<(f64, f64, f64, f64, f64)> {
    let space = |m: &tauri::Monitor| if cfg!(target_os = "macos") { m.scale_factor() } else { 1.0 };
    let bounds = |m: &tauri::Monitor| {
        let s = space(m);
        (m.position().x as f64 / s, m.position().y as f64 / s, m.size().width as f64 / s, m.size().height as f64 / s)
    };
    // the usable part: without the menu bar, the Dock or the taskbar
    let work = |m: &tauri::Monitor| {
        let (s, a) = (space(m), m.work_area());
        (a.position.x as f64 / s, a.position.y as f64 / s, a.size.width as f64 / s, a.size.height as f64 / s, m.scale_factor() / s)
    };
    let monitors = w.available_monitors().ok()?;
    monitors
        .iter()
        .find(|m| { let (x, y, mw, mh) = bounds(m); p.0 >= x && p.0 < x + mw && p.1 >= y && p.1 < y + mh })
        .map(work)
        .or_else(|| w.primary_monitor().ok().flatten().map(|m| work(&m)))
}

#[cfg(target_os = "macos")]
fn cursor_points() -> Option<(f64, f64)> {
    use core_graphics::event::CGEvent;
    use core_graphics::event_source::{CGEventSource, CGEventSourceStateID};
    let src = CGEventSource::new(CGEventSourceStateID::CombinedSessionState).ok()?;
    let p = CGEvent::new(src).ok()?.location();
    Some((p.x, p.y))
}

/// Menu-bar title: the profile on the first connected deck (an MX first: its keys have no labels).
pub fn update_tray_title(app: &AppHandle, title: Option<String>) {
    if let Some(t) = app.tray_by_id("divdeck") {
        let _ = t.set_title(title);
    }
}
