#!/usr/bin/env python3
"""Custom Matcha/Hermes folder + place SVGs. Original artwork.
256 viewBox masters, one 12:00 light, folder back/front depth,
specular rim, contact shadow baked soft, glyph optically centered
at (128,140) front-panel center. No Breeze/Apple artwork copied."""
import pathlib
OUT = pathlib.Path(__file__).parent

# name: (light, mid, dark, glyph_key)
ICONS = {
 # places
 "matcha-place-home": ("#b7d69a","#7fb069","#4d7c4f","home"),
 "matcha-place-desktop": ("#a9c6de","#6f97b8","#466a8a","desktop"),
 "matcha-place-documents": ("#f0d9a8","#d9b36c","#a97f3d","doc"),
 "matcha-place-downloads": ("#a8d8c8","#5fae97","#397763","download"),
 "matcha-place-pictures": ("#c9b8e8","#9378c4","#644a94","image"),
 "matcha-place-music": ("#f2b8c6","#d97f9a","#a34d68","music"),
 "matcha-place-videos": ("#f5c39a","#e08e5a","#a85f33","play"),
 "matcha-place-trash": ("#d8dde2","#9aa3ab","#626b73","trash"),
 "matcha-place-favorites": ("#f5e2a0","#e3c65c","#ad9435","star"),
 "matcha-place-recent": ("#c4d4e8","#84a3c4","#557394","clock"),
 "matcha-place-cloud": ("#cfe6f2","#8fc0d8","#5a8aa6","cloud"),
 # colors (plain folders, subtle embossed dot-free)
 "matcha-folder-matcha": ("#b7d69a","#7fb069","#4d7c4f",""),
 "matcha-folder-sage": ("#c2d4b8","#93b184","#637d58",""),
 "matcha-folder-blue": ("#a9c6de","#6f97b8","#466a8a",""),
 "matcha-folder-cyan": ("#a5dde8","#63b3c4","#3d7d8c",""),
 "matcha-folder-magenta": ("#e3b3d4","#c47bab","#8f4f7c",""),
 "matcha-folder-orange": ("#f5c39a","#e08e5a","#a85f33",""),
 "matcha-folder-red": ("#f0aca0","#d97363","#a34436",""),
 "matcha-folder-grey": ("#d3d8dc","#9aa3ab","#626b73",""),
 "matcha-folder-graphite": ("#8b939c","#565e66","#333a40",""),
 "matcha-folder-sand": ("#ecd9ae","#cdb077","#99804c",""),
 "matcha-folder-clay": ("#e8bfa8","#c98a6d","#96604a",""),
 # work / media glyph folders
 "matcha-folder-development": ("#b8c8e0","#7d96ba","#4f678a","code"),
 "matcha-folder-git": ("#f0bfa8","#d98a63","#a35c3d","branch"),
 "matcha-folder-database": ("#a8d0d8","#639aa6","#3d6b75","database"),
 "matcha-folder-design": ("#e0c2e8","#b384c9","#7d5694","pen"),
 "matcha-folder-notes": ("#f2e3ae","#ddc47a","#a8934f","note"),
 "matcha-folder-books": ("#d8b8a8","#b3846d","#7d5745","book"),
 "matcha-folder-charts": ("#aed8b8","#6fae82","#477a58","chart"),
 "matcha-folder-important": ("#f5d49a","#e3ac4d","#ad7c2e","bang"),
 "matcha-folder-images": ("#c9b8e8","#9378c4","#644a94","image"),
 "matcha-folder-audio": ("#f2b8c6","#d97f9a","#a34d68","music"),
 "matcha-folder-games": ("#b3d8a8","#7ab069","#4d7c45","game"),
 "matcha-folder-podcasts": ("#d4b8e8","#a37fc4","#705294","mic"),
 "matcha-folder-slides": ("#f5c8a8","#e09a63","#a8683d","slides"),
 "matcha-folder-text": ("#e2e6ea","#aab3ba","#707a82","doc"),
 "matcha-folder-gis": ("#aed8c8","#63ae94","#3d7a66","map"),
 "matcha-folder-school": ("#c8d8f0","#87a6cc","#57739c","cap"),
 "matcha-folder-archive": ("#d8c8ae","#b09a76","#7d6a4d","archive"),
}
W="#fffdf5"
def glyph(k):
    s=f'fill="{W}"'
    st=f'fill="none" stroke="{W}" stroke-width="11" stroke-linecap="round" stroke-linejoin="round"'
    g={
 "home":f'<path {s} d="M128 96 166 130h-12v34h-20v-24h-12v24h-20v-34h-12z"/>',
 "desktop":f'<rect x="92" y="104" width="72" height="50" rx="8" {st}/><path {st} d="M128 154v14M106 172h44"/>',
 "doc":f'<path {s} d="M104 96h34l18 18v54h-52z"/><path fill="rgba(0,0,0,.18)" d="M138 96v18h18z"/><path stroke="rgba(0,0,0,.28)" stroke-width="7" stroke-linecap="round" d="M114 130h32M114 146h32"/>',
 "download":f'<path {st} d="M128 98v52M104 128l24 24 24-24M96 172h64"/>',
 "image":f'<rect x="90" y="102" width="76" height="62" rx="10" {st}/><circle cx="110" cy="122" r="8" {s}/><path {s} d="M94 160l24-26 18 18 12-12 14 20z"/>',
 "music":f'<path {st} d="M142 164V104l34-8v56"/><circle cx="126" cy="166" r="16" {s}/><circle cx="160" cy="154" r="16" {s}/>',
 "play":f'<path {s} d="M108 102l54 32-54 32z"/>',
 "star":f'<path {s} d="M128 94l13 27 30 4-22 21 6 30-27-15-27 15 6-30-22-21 30-4z"/>',
 "clock":f'<circle cx="128" cy="136" r="38" {st}/><path {st} d="M128 114v24l18 12"/>',
 "cloud":f'<path {s} d="M92 164a24 24 0 0 1-4-47 34 34 0 0 1 64-10 26 26 0 0 1 16 57z"/>',
 "code":f'<path {st} d="M104 112l-24 24 24 24M152 112l24 24-24 24"/>',
 "branch":f'<circle cx="102" cy="104" r="12" {s}/><circle cx="102" cy="168" r="12" {s}/><circle cx="156" cy="128" r="12" {s}/><path {st} d="M102 116v40M102 140c30 0 24-12 42-12"/>',
 "database":f'<ellipse cx="128" cy="106" rx="38" ry="14" {st}/><path {st} d="M90 106v56c0 8 17 14 38 14s38-6 38-14v-56M90 134c0 8 17 14 38 14s38-6 38-14"/>',
 "pen":f'<path {s} d="M158 92l18 18-62 62-24 6 6-24z"/><path stroke="rgba(0,0,0,.25)" stroke-width="7" d="M146 104l18 18"/>',
 "note":f'<path {st} d="M100 100h56M100 124h56M100 148h36"/>',
 "book":f'<path {st} d="M128 108c-12-10-28-12-40-8v64c12-4 28-2 40 8 12-10 28-12 40-8v-64c-12-4-28-2-40 8zM128 108v64"/>',
 "chart":f'<path {st} d="M94 170V104M94 170h72"/><path {s} d="M108 146h14v24h-14zM130 124h14v46h-14zM152 106h14v64h-14z"/>',
 "bang":f'<path {st} d="M128 100v44"/><circle cx="128" cy="166" r="8" {s}/>',
 "game":f'<rect x="82" y="112" width="92" height="52" rx="26" {st}/><path {st} d="M108 128v20M98 138h20"/><circle cx="148" cy="130" r="6" {s}/><circle cx="162" cy="146" r="6" {s}/>',
 "mic":f'<rect x="112" y="92" width="32" height="56" rx="16" {s}/><path {st} d="M94 132a34 34 0 0 0 68 0M128 166v14"/>',
 "slides":f'<rect x="88" y="100" width="80" height="54" rx="8" {st}/><path {st} d="M128 154v16M104 176h48"/>',
 "map":f'<path {st} d="M88 104l26-10 28 10 26-10v66l-26 10-28-10-26 10zM114 94v66M142 104v66"/>',
 "cap":f'<path {s} d="M128 102l58 24-58 24-58-24z"/><path {st} d="M100 138v26c0 10 56 10 56 0v-26M186 126v34"/>',
 "archive":f'<rect x="88" y="100" width="80" height="22" rx="6" {st}/><path {st} d="M96 122v48h64v-48M114 140h28"/>',
 "trash":f'<path {s} d="M82 84h92l-8 112a14 14 0 0 1-14 12h-48a14 14 0 0 1-14-12z"/><rect x="72" y="66" width="112" height="16" rx="8" {s}/><rect x="106" y="48" width="44" height="14" rx="7" {s}/>',
    }
    return g.get(k,"")

