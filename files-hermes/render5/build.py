#!/usr/bin/env python3
"""Render5: Hermes line icons. Comparison vs original Hermes and
render4 rainbow, new window in Hermes identity, icon sheet."""
import pathlib, subprocess
ROOT = pathlib.Path(__file__).resolve().parents[1]
ICONS = ROOT / 'icons'
OUT = pathlib.Path(__file__).parent
ACCENT = '#9db89a'  # muted Matcha accent; SVG fallback is Hermes #8bc9eb, theme recolors

def ic(name, size):
    s = (ICONS / f'{name}.svg').read_text().replace('#8bc9eb', ACCENT)
    return f'<span class="ic" style="width:{size}px;height:{size}px">{s}</span>'

side = [('matcha-place-home','Home',0),('matcha-place-trash','Trash',0),None,
('matcha-place-desktop','Desktop',0),('matcha-place-documents','Documents',0),
('matcha-place-downloads','Downloads',0),('matcha-place-music','Music',0),
('matcha-place-pictures','Pictures',1),('matcha-place-videos','Videos',0),None,
('PINNED',),('matcha-folder-gis','GIS',0),('matcha-folder-development','Projects',0),None,
('matcha-place-storage','Storage',0),('matcha-place-storage','511 GB Volume',0)]
rows = ''
for item in side:
    if item is None: rows += '<div class="sep"></div>'
    elif len(item) == 1: rows += f'<div class="sect">{item[0]}</div>'
    else:
        i,n,sel = item
        rows += f'<div class="srow{" sel" if sel else ""}">{ic(i,38)}<span>{n}</span></div>'

files = [('matcha-folder','Screenshots','Folder','2026-12-23 21:04'),
('matcha-folder-gis','GIS','Folder','2026-12-22 18:41'),
('matcha-place-pictures','terrain.tif','48 MB','2026-12-20 09:12'),
('matcha-place-documents','field-guide.pdf','12 MB','2026-12-18 14:03'),
('matcha-place-documents','notes.md','12 KB','2026-12-23 23:57'),
('matcha-place-music','song.flac','31 MB','2026-12-15 20:44')]
frows = ''.join(f'<div class="frow">{ic(i,36)}<span class="fname">{n}</span>'
                f'<span class="fcol">{t}</span><span class="fcol">{m}</span></div>'
                for i,n,t,m in files)

catalog = [p.stem for p in sorted(ICONS.glob('matcha-*.svg'))]
picker_names = [n for n in catalog if n.startswith('matcha-folder')]
tiles = ''.join(f'<div class="tile{" pick" if i=="matcha-folder-gis" else ""}">{ic(i,52)}</div>'
                for i in picker_names)

