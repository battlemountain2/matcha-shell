# Big polish audit — Matcha Shell vs macOS / Noctalia / Vicinae / Raycast

2026-12-24 night, branch `feature/design-overhaul`. Brayan locks kept:
glass 0.68, clipboard no-background grammar, Diamond Facet launcher,
real apps/Breeze icons, Google search default, footer menu-button-left
(no Matcha name), Airplane Mode in Edit Controls only.
Proofs: `~/workspace/matcha-big-polish/assets/` (raw transparent +
composited over a gradient stand-in; Umbriel blur is never faked).

## Done this pass (code, not docs)

| Surface | Gap found | Fix |
|---|---|---|
| Launcher footer | Squarish 8px-radius white-wash pills, opaque-looking | Translucent macOS capsules (radius h/2): dark tint 0.22/0.30 + wash + specular top hairline + rim; key chip recessed capsule; menu button + status pill share `draw_footer_capsule` on root, pages, calendar, file search, clipboard |
| Menu bar | No Apple-menu equivalent; hover pills squarish | Diamond Facet mark at far left opens session/power panel; hover/open pills capsule radius 12 |
| Web search | Every engine same grey magnifier; root fallback "Search Web"; settings fallback defaulted DuckDuckGo | Owned provider tiles (Google segmented ring, DDG, YouTube, GitHub, Wikipedia — abstract originals, no copied logos); Google first/default everywhere: Internet Search, root fallback "Search Google", seeded quicklink q0, settings fallback; quicklink rows get provider tile by host |
| Emoji | Preview glyph 18px; fallback chain thin; no proof of color | Cell 36px, preview 30px; chain Noto Color → Apple → Twemoji → Segoe → JoyPixels → Noto Emoji (mono last, not tofu); font report names emoji family; 2x color-pixel test |
| OSD | Missing entirely (volume/brightness keys had no feedback) | `surfaces-core::osd` model + daemon `osd show/hide/status` + auto-show on media-key control verbs (suppressed while CC open) + shell-ui click-through capsule surface `matcha-osd`, 16 segments, 1.5s expiry, seq coalescing |
| Session/power | Missing (no lock/sleep/logout/restart/shutdown surface) | `surfaces-core::session` model + `Panel::Session` + daemon `session` panel + Diamond mark entry; destructive actions arm-then-confirm in place; execution gated `MATCHA_CONTROLS=live`, dry-run status line otherwise |
| Perf: root search | `rows_cache` invalidated in 7 places but never read; full search + page_data rebuild several times per keystroke/frame | Cache wired (query-keyed, invalidated on usage/store/calendar/clipboard/windows/page) |
| Perf: text caches | CPU sprite + GPU shaped-text caches clear-all at 512 → reshape storm | Cap 1024, evict-half keeps working set warm |
| Docs honesty | README/comments still said glass 0.76/0.62 | Corrected to 0.68 where touched |

## Already at bar (verified, untouched)

- Glass 0.68 + rim + hairlines, Mod+K layered glass, solid toggle.
- Clipboard/widgets/detail panes: no-background rim-only grammar.
- Control Center: capsule tiles, glyph circles, capsule sliders with
  percent, Edit Controls (Airplane only there), honest unknown states.
- Menu bar status cluster: owned SF-style glyphs, optical sizes,
  tray dedupe, overflow, tooltips, DBusMenu.
- Dock: pinned + real window apps, neighbor-push magnification 1.4.
- Launcher pages family: one geometry, filter chips, detail pane,
  frecency, calculator/translate/calendar/widgets, real app icons.
- Notifications panel + daemon store, DND/Focus one switch.
- Async slider writers (debounce/coalesce), daemon subscribe (no
  polling), frame-callback pacing, icon prewarm + raster cache.

## Honest gaps (not done, ranked)

1. **Notification banners + freedesktop server**: panel/store exist,
   but no `org.freedesktop.Notifications` D-Bus service and no
   top-right banner stack. Biggest daily-driver gap vs macOS/Noctalia.
2. **Lock authentication**: lock surface renders, no PAM/unlock path
   (daemon deliberately has no unlock verb). Session Lock inherits this.
3. **Alt-Tab window switcher**: overview exists; no hold-Mod switcher.
4. **Screenshot/record UI**: CC catalog icons only, no capture flow.
5. **Clipboard paste + image entries**: text history + copy works;
   paste-into-app and image/file entries missing.
6. **Fractional scaling**: integer scale only (matcha daily 1.0).
7. **Blur regions**: panel rects published in scene, not yet submitted
   through a compositor blur protocol; Umbriel namespace rule must be
   verified live (now including `matcha-session`/`matcha-osd`).
8. **Light mode**: dark-first lock; light after dark stable.
9. **Files/Hermes + ArtCraft**: parked branches, P3/P4 roadmap.
10. **Geist/Maple on VM**: absent, proofs use Noto fallback; final
    baseline check on matcha with real fonts. Emoji proof uses
    Noto Color Emoji (present on VM).
11. **Session execution**: dry-run until `MATCHA_CONTROLS=live`;
    Log Out needs `XDG_SESSION_ID` from the Umbriel session.
12. **OSD for CC slider drags**: intentionally suppressed while CC
    open; media keys outside CC are the wired path.

## Verification

- Full test suite across 10 crates (see commit message / report).
- `--polish-proofs` renders inspected full-size: launcher, internet
  search, emoji, session (armed confirm), OSD volume/brightness,
  control center, menu bar closeup.
- Live matcha untouched; nothing pushed or synced.
