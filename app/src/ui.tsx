import { useEffect, useState, type ReactNode } from "react";
import type { Action, ActionType, AppInfo, LiveSource, MediaKey, Profile, SystemId } from "./api";
import { appIconUrl, installedApps, isWindows } from "./api";

// ------------------------------------------------------------------ icons (24px, stroke)

const P: Record<string, ReactNode> = {
  play: <path d="M7 5.5v13l11-6.5z" />,
  next: <><path d="M5 6l9 6-9 6z" /><path d="M18 6v12" /></>,
  prev: <><path d="M19 6l-9 6 9 6z" /><path d="M6 6v12" /></>,
  volDown: <><path d="M4 9.5h3.5L12 6v12l-4.5-3.5H4z" /><path d="M16 12h4" /></>,
  volUp: <><path d="M4 9.5h3.5L12 6v12l-4.5-3.5H4z" /><path d="M16 12h4M18 10v4" /></>,
  mute: <><path d="M4 9.5h3.5L12 6v12l-4.5-3.5H4z" /><path d="M16 10l4 4M20 10l-4 4" /></>,
  app: <><rect x="4" y="4" width="7" height="7" rx="2" /><rect x="13" y="4" width="7" height="7" rx="2" /><rect x="4" y="13" width="7" height="7" rx="2" /><rect x="13" y="13" width="7" height="7" rx="2" /></>,
  command: <path d="M9 9V6.5A2.5 2.5 0 1 0 6.5 9H9zm0 0h6m-6 0v6m6-6V6.5A2.5 2.5 0 1 1 17.5 9H15zm0 0v6m0 0h-6m6 0v2.5a2.5 2.5 0 1 0 2.5-2.5H15zm-6 0v2.5A2.5 2.5 0 1 1 6.5 15H9z" />,
  link: <><path d="M10 14a4 4 0 0 0 5.7 0l3-3a4 4 0 0 0-5.7-5.7l-1 1" /><path d="M14 10a4 4 0 0 0-5.7 0l-3 3a4 4 0 0 0 5.7 5.7l1-1" /></>,
  type: <><path d="M5 7V5h14v2M12 5v14M9 19h6" /></>,
  terminal: <><rect x="3" y="5" width="18" height="14" rx="2.5" /><path d="M7 10l3 2-3 2M12.5 14.5H17" /></>,
  layers: <><path d="M12 4l8.5 4.5L12 13 3.5 8.5z" /><path d="M3.5 12.5L12 17l8.5-4.5" /></>,
  dot: <circle cx="12" cy="12" r="1.6" />,
  plus: <path d="M12 5v14M5 12h14" />,
  search: <><circle cx="11" cy="11" r="6" /><path d="M20 20l-4.5-4.5" /></>,
  x: <path d="M6 6l12 12M18 6L6 18" />,
  bolt: <path d="M13 3L5 14h6l-1 7 8-11h-6z" />,
  check: <path d="M5 12.5l4.5 4.5L19 7.5" />,
  info: <><circle cx="12" cy="12" r="8.5" /><path d="M12 11v5.5M12 7.6v.1" /></>,
  alert: <><path d="M12 4l9 16H3z" /><path d="M12 10v4.5M12 17.4v.1" /></>,
  trash: <path d="M5 7h14M10 7V5h4v2M7 7l1 12h8l1-12" />,
  usb: <><path d="M12 3v14M9 6l3-3 3 3" /><circle cx="12" cy="19" r="2" /><path d="M12 13l-4-2.5V8M12 11l4-2V7" /></>,
  sun: <><circle cx="12" cy="12" r="3.5" /><path d="M12 3v2M12 19v2M3 12h2M19 12h2M5.6 5.6L7 7M17 17l1.4 1.4M5.6 18.4L7 17M17 7l1.4-1.4" /></>,
  save: <><path d="M5 4h11l3 3v13H5z" /><path d="M8 4v5h7V4M8 20v-6h8v6" /></>,
  warn: <><path d="M12 4l9 16H3z" /><path d="M12 10v4M12 17v.5" /></>,
  record: <circle cx="12" cy="12" r="5" />,
  undo: <><path d="M9 14L4 9l5-5" /><path d="M4 9h10.5a5.5 5.5 0 0 1 0 11H11" /></>,
  redo: <><path d="M15 14l5-5-5-5" /><path d="M20 9H9.5a5.5 5.5 0 0 0 0 11H13" /></>,
  lock: <><rect x="5" y="11" width="14" height="9" rx="2" /><path d="M8 11V8a4 4 0 0 1 8 0v3" /></>,
  screen: <><rect x="3" y="5" width="18" height="12" rx="2.5" /><path d="M9 20h6M12 17v3" /></>,
  keys: <><rect x="3" y="6" width="18" height="12" rx="2.5" /><path d="M7 10h.01M11 10h.01M15 10h.01M7 14h10" /></>,
  // the three decks: MX (keys), Touch (4" wedge, keys on a small screen), Pro (4.3" wide screen, 5 x 3 tiles)
  deckTouch: <><rect x="5" y="3.5" width="14" height="14" rx="2.5" /><path d="M8 21h8" />
    <g fill="currentColor" stroke="none"><rect x="8" y="6.5" width="3.3" height="3.3" rx=".8" /><rect x="12.7" y="6.5" width="3.3" height="3.3" rx=".8" /><rect x="8" y="11.2" width="3.3" height="3.3" rx=".8" /><rect x="12.7" y="11.2" width="3.3" height="3.3" rx=".8" /></g></>,
  deckPro: <><rect x="1.8" y="4" width="20.4" height="13.5" rx="2.6" /><path d="M8.5 21h7M12 17.5V21" />
    <g fill="currentColor" stroke="none">{[0, 1, 2].map((c) => [0, 1].map((r) => <rect key={`${c}${r}`} x={4.6 + c * 5.1} y={6.9 + r * 4.3} width="4" height="3.3" rx=".8" />))}</g></>,
  steps: <><rect x="4" y="4" width="16" height="4.5" rx="1.5" /><rect x="4" y="10" width="16" height="4.5" rx="1.5" /><path d="M4 18.5h9" /></>,
  folder: <path d="M3 7.5A2.5 2.5 0 0 1 5.5 5H9l2 2.5h7.5A2.5 2.5 0 0 1 21 10v6.5a2.5 2.5 0 0 1-2.5 2.5h-13A2.5 2.5 0 0 1 3 16.5z" />,
  pulse: <path d="M3 12h4l2.5-6 4 12 2.5-6H21" />,
  globe: <><circle cx="12" cy="12" r="9" /><path d="M3 12h18M12 3c2.5 2.6 3.8 5.6 3.8 9s-1.3 6.4-3.8 9c-2.5-2.6-3.8-5.6-3.8-9S9.5 5.6 12 3z" /></>,
  gear: <><circle cx="12" cy="12" r="3" /><path d="M19.4 15a1.7 1.7 0 0 0 .3 1.8l.1.1a2 2 0 1 1-2.8 2.8l-.1-.1a1.7 1.7 0 0 0-1.8-.3 1.7 1.7 0 0 0-1 1.5V21a2 2 0 1 1-4 0v-.1a1.7 1.7 0 0 0-1.1-1.5 1.7 1.7 0 0 0-1.8.3l-.1.1a2 2 0 1 1-2.8-2.8l.1-.1a1.7 1.7 0 0 0 .3-1.8 1.7 1.7 0 0 0-1.5-1H3a2 2 0 1 1 0-4h.1a1.7 1.7 0 0 0 1.5-1.1 1.7 1.7 0 0 0-.3-1.8l-.1-.1a2 2 0 1 1 2.8-2.8l.1.1a1.7 1.7 0 0 0 1.8.3H9a1.7 1.7 0 0 0 1-1.5V3a2 2 0 1 1 4 0v.1a1.7 1.7 0 0 0 1 1.5 1.7 1.7 0 0 0 1.8-.3l.1-.1a2 2 0 1 1 2.8 2.8l-.1.1a1.7 1.7 0 0 0-.3 1.8V9a1.7 1.7 0 0 0 1.5 1H21a2 2 0 1 1 0 4h-.1a1.7 1.7 0 0 0-1.5 1z" /></>,
  clock: <><circle cx="12" cy="12" r="8" /><path d="M12 7.5V12l3 2" /></>,
  up: <path d="M7 14l5-5 5 5" />,
  down: <path d="M7 10l5 5 5-5" />,
  rotate: <><path d="M20 12a8 8 0 1 1-2.3-5.6" /><path d="M20 4v4h-4" /></>,
  pin: <><path d="M9 4h6l-1 6 3 3H7l3-3z" /><path d="M12 13v7" /></>,
  key: <><rect x="5" y="5" width="14" height="14" rx="3" /><path d="M9.5 15.5V9l5 6.5V9" /></>,
  mouse: <><rect x="7" y="3.5" width="10" height="17" rx="5" /><path d="M12 3.5V9" /></>,
  swap: <><path d="M4 8h13l-3.5-3.5M20 16H7l3.5 3.5" /></>,
  bot: <><rect x="5" y="8" width="14" height="11" rx="3" /><path d="M12 4.5V8M9.5 13.2h.01M14.5 13.2h.01M3 13v2M21 13v2" /></>,
};
export type IconName = keyof typeof P;

