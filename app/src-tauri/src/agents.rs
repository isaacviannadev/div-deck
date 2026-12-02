//! AI coding agents on the deck (Claude Code). The app installs HTTP hooks in Claude Code's user
//! settings (~/.claude/settings.json) that post every session event to a tiny server on
//! 127.0.0.1. Each "Agente" key shows one session: blue while it works, amber when it waits for
//! you, green when it finished, red on an error. When Claude asks for a permission, a tap on the
//! key allows it and a long press (0.6 s) denies it; if nobody answers in 25 s, the normal prompt
//! in the terminal takes over.

use serde::Serialize;
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    path::PathBuf,
    sync::{mpsc, Mutex, OnceLock},
    thread,
    time::{Duration, Instant},
};
use tauri::{AppHandle, Emitter, Manager};

use crate::config::Action;

pub const PORT: u16 = 47231;
const HOOK_PATH: &str = "/divdeck/claude";
const MARK: &str = "127.0.0.1:47231/divdeck/";
const HOLD: Duration = Duration::from_secs(25);
const LONG_PRESS: Duration = Duration::from_millis(600);

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum AState {
    Idle,
    Working,
    Waiting,
    Done,
    Error,
}

struct Pending {
    tool: String,
    detail: String,
    tx: mpsc::Sender<bool>,
}

struct Session {
    id: String,
    name: String,
    cwd: String,
    state: AState,
    since: Instant,
    last: Instant,
    pending: Option<Pending>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionDto {
    pub id: String,
    pub name: String,
    pub cwd: String,
    pub state: AState,
    pub seconds: u64,
    /// Permission waiting for an answer: "Bash: npm test"
    pub asking: Option<String>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub installed: bool,
    pub settings_path: String,
    pub sessions: Vec<SessionDto>,
}

fn sessions() -> &'static Mutex<Vec<Session>> {
    static S: OnceLock<Mutex<Vec<Session>>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(vec![]))
}
/// Agent keys held down now: when, and the session whose permission the press answers.
fn presses() -> &'static Mutex<HashMap<(String, u8), (Instant, Option<String>)>> {
    static P: OnceLock<Mutex<HashMap<(String, u8), (Instant, Option<String>)>>> = OnceLock::new();
    P.get_or_init(|| Mutex::new(HashMap::new()))
}

/// The key is held down and shows the press feedback ("SIM" / "NAO"): the redraws leave it alone.
pub fn pressing(deck: &str, key: u8) -> bool {
    presses().lock().unwrap().get(&(deck.to_string(), key)).is_some_and(|p| p.1.is_some())
}

static TICK: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
/// Advances the blink clock (every 450 ms); returns the new value.
pub fn tick() -> u32 {
    TICK.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1
}

fn home() -> PathBuf {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from).unwrap_or_default()
}
pub fn settings_path() -> PathBuf {
    home().join(".claude").join("settings.json")
}

/// Secret the hooks send in a header, so only Claude Code's hooks can drive the keys.
fn token(app: &AppHandle) -> String {
    static T: OnceLock<String> = OnceLock::new();
    T.get_or_init(|| {
        let path = app.path().app_config_dir().map(|d| d.join("agents-token")).unwrap_or_else(|_| PathBuf::from("agents-token"));
        if let Ok(t) = std::fs::read_to_string(&path) {
            let t = t.trim().to_string();
            if t.len() >= 16 {
                return t;
            }
        }
        // no rand crate: mix the clock, the process id and a stack address
        let seed = format!("{:?}{}{:p}", std::time::SystemTime::now(), std::process::id(), &path);
        let mut h: u64 = 0xcbf29ce484222325;
        let mut out = String::new();
        for round in 0..2u64 {
            for b in seed.bytes().chain(round.to_le_bytes()) {
                h ^= b as u64;
                h = h.wrapping_mul(0x100000001b3);
            }
            out.push_str(&format!("{h:016x}"));
        }
        if let Some(d) = path.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let _ = std::fs::write(&path, &out);
        out
    })
    .clone()
}

