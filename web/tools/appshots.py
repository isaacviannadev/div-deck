# Screenshots of the app UI (its browser mock, app/dist) for the site:  python3 appshots.py
# Writes PNGs to /tmp/appshots. Build the app first (cd app && npm run build) and the mock icons
# (npx esbuild mkicons.js --bundle --platform=node --outfile=/tmp/mkicons.cjs && node /tmp/mkicons.cjs > /tmp/mockicons.json).
import http.server, threading, functools, pathlib, time
from playwright.sync_api import sync_playwright

root = pathlib.Path(__file__).resolve().parents[2]
dist = root / 'app' / 'dist'
out = pathlib.Path('/tmp/appshots'); out.mkdir(exist_ok=True)
srv = http.server.ThreadingHTTPServer(('127.0.0.1', 8767), functools.partial(http.server.SimpleHTTPRequestHandler, directory=str(dist)))
threading.Thread(target=srv.serve_forever, daemon=True).start()
icons = open('/tmp/mockicons.json').read()

with sync_playwright() as p:
    b = p.chromium.launch(executable_path='/usr/bin/google-chrome', args=['--use-angle=swiftshader', '--enable-unsafe-swiftshader'])

    def page(w, h):
        pg = b.new_page(viewport={'width': w, 'height': h}, device_scale_factor=2, color_scheme='dark')
        pg.on('pageerror', lambda e: print('PAGEERROR', e))
        pg.add_init_script(f'window.__mockIcons = {icons};')
        return pg

    def go(pg, url='index.html'):
        pg.goto('http://127.0.0.1:8767/' + url); time.sleep(2.2)
        pg.evaluate("document.querySelectorAll('.toast-x').forEach(b => b.click())"); time.sleep(0.4)

    def shot(pg, name, **kw):
        time.sleep(0.8); pg.screenshot(path=str(out / f'{name}.png'), **kw); print(name)

    # 1. MX: editing a key of the Discord profile
    pg = page(1180, 760); go(pg)
    pg.locator('.profiles .profile', has_text='Discord').first.click(); time.sleep(0.8)
    pg.locator('.key').nth(6).click()
    shot(pg, 'mx-editor')
    # 2. deck menu with the firmware line (the mock MX runs 1.0.0, the app ships 1.2.5)
    pg.locator('.cascade-trigger').click(); time.sleep(0.6)
    shot(pg, 'deck-menu')
    # 3. Touch: same app, the screen deck
    pg.locator('.cascade-row').nth(1).click(); time.sleep(0.4)
    pg.keyboard.press('Escape'); pg.keyboard.press('Escape'); time.sleep(0.3)
    pg.locator('.profiles .profile', has_text='Claude').first.click(); time.sleep(0.8)
    pg.locator('.key').nth(1).click(); time.sleep(1.2)
    shot(pg, 'touch-editor')
    pg.close()
    # 4. menu-bar peek and the MX HUD
    pg = page(380, 400); go(pg, 'index.html?view=peek'); shot(pg, 'peek', omit_background=True); pg.close()
    pg = page(380, 330); go(pg, 'index.html?view=hud&hold'); shot(pg, 'hud-hold', omit_background=True); pg.close()
    pg = page(380, 210); go(pg, 'index.html?view=hud'); shot(pg, 'hud', omit_background=True); pg.close()
    b.close()
srv.shutdown()