def svg(name, light, mid, dark, gk):
    uid=name.replace("-","")
    if gk=="trash":
        body=f'''<ellipse cx="128" cy="222" rx="62" ry="10" fill="#000" opacity=".28"/>
        <path d="M76 82h104l-9 122a16 16 0 0 1-16 14h-54a16 16 0 0 1-16-14z" fill="url(#f{uid})"/>
        <path d="M76 82h104l-2 26H78z" fill="#fff" opacity=".35"/>
        <path d="M104 104v92M128 104v96M152 104v92" stroke="rgba(255,255,255,.55)" stroke-width="9" stroke-linecap="round"/>
        <rect x="64" y="62" width="128" height="18" rx="9" fill="url(#f{uid})"/>
        <rect x="64" y="62" width="128" height="7" rx="3.5" fill="#fff" opacity=".65"/>
        <rect x="104" y="42" width="48" height="16" rx="8" fill="{dark}"/>'''
    else:
        body=f'''<ellipse cx="128" cy="218" rx="84" ry="11" fill="#000" opacity=".26"/>
        <path d="M34 76a16 16 0 0 1 16-16h52l20 22h84a16 16 0 0 1 16 16v96a18 18 0 0 1-18 18H52a18 18 0 0 1-18-18z" fill="{dark}"/>
        <path d="M34 84h188v104a20 20 0 0 1-20 20H54a20 20 0 0 1-20-20z" fill="url(#f{uid})"/>
        <path d="M34 84h188v10H34z" fill="#fff" opacity=".55"/>
        <path d="M34 94h188v14H34z" fill="#000" opacity=".10"/>
        <path d="M34 188a20 20 0 0 0 20 20h148a20 20 0 0 0 20-20v6a20 20 0 0 1-20 20H54a20 20 0 0 1-20-20z" fill="#000" opacity=".14"/>
        <g filter="url(#s{uid})">{glyph(gk)}</g>'''
    return f'''<svg xmlns="http://www.w3.org/2000/svg" viewBox="20 36 216 216" width="256" height="256" role="img" aria-label="{name}">
<title>{name} — custom Matcha/Hermes icon</title>
<defs><linearGradient id="f{uid}" x1="0" y1="0" x2="0" y2="1">
<stop offset="0" stop-color="{light}"/><stop offset=".55" stop-color="{mid}"/><stop offset="1" stop-color="{dark}"/></linearGradient>
<filter id="s{uid}" x="-20%" y="-20%" width="140%" height="140%"><feDropShadow dx="0" dy="4" stdDeviation="3" flood-color="#000" flood-opacity=".28"/></filter></defs>
{body}</svg>
'''
for name,(l,m,d,gk) in ICONS.items():
    (OUT/f"{name}.svg").write_text(svg(name,l,m,d,gk))
print(len(ICONS),"custom SVGs")
