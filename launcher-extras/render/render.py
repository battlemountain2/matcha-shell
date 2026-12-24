#!/usr/bin/env python3
"""Full-size renders for launcher-extras. PIL only.

Tokens: glass #232529 at 0.88, edge #4A4D52, text #F2EFE9 / #B8B4AC,
accent #9DB89A, radius 28, Geist (Liberation Sans fallback on this VM —
Geist is not installed here; shell renders with Geist/Maple Mono).
Existing-app tiles are muted placeholders for real/Breeze icons, never
redrawn logos. Usage: render.py <outdir>
"""
import math
import os
import sys

from PIL import Image, ImageDraw, ImageFilter, ImageFont

W, H = 2400, 1500
GLASS = (0x23, 0x25, 0x29, 224)  # 0.88 alpha
EDGE = (0x4A, 0x4D, 0x52, 255)
TEXT = (0xF2, 0xEF, 0xE9, 255)
MUTED = (0xB8, 0xB4, 0xAC, 255)
FAINT = (0x8A, 0x87, 0x80, 255)
ACCENT = (0x9D, 0xB8, 0x9A, 255)
SEL = (0xFF, 0xFF, 0xFF, 30)

SANS = "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf"
SANS_B = "/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf"
MONO = "/usr/share/fonts/truetype/liberation/LiberationMono-Regular.ttf"


def font(path, size):
    return ImageFont.truetype(path, size)


def wallpaper():
    img = Image.new("RGB", (W, H))
    px = img.load()
    top, bottom = (38, 52, 44), (16, 20, 18)  # calm matcha-dark gradient
    for y in range(H):
        t = y / H
        c = tuple(int(top[i] + (bottom[i] - top[i]) * t) for i in range(3))
        for x in range(0, W, 4):
            for dx in range(4):
                px[x + dx, y] = c
    glow = Image.new("RGB", (W, H), (0, 0, 0))
    gd = ImageDraw.Draw(glow)
    gd.ellipse([W * 0.55, -H * 0.45, W * 1.25, H * 0.55], fill=(30, 44, 34))
    glow = glow.filter(ImageFilter.GaussianBlur(220))
    return Image.blend(img, Image.blend(img, glow, 0.5), 0.55).convert("RGBA")


def panel(base, box, radius=42):
    x0, y0, x1, y1 = box
    shadow = Image.new("RGBA", (W, H), (0, 0, 0, 0))
    sd = ImageDraw.Draw(shadow)
    sd.rounded_rectangle([x0, y0 + 18, x1, y1 + 18], radius, fill=(0, 0, 0, 130))
    base.alpha_composite(shadow.filter(ImageFilter.GaussianBlur(36)))
    d = ImageDraw.Draw(base)
    d.rounded_rectangle(box, radius, fill=GLASS, outline=EDGE, width=2)
    # 1px top edge highlight
    d = blend_line(base, [x0 + radius + 30, y0 + 2, x1 - radius - 30, y0 + 2], (255, 255, 255, 34), 2)
    return d


def blend_rect(base, box, radius, fill, outline=None, width=2):
    ov = Image.new("RGBA", (W, H), (0, 0, 0, 0))
    ImageDraw.Draw(ov).rounded_rectangle(box, radius, fill=fill, outline=outline, width=width)
    base.alpha_composite(ov)
    return ImageDraw.Draw(base)


def blend_line(base, pts, fill, width=2):
    ov = Image.new("RGBA", (W, H), (0, 0, 0, 0))
    ImageDraw.Draw(ov).line(pts, fill=fill, width=width)
    base.alpha_composite(ov)
    return ImageDraw.Draw(base)


def text_c(d, cx, y, s, f, fill=TEXT):
    w = d.textlength(s, font=f)
    d.text((cx - w / 2, y), s, font=f, fill=fill)
    return w


def text_r(d, x, y, s, f, fill=MUTED):
    w = d.textlength(s, font=f)
    d.text((x - w, y), s, font=f, fill=fill)