export function Icon({ name, size = 18, className }: { name: IconName; size?: number; className?: string }) {
  return (
    <svg className={className} width={size} height={size} viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth={1.7} strokeLinecap="round" strokeLinejoin="round" aria-hidden>
      {P[name]}
    </svg>
  );
}

// ------------------------------------------------------------------ actions

/** What a key can do. `screen`: only on decks with a screen (Touch, Pro): the MX has no display to show it. */
export const ACTION_TYPES: { type: ActionType; label: string; icon: IconName; screen?: boolean }[] = [
  { type: "openApp", label: "Abrir app", icon: "app" },
  { type: "shortcut", label: "Atalho", icon: "command" },
  { type: "media", label: "Mídia", icon: "play" },
  { type: "openUrl", label: "Link", icon: "link" },
  { type: "typeText", label: "Texto", icon: "type" },
  { type: "shell", label: "Comando", icon: "terminal" },
  { type: "switchProfile", label: "Perfil", icon: "layers" },
  { type: "sequence", label: "Sequência", icon: "steps" },
  { type: "system", label: "Sistema", icon: "gear" },
  { type: "live", label: "Ao vivo", icon: "pulse", screen: true },
  { type: "folder", label: "Pasta", icon: "folder" },
  { type: "webhook", label: "Webhook", icon: "globe" },
  { type: "changeHost", label: "Trocar PC", icon: "swap" },
  { type: "agent", label: "Agente IA", icon: "bot" },
  { type: "none", label: "Nenhuma", icon: "dot" },
];

