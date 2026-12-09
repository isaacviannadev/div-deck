import { useEffect, useRef, useState } from "react";
import { api, agentKeyOf, fwOlder, fwUpdate, isScreen, modelName, profileKeyOf, type DeckInfo, type FirmwareProgress, type Profile, type StatusBar } from "./api";
import { OledPreview } from "./components";
import { toast } from "./feedback";
import { Icon, Toggle, type IconName } from "./ui";

/** Each model has its own glyph: MX keys, Touch small screen, Pro wide screen. */
export const deckIconName = (m?: string): IconName => (m === "pro43" ? "deckPro" : m === "pro" ? "deckTouch" : "keys");

const DEFAULT_STATUS: StatusBar = { show: true, time: true, date: true, profile: true };

const STAGE: Record<FirmwareProgress["stage"], string> = {
  preparing: "Preparando…", writing: "Gravando", verifying: "Conferindo…", restarting: "Reiniciando o deck…", done: "Pronto", error: "Falhou",
};

/** Firmware updates in progress, by deck id (kept outside the picker so closing it loses nothing). */
let fwState: Record<string, FirmwareProgress> = {};
const fwSubs = new Set<() => void>();
let fwListening = false;
function useFirmwareProgress() {
  const [, tick] = useState(0);
  useEffect(() => {
    const f = () => tick((n) => n + 1);
    fwSubs.add(f);
    if (!fwListening) {
      fwListening = true;
      api.onFirmware((p) => { fwState = { ...fwState, [p.deck]: p }; fwSubs.forEach((s) => s()); });
    }
    return () => { fwSubs.delete(f); };
  }, []);
  return fwState;
}

export function startFirmwareUpdate(d: DeckInfo) {
  const to = d.firmwareLatest;
  fwState = { ...fwState, [d.id]: { deck: d.id, stage: "preparing", pct: 0, message: null } };
  fwSubs.forEach((s) => s());
  api.firmwareUpdate(d.id)
    .then((v) => toast.success(`${d.name} atualizado`, { description: `Firmware ${v}` }))
    .catch((e) => {
      fwState = { ...fwState, [d.id]: { deck: d.id, stage: "error", pct: 0, message: String(e) } };
      fwSubs.forEach((s) => s());
      toast.error(`Não foi possível atualizar o ${d.name}`, { description: `${String(e)} Desligue e ligue o USB e tente de novo.` });
    });
  return to;
}

/** Firmware line of a deck: installed version, "update available" with a button, and progress while flashing. */
function FirmwareRow({ deck, progress }: { deck: DeckInfo; progress?: FirmwareProgress }) {
  const busy = progress && progress.stage !== "done" && progress.stage !== "error";
  const next = fwUpdate(deck);
  if (busy) {
    return (
      <div className="fw-row busy">
        <div className="fw-line"><strong>Atualizando firmware</strong><small>{STAGE[progress.stage]}{progress.stage === "writing" ? ` ${progress.pct}%` : ""}</small></div>
        <div className="fw-bar"><span style={{ width: `${progress.stage === "preparing" ? 3 : progress.pct}%` }} /></div>
        <small className="deck-meta">Não desligue o deck do USB.</small>
      </div>
    );
  }
  return (
    <div className={`fw-row ${next ? "has-update" : ""}`}>
      <div className="fw-line">
        <strong>Firmware {deck.firmware ?? "—"}</strong>
        <small>{!deck.connected ? "Ligue o deck para ver" : next ? `${next} disponível` : deck.firmwareLatest ? "Atualizado" : ""}</small>
      </div>
      {next && <button className="btn primary small wide" onClick={() => startFirmwareUpdate(deck)}>Atualizar para {next}</button>}
      {/* reinstall only the same version: a deck already ahead of what this app ships keeps its firmware */}
      {!next && deck.connected && deck.firmwareLatest && deck.firmware && !fwOlder(deck.firmwareLatest, deck.firmware) && (
        <button className="btn plain small fw-again" onClick={() => startFirmwareUpdate(deck)}>Reinstalar firmware {deck.firmwareLatest}</button>
      )}
      {progress?.stage === "error" && <small className="deck-meta fw-err">A última tentativa falhou: {progress.message}</small>}
    </div>
  );
}

const deckSub = (d: DeckInfo, profiles: Profile[], fw?: Record<string, FirmwareProgress>) =>
  fw?.[d.id] && fw[d.id].stage !== "done" && fw[d.id].stage !== "error" ? "Atualizando firmware…" :
  d.connected ? `${d.model === "pro" ? "Touch" : d.model === "pro43" ? "Pro" : "MX"} · ${profiles.find((p) => p.id === d.active)?.name ?? ""}` : "Desligado";

