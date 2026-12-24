# Matcha Shell
Monorepo, Unix systems inside. VM-built, nothing installed on matcha/mocha yet.
No GitHub remote yet: private repo creation waits on Brayan sign-in (passkey/1Password fill failed in cloud browser).

## Systems
- `shell-renderer/` wgpu 30 thin shell renderer, cosmic-text/glyphon, real Breeze + Matcha-owned icons
- `daemon/` Unix socket IPC, `matcha-shell msg ...`, one command registry
- `launcher/` providers, ranking, favorites, calculator/translate routing, Mod+K state
- `files-hermes/` Hermes-as-Files reskin layer (GTK CSS, tokens, pin/move model, patch plan)
- `settings/` config schema/TOML, control registry, search landing

## Locked decisions
- Frosted glass fixed opacity 0.88 + Solid toggle, blur 52 owned by Umbriel, dock magnification cap 1.4
- Mod+K (not Ctrl+K), subtle, first launcher screen only, then per-page actions
- Hermes columns kept optional, Details default, Gallery second
- Files pin and move both: pin = Finder-style Favorites shortcut, drag onto pinned folder moves into it
- Existing apps keep real/Breeze icons, custom high-quality icons only for Matcha-owned surfaces
- Dark first, light after dark stable; Geist UI, Maple Mono numbers

## Branches
- main: integrated
- feature/swarm2-renderer, feature/swarm2-daemon, feature/swarm2-launcher,
  feature/swarm2-hermes-files, feature/swarm2-settings (merged)
- Older feature/* branches are empty pointers at the initial commit
