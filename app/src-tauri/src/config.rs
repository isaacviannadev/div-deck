//! Persistent configuration: profiles, the 15 keys of each profile and their actions.
//! Stored as JSON in the app's config directory (~/Library/Application Support/com.divtecnologia.divdeck).

use serde::{Deserialize, Serialize};
use std::{fs, path::Path};

pub const KEYS: usize = 15;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum MediaKey {
    PlayPause,
    Next,
    Previous,
    VolumeUp,
    VolumeDown,
    Mute,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default, PartialEq)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Action {
    #[default]
    None,
    /// Open (or bring to front) an application bundle.
    OpenApp { path: String, name: String },
    /// Open a URL in the default handler (browser, Slack deep link, etc.).
    OpenUrl { url: String },
    /// Keyboard shortcut. `mods` from: cmd, ctrl, alt, shift (win: the Windows key). `key` is a single
    /// character ("c", "4", "/") or a named key ("F5", "Left", "Return", "Space"...).
    /// `win` / `mac`: a different shortcut on that system (⌘⇧4 on a Mac, Win+Shift+S on Windows).
    Shortcut {
        mods: Vec<String>,
        key: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        win: Option<Keys>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mac: Option<Keys>,
    },
    /// Type a piece of text; `submit` presses Return afterwards (send a chat message, run a command).
    TypeText {
        text: String,
        #[serde(default)]
        submit: bool,
    },
    Media { key: MediaKey },
    /// Run a shell command with /bin/zsh -lc, or cmd.exe /C on Windows (non-blocking);
    /// `powershell`: with PowerShell on Windows.
    Shell {
        command: String,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        powershell: bool,
    },
    /// Something the system does, done the right way on each OS: "screenshot", "lock", "desktop",
    /// "clipboard" (Windows), "emoji", "desktopNext", "desktopPrev", "overview".
    System { id: String },
    /// A key that shows something live and updates on the deck: "clock", "date", "timer",
    /// "pomodoro", "cpu", "ram", "volume" (macOS). Tap: start/pause (timers), mute (volume);
    /// hold: reset (timers).
    Live { source: String },
    /// A page of 15 more keys: shows another profile, whose first key goes back.
    Folder { profile: String },
    /// An HTTP request: a webhook, or a Home Assistant service (`token` = its long-lived token,
    /// sent as "Authorization: Bearer"). `method`: GET or POST (default), `body`: JSON or text.
    Webhook {
        url: String,
        #[serde(default = "post")]
        method: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        body: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        token: String,
    },
    /// Switch the deck to another profile.
    SwitchProfile { profile: String },
    /// Several actions one after the other (a macro): e.g. open Slack, wait, ⌘K, type a name,
    /// Return, type a message, Return. `exact`: no automatic pause between steps (recorded
    /// macros and game combos keep their own timing through Wait steps).
    Sequence {
        steps: Vec<Action>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        exact: bool,
    },
    /// Pause inside a sequence, in milliseconds (capped at 10 s).
    Wait { ms: u32 },
    /// One key pressed like a person does it (held `hold_ms`), `repeat` times with `gap_ms`
    /// between: what games need (a 0 ms click is often missed). `key` is a key name as in
    /// Shortcut, or "code:<n>" for a raw macOS key code (recorded macros).
    Key {
        key: String,
        #[serde(default = "default_hold")]
        hold_ms: u32,
        #[serde(default = "one")]
        repeat: u32,
        #[serde(default = "default_gap")]
        gap_ms: u32,
    },
    /// Press or release a single key (recorded chords such as shift held while clicking).
    KeyEvent { key: String, down: bool },
    /// Mouse button at the current pointer position: click (`down` absent) or press/release.
    Mouse {
        button: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        down: Option<bool>,
    },
    /// Logitech Easy-Switch: each listed device goes to its own computer channel (1-3), e.g.
    /// keyboard -> 2 and mouse -> 3. Old form (0.6.0): `host` for every device in `devices`
    /// (empty = all).
    ChangeHost {
        #[serde(default)]
        targets: Vec<HostTarget>,
        #[serde(default, skip_serializing_if = "is_zero")]
        host: u8,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        devices: Vec<String>,
    },
    /// A Claude Code session on the key (see agents.rs): 0 = whoever needs you, 1.. = by start order.
    /// Tap answers "allow" to a pending permission, a long press "deny".
    Agent {
        #[serde(default)]
        slot: u8,
    },
}

/// A shortcut's keys (the per-system variant of Action::Shortcut).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Keys {
    pub mods: Vec<String>,
    pub key: String,
}

fn post() -> String { "POST".into() }

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct HostTarget {
    pub device: String,
    pub host: u8,
}

impl Action {
    /// (device name, channel) pairs of a ChangeHost; "" = every device.
    pub fn host_plan(targets: &[HostTarget], host: u8, devices: &[String]) -> Vec<(String, u8)> {
        if !targets.is_empty() {
            return targets.iter().filter(|t| t.host >= 1).map(|t| (t.device.clone(), t.host)).collect();
        }
        if host == 0 {
            return vec![];
        }
        if devices.is_empty() { vec![(String::new(), host)] } else { devices.iter().map(|d| (d.clone(), host)).collect() }
    }
}

