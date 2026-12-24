#!/usr/bin/env python3
"""Hermes identity render: real breeze-dark SVGs embedded, no redraws.
Sidebar places keep Breeze icons; folder icon picker popover open."""
import pathlib, subprocess, sys
B = pathlib.Path('/usr/share/icons/breeze-dark')
def svg(cat, name, size):
    p = B / cat / '64' / f'{name}.svg'
    s = p.read_text()
    return f'<span class="ic" style="width:{size}px;height:{size}px">{s}</span>'
def place(name, size=46): return svg('places', name, size)
def mime(name, size=40): return svg('mimetypes', name, size)

side = [('user-home','Home',0),('user-desktop','Desktop',0),
        ('folder-documents','Documents',0),('folder-downloads','Downloads',0),
        ('folder-pictures','Pictures',1),('folder-music','Music',0),
        ('folder-video','Videos',0),('folder-chart','GIS',0),
        ('folder-development','Projects',0),('folder-notes','Notes',0)]
rows = ''.join(f'<div class="srow{" sel" if s else ""}">{place(i)}<span>{n}</span></div>'
               for i,n,s in side)
catalog = ['folder-green','folder-blue','folder-cyan','folder-magenta',
 'folder-orange','folder-red','folder-grey','folder-black','user-home',
 'folder-pictures','folder-downloads','folder-documents','folder-music',
 'folder-video','folder-development','folder-git','folder-database',
 'folder-design','folder-notes','folder-book','folder-chart',
 'folder-important','folder-image','folder-sound','folder-games',
 'folder-cloud','folder-favorites','folder-recent']
tiles = ''.join(f'<div class="tile{" pick" if i=="folder-chart" else ""}">{place(i,68)}</div>'
                for i in catalog)
files = [('folder-pictures','Screenshots','folder','—'),
         ('image-x-generic','terrain.tif','48 MB','gis · school'),
         ('application-pdf','field-guide.pdf','12 MB','school'),
         ('text-x-generic','notes.md','12 KB','school'),
         ('audio-x-generic','song.flac','31 MB','music'),
         ('folder-chart','GIS','folder','gis')]
def ficon(i):
    return place(i,44) if i.startswith('folder') else mime(i,44)
frows = ''.join(f'<div class="frow">{ficon(i)}<div class="fname">{n}</div>'
                f'<div class="ftag">{t}</div><div class="fsize">{s}</div></div>'
                for i,n,s,t in files)
