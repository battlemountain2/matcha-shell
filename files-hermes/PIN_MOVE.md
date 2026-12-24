# Pin vs move: drop semantics

Brayan's rule, both verbs kept: **pinning** makes a Finder-style Favorites
shortcut and the file stays put; **dragging onto a pinned/sidebar folder
row moves the file into it**. The drag ghost always names the armed verb
(`Pin to Favorites`, `Move into Pictures`, `Copy into Pictures`,
`Tag “gis”`), and every verb lands with an undo toast. Reference logic:
`model/matcha_files_model.py: resolve_drop` + `FilesState.apply/undo`,
mirrored row-for-row by `tests/test_model.py`.

## State table

| Drag source | Drop target | Zone / modifier | Verb | GTK action | Ghost label |
|---|---|---|---|---|---|
| file(s)/folder(s) | Favorites section / insertion gap | any | Pin | LINK | Pin to Favorites / Pin N… |
| file(s)/folder(s) | Favorites row (folder or file) | top/bottom 25% edge | Pin (insert there) | LINK | Pin to Favorites |
| file(s) | sidebar folder row (Pictures, pinned GIS…) | center | **Move into it** | MOVE | Move into Pictures |
| file(s) | sidebar/content folder | Ctrl held | Copy | COPY | Copy into Pictures |
| file(s) | folder on another volume | none | Copy (Explorer rule; move = copy+delete there) | COPY | Copy into X |
| file(s) | sidebar tag row | any | Add tag | LINK | Tag “gis” |
| file(s) | Trash row | any | Trash | MOVE | Move to Trash |
| file(s) | pinned file row | center | Invalid (refused, no highlight) | none | — |
| pinned row itself | Favorites gap / row edge | any | Reorder | LINK (private type) | Reorder Favorites |
| pinned row itself | folder row center / anywhere else | any | Invalid — pinned rows never nest/move | none | — |
| already-pinned / standard place (Pictures…) | Favorites section | any | No-op, pulse existing row | none | Already in Favorites |
| folder | itself or a descendant | any | Invalid | none | — |
| file(s) | folder they already live in | any | No-op | none | Already in X |
| file(s) | broken pin / unmounted folder | any | Invalid | none | — |

## Rules that keep the two verbs from blurring

1. **Geometry is the verb.** Center of a folder row = move into it;
   edge/gap = pin. Full-row accent fill for move, thin insertion line
   for pin (`theme/matcha-files.css` `.drop-move` vs
   `.sidebar-pin-insertion-zone:drop(active)`). The 25% edge zones are
   the anti-overshoot fix from the AGY critique: aiming to pin and
   landing slightly high still pins, it does not silently move gigabytes.
2. **Pin/tag/reorder negotiate LINK, never MOVE.** In GTK4, a negotiated
   MOVE tells the source `drag-end(delete=true)`; a pin drop that ever
   negotiates MOVE can delete the original. Hermes today returns MOVE
   for local pin drops (`preferred_pin_drop_action`, window.rs) — that
   is the single most important line to change. Use `GtkDropTargetAsync`
   + `gdk_drop_status()` so the verb can switch as the pointer crosses
   center vs edge; plain `GtkDropTarget` cannot multiplex four verbs.
3. **Pinned-row drags only reorder.** Dragging pinned GIS onto Documents
   must not move GIS inside Documents. Unpin is right-click (and removing
   a pin never deletes the file).
4. **Pins and tags follow the file.** Moving a pinned/tagged file rewrites
   the pin path and tag keys; undoing the move rewrites them back.
5. **No silent overwrite.** Name conflict at the destination stops the
   whole drop and asks (Keep both / Skip / Cancel in the model; Replace
   only via Hermes' atomic ops with explicit confirm).
6. **Undo for everything.** Pin, unpin (re-pins at the old index),
   reorder, move, copy (removes the copy), tag, trash. Toast with Undo
   button; Ctrl+Z same path.
7. **Files can be pinned, not just folders.** Hermes currently filters
   pin drops to directories (`dropped_folder_bookmarks`); the reskin
   removes that filter. Standard places (Home/Pictures/…) are already in
   Favorites, so pinning them is a dedupe no-op — open question below.

## Open questions for Brayan

- Cross-volume drag onto a sidebar folder: model defaults to Copy with
  an honest label (Explorer behavior). Override to always-Move?
- Standard places can't be re-pinned/reordered into a custom Favorites
  order (Hermes hides duplicates). Finder lets Pictures sit anywhere in
  Favorites. Worth lifting the Hermes filter?
- Dragging a pinned row out of the sidebar to unpin (Finder gesture):
  model says invalid for now; right-click only.