fn is_zero(v: &u8) -> bool { *v == 0 }

fn default_hold() -> u32 { 40 }
fn default_gap() -> u32 { 60 }
fn one() -> u32 { 1 }

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct KeyConfig {
    pub label: String,
    /// LED colour as "rrggbb".
    pub color: String,
    pub action: Action,
    /// Icon shown on a DIV Deck Pro tile: {"kind":"auto"|"brand"|"emoji"|"image"|"none", ...}.
    /// Only the UI reads it (it renders the picture); kept as-is here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<serde_json::Value>,
    /// Touch / Pro: picture behind the whole tile (JPEG data URL, rendered by the UI into the tile face).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bg_image: Option<String>,
    /// Touch / Pro: show the name over the picture (default true).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub show_label: Option<bool>,
    /// What the key does when held (~0.45 s) instead of tapped. With one, the tap runs on release.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hold: Option<Action>,
    /// A second state: each tap alternates between `action` and `toggle.action`, and the deck shows
    /// the "on" look (name, colour, icon) while it is on. Ex.: mute / unmute.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub toggle: Option<Toggle>,
}

/// The "on" state of a toggle key.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Toggle {
    pub action: Action,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub color: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<serde_json::Value>,
}

impl Default for KeyConfig {
    fn default() -> Self {
        Self { label: String::new(), color: "1c1f26".into(), action: Action::None, icon: None, bg_image: None, show_label: None, hold: None, toggle: None }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Profile {
    pub id: String,
    pub name: String,
    /// Bundle ids that activate this profile automatically when frontmost.
    #[serde(default)]
    pub apps: Vec<String>,
    pub keys: Vec<KeyConfig>,
    /// Touch / Pro: colour behind the tiles, "rrggbb" (default black).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background: Option<String>,
    /// DIV Deck Pro (4.3"): wallpaper {"kind":"color"|"image"|"animated", "image"?: data URL, "preset"?: id}.
    /// Only the UI reads it for now; kept as-is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wallpaper: Option<serde_json::Value>,
    /// A folder's page: the profile it belongs to (its first key goes back there). Folders don't
    /// follow apps and aren't in the profile cycle.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
}

/// A deck the app has seen at least once. Several can be connected at the same time.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DeckConfig {
    pub id: String,
    pub name: String,
    /// "mx" (mechanical keys + LEDs), "pro" (DIV Deck Touch, 4") or "pro43" (DIV Deck Pro, 4.3")
    pub model: String,
    /// Profile this deck shows when no app-linked profile applies.
    pub profile: String,
    /// Follow the app in focus (app-linked profiles) on this deck.
    #[serde(default = "yes")]
    pub follow_app: bool,
    /// Pro only: screen rotated 180°.
    #[serde(default)]
    pub flipped: bool,
    /// Pro only: the status bar above the keys.
    #[serde(default)]
    pub status: StatusBar,
    /// MX only: the key that switches profiles (tap: next profile; hold: shows the keys; hold +
    /// another key: that profile). None = the default (top-left, 0); a negative value = off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile_key: Option<i8>,
    /// The key that shows the AI agents on every profile (whoever needs you; tap approves a
    /// permission, a long press refuses it). None or a negative value = off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_key: Option<i8>,
}

impl DeckConfig {
    /// The MX's profile key, if it has one.
    pub fn profile_key(&self) -> Option<u8> {
        if self.model != "mx" {
            return None;
        }
        match self.profile_key {
            None => Some(0),
            Some(k) if (0..15).contains(&k) => Some(k as u8),
            _ => None,
        }
    }

