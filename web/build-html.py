# Fills the page template and writes the site in two languages:
#   docs/index.html     Portuguese (the template's own text)
#   docs/en/index.html  English (i18n/en.py: exact Portuguese -> English pairs)
import pathlib, re, sys
root = pathlib.Path(__file__).parent
sys.path.insert(0, str(root / 'i18n'))
from en import PAIRS

SITE = 'https://deck.divtecnologia.com.br/'
tpl = (root / 'index.template.html').read_text()
# Public responder URL only. The editor and submitted addresses stay private.
FORM = 'https://docs.google.com/forms/d/e/1FAIpQLSeMSh8MGX-CJnvzyn-OkUhcU3wT5t1bfN-MekAMQI5BoYz0hg/viewform'
ALTERNATES = (f'<link rel="alternate" hreflang="pt-BR" href="{SITE}">\n'
              f'<link rel="alternate" hreflang="en" href="{SITE}en/">\n'
              f'<link rel="alternate" hreflang="x-default" href="{SITE}">\n')
# first visit from a browser that isn't in Portuguese -> English page (a choice made in the switch wins)
REDIRECT = ('<script>try{var l=localStorage.getItem("divdeck-lang");'
            'if(l?l==="en":!/^pt/i.test(navigator.language||""))location.replace("en/"+location.search+location.hash)}catch(e){}</script>\n')

def switch(cur, pt_href, en_href):
    a = lambda code, href, label: (f'<a href="{href}" hreflang="{code}" lang="{code}"'
                                   f'{" aria-current=\"page\"" if cur == code else ""}'
                                   f' onclick="try{{localStorage.setItem(\'divdeck-lang\',\'{code}\')}}catch(e){{}}">{label}</a>')
    label = 'Idioma' if cur == 'pt' else 'Language'
    return f'<div class="lang" role="group" aria-label="{label}">{a("pt", pt_href, "PT")}{a("en", en_href, "EN")}</div>'

def fill(s, lang):
    s = s.replace('{{WAITLIST_FORM}}', FORM).replace('{{ALTERNATES}}', ALTERNATES)
    s = s.replace('{{LANG_REDIRECT}}', REDIRECT if lang == 'pt' else '')
    s = s.replace('{{LANG_SWITCH}}', switch(lang, './', 'en/') if lang == 'pt' else switch(lang, '../', './'))
    return s

pt = fill(tpl, 'pt')
(root.parent / 'docs' / 'index.html').write_text(pt)

en = tpl
missing = []
for a, b in sorted(PAIRS, key=lambda p: -len(p[0])):
    if a not in en:
        missing.append(a)
    en = en.replace(a, b)
en = en.replace('<html lang="pt-BR">', '<html lang="en">')
en = fill(en, 'en')
en = en.replace(f'<link rel="canonical" href="{SITE}">', f'<link rel="canonical" href="{SITE}en/">')
en = en.replace(f'<meta property="og:url" content="{SITE}">', f'<meta property="og:url" content="{SITE}en/">')
# the English page sits one folder down: its own files are one level up
en = re.sub(r'((?:src|href)=")(assets/|img/)', r'\1../\2', en)
(root.parent / 'docs' / 'en').mkdir(exist_ok=True)
(root.parent / 'docs' / 'en' / 'index.html').write_text(en)

for m in missing:
    print('WARN not in template (update i18n/en.py):', m[:90])
left = re.findall(r'>([^<>{}]*[ãõçáéíóúâêôà][^<>{}]*)<', en.split('<body>')[1])
left = [t.strip() for t in left if t.strip()]
print(f'docs/index.html + docs/en/index.html written; {len(missing)} keys missing, {len(left)} Portuguese-looking texts left')
for t in left[:20]:
    print('  PT?', t[:90])
