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
const PEEK_H: f64 = 330.0;
const HUD_W: f64 = 300.0;
const HUD_H: f64 = 210.0;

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
            y = pos.y - ph - 6.0 * scale; // taskbar at the bottom (Windows)
        }
        x = x.clamp(mx + 8.0, mx + mw - pw - 8.0);
    }
    let _ = w.set_position(PhysicalPosition::new(x, y));
    let _ = w.emit("peek://open", ());
    let _ = w.show();
    let _ = w.set_focus();
}

static HUD_GEN: AtomicU64 = AtomicU64::new(0);

/// Show the heads-up for `deck` now showing `profile`, then hide it again.
pub fn show_hud(app: &AppHandle, deck: &str, profile: &str) {
    // the main window already shows it
    if app.get_webview_window("main").is_some_and(|w| w.is_focused().unwrap_or(false) && w.is_visible().unwrap_or(false)) {
        return;
    }
    let Some(w) = app.get_webview_window("hud") else { return };
    let scale = w.scale_factor().unwrap_or(1.0);
    if let Ok(Some(m)) = w.primary_monitor() {
        let (mx, my) = (m.position().x as f64, m.position().y as f64);
        let (mw, mh) = (m.size().width as f64, m.size().height as f64);
        let margin = 24.0 * scale;
        let _ = w.set_position(PhysicalPosition::new(mx + mw - HUD_W * scale - margin, my + mh - HUD_H * scale - margin - 48.0 * scale));
    }
    let _ = w.emit("hud://show", serde_json::json!({ "deck": deck, "profile": profile }));
    let _ = w.show();
    let turn = HUD_GEN.fetch_add(1, Ordering::SeqCst) + 1;
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(2300));
        if HUD_GEN.load(Ordering::SeqCst) == turn {
            if let Some(w) = app.get_webview_window("hud") {
                let _ = w.emit("hud://hide", ());
                std::thread::sleep(Duration::from_millis(220)); // let it fade out
                if HUD_GEN.load(Ordering::SeqCst) == turn {
                    let _ = w.hide();
                }
            }
        }
    });
}

/// Menu-bar title: the profile on the first connected deck (an MX first: its keys have no labels).
pub fn update_tray_title(app: &AppHandle, title: Option<String>) {
    if let Some(t) = app.tray_by_id("divdeck") {
        let _ = t.set_title(title);
    }
}