// ------------------------------------------------------------------ hooks in Claude Code's settings

const EVENTS: [(&str, u32); 8] = [
    ("SessionStart", 5),
    ("UserPromptSubmit", 5),
    ("PostToolUse", 5),
    ("PermissionRequest", 30),
    ("Notification", 5),
    ("Stop", 5),
    ("StopFailure", 5),
    ("SessionEnd", 5),
];

fn is_ours(entry: &Value) -> bool {
    entry.get("hooks").and_then(|h| h.as_array()).is_some_and(|hs| {
        hs.iter().any(|h| h.get("url").and_then(|u| u.as_str()).is_some_and(|u| u.contains(MARK)))
    })
}

pub fn installed() -> bool {
    let Ok(text) = std::fs::read_to_string(settings_path()) else { return false };
    let Ok(v) = serde_json::from_str::<Value>(&text) else { return false };
    v.get("hooks").and_then(|h| h.as_object()).is_some_and(|hooks| hooks.values().any(|list| list.as_array().is_some_and(|l| l.iter().any(is_ours))))
}

/// Add (or remove) the DIV Deck hooks, keeping every other setting and hook as it was.
pub fn install(app: &AppHandle, enable: bool) -> Result<(), String> {
    let path = settings_path();
    let mut v: Value = match std::fs::read_to_string(&path) {
        Ok(t) if !t.trim().is_empty() => serde_json::from_str(&t).map_err(|e| format!("não consegui ler {}: {e}", path.display()))?,
        _ => json!({}),
    };
    if !v.is_object() {
        return Err(format!("{} não é um objeto JSON", path.display()));
    }
    // one backup of the user's own file, the first time we touch it
    let bak = path.with_extension("json.divdeck-backup");
    if path.exists() && !bak.exists() {
        let _ = std::fs::copy(&path, &bak);
    }
    let hooks = v.as_object_mut().unwrap().entry("hooks").or_insert_with(|| json!({}));
    let Some(hooks) = hooks.as_object_mut() else { return Err("\"hooks\" não é um objeto".into()) };
    for list in hooks.values_mut() {
        if let Some(l) = list.as_array_mut() {
            l.retain(|e| !is_ours(e));
        }
    }
    hooks.retain(|_, list| list.as_array().map_or(true, |l| !l.is_empty()));
    if enable {
        let url = format!("http://127.0.0.1:{PORT}{HOOK_PATH}");
        let tk = token(app);
        for (event, timeout) in EVENTS {
            let mut hook = json!({ "type": "http", "url": url, "timeout": timeout, "headers": { "X-DivDeck-Token": tk } });
            if event == "PermissionRequest" {
                hook["statusMessage"] = json!("Aprove ou recuse no DIV Deck…");
            }
            let entry = json!({ "hooks": [hook] });
            let list = hooks.entry(event.to_string()).or_insert_with(|| json!([]));
            if let Some(l) = list.as_array_mut() {
                l.push(entry);
            }
        }
    }
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    let text = serde_json::to_string_pretty(&v).map_err(|e| e.to_string())?;
    std::fs::write(&path, text + "\n").map_err(|e| format!("não consegui gravar {}: {e}", path.display()))?;
    crate::log(format!("agents: Claude Code hooks {}", if enable { "installed" } else { "removed" }));
    Ok(())
}

// ------------------------------------------------------------------ sessions

fn project_name(cwd: &str) -> String {
    cwd.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().filter(|s| !s.is_empty()).unwrap_or("Claude").to_string()
}

fn upsert<'a>(list: &'a mut Vec<Session>, id: &str, cwd: &str) -> &'a mut Session {
    if let Some(i) = list.iter().position(|s| s.id == id) {
        if !cwd.is_empty() && list[i].cwd != cwd {
            list[i].cwd = cwd.to_string();
            list[i].name = project_name(cwd);
        }
        return &mut list[i];
    }
    let now = Instant::now();
    list.push(Session { id: id.to_string(), name: project_name(cwd), cwd: cwd.to_string(), state: AState::Idle, since: now, last: now, pending: None });
    list.last_mut().unwrap()
}

