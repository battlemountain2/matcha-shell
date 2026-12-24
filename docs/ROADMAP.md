# Matcha Shell Roadmap and Wiring Plan

Updated 2026-12-24. VM only, matcha off.

Integration landed on main after this doc was written: perf, wgpu
presentation, desktop surfaces, and roadmap merged in order; daemon
gained exclusive panels, named visibility, revision + subscribe
(polling killed), spec verbs with validation; shell-ui wires every
panel as a `matcha-*` layer surface (exclusive keyboard, outside-click
/Esc, created on show, destroyed on hide), calculator/translate rows,
Mod+K actions menu, and foreign-toplevel window truth
(wlr stateful > ext list > /proc fallback, source logged). Hermes
branches stay parked for icon redo (P3). Remaining honest gaps:
lock authentication, Umbriel blur ack, badges source, slider setters,
clipboard paste, fractional scale. Live Umbriel/Noctalia/dotfiles untouched.
Nothing installed, published, or pushed. Brayan eye decides design; this doc
decides order, wiring, and proof gates.

## Honest state today

Designed and rendered: basically the whole desktop (195-item checklist,
final renders, FigCraft). Real code: shell chrome slice only.
That gap is the problem Brayan called out 2026-12-24. Roadmap closes it
surface by surface, each wired, tested, rendered full-size, then matcha-proven.

Main `bcce1ad`: renderer wgpu 30, daemon IPC, launcher core, settings
registry, Hermes model, shell-ui layer-shell bar/dock/launcher/clipboard.
Matcha proven: RTX 4070 SUPER Vulkan, Geist/Maple, Breeze 6.33, tests pass,
test config validates, nested launched by Brayan and found laggy, dock
cramped, menu-bar/status helpers cluttering dock.

## Working now (2026-12-24 night swarm)

| Slice | Branch / worktree | Owns | Gate |
|---|---|---|---|
| Perf + dock spacing + status filtering | feature/perf-dock-spacing (main checkout, dirty) | shell-ui, renderer cpu/scene/text, theme tokens | idle near-zero, neighbor-push spacing, pinned+window apps only |
| Desktop surfaces | feature/desktop-surfaces | control center, notifications, Settings UI, wallpaper, lock, app grid, calc/translate rows, Mod+K menu, calendar/audio | each surface wired to daemon/settings, full-size render |
| wgpu presentation | feature/wgpu-presentation | SCTK wgpu swapchain replacing wl_shm CPU | frame callback, dirty redraw, atlas cache |
| Hermes Files UI | feature/hermes-files-ui | files-hermes GTK LINK pin/tag, columns optional, glass, Quick Look | pin+move both, spacebar Quick Look |
| Roadmap/wiring | feature/roadmap | docs/ROADMAP.md | this doc |

Merge order: perf first (unblocks feel), wgpu second (presentation),
desktop surfaces third, Hermes fourth. One writer per file area; conflicts
resolved by coordinator, never by overwriting another slice.

## Wiring diagram

```
Umbriel (compositor: windows, tiling, focus, workspaces, blur, VRR, Mod+G)
  binds (test config copy only):
    Mod+Space -> matcha-shell msg launcher toggle
    Mod+V     -> matcha-shell msg clipboard toggle
    Mod+K     -> matcha-shell msg commands   (test config; live = Noctalia kill)
    Mod+X     -> matcha-shell msg control-center toggle
    Mod+N     -> matcha-shell msg notifications toggle
    Mod+Z     -> matcha-settings
    Mod+E luciole, Mod+G workspace 9, Mod+P color-pick: UNCHANGED
  layer_rule blur: ^matcha-(bar|dock|launcher|clipboard|control-center|notifications|settings|wallpaper|lock|app-grid|overview)$
        |
        v
matcha-daemon (Unix socket 0600, framed v1 protocol)
  owns: panel visibility, command registry, clipboard store (pinned survive
        clear), calculator, settings revision, plugin registry (local only)
  clients: matcha-shell msg (binds), shell-ui, settings, launcher, files
  subscribe/push events + revision DONE (shell-ui polls fds, not status)
        |
        +--> shell-ui (SCTK layer-shell, namespaces matcha-*)
        |      bar exclusive 32 clear default, dock exclusive 0 smart
        |      auto-hide, launcher/clipboard/control/notifications Overlay
        |      exclusive keyboard, created on show, destroyed on hide
        |      renderer: wgpu 30 scene, cosmic-text/glyphon, resvg icons,
        |      glass 0.88, magnification 1.4, Geist/Maple, Breeze real icons
        +--> launcher core (desktop parsing, fuzzy+frecency, favorites 6,
        |      calculator/translate/files/clipboard/commands providers)
        +--> settings (TOML config, 28-control registry, search lands on
        |      exact control, A light / B dark tiles, sidebar 0.62/0.55)
        +--> files-hermes (GTK4, sidebar 0.62 header 0.88 list opaque,
               solid until Umbriel blur ack, pin Favorites + move-into,
               columns optional Details default, Quick Look spacebar)
        +--> trash v10 B no drape (dock, tier + exact tooltip, drag target)
```

