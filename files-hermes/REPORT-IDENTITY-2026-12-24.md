# Hermes Files identity + folder icon picker, 2026-12-24

VM only, matcha off. Branch `feature/hermes-identity` from
`feature/hermes-files-ui` 7acf811.

Brayan: keep icons for Home/Pictures/Downloads/sidebar, system to pick
icons for folders, look way better like Hermes identity. Previous
render used green placeholder squares; that was the miss.

## Delivered
- Core `files-hermes/core/src/lib.rs`: folder icon system.
  - Standard places keep real Breeze identity: Home `user-home`,
    Desktop `user-desktop`, Documents/Downloads/Pictures/Music/Videos
    `folder-*`, Trash `user-trash`.
  - Default custom folder = `folder-green` (Matcha folder).
  - Picker catalog 32 real breeze-dark places names (verified on
    disk), categories Places/Colors/Work/Media, search by label/name.
  - Per-folder override > standard place > default. Persist
    `path = icon` lines, parse drops unknown/stale icons so a row
    never blanks, reset removes override.
  - Sizes: sidebar 22px icon in 28px optical box, picker tile 56px
    icon 40px, contact shadow only, artwork untouched.
- CSS `theme/matcha-files.css`: sidebar place icon sizing/shadow,
  `.folder-icon-picker` solid popover, tiles, picked ring. Solid, not
  alpha, glass contract test still passes.
- Render `render3/hermes-identity-2400x1500.png`: real breeze-dark
  SVGs embedded (no redraws), Hermes identity kept (tabs, places
  sidebar, Tags, Locations, status bar, Details/Gallery/Columns),
  picker popover open on GIS with `folder-chart` picked, search,
  reset/use actions. Build `render3/build.py`.

## Tests
- Rust core 8/8 (2 new icon tests). Python model/theme 46/46.
- Hermes compile still unverified on VM (gdk-pixbuf dev missing,
  no installs); picker GTK wiring is integrator work on matcha:
  right-click folder > Folder icon, GtkIconTheme lookup by catalog
  name, apply via FolderIcons::set + persist.

## Critique
- Breeze place folders are blue-heavy against Matcha green; picker
  colors fix custom folders, standard places stay Breeze-blue unless
  Brayan wants Matcha-tinted folder variants as owned artwork.
- Desktop `user-desktop` icon reads abstract at sidebar size.
- Picker needs category tabs if catalog grows past ~40; search
  covers it for now.
