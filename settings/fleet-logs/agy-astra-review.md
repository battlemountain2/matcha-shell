Here is a prioritized critique of the Matcha Settings interactive proof plan.

### P0 — Must Fix Before Building the Proof

1. **Fixed 0.88 Frosted + Clear Menu Bar Contrast**
   - Unpredictable wallpaper luminance will break WCAG contrast (4.5:1 body text, 3:1 UI chrome) under both a clear menu bar and a fixed `0.88` frosted surface—especially over bright, high-frequency, or mixed-tone wallpapers.
   - **Fix:** Test the preview against at least three fixtures (near-white, dark, busy photo), not a flattering dark gradient. Define the fallback rule now (adaptive ink flip, subtle scrim, or frosted floor) so the proof validates worst-case legibility rather than hiding it.

2. **Keyboard Focus + Search Jump Mechanics**
   - Landing on an exact control with a wash + focus ring only works if focus *actually moves* to the target control (not left trapped in search) and clears any sticky header (`scroll-margin-top`).
   - **Fix:** Separate the transient highlight wash (background fade, disabled under `prefers-reduced-motion`) from a crisp, high-contrast `:focus-visible` ring on the control itself. Ensure `Enter` jumps and focuses the control; `Esc` dismisses search/palette and restores prior focus.

3. **`Mod+K` Ambiguity in an HTML Proof**
   - On Linux/Wayland, `Mod` typically means `Super` (compositor-owned and uninterceptable in browsers).
   - **Fix:** Bind `Ctrl+K` / `Cmd+K` in the proof (optionally `/`), display the real target chord without misleading users, and prevent conflicts when typing inside inputs.

4. **Collapsed Icon Rail Accessibility**
   - Collapsing grouped text labels to an icon rail breaks discoverability unless semantics survive.
   - **Fix:** Require `aria-expanded` on the collapse toggle, `aria-current="page"` on active items, `aria-label` on every rail button, and **both** hover and keyboard-focus tooltips. Group dividers must remain perceivable at a glance.

---

### P1 — UX, State, and Visual Systems

- **Wallpaper Tint Auto-Apply Blast Radius:** Auto-applying per-app templates is high-trust. Silent writes to external configs cause confusion when an app ignores live reload or fails. Keep shell preview clearly separated from per-app toggles, show per-app status pills (*Applied*, *Restart required*, *Skipped*), and provide a single-click *Revert* in the proof.
- **Plugin Local-Only Permission Checklist:** "Local-only" must read as a concrete boundary (e.g., *Clipboard*, *Launcher queries*, *Local folder*—explicitly no network), not a vague reassurance. State the consequence of unchecking each box, and avoid pre-checking broad permissions by default.
- **"More" Menus + Search Indexing:** Extra controls tucked in "More" menus must still be indexed by search. Jumping to a buried setting should auto-open the menu (or expand it inline) before applying the wash and focus ring. Implement `aria-haspopup="menu"`, arrow-key traversal, and `Esc` return-focus.
- **Airy vs. Dense Parity:** Using identical sample rows is the right call. Add one stress row (long path/command, CJK/Unicode, truncation) and verify Dense single-line rows preserve usable hit targets (≥32px height) and clear focus outlines without clipping.
- **Dark-First, Light-Later Tokens:** Avoid raw hex values in the Rust HTML generator. Define semantic CSS tokens (`--bg-panel`, `--ink-primary`, `--ink-muted`, `--border-subtle`, `--focus-ring`, `--wash-match`) now so light mode is a token swap later, not a refactor.
- **Typography & Icon Weight:** Specify fallback metrics for **Geist** and **Maple Mono**, and use `tabular-nums` for opacity values, shortcuts, and counts. Align custom Matcha Settings tile icons optically (same bounding box and stroke weight) with real/Breeze app icons so tiles don't feel mismatched.

---

### P2 — Copy Hygiene

- Avoid filler adjectives (*Smart*, *Seamless*, *Adaptive*, *Magic*). Match labels to literal behavior: *Background: Frosted (88%) / Solid*, *Menu bar: Clear*, *Density: Airy / Dense*. Clarify *template toggles* with one plain line (e.g., "Updates config files for selected apps when wallpaper changes").

---

### What the Proof Must Demonstrate vs. Fake

**Must demonstrate (real, wired behavior):**
1. Rust core as the single source of truth generating markup, defaults, collapsed-group structure, and search index.
2. Exact search jump across collapsed groups **and** "More" menus: expand → scroll clear → wash → move real `:focus-visible` ring.
3. Full keyboard flow: `Ctrl/Cmd+K`, `Tab`/`Shift+Tab`, rail toggle + focus tooltips, menu arrows + `Esc`, `prefers-reduced-motion`.
4. Frosted `0.88` vs. Solid and clear menu bar previews over dark, bright, and noisy wallpaper fixtures.
5. Airy (two-line) vs. Dense (single-line) parity across identical + stress sample rows.

**Acceptable to fake (clearly labeled stubs):**
1. Compositor blur shader (approximate with CSS `backdrop-filter`; note fixed `0.88` spec).
2. Filesystem writes, IPC, and live app reloads for wallpaper tint templates (simulate *Applied / Restart / Error* states).
3. Runtime plugin sandboxing/discovery.
4. Light theme visuals (wire semantic tokens only; don't tune light values yet).
5. Unbundled third-party app icons (use Breeze-proportioned SVG placeholders).

**Bottom line:** If the proof survives a bright wallpaper, a keyboard-only pass, and a search jump into a collapsed "More" control, the design is ready for implementation.
