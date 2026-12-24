#!/usr/bin/env python3
"""Full-size proof renders for surfaces-core (2x, logical px in code).

Dark frosted glass over a soft wallpaper, contact shadow, one light
source (top rim). Geometry mirrors the Rust layout modules: control
center 420 wide, pad 16, gap 12, tiles 82, slider cards 64, sound row 56.
Render font is Liberation Sans standing in for Geist (not on this VM);
Maple Mono numbers stand in with Liberation Mono. Proof only.
"""
import math
import os
from PIL import Image, ImageDraw, ImageFilter, ImageFont

S = 2  # render scale
OUT = os.path.expanduser("~/workspace/matcha-desktop-surfaces/assets")
SANS = "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf"
SANS_B = "/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf"
MONO = "/usr/share/fonts/truetype/liberation/LiberationMono-Regular.ttf"

TEXT = (242, 239, 233)
SECOND = (184, 180, 172)
ACCENT = (157, 184, 154)
GLASS = (35, 37, 41)
CARD = (52, 54, 58, 255)  # white 7% pre-blended over glass
CARD_ON = (61, 63, 68, 255)


def font(size, bold=False, mono=False):
    path = MONO if mono else (SANS_B if bold else SANS)
    return ImageFont.truetype(path, int(size * S))


def wallpaper(w, h):
    """Soft dark sage/ink gradient with blurred light blobs."""
    img = Image.new("RGB", (w * S, h * S), (24, 28, 26))
    px = img.load()
    for y in range(h * S):
        t = y / (h * S)
        for x in range(0, w * S, 4):
            u = x / (w * S)
            r = int(26 + 22 * u - 8 * t)
            g = int(34 + 26 * (1 - t) + 10 * u)
            b = int(30 + 18 * t)
            for dx in range(4):
                if x + dx < w * S:
                    px[x + dx, y] = (r, g, b)
    blobs = Image.new("RGB", img.size, (0, 0, 0))
    bd = ImageDraw.Draw(blobs)
    bd.ellipse([-w * S * 0.25, -h * S * 0.35, w * S * 0.75, h * S * 0.45], fill=(52, 72, 54))
    bd.ellipse([w * S * 0.45, h * S * 0.55, w * S * 1.3, h * S * 1.25], fill=(38, 46, 66))
    bd.ellipse([w * S * 0.55, -h * S * 0.2, w * S * 1.15, h * S * 0.35], fill=(66, 58, 40))
    blobs = blobs.filter(ImageFilter.GaussianBlur(90 * S // 2))
    return Image.blend(img, Image.blend(img, blobs, 0.85), 0.75)


class Canvas:
    def __init__(self, panel_w, panel_h, margin=64):
        self.m = margin
        self.w, self.h = panel_w + 2 * margin, panel_h + 2 * margin
        self.img = wallpaper(self.w, self.h).convert("RGBA")
        self.d = ImageDraw.Draw(self.img, "RGBA")

    def panel(self, w, h):
        """Frosted panel: contact shadow, 0.88 glass, top rim light."""
        x, y = self.m * S, self.m * S
        shadow = Image.new("RGBA", self.img.size, (0, 0, 0, 0))
        sd = ImageDraw.Draw(shadow)
        sd.rounded_rectangle([x, y + 14 * S, x + w * S, y + h * S + 14 * S],
                             radius=24 * S, fill=(0, 0, 0, 150))
        self.img.alpha_composite(shadow.filter(ImageFilter.GaussianBlur(22 * S // 2)))
        self.d = ImageDraw.Draw(self.img, "RGBA")
        # Glass at locked 0.88 opacity composited over the wallpaper.
        overlay = Image.new("RGBA", self.img.size, (0, 0, 0, 0))
        od = ImageDraw.Draw(overlay)
        od.rounded_rectangle([x, y, x + w * S, y + h * S], radius=24 * S,
                             fill=GLASS + (224,), outline=(110, 112, 116, 160), width=S)
        self.img.alpha_composite(overlay)
        self.d = ImageDraw.Draw(self.img, "RGBA")
        return self.m, self.m  # panel origin in logical px

    def save(self, name):
        os.makedirs(OUT, exist_ok=True)
        path = os.path.join(OUT, name)
        self.img.convert("RGB").save(path)
        print(path, self.img.size)


def rr(d, x, y, w, h, r, **kw):
    d.rounded_rectangle([x * S, y * S, (x + w) * S, (y + h) * S], radius=r * S, **kw)


def text(d, x, y, s, size=13, color=TEXT, bold=False, mono=False, anchor="la"):
    d.text((x * S, y * S), s, font=font(size, bold, mono), fill=color + (255,), anchor=anchor)


def text_w(s, size=13, bold=False, mono=False):
    return ImageDraw.Draw(Image.new("RGB", (8, 8))).textlength(s, font=font(size, bold, mono)) / S


# --- glyphs (drawn, centered in a box at cx, cy, radius r) ---

def glyph_wifi(d, cx, cy, r, color):
    for i, rr_ in enumerate((r, r * 0.68, r * 0.38)):
        d.arc([(cx - rr_) * S, (cy - rr_ + r * 0.35) * S, (cx + rr_) * S, (cy + rr_ + r * 0.35) * S],
              start=215, end=325, fill=color + (255,), width=max(2, int(2.4 * S)))
    d.ellipse([(cx - 2.2) * S, (cy + r * 0.42) * S, (cx + 2.2) * S, (cy + r * 0.42 + 4.4) * S],
              fill=color + (255,))


def glyph_bluetooth(d, cx, cy, r, color):
    w = max(2, int(2.2 * S))
    pts = [(cx - r * 0.45, cy - r * 0.45), (cx + r * 0.45, cy + r * 0.45),
           (cx, cy + r), (cx, cy - r), (cx + r * 0.45, cy - r * 0.45),
           (cx - r * 0.45, cy + r * 0.45)]
    d.line([(x * S, y * S) for x, y in pts], fill=color + (255,), width=w, joint="curve")


def glyph_moon(d, cx, cy, r, color):
    d.ellipse([(cx - r) * S, (cy - r) * S, (cx + r) * S, (cy + r) * S], fill=color + (255,))
    # Cut with the plate color is caller's problem; use mask trick instead:
    return (cx, cy, r)


def moon_on(d, cx, cy, r, color, plate):
    d.ellipse([(cx - r) * S, (cy - r) * S, (cx + r) * S, (cy + r) * S], fill=color + (255,))
    d.ellipse([(cx - r * 0.15) * S, (cy - r * 1.05) * S, (cx + r * 1.25) * S, (cy + r * 0.75) * S],
              fill=plate + (255,))


def glyph_plane(d, cx, cy, r, color):
    # Fuselage nose NE, wings swept SW: rotate a top-view plane -45deg.
    base = [(1.0, 0.0), (0.25, -0.14), (-0.05, -0.95), (-0.28, -0.95), (-0.32, -0.18),
            (-0.78, -0.5), (-0.95, -0.5), (-0.88, -0.05), (-0.88, 0.05), (-0.95, 0.5),
            (-0.78, 0.5), (-0.32, 0.18), (-0.28, 0.95), (-0.05, 0.95), (0.25, 0.14)]
    a = -math.pi / 4
    pts = [(cx + (x * math.cos(a) - y * math.sin(a)) * r,
            cy + (x * math.sin(a) + y * math.cos(a)) * r) for x, y in base]
    d.polygon([(x * S, y * S) for x, y in pts], fill=color + (255,))


def glyph_half(d, cx, cy, r, color, plate):
    """Dark-mode contrast glyph: half-filled circle."""
    d.ellipse([(cx - r) * S, (cy - r) * S, (cx + r) * S, (cy + r) * S],
              outline=color + (255,), width=max(2, int(2.2 * S)))
    d.pieslice([(cx - r) * S, (cy - r) * S, (cx + r) * S, (cy + r) * S],
               start=90, end=270, fill=color + (255,))


def glyph_sun(d, cx, cy, r, color):
    w = max(2, int(2.2 * S))
    d.ellipse([(cx - r * 0.45) * S, (cy - r * 0.45) * S, (cx + r * 0.45) * S, (cy + r * 0.45) * S],
              outline=color + (255,), width=w)
    for i in range(8):
        a = i * math.pi / 4
        d.line([((cx + math.cos(a) * r * 0.68) * S, (cy + math.sin(a) * r * 0.68) * S),
                ((cx + math.cos(a) * r) * S, (cy + math.sin(a) * r) * S)],
               fill=color + (255,), width=w)


def glyph_speaker(d, cx, cy, r, color):
    pts = [(cx - r * 0.85, cy - r * 0.32), (cx - r * 0.35, cy - r * 0.32),
           (cx + r * 0.25, cy - r * 0.8), (cx + r * 0.25, cy + r * 0.8),
           (cx - r * 0.35, cy + r * 0.32), (cx - r * 0.85, cy + r * 0.32)]
    d.polygon([(x * S, y * S) for x, y in pts], fill=color + (255,))
    for rr_ in (r * 0.62, r * 0.95):
        d.arc([(cx + r * 0.1 - rr_) * S, (cy - rr_) * S, (cx + r * 0.1 + rr_) * S, (cy + rr_) * S],
              start=-55, end=55, fill=color + (255,), width=max(2, int(2.2 * S)))


def glyph_mic(d, cx, cy, r, color):
    w = max(2, int(2.2 * S))
    rr(d, cx - r * 0.32, cy - r, r * 0.64, r * 1.25, r * 0.32, fill=color + (255,))
    d.arc([(cx - r * 0.7) * S, (cy - r * 0.55) * S, (cx + r * 0.7) * S, (cy + r * 0.75) * S],
          start=0, end=180, fill=color + (255,), width=w)
    d.line([(cx * S, (cy + r * 0.75) * S), (cx * S, (cy + r) * S)], fill=color + (255,), width=w)


def glyph_headphones(d, cx, cy, r, color):
    w = max(2, int(2.4 * S))
    d.arc([(cx - r * 0.85) * S, (cy - r * 0.95) * S, (cx + r * 0.85) * S, (cy + r * 0.75) * S],
          start=180, end=360, fill=color + (255,), width=w)
    rr(d, cx - r * 0.98, cy - r * 0.15, r * 0.36, r * 0.95, r * 0.16, fill=color + (255,))
    rr(d, cx + r * 0.62, cy - r * 0.15, r * 0.36, r * 0.95, r * 0.16, fill=color + (255,))


def glyph_chevron(d, cx, cy, r, color, direction=1):
    w = max(2, int(2.2 * S))
    d.line([((cx - direction * r * 0.4) * S, (cy - r * 0.7) * S),
            ((cx + direction * r * 0.45) * S, cy * S),
            ((cx - direction * r * 0.4) * S, (cy + r * 0.7) * S)],
           fill=color + (255,), width=w, joint="curve")


def glyph_check(d, cx, cy, r, color):
    w = max(2, int(2.6 * S))
    d.line([((cx - r * 0.8) * S, cy * S), ((cx - r * 0.2) * S, (cy + r * 0.65) * S),
            ((cx + r * 0.85) * S, (cy - r * 0.7) * S)],
           fill=color + (255,), width=w, joint="curve")


# --- surfaces ---

def control_center():
    W, H = 420, 428
    c = Canvas(W, H)
    ox, oy = c.panel(W, H)
    d = c.d
    pad, gap = 16, 12
    inner = W - 2 * pad
    tiles = [
        # label, sub, on, plate color, glyph
        ("Wi-Fi", "Home", True, (47, 111, 180), glyph_wifi),
        ("Bluetooth", "AirPods Pro", True, (47, 111, 180), glyph_bluetooth),
        ("Focus", "Off", False, (94, 92, 140), "moon"),
        ("Dark", "On", True, (52, 54, 72), "half"),
        ("Airplane", "Off", False, (176, 112, 48), glyph_plane),
    ]
    rects = []
    tw = (inner - 2 * gap) / 3
    for i in range(3):
        rects.append((ox + pad + i * (tw + gap), oy + pad, tw, 82))
    tw2 = (inner - gap) / 2
    for i in range(2):
        rects.append((ox + pad + i * (tw2 + gap), oy + pad + 82 + gap, tw2, 82))
    for (label, sub, on, plate, glyph), (x, y, w, h) in zip(tiles, rects):
        rr(d, x, y, w, h, 18, fill=CARD_ON if on else CARD)
        cx, cy = x + w / 2, y + 12 + 19
        disc = plate if on else (74, 76, 80)
        d.ellipse([(cx - 19) * S, (cy - 19) * S, (cx + 19) * S, (cy + 19) * S], fill=disc + (255,))
        if glyph == "moon":
            moon_on(d, cx, cy, 10, (255, 255, 255), disc)
        elif glyph == "half":
            glyph_half(d, cx, cy, 10, (255, 255, 255), disc)
        else:
            glyph(d, cx, cy, 10.5, (255, 255, 255))
        text(d, cx, y + 56, label, 13, TEXT, bold=True, anchor="ma")
        # sublabel only where it carries real state
        if label in ("Wi-Fi", "Bluetooth"):
            pass  # state shown by plate; name lives in the row below
    # Slider cards
    y = oy + pad + 82 + gap + 82 + gap
    for glyph, value in ((glyph_sun, 0.72), (glyph_speaker, 0.55)):
        rr(d, ox + pad, y, inner, 64, 18, fill=CARD)
        glyph(d, ox + pad + 24, y + 32, 10, SECOND)
        tx, tw_ = ox + pad + 44, inner - 44 - 48
        rr(d, tx, y + 29, tw_, 6, 3, fill=(76, 78, 82, 255))
        rr(d, tx, y + 29, tw_ * value, 6, 3, fill=ACCENT + (255,))
        thumb_x = tx + tw_ * value
        d.ellipse([(thumb_x - 9) * S, (y + 23) * S, (thumb_x + 9) * S, (y + 41) * S],
                  fill=(245, 244, 240, 255))
        text(d, ox + pad + inner - 14, y + 32, f"{int(value * 100)}%", 13, SECOND,
             mono=True, anchor="rm")
        y += 64 + gap
    # Sound output row
    rr(d, ox + pad, y, inner, 56, 18, fill=CARD)
    cx, cy = ox + pad + 26, y + 28
    d.ellipse([(cx - 15) * S, (cy - 15) * S, (cx + 15) * S, (cy + 15) * S], fill=(64, 84, 62, 255))
    glyph_headphones(d, cx, cy, 8.5, (255, 255, 255))
    text(d, ox + pad + 52, y + 28, "AirPods Pro", 14, TEXT, bold=True, anchor="lm")
    glyph_chevron(d, ox + pad + inner - 20, y + 28, 7, SECOND)
    c.save("control-center.png")


def notif_card(c, x, y, w, icon, plate, title, body, when, alpha=255):
    d = c.d
    rr(d, x, y, w, 76, 20, fill=(44, 46, 50, alpha), outline=(84, 86, 90, 255), width=S)
    rr(d, x + 14, y + 14, 48, 48, 12, fill=plate + (alpha,))
    icon(d, x + 38, y + 38, plate)
    text(d, x + 76, y + 16, title, 14, TEXT, bold=True)
    text(d, x + 76, y + 40, body, 13, SECOND)
    text(d, x + w - 16, y + 17, when, 11, SECOND, anchor="ra")


def icon_messages(d, cx, cy, plate):
    rr(d, cx - 13, cy - 10, 26, 19, 9, fill=(255, 255, 255, 255))
    d.polygon([((cx - 6) * S, (cy + 8) * S), ((cx - 10) * S, (cy + 15) * S),
               ((cx + 2) * S, (cy + 9) * S)], fill=(255, 255, 255, 255))


def icon_mail(d, cx, cy, plate):
    rr(d, cx - 14, cy - 10, 28, 20, 4, fill=(255, 255, 255, 255))
    d.line([((cx - 13) * S, (cy - 8) * S), (cx * S, (cy + 3) * S), ((cx + 13) * S, (cy - 8) * S)],
           fill=plate + (255,), width=max(2, int(2.2 * S)), joint="curve")


def icon_calendar(d, cx, cy, plate):
    rr(d, cx - 13, cy - 13, 26, 26, 6, fill=(255, 255, 255, 255))
    rr(d, cx - 13, cy - 13, 26, 8, 4, fill=(206, 84, 74, 255))
    text(d, cx, cy + 9, "24", 13, (40, 40, 44), bold=True, anchor="mm")


def notifications():
    W = 380
    # Messages collapsed stack (76 + 2*6 peek) + gap + Mail + gap + Calendar
    H = 88 + 10 + 76 + 10 + 76
    c = Canvas(W, H + 0, margin=64)
    # No panel behind banners: they float. Draw shadow per stack instead.
    ox, oy = c.m, c.m
    d = c.d
    # Peek layers behind the Messages card, centered insets.
    for depth in (2, 1):
        inset = 8 * depth
        rr(d, ox + inset, oy + 6 * depth, W - 2 * inset, 76, 20,
           fill=(40, 42, 46, 235), outline=(76, 78, 82, 255), width=S)
    notif_card(c, ox, oy, W, icon_messages, (62, 168, 92),
               "M!ke", "that clip is actually clean", "now")
    y = oy + 88 + 10
    notif_card(c, ox, y, W, icon_mail, (52, 104, 178),
               "UNM", "Your grades have been posted", "12m")
    y += 76 + 10
    notif_card(c, ox, y, W, icon_calendar, (240, 238, 232),
               "Calendar", "Design review in 30 minutes", "1h")
    c.save("notifications.png")


def calendar():
    W = 360
    H = 16 + 40 + 22 + 6 * 40 + 12 + 3 * 44 + 16
    c = Canvas(W, H)
    ox, oy = c.panel(W, H)
    d = c.d
    pad = 16
    text(d, ox + pad, oy + pad + 20, "December 2026", 17, TEXT, bold=True, anchor="lm")
    glyph_chevron(d, ox + W - pad - 34, oy + pad + 20, 7, SECOND, direction=-1)
    glyph_chevron(d, ox + W - pad - 8, oy + pad + 20, 7, SECOND, direction=1)
    inner = W - 2 * pad
    cell_w = inner / 7
    wy = oy + pad + 40
    for i, wd in enumerate("SMTWTFS"):
        text(d, ox + pad + cell_w * (i + 0.5), wy + 11, wd, 11, SECOND, bold=True, anchor="mm")
    # Dec 2026: 1st is Tuesday. Grid starts Sun Nov 29.
    days = list(range(29, 31)) + list(range(1, 32)) + list(range(1, 10))
    in_month = [False, False] + [True] * 31 + [False] * 9
    event_days = {3, 9, 15, 18, 24, 27}
    gy = wy + 22
    for i, (day, in_m) in enumerate(zip(days, in_month)):
        cx = ox + pad + cell_w * (i % 7 + 0.5)
        cy = gy + 40 * (i // 7) + 18
        is_today = in_m and day == 24
        if is_today:
            d.ellipse([(cx - 16) * S, (cy - 16) * S, (cx + 16) * S, (cy + 16) * S],
                      fill=ACCENT + (255,))
        color = (28, 32, 28) if is_today else (TEXT if in_m else (120, 118, 112))
        text(d, cx, cy, str(day), 14, color, bold=is_today, mono=True, anchor="mm")
        if in_m and day in event_days and not is_today:
            dot = (28, 32, 28) if is_today else ACCENT
            d.ellipse([(cx - 2.5) * S, (cy + 13) * S, (cx + 2.5) * S, (cy + 18) * S],
                      fill=dot + (255,))
    y = gy + 6 * 40 + 12
    events = [("2:00 PM", "Design review", (157, 184, 154)),
              ("5:30 PM", "Gym", (120, 160, 210)),
              ("7:00 PM", "Call Mom", (210, 160, 110))]
    for when, title, color in events:
        rr(d, ox + pad, y + 8, 4, 28, 2, fill=color + (255,))
        text(d, ox + pad + 16, y + 22, title, 14, TEXT, anchor="lm")
        text(d, ox + W - pad, y + 22, when, 12, SECOND, mono=True, anchor="rm")
        y += 44
    c.save("calendar.png")


def sound():
    W = 380
    H = 16 + 28 + 3 * 52 + 12 + 28 + 2 * 52 + 16
    c = Canvas(W, H)
    ox, oy = c.panel(W, H)
    d = c.d
    pad = 16
    inner = W - 2 * pad

    def section(y, label, rows):
        text(d, ox + pad + 4, y + 14, label.upper(), 11, SECOND, bold=True, anchor="lm")
        y += 28
        for glyph, name, selected, detail in rows:
            if selected:
                rr(d, ox + pad, y + 3, inner, 46, 14, fill=CARD_ON)
            cx, cy = ox + pad + 28, y + 26
            disc = (64, 84, 62) if selected else (62, 64, 68)
            d.ellipse([(cx - 16) * S, (cy - 16) * S, (cx + 16) * S, (cy + 16) * S],
                      fill=disc + (255,))
            glyph(d, cx, cy, 9, (255, 255, 255))
            text(d, ox + pad + 56, cy, name, 14, TEXT, bold=selected, anchor="lm")
            if detail == "check":
                glyph_check(d, ox + pad + inner - 22, cy, 8, ACCENT)
            elif detail.startswith("level:"):
                level = float(detail.split(":")[1])
                bx, bw = ox + pad + inner - 96, 72
                rr(d, bx, cy - 3, bw, 6, 3, fill=(76, 78, 82, 255))
                rr(d, bx, cy - 3, bw * level, 6, 3, fill=ACCENT + (255,))
            elif detail:
                text(d, ox + pad + inner - 16, cy, detail, 12, SECOND, mono=True, anchor="rm")
            y += 52
        return y

    y = section(oy + pad, "Output", [
        (glyph_headphones, "AirPods Pro", True, "check"),
        (glyph_speaker, "Built-in Audio", False, "60%"),
        (glyph_speaker, "LG A2", False, "45%"),
    ])
    section(y + 12, "Input", [
        (glyph_mic, "AirPods Pro Mic", True, "level:0.42"),
        (glyph_mic, "Built-in Microphone", False, ""),
    ])
    c.save("sound.png")


if __name__ == "__main__":
    control_center()
    notifications()
    calendar()
    sound()
