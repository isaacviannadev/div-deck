# Screenshots of the built site (docs/) at given scroll fractions: python3 shots.py out_prefix [w h] [frac ...]
import sys, http.server, threading, functools, pathlib, time
from playwright.sync_api import sync_playwright
docs = pathlib.Path(__file__).resolve().parents[2] / 'docs'
pre = sys.argv[1]; w, h = int(sys.argv[2]), int(sys.argv[3]); fr = sys.argv[4:] or ['0']
srv = http.server.ThreadingHTTPServer(('127.0.0.1', 8766), functools.partial(http.server.SimpleHTTPRequestHandler, directory=str(docs)))
threading.Thread(target=srv.serve_forever, daemon=True).start()
with sync_playwright() as p:
    b = p.chromium.launch(executable_path='/usr/bin/google-chrome', args=['--use-angle=swiftshader', '--enable-unsafe-swiftshader', '--ignore-gpu-blocklist'])
    pg = b.new_page(viewport={'width': w, 'height': h})
    pg.on('pageerror', lambda e: print('PAGEERROR', e))
    pg.on('console', lambda m: print('console', m.type, m.text) if m.type in ('error', 'warning') else None)
    pg.goto('http://127.0.0.1:8766/index.html?modelo=mx')
    try: pg.wait_for_selector('.deck-ready', timeout=60000)
    except Exception as e: print('not ready', e)
    for f in fr:
        if f[0] in '#.':
            pg.evaluate(f"document.querySelector('{f}').scrollIntoView()")
        else:
            pg.evaluate(f"window.scrollTo(0, document.getElementById('story').offsetHeight * {f})")
        time.sleep(2.5)
        pg.screenshot(path=f'{pre}_{abs(hash(f))%1000}.png'); print('shot', f)
    b.close()
srv.shutdown()
