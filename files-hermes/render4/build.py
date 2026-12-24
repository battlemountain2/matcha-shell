#!/usr/bin/env python3
"""Hermes custom icons render: NO Breeze, tags OFF state shown."""
import pathlib, subprocess
ROOT=pathlib.Path(__file__).resolve().parents[1]
ICONS=ROOT/'icons'
def ic(name,size):
    s=(ICONS/f'{name}.svg').read_text()
    return f'<span class="ic" style="width:{size}px;height:{size}px">{s}</span>'
side=[('matcha-place-home','Home',0),('matcha-place-desktop','Desktop',0),
('matcha-place-documents','Documents',0),('matcha-place-downloads','Downloads',0),
('matcha-place-pictures','Pictures',1),('matcha-place-music','Music',0),
('matcha-place-videos','Videos',0),('matcha-folder-gis','GIS',0),
('matcha-folder-development','Projects',0),('matcha-folder-notes','Notes',0)]
rows=''.join(f'<div class="srow{" sel" if s else ""}">{ic(i,46)}<span>{n}</span></div>' for i,n,s in side)
catalog=[p.stem for p in sorted(ICONS.glob('matcha-*.svg')) if 'trash' not in p.stem]
tiles=''.join(f'<div class="tile{" pick" if i=="matcha-folder-gis" else ""}">{ic(i,68)}</div>' for i in catalog[:28])
files=[('matcha-place-pictures','Screenshots','folder'),('matcha-folder-charts','terrain.tif','48 MB'),
('matcha-place-documents','field-guide.pdf','12 MB'),('matcha-folder-text','notes.md','12 KB'),
('matcha-place-music','song.flac','31 MB'),('matcha-folder-gis','GIS','folder')]
frows=''.join(f'<div class="frow">{ic(i,44)}<div class="fname">{n}</div><div class="fsize">{s}</div></div>' for i,n,s in files)
css="""*{margin:0;box-sizing:border-box;font-family:'Noto Sans',sans-serif}
body{width:2400px;height:1500px;background:#191b1e;color:#ece9e2;overflow:hidden}
.ic{display:inline-flex;flex:none;filter:drop-shadow(0 3px 4px rgba(0,0,0,.45))}.ic svg{width:100%;height:100%}
header{height:92px;background:#22252a;display:flex;align-items:center;gap:18px;padding:0 28px;border-bottom:1px solid #33373d}
.dot{width:26px;height:26px;border-radius:50%}.title{font-size:30px;font-weight:700;margin-left:10px}
.tab{background:#2c3037;border-radius:12px;padding:12px 22px;font-size:24px;color:#c9c5bb}.tab.on{background:#343a42;color:#fff}
.seg{margin-left:auto;display:flex;gap:10px}.seg div{background:#2c3037;border-radius:12px;padding:13px 30px;font-size:24px;color:#c9c5bb}
.seg .on{background:#9dc08b;color:#16200f;font-weight:700}
main{display:flex;height:1336px}aside{width:520px;background:#23282a;padding:34px 22px;border-right:1px solid #33373d}
h3{font-size:21px;letter-spacing:.14em;color:#a8a294;margin:8px 14px 18px}
.srow{display:flex;align-items:center;gap:20px;padding:10px 16px;border-radius:16px;font-size:29px}
.srow.sel{background:rgba(157,192,139,.28)}
section{flex:1;padding:36px 44px;position:relative}.crumb{font-size:26px;color:#a8a294;margin-bottom:28px}.crumb b{color:#ece9e2}
.frow{display:flex;align-items:center;gap:24px;background:#22252a;border-radius:18px;padding:22px 28px;margin-bottom:16px}
.fname{font-size:30px;font-weight:600;flex:1}.fsize{font-size:24px;color:#a8a294;font-family:monospace}
.picker{position:absolute;left:120px;top:470px;width:920px;background:rgba(38,41,47,.97);border:1px solid #454b54;border-radius:28px;padding:34px;box-shadow:0 40px 90px rgba(0,0,0,.6)}
.picker h2{font-size:32px;display:flex;align-items:center;gap:18px}
.search{background:#1d1f23;border-radius:14px;padding:16px 22px;font-size:26px;color:#8f8a7d;margin:24px 0}
.grid{display:grid;grid-template-columns:repeat(7,1fr);gap:14px}
.tile{height:104px;display:flex;align-items:center;justify-content:center;border-radius:18px;background:#2b2f36}
.tile.pick{outline:4px solid #9dc08b;background:#333d31}
.pfoot{display:flex;justify-content:space-between;margin-top:26px;font-size:25px;color:#c9c5bb}.pfoot b{color:#9dc08b}
footer{height:72px;background:#22252a;border-top:1px solid #33373d;display:flex;align-items:center;padding:0 28px;font-size:23px;color:#a8a294;gap:36px}
.toggle{width:64px;height:36px;border-radius:999px;background:#3a3f46;position:relative;display:inline-block;vertical-align:middle}
.toggle:after{content:'';position:absolute;left:4px;top:4px;width:28px;height:28px;border-radius:50%;background:#ece9e2}
"""
html=f"""<!doctype html><meta charset=utf-8><style>{css}</style>
<header><span class=dot style="background:#e06c60"></span><span class=dot style="background:#e3b341"></span>
<span class=dot style="background:#7fb069"></span><span class=title>Files</span>
<span class="tab on">Pictures</span><span class=tab>GIS</span><span class=tab>Downloads</span>
<div class=seg><div class=on>Details</div><div>Gallery</div><div>Columns</div></div></header>
<main><aside><h3>FAVORITES</h3>{rows}
<h3 style="margin-top:44px">LOCATIONS</h3>
<div class=srow>{ic('matcha-place-trash',46)}<span>Trash</span></div>
<div style="margin:52px 14px 0;font-size:25px;color:#a8a294">Show tags &nbsp;<span class=toggle></span></div>
</aside>
<section><div class=crumb>Home &nbsp;/&nbsp; <b>Pictures</b></div>{frows}
<div class=picker><h2>{ic('matcha-folder-gis',48)} Folder icon — GIS</h2>
<div class=search>Search custom icons</div><div class=grid>{tiles}</div>
<div class=pfoot><span>Reset to Matcha folder</span><b>Use this icon</b></div></div>
</section></main>
<footer><span>6 items</span><span>Details</span><span>Space — Quick Look</span><span>Tags off</span><span style="margin-left:auto">Hermes</span></footer>"""
out=pathlib.Path(__file__).parent
(out/'index.html').write_text(html)
# icon sheet optical sizes
sheet_rows=''
for name in catalog[:20]:
    cells=''.join(f'<div class=cell>{ic(name,z)}<span>{z}</span></div>' for z in (16,24,32,48,64))
    sheet_rows+=f'<div class=srow2><div class=lab>{name}</div>{cells}</div>'