# Muted tile colors + minimal glyph kind. Placeholders for real icons.
APPS = [
    ("Ghostty", (52, 58, 64), "term"), ("Obsidian", (74, 62, 96), "gem"),
    ("Files", (70, 92, 74), "folder"), ("Anki", (62, 78, 98), "cards"),
    ("Ardia", (58, 84, 88), "compass"), ("Ark", (96, 78, 58), "box"),
    ("Blender", (104, 74, 52), "ring"), ("Discord", (70, 76, 110), "chat"),
    ("Dolphin", (56, 84, 104), "folder"), ("FL Studio", (96, 64, 58), "wave"),
    ("Firefox", (104, 70, 50), "compass"), ("GIMP", (84, 84, 88), "brush"),
    ("Kate", (62, 72, 96), "doc"), ("KeePassXC", (58, 92, 70), "key"),
    ("Konsole", (48, 52, 58), "term"), ("LibreOffice Calc", (58, 96, 66), "grid"),
    ("LibreOffice Writer", (60, 80, 110), "doc"), ("OBS Studio", (52, 52, 56), "ring"),
    ("Okular", (96, 62, 66), "doc"), ("QGIS", (62, 96, 62), "map"),
    ("Settings", (66, 68, 72), "gear"), ("Signal", (56, 78, 112), "chat"),
    ("Spectacle", (70, 66, 96), "camera"), ("Spotify", (52, 96, 62), "wave"),
    ("Steam", (52, 66, 84), "ring"), ("Thunderbird", (58, 76, 104), "mail"),
    ("Visual Studio Code", (54, 78, 108), "code"), ("VLC", (108, 76, 48), "play"),
]


