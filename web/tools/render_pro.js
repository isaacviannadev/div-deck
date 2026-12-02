// Product shots of the DIV Deck Pro 4.3" for the site, rendered from the printable STLs.
// Built with esbuild and run in headless Chrome by render_pro.py. ?view=front|angle|exploded
import * as THREE from 'three';
import { STLLoader } from 'three/addons/loaders/STLLoader.js';
import { RoomEnvironment } from 'three/addons/environments/RoomEnvironment.js';
import { toCreasedNormals } from 'three/addons/utils/BufferGeometryUtils.js';
import { drawIcon, hasIcon } from '../src/icons.js';
import presets from '../src/presets.json';

const view = new URLSearchParams(location.search).get('view') || 'angle';
const W = 1600, H = 1200;
const renderer = new THREE.WebGLRenderer({ antialias: true, alpha: true, preserveDrawingBuffer: true });
renderer.setSize(W, H); renderer.setPixelRatio(1);
renderer.toneMapping = THREE.ACESFilmicToneMapping; renderer.toneMappingExposure = 1.0;
renderer.outputColorSpace = THREE.SRGBColorSpace;
document.body.appendChild(renderer.domElement);
const scene = new THREE.Scene();
scene.environment = new THREE.PMREMGenerator(renderer).fromScene(new RoomEnvironment(), 0.04).texture;
const key = new THREE.DirectionalLight(0xffffff, 1.4); key.position.set(-120, 160, 220); scene.add(key);
const rim = new THREE.DirectionalLight(0x9fd8ff, 0.8); rim.position.set(160, 80, -120); scene.add(rim);

// ---- the screen: the Padrão profile as the deck draws it (800 x 480)
const MOD = { ctrl: '⌃', alt: '⌥', shift: '⇧', cmd: '⌘' };
const shortcutText = (a) => ['ctrl', 'alt', 'shift', 'cmd'].filter((m) => a.mods.includes(m)).map((m) => MOD[m]).join('') + (a.key.length === 1 ? a.key.toUpperCase() : a.key);
const mediaIcon = { playPause: 'play', next: 'next', previous: 'prev', volumeUp: 'volup', volumeDown: 'voldown', mute: 'mute' };
const appIcon = { 'Visual Studio Code': 'vscode', Cursor: 'cursor', Figma: 'figma', ChatGPT: 'chatgpt', Claude: 'claude', Discord: 'discord', Steam: 'steam' };
const scr = document.createElement('canvas'); scr.width = 1600; scr.height = 960;
{
  const g = scr.getContext('2d'); const S = 2;
  const bg = g.createLinearGradient(0, 0, 1600, 960);
  bg.addColorStop(0, '#0b1a2e'); bg.addColorStop(0.55, '#101a3a'); bg.addColorStop(1, '#2a1240');
  g.fillStyle = bg; g.fillRect(0, 0, 1600, 960);
  // status bar
  g.fillStyle = 'rgba(255,255,255,.75)'; g.font = `600 ${15 * S}px -apple-system, Inter, system-ui, sans-serif`;
  g.textBaseline = 'middle'; g.textAlign = 'left'; g.fillText('14:32', 18 * S, 16 * S);
  g.textAlign = 'right'; g.fillText('Padrão', 782 * S, 16 * S);
  const p = presets.profiles.find((x) => x.id === 'default');
  const TW = 133, TH = 140, GX = (800 - 5 * TW) / 6, Y0 = 34, GY = (480 - Y0 - 3 * TH) / 4;
  p.keys.forEach((k, i) => {
    const x = (GX + (i % 5) * (TW + GX)) * S, y = (Y0 + GY + Math.floor(i / 5) * (TH + GY)) * S;
    const c = new THREE.Color('#' + k.color);
    g.fillStyle = `rgba(${c.r * 255 * 0.8},${c.g * 255 * 0.8},${c.b * 255 * 0.8},0.92)`;
    g.beginPath(); g.roundRect(x, y, TW * S, TH * S, 23 * S); g.fill();
    const gr = g.createLinearGradient(0, y, 0, y + TH * S); gr.addColorStop(0, 'rgba(255,255,255,.2)'); gr.addColorStop(0.55, 'rgba(255,255,255,0)');
    g.fillStyle = gr; g.fill();
    const a = k.action;
    let icon = a.type === 'media' ? mediaIcon[a.key] : a.type === 'openApp' ? appIcon[a.name] : a.type === 'openUrl' ? (k.label.startsWith('Dota') ? 'dota2' : 'steam') : k.label === 'Print' ? 'camera' : null;
    if (icon && !hasIcon(icon)) icon = null;
    const lum = 0.299 * c.r + 0.587 * c.g + 0.114 * c.b, ink = lum * 0.8 > 0.68 ? '#111' : '#fff';
    if (icon) drawIcon(g, icon, x + TW * S / 2, y + TH * S / 2 - 12 * S, 54 * S, ink);
    else { g.fillStyle = ink; g.textAlign = 'center'; g.font = `700 ${32 * S}px -apple-system, Inter, system-ui, sans-serif`; g.fillText(a.type === 'shortcut' ? shortcutText(a) : k.label.slice(0, 3), x + TW * S / 2, y + TH * S / 2 - 12 * S); }
    g.fillStyle = ink; g.globalAlpha = 0.9; g.textAlign = 'center'; g.font = `600 ${17 * S}px -apple-system, Inter, system-ui, sans-serif`;
    g.fillText(k.label, x + TW * S / 2, y + TH * S - 20 * S); g.globalAlpha = 1;
  });
}
const scrTex = new THREE.CanvasTexture(scr); scrTex.colorSpace = THREE.SRGBColorSpace; scrTex.anisotropy = 8;