fn set_state(s: &mut Session, st: AState) {
    if s.state != st {
        s.state = st;
        s.since = Instant::now();
    }
    s.last = Instant::now();
}

pub fn status() -> Status {
    let list = sessions().lock().unwrap();
    Status {
        installed: installed(),
        settings_path: settings_path().display().to_string(),
        sessions: list.iter().map(dto).collect(),
    }
}

fn dto(s: &Session) -> SessionDto {
    SessionDto {
        id: s.id.clone(),
        name: s.name.clone(),
        cwd: s.cwd.clone(),
        state: s.state,
        seconds: s.since.elapsed().as_secs(),
        asking: s.pending.as_ref().map(|p| if p.detail.is_empty() { p.tool.clone() } else { format!("{}: {}", p.tool, p.detail) }),
    }
}

/// Index of the session an "Agente" key shows: slot 0 = whoever needs you most, 1.. = by start order.
fn pick(list: &[Session], slot: u8) -> Option<usize> {
    if slot > 0 {
        return (slot as usize <= list.len()).then(|| slot as usize - 1);
    }
    let rank = |s: &Session| match (s.state, s.pending.is_some()) {
        (AState::Waiting, true) => 0,
        (AState::Waiting, false) => 1,
        (AState::Error, _) => 2,
        (AState::Done, _) => 3,
        (AState::Working, _) => 4,
        _ => 5,
    };
    (0..list.len()).min_by_key(|&i| (rank(&list[i]), list[i].since))
}

/// What an "Agente" key looks like now: (LED / tile colour, label, Touch glyph, needs-you blink).
pub fn look(slot: u8) -> (String, String, String, bool) {
    let list = sessions().lock().unwrap();
    let Some(s) = pick(&list, slot).map(|i| &list[i]) else {
        let label = if slot == 0 { "Agentes".to_string() } else { format!("Agente {slot}") };
        return ("1c1f26".into(), label, "txt -".into(), false);
    };
    let name: String = s.name.chars().take(10).collect();
    match (s.state, s.pending.is_some()) {
        // a permission: the tile label turns between the project and how to answer
        (AState::Waiting, true) => {
            let label = match (TICK.load(std::sync::atomic::Ordering::Relaxed) / 3) % 3 {
                0 => name,
                1 => "toque: SIM".into(),
                _ => "segure: NAO".into(),
            };
            ("ffb020".into(), label, "txt ?".into(), true)
        }
        (AState::Waiting, false) => ("ffb020".into(), name, "txt ...".into(), false),
        (AState::Working, _) => ("2a6cff".into(), name, "txt >_".into(), false),
        (AState::Done, _) => ("30d158".into(), name, "txt ok".into(), false),
        (AState::Error, _) => ("ff453a".into(), name, "txt !".into(), false),
        (AState::Idle, _) => ("3a3d43".into(), name, "txt -".into(), false),
    }
}

fn changed(app: &AppHandle) {
    crate::refresh_agent_keys(app, None);
    let _ = app.emit("agents://status", status());
}

// ------------------------------------------------------------------ deck keys

/// Some session waits for you (the MX doesn't rest then: its keys must show it).
pub fn needs_you() -> bool {
    sessions().lock().unwrap().iter().any(|s| s.state == AState::Waiting)
}

/// The permission an "Agente" key would answer now: (project, tool).
pub fn asking(slot: u8) -> Option<(String, String)> {
    let list = sessions().lock().unwrap();
    let s = &list[pick(&list, slot)?];
    s.pending.as_ref().map(|p| (s.name.clone(), p.tool.clone()))
}