/** System actions (each done the right way on its OS); `mac: false` = Windows only. */
export const SYSTEM_ACTIONS: { id: SystemId; label: string; hint: string; mac?: boolean }[] = [
  { id: "screenshot", label: "Recortar tela", hint: isWindows ? "Win+Shift+S" : "Captura de Tela (⌘⇧5)" },
  { id: "lock", label: "Bloquear o computador", hint: isWindows ? "Win+L" : "⌃⌘Q" },
  { id: "desktop", label: "Mostrar a área de trabalho", hint: isWindows ? "Win+D" : "Mission Control" },
  { id: "clipboard", label: "Histórico da área de transferência", hint: "Win+V", mac: false },
  { id: "emoji", label: "Emojis", hint: isWindows ? "Win+." : "⌃⌘Espaço" },
  { id: "overview", label: isWindows ? "Visão de tarefas" : "Mission Control", hint: isWindows ? "Win+Tab" : "⌃↑" },
  { id: "desktopNext", label: "Área de trabalho seguinte", hint: isWindows ? "Win+Ctrl+→" : "⌃→" },
  { id: "desktopPrev", label: "Área de trabalho anterior", hint: isWindows ? "Win+Ctrl+←" : "⌃←" },
];

/** Live keys: what they show, and what a tap / hold does. */
export const LIVE_SOURCES: { id: LiveSource; label: string; hint: string; win?: boolean }[] = [
  { id: "clock", label: "Hora", hint: "Mostra a hora." },
  { id: "date", label: "Data", hint: "Mostra o dia e o mês." },
  { id: "timer", label: "Cronômetro", hint: "Toque: começa / pausa. Segure: zera." },
  { id: "pomodoro", label: "Pomodoro (25 min)", hint: "Toque: começa / pausa. Segure: zera. Fica laranja no fim." },
  { id: "cpu", label: "Uso do processador", hint: "Porcentagem de CPU em uso." },
  { id: "ram", label: "Uso da memória", hint: "Porcentagem de memória em uso." },
  { id: "volume", label: "Volume", hint: "Mostra o volume. Toque: mudo.", win: false },
];

