# Renders the DIV Deck Pro shots: python3 render_pro.py  ->  ../../docs/img/pro43-*.png
import base64, http.server, pathlib, subprocess, threading, functools
from playwright.sync_api import sync_playwright
here = pathlib.Path(__file__).parent
subprocess.run(['npx', 'esbuild', 'render_pro.js', '--bundle', '--format=esm', '--target=es2022', '--outfile=render_pro.bundle.js'], cwd=here, check=True)
(here / 'render.html').write_text('<!doctype html><body style="margin:0;background:transparent"><script type="module" src="render_pro.bundle.js"></script>')
srv = http.server.ThreadingHTTPServer(('127.0.0.1', 8765), functools.partial(http.server.SimpleHTTPRequestHandler, directory=str(here)))
threading.Thread(target=srv.serve_forever, daemon=True).start()
with sync_playwright() as p:
    b = p.chromium.launch(executable_path='/usr/bin/google-chrome', args=['--use-angle=swiftshader', '--enable-unsafe-swiftshader', '--ignore-gpu-blocklist'])
    pg = b.new_page(viewport={'width': 1600, 'height': 1200})
    pg.on('console', lambda m: print('console:', m.text))
    for v in ['angle', 'front', 'exploded']:
        pg.goto(f'http://127.0.0.1:8765/render.html?view={v}')
        pg.wait_for_function('window.done === true', timeout=120000)
        data = pg.evaluate("document.querySelector('canvas').toDataURL('image/png')")
        out = here / f'pro43-{v}.png'
        out.write_bytes(base64.b64decode(data.split(',')[1])); print('wrote', out)
    b.close()
srv.shutdown()