/// Called for every key event before the normal actions. True = it was an "Agente" key.
/// A press on a key that shows a permission answers it when released: the key turns green ("SIM")
/// at once and red ("NAO") once held for 0.6 s, so what happens on release is always on the key.
pub fn on_key(app: &AppHandle, deck: &str, key: u8, down: bool, action: &Action) -> bool {
    let Action::Agent { slot } = action else { return false };
    let k = (deck.to_string(), key);
    if down {
        let target = {
            let list = sessions().lock().unwrap();
            pick(&list, *slot).filter(|&i| list[i].pending.is_some()).map(|i| list[i].id.clone())
        };
        let since = Instant::now();
        let asks = target.is_some();
        presses().lock().unwrap().insert(k.clone(), (since, target));
        if asks {
            crate::agent_feedback(app, deck, key, Some(true));
            let app = app.clone();
            thread::spawn(move || {
                thread::sleep(LONG_PRESS);
                let still = presses().lock().unwrap().get(&k).is_some_and(|p| p.0 == since);
                if still {
                    crate::agent_feedback(&app, &k.0, k.1, Some(false));
                }
            });
        }
        return true;
    }
    let Some((since, target)) = presses().lock().unwrap().remove(&k) else { return true };
    let allow = since.elapsed() < LONG_PRESS;
    let mut list = sessions().lock().unwrap();
    match target {
        Some(id) => {
            if let Some(s) = list.iter_mut().find(|s| s.id == id) {
                if let Some(p) = s.pending.take() {
                    crate::log(format!("agents: {} {} ({})", if allow { "allowed" } else { "denied" }, p.tool, s.name));
                    let _ = p.tx.send(allow);
                    set_state(s, AState::Working);
                }
            }
        }
        None => {
            if let Some(i) = pick(&list, *slot) {
                if matches!(list[i].state, AState::Done | AState::Error) {
                    set_state(&mut list[i], AState::Idle); // seen
                }
            }
        }
    }
    drop(list);
    crate::agent_feedback(app, deck, key, None);
    changed(app);
    true
}

// ------------------------------------------------------------------ hook server

pub fn spawn(app: AppHandle) {
    thread::Builder::new()
        .name("divdeck-agents".into())
        .spawn(move || {
            let listener = match TcpListener::bind(("127.0.0.1", PORT)) {
                Ok(l) => l,
                Err(e) => {
                    crate::log(format!("agents: port {PORT} unavailable: {e}"));
                    return;
                }
            };
            for stream in listener.incoming().flatten() {
                let app = app.clone();
                let _ = thread::Builder::new().name("divdeck-hook".into()).spawn(move || {
                    let _ = serve(&app, stream);
                });
            }
        })
        .expect("spawn agents server");
    // stale sessions (Claude closed without SessionEnd) leave after 3 h without events
    thread::Builder::new()
        .name("divdeck-agents-tick".into())
        .spawn(|| loop {
            thread::sleep(Duration::from_secs(60));
            sessions().lock().unwrap().retain(|s| s.pending.is_some() || s.last.elapsed() < Duration::from_secs(3 * 3600));
        })
        .ok();
}

fn respond(stream: &mut TcpStream, code: &str, body: &str) -> std::io::Result<()> {
    write!(stream, "HTTP/1.1 {code}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())?;
    stream.flush()
}

fn serve(app: &AppHandle, mut stream: TcpStream) -> std::io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let path_ok = line.starts_with("POST ") && line.split_whitespace().nth(1) == Some(HOOK_PATH);
    let (mut len, mut tok) = (0usize, String::new());
    loop {
        let mut h = String::new();
        if reader.read_line(&mut h)? == 0 || h == "\r\n" || h == "\n" {
            break;
        }
        let (k, v) = h.split_once(':').unwrap_or((&h, ""));
        match k.trim().to_ascii_lowercase().as_str() {
            "content-length" => len = v.trim().parse().unwrap_or(0),
            "x-divdeck-token" => tok = v.trim().to_string(),
            _ => {}
        }
    }
    if !path_ok {
        return respond(&mut stream, "404 Not Found", "{}");
    }
    if tok != token(app) {
        return respond(&mut stream, "403 Forbidden", "{}");
    }
    let mut body = vec![0u8; len.min(4 << 20)];
    reader.read_exact(&mut body)?;
    let v: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    let out = handle(app, &v);
    respond(&mut stream, "200 OK", &out.to_string())
}