    /// The pinned agent key, if it has one (the profile key wins the same position).
    pub fn agent_key(&self) -> Option<u8> {
        match self.agent_key {
            Some(k) if (0..15).contains(&k) && self.profile_key() != Some(k as u8) => Some(k as u8),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct StatusBar {
    pub show: bool,
    pub time: bool,
    pub date: bool,
    pub profile: bool,
}
impl Default for StatusBar {
    fn default() -> Self { Self { show: true, time: true, date: true, profile: true } }
}
impl StatusBar {
    pub fn mask(&self) -> u8 {
        (self.show as u8) | (self.time as u8) << 1 | (self.date as u8) << 2 | (self.profile as u8) << 3
    }
}
fn yes() -> bool {
    true
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Config {
    pub profiles: Vec<Profile>,
    /// Profile chosen by the user; the deck falls back to it when no app-linked profile matches.
    pub base_profile: String,
    pub auto_switch: bool,
    /// 0..=96 (the firmware caps it).
    pub brightness: u8,
    pub press_color: String,
    /// Built-in presets already merged into this config.
    #[serde(default)]
    pub presets_version: u32,
    /// Every deck seen so far (connected or not).
    #[serde(default)]
    pub decks: Vec<DeckConfig>,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            profiles: crate::presets::all(),
            base_profile: "default".into(),
            auto_switch: true,
            brightness: 48,
            press_color: "ffffff".into(),
            presets_version: crate::presets::PRESETS_VERSION,
            decks: vec![],
        }
    }
}

impl Config {
    pub fn load(path: &Path) -> Self {
        let mut cfg = fs::read_to_string(path)
            .ok()
            .and_then(|s| serde_json::from_str::<Config>(&s).ok())
            .unwrap_or_default();
        cfg.normalize();
        cfg
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, serde_json::to_vec_pretty(self).unwrap())?;
        fs::rename(tmp, path)
    }

    /// Keep the invariants the rest of the app relies on.
    pub fn normalize(&mut self) {
        if self.profiles.is_empty() {
            *self = Config::default();
        }
        // the standard deck is now called "DIV Deck MX": rename decks still on the old default name
        // and the touch-screen deck is "DIV Deck Touch" (the model id stays "pro" in the config and firmware)
        for d in self.decks.iter_mut().filter(|d| d.model == "pro") {
            if let Some(rest) = d.name.strip_prefix("DIV Deck Pro") {
                d.name = format!("DIV Deck Touch{rest}");
            }
        }
        for d in self.decks.iter_mut().filter(|d| d.model == "mx" || d.model.is_empty()) {
            if d.name == "DIV Deck" {
                d.name = "DIV Deck MX".into();
            } else if let Some(n) = d.name.strip_prefix("DIV Deck ").filter(|n| n.parse::<u32>().is_ok()) {
                d.name = format!("DIV Deck MX {n}");
            }
        }
        if self.presets_version < crate::presets::PRESETS_VERSION {
            // the first-run "Padrão" from v0.1 was a generic demo: swap it for the new launcher,
            // unless the user renamed or edited its keys
            const V0: [&str; 5] = ["Play", "Anterior", "Próxima", "Vol −", "Vol +"];
            if self.presets_version == 0 {
                if let Some(i) = self.profiles.iter().position(|p| p.id == "default") {
                    let labels: Vec<&str> = self.profiles[i].keys.iter().take(5).map(|k| k.label.as_str()).collect();
                    if labels == V0 && self.profiles[i].keys[5].label == "Terminal" {
                        self.profiles[i] = crate::presets::all().remove(0);
                    }
                }
            }
            // v1 -> v2: built-in profiles the user never edited get the new keys (icons, clearer names)
            if self.presets_version < 2 {
                let old = crate::presets_v1::all();
                let same = |a: &[crate::config::KeyConfig], b: &[crate::config::KeyConfig]| {
                    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.label == y.label && x.action == y.action && x.icon.is_none())
                };
                for new in crate::presets::all() {
                    let Some(o) = old.iter().find(|p| p.id == new.id) else { continue };
                    if let Some(p) = self.profiles.iter_mut().find(|p| p.id == new.id) {
                        if same(&p.keys, &o.keys) {
                            p.keys = new.keys.clone();
                        }
                    }
                }
            }
            // add the built-in profiles the user doesn't have yet (never overwrite edited ones)
            for p in crate::presets::all() {
                if self.profile(&p.id).is_none() {
                    self.profiles.push(p);
                }
            }
            self.presets_version = crate::presets::PRESETS_VERSION;
        }
        // built-in profiles keep the apps they ship with: those can't be unlinked or moved
        for preset in crate::presets::all() {
            if self.profile(&preset.id).is_none() {
                continue;
            }
            for p in &mut self.profiles {
                if p.id == preset.id {
                    for a in preset.apps.iter().rev() {
                        if !p.apps.iter().any(|x| x.eq_ignore_ascii_case(a)) {
                            p.apps.insert(0, a.clone());
                        }
                    }
                } else {
                    p.apps.retain(|x| !preset.apps.iter().any(|a| a.eq_ignore_ascii_case(x)));
                }
            }
        }
        for p in &mut self.profiles {
            p.keys.resize(KEYS, KeyConfig::default());
        }
        if self.profile(&self.base_profile).is_none() {
            self.base_profile = self.profiles[0].id.clone();
        }
        self.brightness = self.brightness.min(96);
        let base = self.base_profile.clone();
        let ids: Vec<String> = self.profiles.iter().map(|p| p.id.clone()).collect();
        for d in &mut self.decks {
            if !ids.contains(&d.profile) {
                d.profile = base.clone();
            }
        }
    }

    pub fn deck(&self, id: &str) -> Option<&DeckConfig> {
        self.decks.iter().find(|d| d.id == id)
    }
    pub fn deck_mut(&mut self, id: &str) -> Option<&mut DeckConfig> {
        self.decks.iter_mut().find(|d| d.id == id)
    }

    pub fn profile(&self, id: &str) -> Option<&Profile> {
        self.profiles.iter().find(|p| p.id == id)
    }

    /// Profile linked to the frontmost app. Entries match the bundle id or, for apps without a
    /// stable one (games), the app name, case-insensitively.
    pub fn profile_for_app(&self, bundle_id: &str, name: &str) -> Option<&Profile> {
        self.profiles.iter().find(|p| {
            p.apps.iter().any(|a| a == bundle_id || (!name.is_empty() && a.eq_ignore_ascii_case(name)))
        })
    }
}
