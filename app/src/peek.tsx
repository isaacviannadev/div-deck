// Outside the main window: the menu-bar panel ("peek") and the profile heads-up ("hud").
// Both show the 15 keys of a deck's active profile, laid out like the deck.
import { useEffect, useState } from "react";
import { api, isScreen, isTauri, profileKeyOf, type AppStateDto, type DeckInfo, type KeyConfig, type Profile } from "./api";
import { FaceTile, KeyGlyph } from "./components";
import { profileBg } from "./tileIcons";
import { Icon, actionSummary } from "./ui";
import "./App.css";
import "./peek.css";

/** The deck to show: the first connected MX (no labels on its keys), else any connected deck. */
function pickDeck(decks: DeckInfo[], want?: string | null): DeckInfo | undefined {
  const on = decks.filter((d) => d.connected);
  return on.find((d) => d.id === want) ?? on.find((d) => d.model === "mx") ?? on[0];
}

function MiniKey({ k, profiles, model, bg }: { k: KeyConfig; profiles: Profile[]; model: string; bg: string }) {
  if (isScreen(model)) return <div className="mini-key face"><FaceTile k={k} profiles={profiles} bg={bg} glass={model === "pro43"} /></div>;
  const empty = k.action.type === "none" && !k.label.trim();
  const label = k.label || (empty ? "" : actionSummary(k.action, profiles));
  return (
    <div className={`mini-key ${empty ? "empty" : ""}`} style={{ ["--led" as string]: `#${k.color}` }} title={label}>
      <span className="mini-led" />
      {!empty && <span className="mini-glyph"><KeyGlyph k={k} size={22} /></span>}
      <span className="mini-label">{label}</span>
    </div>
  );
}

function KeyGrid({ profile, profiles, model, profileKey = null }: { profile: Profile; profiles: Profile[]; model: string; profileKey?: number | null }) {
  const bg = profileBg(profile);
  return (
    <div className={`mini-grid ${isScreen(model) ? "screen" : ""}`}>
      {profile.keys.map((k, i) => i === profileKey
        ? <div key={i} className="mini-key pk" style={{ ["--led" as string]: "#ffffff" }}><span className="mini-led" /><span className="mini-glyph"><Icon name="layers" size={18} /></span><span className="mini-label">Perfil</span></div>
        : <MiniKey key={i} k={k} profiles={profiles} model={model} bg={bg} />)}
    </div>
  );
}

function useAppState(refreshOn: string) {
  const [st, setSt] = useState<AppStateDto | null>(null);
  useEffect(() => {
    const load = () => api.getState().then(setSt).catch(() => {});
    load();
    const un = [api.onDecks((decks) => setSt((s) => (s ? { ...s, decks } : s))), api.onEvent(refreshOn, () => load())];
    return () => { un.forEach((p) => p.then((f) => f())); };
  }, [refreshOn]);
  return [st, setSt] as const;
}

export function Peek() {
  const [st] = useAppState("peek://open");
  const [deckId, setDeckId] = useState<string | null>(null);
  if (!st) return <div className="peek" />;
  const { config } = st;
  const deck = pickDeck(st.decks, deckId);
  const connected = st.decks.filter((d) => d.connected);
  const profile = deck ? config.profiles.find((p) => p.id === deck.active) : undefined;
  return (
    <div className="peek">
      <div className="peek-head">
        {connected.length > 1 ? (
          <div className="peek-decks">
            {connected.map((d) => (
              <button key={d.id} className={d.id === deck?.id ? "on" : ""} onClick={() => setDeckId(d.id)} title={d.name}>{d.model === "mx" ? "MX" : d.model === "pro43" ? "Pro" : "Touch"}</button>
            ))}
          </div>
        ) : <span className="peek-deck">{deck?.name ?? "Nenhum deck ligado"}</span>}
        <button className="peek-open" onClick={() => api.showMain()}>Abrir app</button>
      </div>
      {deck && profile ? (
        <>
          <div className="peek-title">{profile.name}</div>
          <KeyGrid profile={profile} profiles={config.profiles} model={deck.model} profileKey={profileKeyOf(deck)} />
          <div className="peek-profiles">
            {config.profiles.map((p) => (
              <button key={p.id} className={p.id === profile.id ? "on" : ""} onClick={() => api.setProfile(deck.id, p.id)}>{p.name}</button>
            ))}
          </div>
        </>
      ) : <p className="peek-empty">Ligue um DIV Deck no USB para ver as teclas aqui.</p>}
    </div>
  );
}

type HudShow = { deck: string; profile: string; hold?: boolean; picker?: [number, string][] };

export function Hud() {
  const [st] = useAppState("hud://show");
  const [shown, setShown] = useState<HudShow | null>(null);
  const [visible, setVisible] = useState(false);
  useEffect(() => {
    const un = [
      api.onEvent<HudShow>("hud://show", (p) => { setShown(p); setVisible(true); }),
      api.onEvent("hud://hide", () => setVisible(false)),
    ];
    return () => { un.forEach((p) => p.then((f) => f())); };
  }, []);
  useEffect(() => {   // in the browser preview (no app behind it): show the first deck right away
    if (!isTauri && st && !shown) {
      const d = pickDeck(st.decks);
      const hold = new URLSearchParams(window.location.search).has("hold");
      if (d) { setShown({ deck: d.id, profile: d.active, hold, picker: hold ? st.config.profiles.slice(0, 14).map((p, i) => [i + 1, p.id]) : [] }); setVisible(true); }
    }
  }, [st, shown]);
  const profile = shown && st?.config.profiles.find((p) => p.id === shown.profile);
  const deck = shown && st?.decks.find((d) => d.id === shown.deck);
  if (!profile || !st) return <div className="hud" />;
  const pickAt = new Map((shown.picker ?? []).map(([k, id]) => [k, id]));
  return (
    <div className={`hud ${visible ? "in" : ""}`}>
      <div className="hud-title"><span>{profile.name}</span><small>{deck?.name}</small></div>
      <KeyGrid profile={profile} profiles={st.config.profiles} model={deck?.model ?? "mx"} profileKey={shown.hold || deck?.model === "mx" ? profileKeyOf(deck) : null} />
      {shown.hold && pickAt.size > 0 && (
        <>
          <div className="hud-sub">Aperte uma tecla para trocar de perfil</div>
          <div className="pick-grid">
            {Array.from({ length: 15 }, (_, k) => {
              const id = pickAt.get(k);
              const p = id ? st.config.profiles.find((x) => x.id === id) : undefined;
              return <div key={k} className={`pick ${p?.id === profile.id ? "on" : ""} ${!p ? "none" : ""}`}>{k === profileKeyOf(deck) ? "●" : p?.name ?? ""}</div>;
            })}
          </div>
        </>
      )}
    </div>
  );
}