css = """
*{margin:0;box-sizing:border-box;font-family:'JetBrains Mono','DejaVu Sans Mono',monospace}
body{width:2400px;height:1500px;color:#d8d5cc;overflow:hidden;
background:linear-gradient(160deg,#20261f 0%,#161a17 45%,#101312 100%)}
.ic{display:inline-flex;flex:none}.ic svg{width:100%;height:100%}
header{height:86px;display:flex;align-items:center;gap:26px;padding:0 30px;
border-bottom:1px solid rgba(255,255,255,.09);background:rgba(0,0,0,.25);font-size:28px}
header .crumb{color:#8f948a}header .crumb b{color:#9db89a;font-weight:400}
header .sp{margin-left:auto;display:flex;gap:34px;color:#8f948a;font-size:30px}
.tabs{height:78px;display:flex;align-items:stretch;gap:6px;padding:0 14px;
border-bottom:1px solid rgba(255,255,255,.09);background:rgba(0,0,0,.18);font-size:27px}
.tab{display:flex;align-items:center;gap:44px;padding:0 26px;color:#9aa094}
.tab.on{color:#ece9e0;box-shadow:inset 0 3px 0 #9db89a;background:rgba(255,255,255,.04)}
.tab .x{color:#6f756b}.tab.plus{font-size:34px}
main{display:flex;height:1252px}
aside{width:440px;padding:26px 16px;border-right:1px solid rgba(255,255,255,.09);
background:rgba(0,0,0,.22)}
.srow{display:flex;align-items:center;gap:22px;padding:13px 18px;border-radius:10px;font-size:28px}
.srow.sel{background:rgba(157,184,154,.16);color:#f0eee6}
.sep{height:1px;background:rgba(255,255,255,.09);margin:20px 18px}
.sect{font-size:20px;letter-spacing:.16em;color:#7d8378;margin:6px 18px 12px}
section{flex:1;position:relative}
.toolbar{height:78px;display:flex;align-items:center;gap:30px;padding:0 34px;
border-bottom:1px solid rgba(255,255,255,.09);font-size:27px;color:#8f948a}
.toolbar b{color:#9db89a;font-weight:400}
.cols{display:flex;padding:16px 34px 12px 92px;font-size:21px;color:#7d8378;
border-bottom:1px solid rgba(255,255,255,.07)}
.cols span:nth-child(1){flex:1}.cols span:nth-child(2){width:300px}.cols span:nth-child(3){width:340px}
.frow{display:flex;align-items:center;gap:22px;padding:17px 34px;font-size:27px;
border-bottom:1px solid rgba(255,255,255,.045)}
.fname{flex:1}.fcol{width:300px;color:#9aa094;font-size:24px}.fcol:last-child{width:340px}
.picker{position:absolute;right:70px;bottom:56px;width:760px;background:rgba(24,28,25,.97);
border:1px solid rgba(255,255,255,.14);border-radius:16px;padding:30px;
box-shadow:0 40px 90px rgba(0,0,0,.6)}
.picker h2{font-size:27px;font-weight:400;display:flex;align-items:center;gap:18px}
.search{background:rgba(0,0,0,.35);border:1px solid rgba(255,255,255,.08);border-radius:9px;
padding:14px 20px;font-size:24px;color:#7d8378;margin:22px 0}
.grid{display:grid;grid-template-columns:repeat(7,1fr);gap:10px}
.tile{height:88px;display:flex;align-items:center;justify-content:center;border-radius:10px}
.tile:hover{background:rgba(255,255,255,.05)}
.tile.pick{outline:2px solid #9db89a;background:rgba(157,184,154,.14)}
.pfoot{display:flex;justify-content:space-between;margin-top:24px;font-size:23px;color:#9aa094}
.pfoot b{color:#9db89a;font-weight:400}
footer{height:84px;display:flex;align-items:center;padding:0 30px;font-size:24px;
color:#8f948a;border-top:1px solid rgba(255,255,255,.09);background:rgba(0,0,0,.25)}
footer span:last-child{margin-left:auto}
"""
html = f"""<!doctype html><meta charset=utf-8><style>{css}</style>
<header><span style="color:{ACCENT}">▦</span><span class=crumb>~ &nbsp;/&nbsp; <b>Pictures</b></span>
<span class=sp><span>⌕</span><span>+</span><span>☰</span><span>⚙</span><span>✕</span></span></header>
<div class=tabs><div class="tab on">Pictures <span class=x>✕</span></div>
<div class=tab>Favorites <span class=x>✕</span></div><div class="tab plus">+</div></div>
<main><aside>{rows}</aside>
<section><div class=toolbar><span>←</span><span>→</span><span>↑</span><b>Pictures</b></div>
<div class=cols><span>Name</span><span>Type</span><span>Modified</span></div>{frows}
<div class=picker><h2>{ic('matcha-folder-gis',40)} Folder icon — GIS</h2>
<div class=search>Search icons</div><div class=grid>{tiles}</div>
<div class=pfoot><span>Reset to folder</span><b>Use this icon</b></div></div>
</section></main>
<footer><span>6 items</span><span>1.5 TB free</span></footer>"""
(OUT / 'index.html').write_text(html)