html = f"""<!doctype html><meta charset=utf-8><style>
*{{margin:0;box-sizing:border-box;font-family:'Noto Sans',sans-serif}}
body{{width:2400px;height:1500px;background:#191b1e;color:#ece9e2;overflow:hidden}}
.ic{{display:inline-flex;flex:none;filter:drop-shadow(0 3px 4px rgba(0,0,0,.45))}}
.ic svg{{width:100%;height:100%}}
header{{height:92px;background:#22252a;display:flex;align-items:center;gap:18px;padding:0 28px;border-bottom:1px solid #33373d}}
.dot{{width:26px;height:26px;border-radius:50%}}
.title{{font-size:30px;font-weight:700;margin-left:10px}}
.tab{{background:#2c3037;border-radius:12px;padding:12px 22px;font-size:24px;color:#c9c5bb}}
.tab.on{{background:#343a42;color:#fff}}
.seg{{margin-left:auto;display:flex;gap:10px}}
.seg div{{background:#2c3037;border-radius:12px;padding:13px 30px;font-size:24px;color:#c9c5bb}}
.seg .on{{background:#9dc08b;color:#16200f;font-weight:700}}
main{{display:flex;height:1336px}}
aside{{width:520px;background:#23282a;padding:34px 22px;border-right:1px solid #33373d}}
h3{{font-size:21px;letter-spacing:.14em;color:#a8a294;margin:8px 14px 18px}}
.srow{{display:flex;align-items:center;gap:20px;padding:10px 16px;border-radius:16px;font-size:29px}}
.srow.sel{{background:rgba(157,192,139,.28)}}
.tag{{display:flex;align-items:center;gap:20px;padding:11px 16px;font-size:27px;color:#d8d3c8}}
.tdot{{width:24px;height:24px;border-radius:50%;margin:0 5px}}
section{{flex:1;padding:36px 44px;position:relative}}
.crumb{{font-size:26px;color:#a8a294;margin-bottom:28px}}
.crumb b{{color:#ece9e2}}
.frow{{display:flex;align-items:center;gap:24px;background:#22252a;border-radius:18px;padding:22px 28px;margin-bottom:16px}}
.fname{{font-size:30px;font-weight:600;flex:1}}
.ftag{{font-size:24px;color:#a8a294;width:300px}}
.fsize{{font-size:24px;color:#a8a294;width:140px;text-align:right;font-family:monospace}}
.picker{{position:absolute;left:120px;top:470px;width:920px;background:rgba(38,41,47,.97);
 border:1px solid #454b54;border-radius:28px;padding:34px;box-shadow:0 40px 90px rgba(0,0,0,.6)}}
.picker h2{{font-size:32px;display:flex;align-items:center;gap:18px}}
.search{{background:#1d1f23;border-radius:14px;padding:16px 22px;font-size:26px;color:#8f8a7d;margin:24px 0}}
.grid{{display:grid;grid-template-columns:repeat(7,1fr);gap:14px}}
.tile{{height:104px;display:flex;align-items:center;justify-content:center;border-radius:18px;background:#2b2f36}}
.tile.pick{{outline:4px solid #9dc08b;background:#333d31}}
.pfoot{{display:flex;justify-content:space-between;margin-top:26px;font-size:25px;color:#c9c5bb}}
.pfoot b{{color:#9dc08b}}
footer{{height:72px;background:#22252a;border-top:1px solid #33373d;display:flex;align-items:center;padding:0 28px;font-size:23px;color:#a8a294;gap:36px}}
</style>
<header><span class=dot style="background:#e06c60"></span><span class=dot style="background:#e3b341"></span>
<span class=dot style="background:#7fb069"></span><span class=title>Files</span>
<span class="tab on">Pictures</span><span class=tab>GIS</span><span class=tab>Downloads</span>
<div class=seg><div class=on>Details</div><div>Gallery</div><div>Columns</div></div></header>
<main><aside><h3>FAVORITES</h3>{rows}
<h3 style="margin-top:44px">TAGS</h3>
<div class=tag><span class=tdot style="background:#8fa8c8"></span>gis</div>
<div class=tag><span class=tdot style="background:#d9b36c"></span>school</div>
<div class=tag><span class=tdot style="background:#c88fa8"></span>music</div>
<h3 style="margin-top:44px">LOCATIONS</h3>
<div class=srow>{place('user-trash')}<span>Trash</span></div></aside>
<section><div class=crumb>Home &nbsp;/&nbsp; <b>Pictures</b></div>{frows}
<div class=picker><h2>{place('folder-chart',48)} Folder icon — GIS</h2>
<div class=search>Search icons</div><div class=grid>{tiles}</div>
<div class=pfoot><span>Reset to Matcha folder</span><b>Use this icon</b></div></div>
</section></main>
<footer><span>6 items</span><span>Details</span><span>Space — Quick Look</span><span style="margin-left:auto">Hermes</span></footer>"""
out = pathlib.Path(__file__).parent
(out/'index.html').write_text(html)
chrome = pathlib.Path.home()/'.cache/ms-playwright/chromium_headless_shell-1255/chrome-headless-shell-linux64/chrome-headless-shell'
subprocess.run([str(chrome),'--headless','--disable-gpu','--no-sandbox',
  '--window-size=2400,1500','--screenshot=hermes-identity-2400x1500.png',
  (out/'index.html').as_uri()],cwd=out,check=True)
print('ok', out/'hermes-identity-2400x1500.png')
