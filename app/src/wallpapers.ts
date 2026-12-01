// Animated wallpapers for the DIV Deck Pro (4.3", 800 x 480). Original, procedural and slow, in the
// spirit of the macOS desktop pictures: flowing colour ribbons, drifting glows, layered hills.
// The same recipe (algorithm + palette + speed) will be drawn by the Pro's firmware; here it powers
// the previews. Everything is a function of time, so a frame can be drawn at any size.

export type WallpaperAlgo = "ribbons" | "glow" | "hills";

export interface WallpaperPreset {
  id: string;
  name: string;
  algo: WallpaperAlgo;
  /** Sky / base, top to bottom. */
  base: [string, string];
  /** Ribbon, glow or hill colours (back to front). */
  colors: string[];
  /** Cycles per minute, roughly. */
  speed: number;
}

export const WALLPAPERS: WallpaperPreset[] = [
  { id: "ondas", name: "Ondas", algo: "ribbons", base: ["#07112b", "#0d2350"], colors: ["#1f6fff", "#3ec7ff", "#8b5cff", "#ff5fa8"], speed: 5 },
  { id: "aurora", name: "Aurora", algo: "glow", base: ["#050a14", "#0a1424"], colors: ["#19e6a1", "#1fa2ff", "#7b5cff", "#2bd4ff"], speed: 4 },
  { id: "dunas", name: "Dunas", algo: "hills", base: ["#ffb86b", "#ff7a59"], colors: ["#e0605a", "#b8465f", "#7e3560", "#3e2449"], speed: 3 },
  { id: "nebulosa", name: "Nebulosa", algo: "glow", base: ["#0b0614", "#140a22"], colors: ["#b14dff", "#ff4f9a", "#4f5bff", "#ff8a3d"], speed: 4 },
  { id: "lagoa", name: "Lagoa", algo: "hills", base: ["#9fe7ff", "#4fb8e8"], colors: ["#2f9bd1", "#1c78b0", "#13558a", "#0a345c"], speed: 2.5 },
  { id: "grafite", name: "Grafite", algo: "ribbons", base: ["#0e0f12", "#1a1c21"], colors: ["#3a3d45", "#5a5e69", "#8b909c", "#c7cbd4"], speed: 3.5 },
];

export const wallpaperById = (id: string | undefined) => WALLPAPERS.find((w) => w.id === id) ?? WALLPAPERS[0];

const TAU = Math.PI * 2;

function rgba(hex: string, a: number): string {
  const n = parseInt(hex.slice(1), 16);
  return `rgba(${(n >> 16) & 255},${(n >> 8) & 255},${n & 255},${a})`;
}

function base(g: CanvasRenderingContext2D, w: number, h: number, p: WallpaperPreset) {
  const gr = g.createLinearGradient(0, 0, 0, h);
  gr.addColorStop(0, p.base[0]); gr.addColorStop(1, p.base[1]);
  g.globalCompositeOperation = "source-over";
  g.fillStyle = gr; g.fillRect(0, 0, w, h);
}

/** Wide translucent ribbons that drift sideways and breathe. */
function ribbons(g: CanvasRenderingContext2D, w: number, h: number, p: WallpaperPreset, t: number) {
  base(g, w, h, p);
  g.globalCompositeOperation = "screen";
  p.colors.forEach((c, i) => {
    const ph = t * TAU * p.speed / 60 * (1 + i * 0.23) + i * 1.7;
    const y0 = h * (0.28 + i * 0.15);
    const amp = h * (0.10 + 0.03 * Math.sin(ph * 0.7));
    const thick = h * (0.20 + 0.06 * Math.sin(ph * 0.5 + i));
    g.beginPath();
    const N = 48;
    for (let s = 0; s <= N; s++) {
      const x = (s / N) * w;
      const u = x / w * TAU;
      const y = y0 + amp * Math.sin(u * 0.9 + ph) + amp * 0.45 * Math.sin(u * 2.1 - ph * 1.3 + i);
      if (s === 0) g.moveTo(x, y); else g.lineTo(x, y);
    }
    for (let s = N; s >= 0; s--) {
      const x = (s / N) * w;
      const u = x / w * TAU;
      const y = y0 + thick + amp * Math.sin(u * 0.9 + ph + 0.6) + amp * 0.35 * Math.sin(u * 1.7 - ph + i);
      g.lineTo(x, y);
    }
    g.closePath();
    const gr = g.createLinearGradient(0, y0 - amp, 0, y0 + thick + amp);
    gr.addColorStop(0, rgba(c, 0)); gr.addColorStop(0.45, rgba(c, 0.55)); gr.addColorStop(1, rgba(c, 0));
    g.fillStyle = gr; g.fill();
  });
  g.globalCompositeOperation = "source-over";
}