fn handle(app: &AppHandle, v: &Value) -> Value {
    let event = v["hook_event_name"].as_str().unwrap_or("");
    let id = v["session_id"].as_str().unwrap_or("").to_string();
    let cwd = v["cwd"].as_str().unwrap_or("");
    if id.is_empty() {
        return json!({});
    }
    let mut list = sessions().lock().unwrap();
    match event {
        "SessionEnd" => {
            list.retain(|s| s.id != id);
        }
        "SessionStart" => set_state(upsert(&mut list, &id, cwd), AState::Idle),
        "UserPromptSubmit" | "PostToolUse" => {
            let s = upsert(&mut list, &id, cwd);
            s.pending = None;
            set_state(s, AState::Working);
        }
        "Notification" => {
            let kind = v["notification_type"].as_str().unwrap_or("");
            if matches!(kind, "permission_prompt" | "idle_prompt" | "agent_needs_input" | "elicitation_dialog") {
                let s = upsert(&mut list, &id, cwd);
                if s.pending.is_none() {
                    set_state(s, AState::Waiting);
                }
            }
        }
        "Stop" => {
            let s = upsert(&mut list, &id, cwd);
            s.pending = None;
            set_state(s, AState::Done);
        }
        "StopFailure" => {
            let s = upsert(&mut list, &id, cwd);
            s.pending = None;
            set_state(s, AState::Error);
        }
        "PermissionRequest" => {
            let tool = v["tool_name"].as_str().unwrap_or("?").to_string();
            let input = &v["tool_input"];
            let detail = ["command", "file_path", "url", "pattern", "description"]
                .iter()
                .find_map(|k| input[*k].as_str())
                .unwrap_or("")
                .chars()
                .take(80)
                .collect::<String>();
            let (tx, rx) = mpsc::channel();
            let wait = crate::has_agent_keys(app);
            {
                let s = upsert(&mut list, &id, cwd);
                s.pending = wait.then(|| Pending { tool: tool.clone(), detail, tx });
                set_state(s, AState::Waiting);
            }
            drop(list);
            changed(app);
            if !wait {
                return json!({});
            }
            // hold the hook until a key answers (or let the terminal prompt take over)
            let answer = rx.recv_timeout(HOLD).ok();
            {
                let mut list = sessions().lock().unwrap();
                if let Some(s) = list.iter_mut().find(|s| s.id == id) {
                    s.pending = None;
                }
            }
            changed(app);
            return match answer {
                Some(true) => json!({ "hookSpecificOutput": { "hookEventName": "PermissionRequest", "decision": { "behavior": "allow" } } }),
                Some(false) => json!({ "hookSpecificOutput": { "hookEventName": "PermissionRequest", "decision": { "behavior": "deny", "message": "Recusado no DIV Deck." } } }),
                None => json!({}),
            };
        }
        _ => return json!({}),
    }
    drop(list);
    changed(app);
    json!({})
}

// ------------------------------------------------------------------ commands

#[tauri::command]
pub fn agents_status() -> Status {
    status()
}

#[tauri::command]
pub fn agents_install(app: AppHandle, enable: bool) -> Result<Status, String> {
    install(&app, enable)?;
    Ok(status())
}

/// Answer the pending permission of a session from the app (allow / deny).
#[tauri::command]
pub fn agents_answer(app: AppHandle, session: String, allow: bool) -> Result<(), String> {
    let mut list = sessions().lock().unwrap();
    let Some(s) = list.iter_mut().find(|s| s.id == session) else { return Err("sessão não encontrada".into()) };
    let Some(p) = s.pending.take() else { return Err("nada para aprovar".into()) };
    let _ = p.tx.send(allow);
    set_state(s, AState::Working);
    drop(list);
    changed(&app);
    Ok(())
}