/** Device picker as a cascader (Miller columns): decks → the deck's settings → its status bar / OLED.
 * The trigger shows the whole path, so with several decks it stays clear which one is being edited. */
export function DeckCascader({ decks, deck, profiles, onSelect, onChange, onForget }: {
  decks: DeckInfo[]; deck: DeckInfo | null; profiles: Profile[];
  onSelect: (d: DeckInfo) => void; onChange: (patch: Partial<DeckInfo>) => void; onForget: (d: DeckInfo) => void;
}) {
  const [open, setOpen] = useState(false);
  const [level, setLevel] = useState(1);
  const [name, setName] = useState(deck?.name ?? "");
  const box = useRef<HTMLDivElement>(null);
  const fw = useFirmwareProgress();
  // one toast per deck and version when a deck with older firmware shows up
  const told = useRef(new Set<string>());
  useEffect(() => {
    for (const d of decks) {
      const next = fwUpdate(d);
      if (!next || told.current.has(`${d.id}@${next}`) || fw[d.id]?.stage === "writing") continue;
      told.current.add(`${d.id}@${next}`);
      toast.info(`Firmware ${next} disponível para o ${d.name}`, {
        description: `Instalado: ${d.firmware}`,
        action: { label: "Atualizar", onClick: () => startFirmwareUpdate(d) },
      });
    }
  }, [decks, fw]);
  const anyUpdate = decks.some((d) => fwUpdate(d));
  useEffect(() => setName(deck?.name ?? ""), [deck?.id, deck?.name]);
  useEffect(() => {
    if (!open) return;
    const down = (e: PointerEvent) => { if (box.current && !box.current.contains(e.target as Node)) setOpen(false); };
    const key = (e: KeyboardEvent) => {
      if ((e.target as HTMLElement).tagName === "INPUT" && e.key !== "Escape") return;
      if (e.key === "Escape" || e.key === "ArrowLeft") {
        e.preventDefault();
        if (level > 1) setLevel(level - 1); else if (e.key === "Escape") setOpen(false);
      } else if (e.key === "ArrowRight" && level < 3 && deck) { e.preventDefault(); setLevel(level + 1); }
      else if ((e.key === "ArrowDown" || e.key === "ArrowUp") && level === 1 && decks.length) {
        e.preventDefault();
        const i = Math.max(0, decks.findIndex((d) => d.id === deck?.id));
        onSelect(decks[(i + (e.key === "ArrowDown" ? 1 : decks.length - 1)) % decks.length]);
      }
    };
    window.addEventListener("pointerdown", down);
    window.addEventListener("keydown", key);
    return () => { window.removeEventListener("pointerdown", down); window.removeEventListener("keydown", key); };
  }, [open, level, deck, decks, onSelect]);

  if (decks.length === 0) {
    return (
      <div className="device cascade-trigger idle">
        <span className="device-icon"><Icon name="usb" size={15} /></span>
        <span className="device-text"><strong>DIV Deck</strong><small>Procurando… ligue o deck no USB</small></span>
        <span className="device-dot" />
      </div>
    );
  }
  const status = deck?.status ?? DEFAULT_STATUS;
  const statusName = isScreen(deck?.model) ? "Barra de estado" : "Tela OLED";
  const statusSum = !status.show ? "Desligada" : ([["time", "Hora"], ["date", "Data"], ["profile", "Perfil"]] as const)
    .filter(([k]) => status[k]).map(([, l]) => l).join(" · ") || "Vazia";
  const setStatus = (p: Partial<StatusBar>) => onChange({ status: { ...status, ...p } });

  return (
    <div className="cascade" ref={box}>
      <button className={`device cascade-trigger ${deck?.connected ? "ok" : ""} ${open ? "open" : ""}`}
        onClick={() => { setOpen(!open); setLevel(deck ? 2 : 1); }} aria-haspopup="menu" aria-expanded={open}>
        <span className={`device-icon m-${deck?.model ?? "mx"}`}><Icon name={deckIconName(deck?.model)} size={15} /></span>
        <span className="device-text">
          <strong>{deck?.name ?? "Escolher deck"}</strong>
          <small>{deck ? deckSub(deck, profiles, fw) : `${decks.length} dispositivos`}</small>
        </span>
        {anyUpdate && <span className="fw-badge" title="Atualização de firmware disponível">↑</span>}
        {decks.length > 1 && <span className="cascade-count">{decks.length}</span>}
        <span className="device-dot" />
        <span className="cascade-chev"><Icon name="down" size={13} /></span>
      </button>

      {open && (
        <div className="cascade-pop" role="menu">
          {/* 1: decks */}
          <div className="cascade-col">
            <div className="cascade-head">Dispositivos</div>
            {decks.map((d) => (
              <button key={d.id} className={`cascade-row ${d.id === deck?.id ? "on" : ""} ${d.connected ? "ok" : ""}`}
                onClick={() => { onSelect(d); setLevel(2); }}>
                <span className={`device-icon m-${d.model}`}><Icon name={deckIconName(d.model)} size={14} /></span>
                <span className="device-text"><strong>{d.name}</strong><small>{deckSub(d, profiles, fw)}</small></span>
                {fwUpdate(d) && <span className="fw-badge" title={`Firmware ${fwUpdate(d)} disponível`}>↑</span>}
                <span className="device-dot" />
                <Icon name="next" size={10} className="cascade-arrow" />
              </button>
            ))}
          </div>

          {/* 2: the deck's settings */}
          {level >= 2 && deck && (
            <div className="cascade-col">
              <div className="cascade-head">
                <button className="cascade-back" onClick={() => setLevel(1)} aria-label="Voltar"><Icon name="prev" size={10} /></button>
                {deck.name}
              </div>
              <div className="cascade-body">
                <input className="deck-name" value={name} maxLength={32} aria-label="Nome do deck"
                  onChange={(e) => setName(e.target.value)}
                  onBlur={() => name.trim() !== deck.name && onChange({ name: name.trim() || modelName(deck.model) })}
                  onKeyDown={(e) => e.key === "Enter" && (e.target as HTMLInputElement).blur()} />
                <small className="deck-meta">{modelName(deck.model)}</small>
                <FirmwareRow deck={deck} progress={fw[deck.id]} />
                <Toggle label="Segue o app em foco" checked={deck.followApp} onChange={(v) => onChange({ followApp: v })} />
                {isScreen(deck.model) && <Toggle label="Tela invertida (180°)" checked={deck.flipped} onChange={(v) => onChange({ flipped: v })} />}
                {deck.model === "mx" && <>
                  <Toggle label="Tecla de perfil (canto superior esquerdo)" checked={profileKeyOf(deck) != null} onChange={(v) => onChange({ profileKey: v ? 0 : -1 })} />
                  <small className="deck-meta">Toque: próximo perfil. Segure: mostra as teclas na tela. Segure e aperte outra tecla: vai para aquele perfil.</small>
                </>}
                <Toggle label="Tecla do agente IA (canto inferior direito)" checked={agentKeyOf(deck) != null} onChange={(v) => onChange({ agentKey: v ? 14 : -1 })} />
                <small className="deck-meta">Igual em todos os perfis. Mostra o Claude Code: toque aprova um pedido, segure 1 s para recusar.</small>
                <button className={`cascade-row sub ${level === 3 ? "on" : ""}`} onClick={() => setLevel(3)}>
                  <span className="device-text"><strong>{statusName}</strong><small>{statusSum}</small></span>
                  <Icon name="next" size={10} className="cascade-arrow" />
                </button>
                {!deck.connected && decks.length > 1 && (
                  <button className="btn plain small danger" onClick={() => onForget(deck)}>Remover da lista</button>
                )}
              </div>
            </div>
          )}

          {/* 3: status bar (Pro) / OLED (MX) */}
          {level >= 3 && deck && (
            <div className="cascade-col">
              <div className="cascade-head">
                <button className="cascade-back" onClick={() => setLevel(2)} aria-label="Voltar"><Icon name="prev" size={10} /></button>
                {statusName}
              </div>
              <div className="cascade-body">
                <Toggle label="Mostrar" checked={status.show} onChange={(v) => setStatus({ show: v })} />
                {status.show && (
                  <div className="status-opts">
                    {([["time", "Hora"], ["date", "Data"], ["profile", "Perfil"]] as const).map(([k, l]) => (
                      <label key={k} className="chk">
                        <input type="checkbox" checked={status[k]} onChange={(e) => setStatus({ [k]: e.target.checked })} />
                        {l}
                      </label>
                    ))}
                  </div>
                )}
                {deck.model === "mx" && (
                  <>
                    <OledPreview status={status} profile={profiles.find((p) => p.id === deck.active)?.name ?? ""} connected={deck.connected} />
                    {deck.connected && deck.firmware && fwOlder(deck.firmware, "1.2.0") && (
                      <small className="deck-meta">A tela OLED precisa do firmware 1.2 ou mais recente.</small>
                    )}
                  </>
                )}
                {isScreen(deck.model) && <small className="deck-meta">Aparece no topo da tela, por cima das teclas.</small>}
              </div>
            </div>
          )}
        </div>
      )}
    </div>
  );
}