const black = new THREE.MeshPhysicalMaterial({ color: 0x0b0c0e, roughness: 0.42, metalness: 0, clearcoat: 0.3, clearcoatRoughness: 0.5 });
const root = new THREE.Group(); scene.add(root);
const deck = new THREE.Group(); root.add(deck);
const load = (n) => new Promise((ok) => new STLLoader().load(`pro43/${n}.stl`, (g) => ok(toCreasedNormals(g, THREE.MathUtils.degToRad(35)))));
const [frameG, lidG] = await Promise.all([load('pro43_frame'), load('pro43_lid')]);
// frame printed face down: front = z 0. Turn it so the front looks at +z.
const frame = new THREE.Mesh(frameG, black); frame.scale.z = -1; deck.add(frame);
const lid = new THREE.Mesh(lidG, black); lid.position.z = -17.2; deck.add(lid);   // printed back down
// glass + display
const glass = new THREE.Mesh(new THREE.PlaneGeometry(110.6, 73.4), new THREE.MeshPhysicalMaterial({ color: 0x050506, roughness: 0.05, metalness: 0, clearcoat: 1 }));
glass.position.set(0, 0, -0.35); deck.add(glass);
const disp = new THREE.Mesh(new THREE.PlaneGeometry(95.0, 57.0), new THREE.MeshBasicMaterial({ map: scrTex, toneMapped: false }));
disp.position.set(0, 0.5, -0.3); deck.add(disp);
frame.material.side = THREE.DoubleSide; // the mirrored frame flips its winding

if (view === 'exploded') {
  lid.position.z -= 36; glass.position.z += 14; disp.position.z += 14;
}
deck.rotation.x = view === 'front' ? 0 : -0.32;
root.rotation.y = view === 'front' ? 0 : view === 'exploded' ? -0.62 : -0.48;
root.rotation.x = view === 'front' ? 0 : 0.12;
const cam = new THREE.PerspectiveCamera(view === 'front' ? 24 : 28, W / H, 1, 3000);
cam.position.set(0, view === 'front' ? 0 : 30, view === 'exploded' ? 360 : 300); cam.lookAt(0, view === 'exploded' ? 0 : -6, view === 'exploded' ? -18 : 0);
renderer.render(scene, cam);
window.done = true;