Rules: daemon is source of truth for panel state; UI never invents state.
Umbriel owns windows/blur; shell never fakes blur or window lists.
Existing apps keep real/Breeze icons; custom only Matcha-owned surfaces.

## Phases

### P0 Feel (now)
Perf/dock/menu filtering, wgpu presentation, daemon subscribe.
Exit: idle CPU near zero, hover magnification smooth neighbor-push,
dock = pinned + real window apps, no tray helpers, menu bar Geist 13
rhythm. Proof: nested on matcha, Brayan screenshot verdict.

### P1 Whole desktop visible
Control center 420, notifications stacks, Settings UI window, wallpaper
picker palettes/templates, lock screen, app grid, calculator/translate
rows, Mod+K action menu, calendar, sound/audio switcher, overview entry.
Exit: every checklist P0 shell surface opens from bind/dock/menu, wired
to daemon/settings, honest stub labeled in report never in UI.

### P2 Compositor truth
Umbriel window list IPC: running/minimized/badge/focus/app menus real,
two-dot and minimized after separator from windows not /proc.
Blur regions ack for Hermes toplevel, fractional scale viewport,
per-output dock/bar (AOC landscape, LG portrait), Alt-Tab.
Exit: no /proc guessing anywhere in dock.

### P3 Files and Quick Look daily
Hermes patch applied, GTK LINK pin/tag, file ops queue/undo/conflicts,
search/indexing with Personal exclusions, thumbnails, share LocalSend,
trash restore/empty policy, defaults smart no chooser.
Exit: Brayan can live in Files for a school day.

### P4 ArtCraft bundle
PdfCraft, WordCraft, DeckCraft, FilmCraft, GridCraft reskin transparent
glass copy-first, FigCraft source rebuilt. SoundCraft out, mail out.
Format corpus tests, XLSX highest risk.
Exit: defaults point at Craft apps, school doc round-trip clean.

### P5 Daily driver toggle
Packaging (user units, autostart), chezmoi dotfiles switch with rollback,
Noctalia watcher retirement plan, gaming Mod+G proof CS2/Deadlock VRR
tearing direct scanout shell cost, light mode proof after dark stable.
Exit: Brayan chooses Matcha at login for a week, rollback one command.

### P6 Product later
Private GitHub repo battlemountain2/matcha-shell (waits Brayan sign-in,
create empty private, push branches, verify), plugin store only if
popular, ISO called Matcha separate repo. No ISO before P5.

## Matcha tomorrow test sequence

1. Sync merged main chunked 256KB, verify each chunk + whole sha256.
2. Build/test on matcha, renderer adapter must be RTX 4070 SUPER Vulkan.
3. Test config copy validate, live hash before/after unchanged.
4. Nested: `umbriel -c ~/matcha-shell-test-config/config.toml`
   Check blur, auto-hide, magnification spacing, launcher calc, clipboard
   paste, control/notifications, dock filtering, trash tiers.
5. Second TTY only after nested passes. Mod+G gaming last.
Rollback: close nested window; live session never modified. Test dirs
removed only with Brayan approval. Watcher: live noctalia-bar-recover
still running, decide handling before TTY, never kill without Brayan call.

## Blockers

- Umbriel window/blur IPC richness unknown; P2 may need upstream patch.
- Clipboard paste not wired; lock auth not wired (no unlock verb).
- Fractional scale integer-only; matcha daily 1.0 so not blocking Brayan.
- GitHub creation blocked on Brayan sign-in/passkey; local Git only.
- FigCraft binary stale; design source rebuild owed.
- Translate stub ~60 entries; calculator currency cache offline owed.

## Brayan decisions queued

1. Dock magnification neighbor-push (recommended) vs fixed centers.
2. Cross-volume drag onto sidebar: Copy (Explorer rule, recommended) vs Move.
3. Files keymap Mod+K + Ctrl+K alias, search Ctrl+Shift+F.
4. Sidebar opacity 0.62 kept vs 0.78-0.85 on bright wallpaper (matcha decides).
5. Launcher Mod+K hint retire after 5 opens vs 1.
6. Inactive icon dimming strength; favorites exact behavior.
7. Plugin permission manifest/ask/revoke beyond local-only.

## Critique

- Too many renders, not enough wired surfaces. P1 fixes that, renders
  become proof of code not substitutes.
- wl_shm CPU presentation was a lifecycle proof, shipping it as feel
  was wrong; wgpu swapchain is P0 not polish.
- /proc running detection put menu-bar helpers in dock; compositor
  truth is the only honest source.
- Polling daemon at 250ms contradicts near-zero idle; subscribe or bust.
- Checklist 195 items, P0 88: daily driver is P0+P2+P3, not everything.