/** What a step inside a sequence can be (no nested sequences). */
export const STEP_TYPES: { type: ActionType; label: string; icon: IconName }[] = [
  { type: "shortcut", label: "Atalho", icon: "command" },
  { type: "key", label: "Tecla (jogos)", icon: "key" },
  { type: "typeText", label: "Texto", icon: "type" },
  { type: "wait", label: "Esperar", icon: "clock" },
  { type: "mouse", label: "Clique", icon: "mouse" },
  { type: "keyEvent", label: "Premir/soltar", icon: "key" },
  { type: "changeHost", label: "Trocar PC", icon: "swap" },
  { type: "openApp", label: "Abrir app", icon: "app" },
  { type: "openUrl", label: "Link", icon: "link" },
  { type: "media", label: "Mídia", icon: "play" },
  { type: "shell", label: "Comando", icon: "terminal" },
  { type: "system", label: "Sistema", icon: "gear" },
  { type: "webhook", label: "Webhook", icon: "globe" },
  { type: "switchProfile", label: "Perfil", icon: "layers" },
];

export const MEDIA: { key: MediaKey; label: string; icon: IconName }[] = [
  { key: "playPause", label: "Play / Pausa", icon: "play" },
  { key: "previous", label: "Anterior", icon: "prev" },
  { key: "next", label: "Próxima", icon: "next" },
  { key: "volumeDown", label: "Volume −", icon: "volDown" },
  { key: "volumeUp", label: "Volume +", icon: "volUp" },
  { key: "mute", label: "Mudo", icon: "mute" },
];

export function defaultAction(type: ActionType, profiles: Profile[]): Action {
  switch (type) {
    case "none": return { type };
    case "openApp": return { type, path: "", name: "" };
    case "openUrl": return { type, url: "https://" };
    case "shortcut": return { type, mods: ["cmd"], key: "" };
    case "typeText": return { type, text: "" };
    case "media": return { type, key: "playPause" };
    case "shell": return { type, command: "" };
    case "switchProfile": return { type, profile: profiles[0]?.id ?? "" };
    case "sequence": return { type, steps: [] };
    case "wait": return { type, ms: 500 };
    case "key": return { type, key: "", holdMs: 40, repeat: 1, gapMs: 60 };
    case "keyEvent": return { type, key: "", down: true };
    case "mouse": return { type, button: "left" };
    case "changeHost": return { type, targets: [] };
    case "agent": return { type, slot: 0 };
    case "system": return { type, id: "screenshot" };
    case "live": return { type, source: "clock" };
    case "folder": return { type, profile: "" };
    case "webhook": return { type, url: "", method: "POST", body: "" };
  }
}

/** Recorded macOS key codes ("code:12") and plain names -> what people read ("Q"). */
const MAC_CODES: Record<number, string> = {
  0: "A", 1: "S", 2: "D", 3: "F", 4: "H", 5: "G", 6: "Z", 7: "X", 8: "C", 9: "V", 11: "B", 12: "Q", 13: "W", 14: "E", 15: "R",
  16: "Y", 17: "T", 18: "1", 19: "2", 20: "3", 21: "4", 22: "6", 23: "5", 24: "=", 25: "9", 26: "7", 27: "-", 28: "8", 29: "0",
  30: "]", 31: "O", 32: "U", 33: "[", 34: "I", 35: "P", 36: "↩", 37: "L", 38: "J", 39: "'", 40: "K", 41: ";", 42: "\\", 43: ",",
  44: "/", 45: "N", 46: "M", 47: ".", 48: "⇥", 49: "Espaço", 50: "`", 51: "⌫", 53: "esc", 117: "⌦",
  122: "F1", 120: "F2", 99: "F3", 118: "F4", 96: "F5", 97: "F6", 98: "F7", 100: "F8", 101: "F9", 109: "F10", 103: "F11", 111: "F12",
  123: "←", 124: "→", 125: "↓", 126: "↑", 115: "↖", 119: "↘", 116: "⇞", 121: "⇟",
};
export function keyLabel(key: string): string {
  const m = /^code:(\d+)$/.exec(key);
  if (m) return MAC_CODES[+m[1]] ?? `#${m[1]}`;
  const mods: Record<string, string> = { Meta: isWindows ? "Win" : "⌘", Shift: "⇧", Alt: isWindows ? "Alt" : "⌥", Control: isWindows ? "Ctrl" : "⌃" };
  if (mods[key]) return mods[key];
  return KEY_GLYPH[key] ?? (key.length === 1 ? key.toUpperCase() : key);
}
/** Targets of a ChangeHost, also for the 0.6.0 form (one channel for every device). */
export function hostTargets(a: Extract<Action, { type: "changeHost" }>) {
  if (a.targets?.length) return a.targets.filter((t) => t.host >= 1);
  if (!a.host) return [];
  return a.devices?.length ? a.devices.map((device) => ({ device, host: a.host! })) : [{ device: "", host: a.host }];
}
/** "MX Master 4 for Mac" -> "MX Master 4" */
export const shortDevice = (n: string) => n.replace(/\s+for (Mac|Business)$/i, "");
const MOUSE_LABEL = { left: "esquerdo", right: "direito", middle: "do meio" } as const;

