import json, pathlib, re, subprocess, sys, unittest

ROOT = pathlib.Path(__file__).resolve().parent.parent
TOK = json.loads((ROOT / "tokens/matcha-tokens.json").read_text())
CSS = (ROOT / "theme/matcha-files.css").read_text()
GEN = (ROOT / "theme/matcha-tokens.css").read_text()


class Tokens(unittest.TestCase):
    def test_generator_check_clean(self):
        r = subprocess.run([sys.executable, "tools/generate_tokens.py", "--check"],
                           cwd=ROOT, capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
    def test_every_color_defined(self):
        for k, v in TOK["color"].items():
            self.assertIn(f"@define-color matcha_{k} {v};", GEN)
    def test_hermes_toml_nine_keys(self):
        toml = (ROOT / "theme/matcha-dark.toml").read_text()
        keys = re.findall(r"^(\w+) =", toml, re.M)
        self.assertEqual(keys, ["name", "background", "surface", "text", "accent",
                                "danger", "muted", "highlight", "border", "dim_text"])
    def test_alphas_match_tokens(self):
        self.assertEqual(TOK["glass"]["sidebar_alpha"], 0.62)
        self.assertEqual(TOK["glass"]["header_alpha"], 0.88)
        self.assertIn("alpha(@matcha_sidebar_tint, 0.62)", CSS)
        self.assertIn("alpha(@matcha_header_tint, 0.88)", CSS)
    def test_no_hardcoded_hex_in_overlay(self):
        # Colors come from tokens; white/black alpha helpers only.
        self.assertEqual(re.findall(r"#[0-9a-fA-F]{3,8}\b", CSS), [])
    def test_every_matcha_color_used_is_defined(self):
        used = set(re.findall(r"@matcha_(\w+)", CSS))
        defined = set(re.findall(r"@define-color matcha_(\w+)", GEN))
        self.assertEqual(used - defined, set())


class GlassCss(unittest.TestCase):
    def test_content_opaque_both_states(self):
        block = re.search(r"\.mode-explorer[^{]*\{([^}]*)\}", CSS).group(1)
        self.assertIn("background: @matcha_bg;", block)
        self.assertNotIn("alpha(", block)
    def test_alpha_only_under_glass_class(self):
        # Every alpha(@matcha_*_tint ...) chrome rule is gated on .matcha-glass,
        # except quicklook/toast surfaces which are floating panels.
        for sel, body in re.findall(r"([^{}]+)\{([^{}]*)\}", CSS):
            if "alpha(@matcha_sidebar_tint" in body or "alpha(@matcha_header_tint" in body:
                self.assertIn("matcha-glass", sel, sel.strip())
    def test_solid_default_present(self):
        self.assertIn("window, window.matcha-solid", CSS)
        self.assertIn("window.matcha-glass {\n  background: transparent;", CSS)
    def test_traffic_lights_and_fonts(self):
        for cls in ("close", "minimize", "maximize"):
            self.assertIn(f"windowcontrols button.{cls}", CSS)
        self.assertIn('"Geist"', CSS); self.assertIn('"Maple Mono"', CSS)
    def test_drop_verb_styles_distinct(self):
        self.assertIn(".sidebar-row.drop-move:drop(active)", CSS)
        self.assertIn(".sidebar-pin-insertion-zone:drop(active)", CSS)
        self.assertIn(".sidebar-row.drop-tag:drop(active)", CSS)
        self.assertIn(".tag-chip", CSS); self.assertIn(".undo-toast", CSS)
    def test_balanced_braces(self):
        self.assertEqual(CSS.count("{"), CSS.count("}"))


if __name__ == "__main__":
    unittest.main()