/** Big soft lights drifting on slow loops. */
function glow(g: CanvasRenderingContext2D, w: number, h: number, p: WallpaperPreset, t: number) {
  base(g, w, h, p);
  g.globalCompositeOperation = "lighter";
  p.colors.forEach((c, i) => {
    const ph = t * TAU * p.speed / 60 + i * 2.1;
    const x = w * (0.5 + 0.38 * Math.sin(ph * (0.7 + i * 0.13) + i));
    const y = h * (0.5 + 0.34 * Math.cos(ph * (0.9 - i * 0.11) + i * 0.6));
    const r = Math.max(w, h) * (0.42 + 0.08 * Math.sin(ph * 1.3 + i));
    const gr = g.createRadialGradient(x, y, 0, x, y, r);
    gr.addColorStop(0, rgba(c, 0.55)); gr.addColorStop(0.5, rgba(c, 0.18)); gr.addColorStop(1, rgba(c, 0));
    g.fillStyle = gr; g.fillRect(0, 0, w, h);
  });
  g.globalCompositeOperation = "source-over";
  const v = g.createRadialGradient(w / 2, h / 2, Math.min(w, h) * 0.3, w / 2, h / 2, Math.max(w, h) * 0.75);
  v.addColorStop(0, "rgba(0,0,0,0)"); v.addColorStop(1, "rgba(0,0,0,.45)");
  g.fillStyle = v; g.fillRect(0, 0, w, h);
}

/** Layered hills under a warm sky, each layer drifting at its own pace. */
function hills(g: CanvasRenderingContext2D, w: number, h: number, p: WallpaperPreset, t: number) {
  base(g, w, h, p);
  const n = p.colors.length;
  p.colors.forEach((c, i) => {
    const ph = t * TAU * p.speed / 60 * (0.4 + i * 0.35) + i * 1.3;
    const y0 = h * (0.42 + i * 0.13);
    const amp = h * (0.07 + i * 0.012);
    g.beginPath(); g.moveTo(0, h);
    const N = 40;
    for (let s = 0; s <= N; s++) {
      const x = (s / N) * w;
      const u = x / w * TAU;
      g.lineTo(x, y0 + amp * Math.sin(u * (0.8 + i * 0.25) + ph) + amp * 0.5 * Math.sin(u * (1.9 + i * 0.3) - ph * 0.6));
    }
    g.lineTo(w, h); g.closePath();
    const gr = g.createLinearGradient(0, y0 - amp, 0, h);
    gr.addColorStop(0, c); gr.addColorStop(1, i === n - 1 ? "#000" : c);
    g.fillStyle = gr; g.fill();
  });
}

/** One frame of a preset at time t (seconds), on a w x h canvas. */
export function drawWallpaper(g: CanvasRenderingContext2D, w: number, h: number, p: WallpaperPreset, t: number) {
  if (p.algo === "ribbons") ribbons(g, w, h, p, t);
  else if (p.algo === "glow") glow(g, w, h, p, t);
  else hills(g, w, h, p, t);
}