// "win" (the Windows key) exists only on Windows; "cmd" there means Ctrl (profiles made on a Mac)
const MOD_ORDER = ["win", "ctrl", "alt", "shift", "cmd"];
const MOD_GLYPH: Record<string, string> = { ctrl: "⌃", alt: "⌥", shift: "⇧", cmd: "⌘", win: "⊞" };
const KEY_GLYPH: Record<string, string> = {
  Return: "↩", Space: "Espaço", Tab: "⇥", Escape: "esc", Backspace: "⌫", Delete: "⌦",
  Left: "←", Right: "→", Up: "↑", Down: "↓", Home: "↖", End: "↘", PageUp: "⇞", PageDown: "⇟",
};
// declared before MODS: MODS reads it while the module loads (on Windows it was still undefined)
const WIN_MOD: Record<string, string> = { win: "Win", ctrl: "Ctrl", alt: "Alt", shift: "Shift", cmd: "Ctrl" };
export const MODS = (isWindows ? ["win", "ctrl", "alt", "shift"] : ["ctrl", "alt", "shift", "cmd"]).map((m) => ({ id: m, glyph: isWindows ? WIN_MOD[m] : MOD_GLYPH[m] }));

/** The keys a shortcut presses on this system (its own version for this OS, if it has one). */
export function ownShortcut(a: { mods: string[]; key: string; win?: { mods: string[]; key: string }; mac?: { mods: string[]; key: string } }) {
  const own = isWindows ? a.win : a.mac;
  return own?.key ? own : { mods: a.mods, key: a.key };
}

export function formatShortcut(mods: string[], key: string, win = isWindows) {
  if (win) {
    const m = [...new Set(MOD_ORDER.filter((x) => mods.includes(x)).map((x) => WIN_MOD[x]))];
    const k = key.length === 1 ? key.toUpperCase() : key === "Space" ? "Espaço" : key;
    return [...m, k].join("+");
  }
  const m = MOD_ORDER.filter((x) => mods.includes(x)).map((x) => MOD_GLYPH[x]).join("");
  const k = KEY_GLYPH[key] ?? (key.length === 1 ? key.toUpperCase() : key);
  return m + k;
}

/** The modifier buttons for a system (the other one's, for a shortcut's per-system version). */
export const modsFor = (win: boolean) => (win ? ["win", "ctrl", "alt", "shift"] : ["ctrl", "alt", "shift", "cmd"]).map((m) => ({ id: m, glyph: win ? WIN_MOD[m] : MOD_GLYPH[m] }));

/** KeyboardEvent → the key name the Rust side understands. */
export function keyFromEvent(e: KeyboardEvent): string | null {
  const c = e.code;
  if (/^Key[A-Z]$/.test(c)) return c.slice(3).toLowerCase();
  if (/^Digit\d$/.test(c)) return c.slice(5);
  if (/^F\d{1,2}$/.test(c)) return c;
  const named: Record<string, string> = {
    ArrowLeft: "Left", ArrowRight: "Right", ArrowUp: "Up", ArrowDown: "Down", Space: "Space", Enter: "Return",
    NumpadEnter: "Return", Tab: "Tab", Escape: "Escape", Backspace: "Backspace", Delete: "Delete",
    Home: "Home", End: "End", PageUp: "PageUp", PageDown: "PageDown",
  };
  if (named[c]) return named[c];
  if (["Meta", "Control", "Alt", "Shift", "CapsLock"].includes(e.key)) return null;
  return e.key.length === 1 ? e.key.toLowerCase() : null;
}

export function actionIcon(a: Action): IconName {
  if (a.type === "media") return MEDIA.find((m) => m.key === a.key)?.icon ?? "play";
  if (a.type === "wait") return "clock";
  return ACTION_TYPES.find((t) => t.type === a.type)?.icon ?? "dot";
}