def glyph(d, kind, cx, cy, s):
    """Simple centered line glyph, optically centered in the tile."""
    c, w = (240, 238, 232, 235), 7
    r = s * 0.26
    if kind == "term":
        d.line([cx - r, cy - r * 0.7, cx - r * 0.2, cy, cx - r, cy + r * 0.7], fill=c, width=w, joint="curve")
        d.line([cx + r * 0.15, cy + r * 0.75, cx + r, cy + r * 0.75], fill=c, width=w)
    elif kind == "gem":
        d.polygon([(cx, cy - r), (cx + r * 0.8, cy - r * 0.2), (cx, cy + r), (cx - r * 0.8, cy - r * 0.2)], outline=c, width=w)
    elif kind == "folder":
        d.line([cx - r, cy - r * 0.35, cx - r * 0.35, cy - r * 0.35, cx - r * 0.1, cy - r * 0.65, cx + r * 0.55, cy - r * 0.65], fill=c, width=w, joint="curve")
        d.rounded_rectangle([cx - r, cy - r * 0.35, cx + r, cy + r * 0.8], max(3, int(r * 0.3)), outline=c, width=w)
    elif kind == "gear":
        for i in range(8):
            a = i * math.pi / 4
            d.line([cx + math.cos(a) * r * 0.78, cy + math.sin(a) * r * 0.78,
                    cx + math.cos(a) * r * 1.02, cy + math.sin(a) * r * 1.02], fill=c, width=w + 7)
        d.ellipse([cx - r * 0.55, cy - r * 0.55, cx + r * 0.55, cy + r * 0.55], outline=c, width=w)
    elif kind == "compass":
        d.ellipse([cx - r, cy - r, cx + r, cy + r], outline=c, width=w)
        d.polygon([(cx, cy - r * 0.65), (cx + r * 0.28, cy + r * 0.28), (cx - r * 0.28, cy - r * 0.28)], fill=c)
    elif kind in ("ring",):
        d.ellipse([cx - r, cy - r, cx + r, cy + r], outline=c, width=w)
        d.ellipse([cx - r * 0.35, cy - r * 0.35, cx + r * 0.35, cy + r * 0.35], fill=c)
    elif kind == "chat":
        d.rounded_rectangle([cx - r, cy - r * 0.75, cx + r, cy + r * 0.55], 16, outline=c, width=w)
        d.polygon([(cx - r * 0.4, cy + r * 0.55), (cx - r * 0.4, cy + r), (cx + r * 0.1, cy + r * 0.55)], fill=c)
    elif kind == "wave":
        pts = [(cx - r + i * (2 * r / 24), cy + math.sin(i / 24 * math.pi * 2.2) * r * 0.55) for i in range(25)]
        d.line(pts, fill=c, width=w, joint="curve")
    elif kind == "doc":
        d.rounded_rectangle([cx - r * 0.72, cy - r, cx + r * 0.72, cy + r], 8, outline=c, width=w)
        for i, dy in enumerate((-0.4, 0.0, 0.4)):
            d.line([cx - r * 0.42, cy + dy * r, cx + r * (0.42 if i < 2 else 0.1), cy + dy * r], fill=c, width=w - 1)
    elif kind == "grid":
        d.rounded_rectangle([cx - r * 0.85, cy - r * 0.85, cx + r * 0.85, cy + r * 0.85], 8, outline=c, width=w)
        d.line([cx, cy - r * 0.85, cx, cy + r * 0.85], fill=c, width=w - 1)
        d.line([cx - r * 0.85, cy, cx + r * 0.85, cy], fill=c, width=w - 1)
    elif kind == "key":
        d.ellipse([cx - r, cy - r * 0.55, cx - r * 0.05, cy + r * 0.4], outline=c, width=w)
        d.line([cx - r * 0.05, cy - r * 0.08, cx + r, cy - r * 0.08], fill=c, width=w)
        d.line([cx + r * 0.6, cy - r * 0.08, cx + r * 0.6, cy + r * 0.35], fill=c, width=w)
    elif kind == "code":
        d.line([cx - r * 0.35, cy - r * 0.7, cx - r, cy, cx - r * 0.35, cy + r * 0.7], fill=c, width=w, joint="curve")
        d.line([cx + r * 0.35, cy - r * 0.7, cx + r, cy, cx + r * 0.35, cy + r * 0.7], fill=c, width=w, joint="curve")
    elif kind == "play":
        d.polygon([(cx - r * 0.55, cy - r * 0.8), (cx - r * 0.55, cy + r * 0.8), (cx + r * 0.85, cy)], fill=c)
    elif kind == "mail":
        d.rounded_rectangle([cx - r, cy - r * 0.7, cx + r, cy + r * 0.7], 10, outline=c, width=w)
        d.line([cx - r, cy - r * 0.7, cx, cy + r * 0.15, cx + r, cy - r * 0.7], fill=c, width=w, joint="curve")
    elif kind == "camera":
        d.rounded_rectangle([cx - r, cy - r * 0.7, cx + r, cy + r * 0.7], 12, outline=c, width=w)
        d.ellipse([cx - r * 0.42, cy - r * 0.42, cx + r * 0.42, cy + r * 0.42], outline=c, width=w)
    elif kind == "map":
        d.line([cx - r, cy - r * 0.6, cx - r * 0.33, cy - r, cx + r * 0.33, cy - r * 0.6, cx + r, cy - r], fill=c, width=w, joint="curve")
        d.line([cx - r, cy + r * 0.9, cx - r * 0.33, cy + r * 0.5, cx + r * 0.33, cy + r * 0.9, cx + r, cy + r * 0.5], fill=c, width=w, joint="curve")
        d.line([cx - r, cy - r * 0.6, cx - r, cy + r * 0.9], fill=c, width=w)
        d.line([cx + r, cy - r, cx + r, cy + r * 0.5], fill=c, width=w)
    elif kind == "cards":
        d.rounded_rectangle([cx - r * 0.8, cy - r * 0.55, cx + r * 0.55, cy + r * 0.8], 10, outline=c, width=w)
        d.rounded_rectangle([cx - r * 0.45, cy - r * 0.9, cx + r * 0.9, cy + r * 0.45], 10, outline=c, width=w)
    elif kind == "box":
        d.polygon([(cx, cy - r), (cx + r * 0.9, cy - r * 0.45), (cx + r * 0.9, cy + r * 0.55),
                   (cx, cy + r), (cx - r * 0.9, cy + r * 0.55), (cx - r * 0.9, cy - r * 0.45)], outline=c, width=w)
        d.line([cx - r * 0.9, cy - r * 0.45, cx, cy, cx + r * 0.9, cy - r * 0.45], fill=c, width=w, joint="curve")
    elif kind == "brush":
        d.line([cx + r * 0.7, cy - r, cx - r * 0.25, cy + r * 0.35], fill=c, width=w + 3)
        d.polygon([(cx - r * 0.25, cy + r * 0.35), (cx - r * 0.85, cy + r), (cx + r * 0.25, cy + r * 0.75)], fill=c)
    else:
        d.ellipse([cx - r * 0.6, cy - r * 0.6, cx + r * 0.6, cy + r * 0.6], outline=c, width=w)