sheet=f"""<!doctype html><meta charset=utf-8><style>
*{{margin:0;box-sizing:border-box;font-family:'Noto Sans',sans-serif}}
body{{width:1800px;height:1500px;background:#1d2024;color:#ece9e2;padding:44px}}
h1{{font-size:36px;margin-bottom:28px}}.ic{{display:inline-flex}}.ic svg{{width:100%;height:100%}}
.srow2{{display:flex;align-items:center;gap:36px;padding:7px 0;border-bottom:1px solid #33373d}}
.lab{{width:430px;font-size:21px;color:#c9c5bb;font-family:monospace}}
.cell{{display:flex;flex-direction:column;align-items:center;gap:4px;width:90px}}
.cell span{{font-size:15px;color:#8f8a7d}}</style>
<h1>Custom Matcha/Hermes icons — optical 16/24/32/48/64, no Breeze</h1>{sheet_rows}"""
(out/'icon-sheet.html').write_text(sheet)
chrome=pathlib.Path.home()/'.cache/ms-playwright/chromium_headless_shell-1255/chrome-headless-shell-linux64/chrome-headless-shell'
for src,png,w,h in [('index.html','hermes-custom-icons-2400x1500.png',2400,1500),
                    ('icon-sheet.html','icon-sheet-1800x1500.png',1800,1500)]:
    subprocess.run([str(chrome),'--headless','--disable-gpu','--no-sandbox',
      f'--window-size={w},{h}',f'--screenshot={png}',(out/src).as_uri()],cwd=out,check=True)
print('ok renders')