export function actionSummary(a: Action, profiles: Profile[]): string {
  switch (a.type) {
    case "none": return "Sem ação";
    case "openApp": return a.name ? `Abre ${a.name}` : "Escolha um app";
    case "openUrl": return a.url.replace(/^https?:\/\//, "");
    case "shortcut": {
      const k = ownShortcut(a);
      return k.key ? formatShortcut(k.mods, k.key) : "Grave um atalho";
    }
    case "typeText": return (a.text ? `“${a.text.slice(0, 24)}${a.text.length > 24 ? "…" : ""}”` : a.submit ? "Enter" : "Texto vazio") + (a.submit && a.text ? " ↩" : "");
    case "media": return MEDIA.find((m) => m.key === a.key)?.label ?? "";
    case "shell": return a.command || "Comando vazio";
    case "switchProfile": return `→ ${profiles.find((p) => p.id === a.profile)?.name ?? "?"}`;
    case "wait": return `Esperar ${(a.ms / 1000).toLocaleString("pt-BR", { maximumFractionDigits: 2 })} s`;
    case "key": return a.key ? `${keyLabel(a.key)}${a.repeat > 1 ? ` ×${a.repeat}` : ""}` : "Escolha a tecla";
    case "keyEvent": return a.key ? `${a.down ? "Premir" : "Soltar"} ${keyLabel(a.key)}` : "Escolha a tecla";
    case "mouse": return `${a.down === undefined ? "Clique" : a.down ? "Premir botão" : "Soltar botão"} ${MOUSE_LABEL[a.button]}`;
    case "changeHost": {
      const t = hostTargets(a);
      if (!t.length) return "Escolha os canais";
      return t.map((x) => `${x.device ? shortDevice(x.device) : "Todos"} → ${x.host}`).join(", ");
    }
    case "agent": return a.slot ? `Sessão ${a.slot} do Claude Code` : "Quem precisa de você";
    case "system": return SYSTEM_ACTIONS.find((x) => x.id === a.id)?.label ?? "";
    case "live": return LIVE_SOURCES.find((x) => x.id === a.source)?.label ?? "";
    case "folder": { const f = profiles.find((p) => p.id === a.profile); return f ? `Pasta ${f.name}` : "Crie a pasta"; }
    case "webhook": return a.url ? `${a.method} ${a.url.replace(/^https?:\/\//, "")}` : "Endereço vazio";
    case "sequence": return a.steps.length ? `${a.steps.length} passo${a.steps.length > 1 ? "s" : ""}: ${a.steps.filter((x) => x.type !== "wait").map((x) => actionSummary(x, profiles)).slice(0, 2).join(", ")}` : "Sequência vazia";
  }
}

// ------------------------------------------------------------------ app icons

export function useApps() {
  const [apps, setApps] = useState<AppInfo[]>([]);
  useEffect(() => { installedApps().then(setApps); }, []);
  return apps;
}

export function AppIcon({ app, path, bundleId, size = 28 }: { app?: AppInfo | null; path?: string; bundleId?: string; size?: number }) {
  const apps = useApps();
  const info = app ?? apps.find((a) => (path && a.path === path) || (bundleId && a.bundleId === bundleId)) ?? null;
  const [src, setSrc] = useState<string | null>(null);
  useEffect(() => {
    let alive = true;
    appIconUrl(info?.icon).then((u) => alive && setSrc(u));
    return () => { alive = false; };
  }, [info?.icon]);
  const name = info?.name ?? path?.split("/").pop()?.replace(/\.app$/, "") ?? bundleId?.split(".").pop() ?? "?";
  if (src) return <img className="app-icon" src={src} width={size} height={size} alt="" />;
  return (
    <span className="app-icon mono" style={{ width: size, height: size, fontSize: size * 0.42 }}>
      {name.slice(0, 1).toUpperCase()}
    </span>
  );
}

export function appName(apps: AppInfo[], bundleId: string | null | undefined) {
  if (!bundleId) return null;
  return apps.find((a) => a.bundleId === bundleId)?.name ?? bundleId.split(".").pop() ?? bundleId;
}

// ------------------------------------------------------------------ small controls

export function Toggle({ checked, onChange, label }: { checked: boolean; onChange: (v: boolean) => void; label: string }) {
  return (
    <label className="toggle">
      <span>{label}</span>
      <button type="button" role="switch" aria-checked={checked} className={checked ? "on" : ""} onClick={() => onChange(!checked)}>
        <i />
      </button>
    </label>
  );
}