def tile(base, cx, cy, size, color, kind, selected=False):
    d = ImageDraw.Draw(base)
    x0, y0 = cx - size / 2, cy - size / 2
    if selected:
        d.rounded_rectangle([x0 - 14, y0 - 14, x0 + size + 14, y0 + size + 14], 36,
                            outline=ACCENT, width=4)
    d.rounded_rectangle([x0, y0, x0 + size, y0 + size], int(size * 0.24),
                        fill=color + (255,), outline=(255, 255, 255, 40), width=2)
    glyph(d, kind, cx, cy, size)


def render_grid(out):
    img = wallpaper()
    box = (220, 110, W - 220, H - 110)
    d = panel(img, box, 48)
    # Search pill, centered.
    sw, sh, sy = 760, 76, box[1] + 64
    sx = W / 2 - sw / 2
    d = blend_rect(img, [sx, sy, sx + sw, sy + sh], sh // 2,
                   (255, 255, 255, 20), outline=EDGE, width=2)
    # magnifier
    mx, my = sx + 52, sy + sh / 2
    d.ellipse([mx - 15, my - 15, mx + 15, my + 15], outline=MUTED, width=5)
    d.line([mx + 11, my + 11, mx + 24, my + 24], fill=MUTED, width=5)
    d.text((sx + 96, sy + 16), "Search apps", font=font(SANS, 34), fill=FAINT)
    # Grid 7 x 4, favorites first (Ghostty, Obsidian, Files), Ghostty selected.
    cols, rows, tile_s = 7, 4, 132
    gx0, gx1 = box[0] + 150, box[2] - 150
    gy0 = sy + sh + 110
    cell_w = (gx1 - gx0) / cols
    cell_h = 248
    label_f = font(SANS, 25)
    for i, (name, color, kind) in enumerate(APPS):
        cx = gx0 + cell_w * (i % cols + 0.5)
        cy = gy0 + cell_h * (i // cols) + tile_s / 2
        tile(img, cx, cy, tile_s, color, kind, selected=(i == 0))
        d = ImageDraw.Draw(img)
        label = name if d.textlength(name, font=label_f) < cell_w - 16 else name[:16] + "…"
        text_c(d, cx, cy + tile_s / 2 + 20, label, label_f, TEXT if i == 0 else MUTED)
    # Page dots: 2 pages, first active.
    dy = box[3] - 64
    for i in range(2):
        cx = W / 2 + (i - 0.5) * 44
        r = 9 if i == 0 else 7
        d.ellipse([cx - r, dy - r, cx + r, dy + r],
                  fill=TEXT if i == 0 else (255, 255, 255, 70))
    img.convert("RGB").save(os.path.join(out, "app-grid.png"))


def launcher_card(img, box, query, rows, footer_hint=True):
    """rows: (title, subtitle, right_text, selected)"""
    d = panel(img, box, 42)
    x0, y0, x1, _ = box
    d.text((x0 + 48, y0 + 40), query, font=font(SANS, 44), fill=TEXT)
    # caret
    if query:
        qw = d.textlength(query, font=font(SANS, 44))
        d.line([x0 + 56 + qw, y0 + 48, x0 + 56 + qw, y0 + 92], fill=ACCENT, width=4)
    d = blend_line(img, [x0 + 36, y0 + 132, x1 - 36, y0 + 132], (255, 255, 255, 30), 2)
    y = y0 + 156
    for row in rows:
        title, sub, right, sel = row[:4]
        icon = row[4] if len(row) > 4 else None
        if sel:
            d = blend_rect(img, [x0 + 24, y, x1 - 24, y + 108], 24, SEL)
        tx = x0 + 52
        if icon:
            tile(img, x0 + 92, y + 54, 72, icon[0], icon[1])
            d = ImageDraw.Draw(img)
            tx = x0 + 156
        d.text((tx, y + 16), title, font=font(SANS_B, 38), fill=TEXT)
        if sub:
            d.text((tx, y + 64), sub, font=font(SANS, 27), fill=MUTED)
        if right:
            text_r(d, x1 - 52, y + 30, right, font(MONO, 30), MUTED)
        y += 120
    if footer_hint:
        # Subtle first-screen hint, bottom-right, quiet.
        text_r(d, x1 - 48, box[3] - 58, "Mod K", font(MONO, 25), FAINT)
    return d


def render_calc_translate(out):
    img = wallpaper()
    # Two states side by side: calculator claim, translate claim.
    launcher_card(img, (150, 520, 1150, 980), "2 x 2", [
        ("4", "2 x 2", "Copy", True),
    ])
    launcher_card(img, (1250, 520, 2250, 980), "thank you in spanish", [
        ("gracias", "Spanish · offline", "Copy", True),
    ], footer_hint=False)
    img.convert("RGB").save(os.path.join(out, "launcher-calc-translate.png"))


def render_modk(out):
    img = wallpaper()
    box = (420, 210, 1980, 1290)
    d = launcher_card(img, box, "", [
        ("Ghostty", "Terminal", "", True, ((52, 58, 64), "term")),
        ("Obsidian", "Notes", "", False, ((74, 62, 96), "gem")),
        ("Files", "", "", False, ((70, 92, 74), "folder")),
        ("Clipboard History", "", "", False, ((66, 72, 84), "cards")),
        ("Settings", "", "", False, ((66, 68, 72), "gear")),
    ], footer_hint=False)
    # Empty query placeholder
    d.text((box[0] + 72, box[1] + 40), "Search apps, files, and commands",
           font=font(SANS, 44), fill=FAINT)
    # Actions menu floating bottom-right, overlapping the panel edge.
    actions = [
        ("Open Ghostty", "Enter", True, False),
        ("Add to Favorites", "Ctrl P", False, False),
        ("Show in Files", "", False, False),
        ("Open App Grid", "", False, True),
        ("Clipboard History", "", False, False),
        ("Toggle Density", "", False, False),
        ("Launcher Settings", "", False, False),
    ]
    mw, row_h = 640, 72
    mh = row_h * len(actions) + 48
    mx1, my1 = box[2] - 72, box[3] - 72
    mx0, my0 = mx1 - mw, my1 - mh
    d = panel(img, (mx0, my0, mx1, my1), 32)
    y = my0 + 24
    for label, shortcut, sel, sep in actions:
        if sep:
            d = blend_line(img, [mx0 + 28, y - 6, mx1 - 28, y - 6], (255, 255, 255, 32), 2)
        if sel:
            d = blend_rect(img, [mx0 + 16, y, mx1 - 16, y + row_h - 8], 18, SEL)
        d.text((mx0 + 40, y + 14), label, font=font(SANS, 32), fill=TEXT)
        if shortcut:
            text_r(d, mx1 - 40, y + 17, shortcut, font(MONO, 27), MUTED)
        y += row_h
    img.convert("RGB").save(os.path.join(out, "modk-actions.png"))


if __name__ == "__main__":
    out = sys.argv[1] if len(sys.argv) > 1 else "."
    os.makedirs(out, exist_ok=True)
    render_grid(out)
    render_calc_translate(out)
    render_modk(out)
    print("wrote app-grid.png launcher-calc-translate.png modk-actions.png ->", out)
