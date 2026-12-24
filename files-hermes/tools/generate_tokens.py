#!/usr/bin/env python3
"""Generate every token artifact from tokens/matcha-tokens.json (one source).

Outputs (all checked in, regenerate after editing the JSON):
  theme/matcha-tokens.css  GTK @define-color matcha_* + font stacks
  theme/matcha-dark.toml   Hermes 9-key theme (data/themes/matcha-dark.toml)
  theme/tokens.rs          Rust constants for the integrator
  render/tokens.css        CSS variables for the HTML render proof
Run: python3 tools/generate_tokens.py [--check]   (--check: exit 1 if stale)
"""
import json, pathlib, sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
TOK = json.loads((ROOT / "tokens/matcha-tokens.json").read_text())
C, G, F, R = TOK["color"], TOK["glass"], TOK["font"], TOK["radius"]
HDR = "/* GENERATED from tokens/matcha-tokens.json by tools/generate_tokens.py. Do not edit. */\n"


def gtk_css() -> str:
    lines = [HDR]
    for k, v in C.items():
        lines.append(f"@define-color matcha_{k} {v};\n")
    for k, v in TOK["folder_variants"].items():
        if k != "comment":
            lines.append(f"@define-color matcha_folder_{k} {v};\n")
    for k, v in TOK["tag_palette"].items():
        if k != "comment":
            lines.append(f"@define-color matcha_tag_{k} {v};\n")
    lines.append(f"/* glass: sidebar alpha {G['sidebar_alpha']}, header {G['header_alpha']}, "
                 f"frosted {G['frosted_alpha']}, Umbriel blur {G['blur_px']}px sat {G['saturation']} */\n")
    lines.append(f"/* fonts: ui {F['ui']} | mono {F['mono']} */\n")
    return "".join(lines)


def hermes_toml() -> str:
    m = TOK["hermes_theme_map"]
    out = [f'# GENERATED from tokens/matcha-tokens.json. Hermes theme: {TOK["name"]}\n',
           f'name = "{TOK["name"]}"\n']
    for key in ("background", "surface", "text", "accent", "danger",
                "muted", "highlight", "border", "dim_text"):
        out.append(f'{key} = "{C[m[key]]}"\n')
    return "".join(out)


def rust() -> str:
    out = ["// GENERATED from tokens/matcha-tokens.json by tools/generate_tokens.py. Do not edit.\n",
           "pub mod matcha_tokens {\n"]
    for k, v in C.items():
        out.append(f'    pub const {k.upper()}: &str = "{v}";\n')
    out.append(f"    pub const SIDEBAR_ALPHA: f64 = {G['sidebar_alpha']};\n")
    out.append(f"    pub const HEADER_ALPHA: f64 = {G['header_alpha']};\n")
    out.append(f"    pub const FROSTED_ALPHA: f64 = {G['frosted_alpha']};\n")
    out.append(f"    pub const BLUR_PX: u32 = {G['blur_px']};\n")
    out.append(f"    pub const RADIUS_CONTROL: i32 = {R['control']};\n")
    out.append(f"    pub const RADIUS_WINDOW: i32 = {R['window']};\n")
    out.append("}\n")
    return "".join(out)


def render_css() -> str:
    out = [HDR, ":root {\n"]
    for k, v in C.items():
        out.append(f"  --matcha-{k.replace('_', '-')}: {v};\n")
    out.append(f"  --matcha-sidebar-alpha: {G['sidebar_alpha']};\n")
    out.append(f"  --matcha-header-alpha: {G['header_alpha']};\n")
    out.append(f"  --matcha-blur: {G['blur_px']}px;\n")
    out.append(f"  --matcha-font-ui: {F['ui']};\n  --matcha-font-mono: {F['mono']};\n}}\n")
    return "".join(out)


OUTPUTS = {
    "theme/matcha-tokens.css": gtk_css,
    "theme/matcha-dark.toml": hermes_toml,
    "theme/tokens.rs": rust,
    "render/tokens.css": render_css,
}

if __name__ == "__main__":
    check = "--check" in sys.argv
    stale = []
    for rel, fn in OUTPUTS.items():
        p = ROOT / rel
        want = fn()
        if check:
            if not p.exists() or p.read_text() != want:
                stale.append(rel)
        else:
            p.parent.mkdir(parents=True, exist_ok=True)
            p.write_text(want)
            print(f"wrote {rel}")
    if stale:
        print("STALE:", ", ".join(stale)); sys.exit(1)
    if check:
        print("tokens up to date")
