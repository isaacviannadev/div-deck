// App-icon style data URLs (brand glyph on a coloured squircle) for the app's browser mock screenshots.
import { svg } from '../src/icons.js';
const apps = { 'Visual Studio Code': ['vscode', '#1f6fd1'], Cursor: ['cursor', '#1c1c1e'], Figma: ['figma', '#1e1e1e'], Discord: ['discord', '#5865f2'],
  Steam: ['steam', '#16202d'], ChatGPT: ['chatgpt', '#10a37f'], Claude: ['claude', '#d97757'] };
const out = {};
for (const [n, [ic, bg]] of Object.entries(apps)) {
  const inner = svg(ic, 36, '#fff').replace('<svg ', '<svg x="14" y="14" ');
  const s = `<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64" viewBox="0 0 64 64"><rect x="2" y="2" width="60" height="60" rx="14" fill="${bg}"/>${inner}</svg>`;
  out[n] = 'data:image/svg+xml;base64,' + Buffer.from(s).toString('base64');
}
console.log(JSON.stringify(out));