# comparison: original Hermes | render4 rainbow | new
orig = (pathlib.Path.home() / 'workspace/hermes-inspect/hermes/docs/assets/hermes-grid.png').as_uri()
old = (ROOT / 'render4/hermes-custom-icons-2400x1500.png').as_uri()
new = (OUT / 'hermes-line-icons-2400x1500.png').as_uri()
comp = f"""<!doctype html><meta charset=utf-8><style>
*{{margin:0;box-sizing:border-box;font-family:'JetBrains Mono','DejaVu Sans Mono',monospace}}
body{{width:2400px;height:1500px;background:#141614;color:#d8d5cc;padding:36px}}
h1{{font-size:34px;font-weight:400;margin-bottom:8px}}p{{font-size:23px;color:#8f948a;margin-bottom:28px}}
.row{{display:flex;gap:24px}}.panel{{flex:1}}
.panel h2{{font-size:24px;font-weight:400;margin-bottom:14px;color:#9db89a}}
.panel img{{width:100%;height:760px;object-fit:cover;object-position:top left;
border:1px solid rgba(255,255,255,.14);border-radius:10px}}
ul{{margin:30px 0 0 26px;font-size:24px;line-height:1.65;color:#c9c6bb}}
</style><h1>Hermes icons: original vs ours</h1>
<p>Original is Lucide line icons, one accent stroke, mono type. Render4 invented rainbow filled folders. New goes back to Hermes geometry.</p>
<div class=row>
<div class=panel><h2>Original Hermes</h2><img src="{orig}"></div>
<div class=panel><h2>Ours render4 (rejected)</h2><img src="{old}"></div>
<div class=panel><h2>New line icons</h2><img src="{new}"></div></div>
<ul>
<li>Sidebar: house / trash / folder / file-text / download / music / image / video, single accent, no plates</li>
<li>Picker: folder outline + quiet glyph, same accent. No color palette, no rainbow</li>
<li>Rows flat with hairlines and mono type like Hermes, not cards. Tags section gone, default off</li>
</ul>"""
(OUT / 'comparison.html').write_text(comp)

sheet_rows = ''
for name in catalog:
    cells = ''.join(f'<div class=cell>{ic(name,z)}<span>{z}</span></div>' for z in (16,24,32,48,64))
    sheet_rows += f'<div class=srow2><div class=lab>{name}</div>{cells}</div>'
sheet = f"""<!doctype html><meta charset=utf-8><style>
*{{margin:0;box-sizing:border-box;font-family:'JetBrains Mono','DejaVu Sans Mono',monospace}}
body{{width:1800px;height:1500px;background:#161a17;color:#d8d5cc;padding:44px}}
h1{{font-size:32px;font-weight:400;margin-bottom:26px}}.ic{{display:inline-flex}}.ic svg{{width:100%;height:100%}}
.srow2{{display:flex;align-items:center;gap:36px;padding:6px 0;border-bottom:1px solid rgba(255,255,255,.07)}}
.lab{{width:460px;font-size:20px;color:#9aa094}}
.cell{{display:flex;flex-direction:column;align-items:center;gap:4px;width:90px}}
.cell span{{font-size:14px;color:#7d8378}}</style>
<h1>Hermes line icons — 16/24/32/48/64, one accent, no fills</h1>{sheet_rows}"""
(OUT / 'icon-sheet.html').write_text(sheet)

chrome = pathlib.Path.home() / '.cache/ms-playwright/chromium_headless_shell-1255/chrome-headless-shell-linux64/chrome-headless-shell'
for src, png, w, h in [('index.html','hermes-line-icons-2400x1500.png',2400,1500),
                       ('comparison.html','comparison-2400x1500.png',2400,1500),
                       ('icon-sheet.html','icon-sheet-1800x1500.png',1800,1500)]:
    subprocess.run([str(chrome),'--headless','--disable-gpu','--no-sandbox',
                    f'--window-size={w},{h}',f'--screenshot={png}',(OUT/src).as_uri()],
                   cwd=OUT, check=True)
print('ok renders')
