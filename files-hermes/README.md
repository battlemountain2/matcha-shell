# Hermes as Matcha Files: reskin layer

VM only. Matcha/mocha untouched, nothing published, Hermes not cloned or
built here — this is the reskin layer (theme, semantics model, patch
plan) that drops onto Hermes when Brayan says go. Decisions baked in:
Details default, Gallery second, Columns kept optional; pin = Favorites
shortcut (file stays) AND drag onto a sidebar folder = move into it;
glass sidebar 0.62 / header 0.88 / list opaque, solid fallback whenever
blur is unconfirmed; Matcha tokens, Geist + Maple Mono, traffic lights,
tags (3 chips + "+N", AND filter), Quick Look one Open + two quiet
secondaries, LocalSend share, music player parked, Mod+K page actions.

## What's here

| Path | What |
|---|---|
| `tokens/matcha-tokens.json` | ONE token source. Edit here only. |
| `tools/generate_tokens.py` | Emits the four artifacts below; `--check` fails if stale. |
| `theme/matcha-tokens.css` | Generated `@define-color matcha_*` for GTK. |
| `theme/matcha-dark.toml` | Generated Hermes 9-key theme (`data/themes/`). |
| `theme/tokens.rs` | Generated Rust constants. |
| `theme/matcha-files.css` | Hand-written GTK4 overlay: glass/solid classes, traffic lights, drop-verb highlights, segmented view control, tag chips, Quick Look, undo toast. No hardcoded hex. |
| `model/matcha_files_model.py` | Reference semantics: glass resolution, blur regions, view state + persistence/migration, tags, pin/move/copy/tag/trash/reorder drop resolution, apply + undo, Quick Look actions, keymap. |
| `tests/` | 46 tests (34 model + 12 theme), all passing. |
| `PIN_MOVE.md` | Pin-vs-move state table + rules + open questions. |
| `PATCH_PLAN.md` | Integration diff description against Hermes structure (`style.css`, `@theme_*`, window.rs anchors). |
| `render/` | 2400×1500 render proof (`matcha-files-2400x1500.png`, built by AGY, screenshot verified). HTML backdrop-blur approximates Umbriel; fonts fall back on this VM. |
| `fleet-logs/` | AGY critique + render logs, Codex attempt log. |

Run tests: `python3 -m unittest discover -s tests`
Regenerate tokens: `python3 tools/generate_tokens.py`

## Fleet use

- **AGY** (VM): independent critique of the pin/move + glass design
  (`fleet-logs/agy-critique.log`) and the render HTML. Its two best
  catches are in the code: pin/tag drops must negotiate LINK never MOVE
  (GTK MOVE tells the source to delete the original), and 25% edge zones
  on Favorites rows so aiming to pin can't overshoot into a move.
- **Codex** (VM): attempted for the render; failed before writing
  anything — `codex-code-mode-host` executable missing on this VM
  (`fleet-logs/codex-render.log`). AGY covered it. Flagging because
  Codex-as-subagent is currently broken here, not a prompt problem.

## Critique / limits

- **Main risk: Umbriel toplevel blur is unproven.** GTK alpha is easy;
  blur is compositor work via `ext-background-effect-v1`, and whether
  Umbriel grants it to regular GTK toplevels (vs layer-shell only) needs
  matcha proof. Design is fail-safe: solid until blur is acked, so worst
  case Files ships solid with dormant glass CSS. Alpha-without-blur is
  never a state.
- Sidebar 0.62 is Brayan's pick; AGY argued 0.78–0.85 even with blur.
  Bright-wallpaper contrast test on matcha decides; raising the token
  is a one-line change. (Token blur is 52px per the glass renders;
  TOKENS.md's older 24–32px recipe disagrees — reconcile on matcha.)
- The model is Python reference logic, not Rust in Hermes. It pins the
  contract; the integrator ports rules + tests into Rust first.
- GTK CSS here is untested against a live Hermes build (not built, per
  task). Selector names come from the inspected `style.css`; new classes
  (`.matcha-view-seg`, `.tag-chip`, `.drop-move`, `.quicklook-*`,
  `.undo-toast`, `.status-bar`) need widgets to carry them.
- Mod+K: Super may be eaten by Umbriel, so Ctrl+K is bound to the same
  page actions as in-app alias; search moves to Ctrl+Shift+F. Brayan
  picked Mod+K over Ctrl+K for the launcher language — if he wants
  Ctrl+K to stay search inside Files, that's a one-line keymap change,
  but then page actions have no guaranteed in-app key.
- Cross-volume sidebar drop defaults to Copy (Explorer rule) with an
  honest ghost label, against a strict reading of "dragging onto a
  pinned folder moves". Open question in PIN_MOVE.md.
- Columns kept optional means Columns must stay first-class (DnD, Quick
  Look, keyboard) or rot. That's real maintenance, priced in PATCH_PLAN.
- GPL: Hermes is GPL-3.0-or-later; as main Files it stays a separate
  executable in the monorepo so shell/daemon licensing is untouched.
