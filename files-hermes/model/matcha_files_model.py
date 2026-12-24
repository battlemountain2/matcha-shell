"""Matcha Files reskin semantics model (reference implementation).

Pure logic, no GTK, no real filesystem. This is the contract the Hermes
integrator implements in Rust; tests in ../tests pin every rule. Decisions
(Brayan, 2026-12-23): Details default / Gallery second / Columns optional;
pin = Favorites shortcut (file stays), drag onto a sidebar folder row =
move into it; glass only with confirmed blur; tags max 3 chips + "+N";
Quick Look one Open + two quiet secondaries; Mod+K page actions.
"""
from __future__ import annotations

import json
import posixpath
import re
from dataclasses import dataclass, field
from enum import Enum

# ---------------------------------------------------------------- glass

class GlassMode(Enum):
    GLASS = "matcha-glass"   # alpha chrome, blur confirmed
    SOLID = "matcha-solid"   # opaque chrome, always safe


def resolve_glass(*, blur_confirmed: bool, opacity_toggle_solid: bool = False,
                  game_mode: bool = False, reduce_transparency: bool = False,
                  increase_contrast: bool = False) -> GlassMode:
    """Glass ONLY when Umbriel confirmed blur regions AND nothing forces
    solid. Default before any handshake is SOLID: alpha without blur is
    the failure mode, never a shipping state."""
    if not blur_confirmed:
        return GlassMode.SOLID
    if opacity_toggle_solid or game_mode or reduce_transparency or increase_contrast:
        return GlassMode.SOLID
    return GlassMode.GLASS


def blur_regions(window_w: int, window_h: int, sidebar_w: int, header_h: int,
                 sidebar_visible: bool = True) -> list[tuple[int, int, int, int]]:
    """(x, y, w, h) rects to publish via ext-background-effect-v1.
    Sidebar + header only; the file list is opaque and never blurred."""
    regions = [(0, 0, window_w, header_h)]
    if sidebar_visible and sidebar_w > 0:
        regions.append((0, header_h, sidebar_w, window_h - header_h))
    return regions


# ---------------------------------------------------------------- views

class ViewMode(Enum):
    DETAILS = "details"    # Hermes Explorer; default
    GALLERY = "gallery"    # Hermes Grid; second
    COLUMNS = "columns"    # Hermes Columns/List; optional, kept

    @property
    def label(self) -> str:
        return {"details": "Details", "gallery": "Gallery", "columns": "Columns"}[self.value]


VIEW_ORDER = [ViewMode.DETAILS, ViewMode.GALLERY, ViewMode.COLUMNS]  # segmented order
_HERMES_ALIASES = {  # persisted Hermes values -> Matcha; existing users keep their mode
    "explorer": ViewMode.DETAILS, "details": ViewMode.DETAILS,
    "grid": ViewMode.GALLERY, "gallery": ViewMode.GALLERY,
    "columns": ViewMode.COLUMNS, "list": ViewMode.COLUMNS,
}


def parse_view_mode(raw: str | None) -> ViewMode:
    """Unknown/corrupt/missing => DETAILS (fresh-install default)."""
    return _HERMES_ALIASES.get((raw or "").strip().lower(), ViewMode.DETAILS)


@dataclass
class ViewState:
    """Global default + per-folder overrides, persisted as JSON.
    Switching view preserves selection, tag filter, and sort: a view
    switch is a re-render, not a navigation."""
    global_mode: ViewMode = ViewMode.DETAILS
    per_folder: dict[str, ViewMode] = field(default_factory=dict)
    selection: list[str] = field(default_factory=list)
    tag_filter: list[str] = field(default_factory=list)
    sort_key: str = "name"

    def mode_for(self, folder: str) -> ViewMode:
        return self.per_folder.get(folder, self.global_mode)

    def set_mode(self, folder: str, mode: ViewMode, *, remember_folder: bool = True) -> None:
        if remember_folder:
            self.per_folder[folder] = mode
        else:
            self.global_mode = mode
        # selection / tag_filter / sort_key intentionally untouched

    def to_json(self) -> str:
        return json.dumps({"global": self.global_mode.value,
                           "per_folder": {k: v.value for k, v in self.per_folder.items()}})

    @classmethod
    def from_json(cls, raw: str | None) -> "ViewState":
        try:
            data = json.loads(raw or "{}")
            per = {k: parse_view_mode(v) for k, v in (data.get("per_folder") or {}).items()}
            return cls(global_mode=parse_view_mode(data.get("global")), per_folder=per)
        except (ValueError, AttributeError):
            return cls()


# ---------------------------------------------------------------- tags

_TAG_BAD = re.compile(r"[/\\:\x00-\x1f]")


def normalize_tag(raw: str) -> str | None:
    """Case-insensitive identity, whitespace collapsed, max 32 chars,
    no path characters. Returns None for unusable names."""
    name = " ".join((raw or "").split()).casefold()
    if not name or len(name) > 32 or _TAG_BAD.search(name):
        return None
    return name


def visible_chips(tags: list[str], active_filter: list[str] | None = None,
                  max_chips: int = 3) -> tuple[list[str], int]:
    """(shown, overflow_count). Matched filter tags sort first so a row
    never looks like it fails its own filter (AGY critique)."""
    active = [t for t in (active_filter or []) if t in tags]
    rest = [t for t in tags if t not in active]
    ordered = active + rest
    return ordered[:max_chips], max(0, len(ordered) - max_chips)


def matches_tag_filter(file_tags: list[str], active_filter: list[str]) -> bool:
    """AND semantics: file must carry every active tag."""
    return all(t in file_tags for t in active_filter)


def toggle_tag_filter(active: list[str], tag: str, *, additive: bool) -> list[str]:
    """Click = filter by just this tag (click again clears); Mod-click adds."""
    tag = normalize_tag(tag) or tag
    if additive:
        return [t for t in active if t != tag] if tag in active else active + [tag]
    return [] if active == [tag] else [tag]


# ---------------------------------------------------------------- drops

class Verb(Enum):
    PIN = "pin"            # Favorites shortcut; file does not move
    MOVE = "move"          # relocate into folder
    COPY = "copy"          # Ctrl held, or cross-volume default
    REORDER = "reorder"    # pinned row dragged within Favorites
    ADD_TAG = "add-tag"
    TRASH = "trash"
    NOOP = "noop"
    INVALID = "invalid"


# GTK negotiated action per verb. CRITICAL: pin/tag/reorder must NEVER
# negotiate MOVE -- gdk tells the source drag-end(delete=true) and the
# original can be deleted. LINK (or a private target) is the safe verb.
GTK_ACTION = {Verb.PIN: "link", Verb.ADD_TAG: "link", Verb.REORDER: "link",
              Verb.MOVE: "move", Verb.TRASH: "move", Verb.COPY: "copy",
              Verb.NOOP: "none", Verb.INVALID: "none"}


@dataclass(frozen=True)
class Target:
    kind: str  # favorites_section | sidebar_folder | sidebar_file | tag | trash | content_folder
    path: str | None = None       # folder/file path where relevant
    name: str | None = None       # display name / tag name
    zone: str = "center"          # center | edge (top/bottom 25% of a Favorites row)
    exists: bool = True           # False = broken pin / unmounted


@dataclass(frozen=True)
class Decision:
    verb: Verb
    label: str                    # drag-ghost text; the verb is never a surprise
    gtk_action: str
    reason: str = ""


def _decide(verb: Verb, label: str, reason: str = "") -> Decision:
    return Decision(verb, label, GTK_ACTION[verb], reason)


def resolve_drop(sources: list[str], target: Target, *, ctrl: bool = False,
                 source_is_pin_row: bool = False, same_volume: bool = True,
                 pinned_paths: set[str] | None = None,
                 standard_places: set[str] | None = None) -> Decision:
    """One function decides every sidebar/content drop. State table is in
    PIN_MOVE.md; tests mirror it row for row."""
    pinned_paths = pinned_paths or set()
    standard_places = standard_places or set()
    n = len(sources)
    if n == 0:
        return _decide(Verb.INVALID, "", "empty drag")

    # Dragging a pinned row itself: reorder only, NEVER move/nest.
    if source_is_pin_row:
        if target.kind in ("favorites_section",) or target.zone == "edge":
            return _decide(Verb.REORDER, "Reorder Favorites")
        return _decide(Verb.INVALID, "", "pinned rows only reorder; unpin via right-click")

    # Edge zones of Favorites rows + the section/insertion zone = PIN.
    if target.kind == "favorites_section" or (target.zone == "edge"
                                              and target.kind in ("sidebar_folder", "sidebar_file")):
        fresh = [s for s in sources if s not in pinned_paths and s not in standard_places]
        if not fresh:
            return _decide(Verb.NOOP, "Already in Favorites", "dedupe: pulse existing row")
        label = "Pin to Favorites" if len(fresh) == 1 else f"Pin {len(fresh)} to Favorites"
        return _decide(Verb.PIN, label)

    if target.kind == "tag":
        tag = normalize_tag(target.name or "")
        if tag is None:
            return _decide(Verb.INVALID, "", "bad tag name")
        return _decide(Verb.ADD_TAG, f"Tag “{tag}”" if n == 1 else f"Tag {n} “{tag}”")

    if target.kind == "trash":
        return _decide(Verb.TRASH, "Move to Trash" if n == 1 else f"Move {n} to Trash")

    if target.kind == "sidebar_file":
        return _decide(Verb.INVALID, "", "a pinned file is not a container")

    if target.kind in ("sidebar_folder", "content_folder"):
        dest = target.path or ""
        name = target.name or posixpath.basename(dest.rstrip("/")) or dest
        if not target.exists:
            return _decide(Verb.INVALID, "", "destination not found (broken pin/unmounted)")
        for s in sources:
            if s == dest or dest.startswith(s.rstrip("/") + "/"):
                return _decide(Verb.INVALID, "", "cannot move a folder into itself/descendant")
        if all(posixpath.dirname(s.rstrip("/")) == dest.rstrip("/") for s in sources):
            return _decide(Verb.NOOP, f"Already in {name}")
        # Default verb is MOVE (Brayan). Ctrl copies. Cross-volume defaults
        # to copy (Explorer rule) because move = copy+delete there; the
        # ghost label always says which one is armed.
        if ctrl or not same_volume:
            return _decide(Verb.COPY, f"Copy into {name}" if n == 1 else f"Copy {n} into {name}",
                           "" if ctrl else "cross-volume default")
        return _decide(Verb.MOVE, f"Move into {name}" if n == 1 else f"Move {n} into {name}")

    return _decide(Verb.INVALID, "", f"unknown target {target.kind}")


# ---------------------------------------------------------------- state + undo

@dataclass
class FilesState:
    """In-memory FS + pins + tags with an undo stack. Paths are posix."""
    files: dict[str, bool] = field(default_factory=dict)      # path -> is_dir
    pins: list[str] = field(default_factory=list)             # Favorites order
    tags: dict[str, list[str]] = field(default_factory=dict)  # path -> [tag]
    trash: dict[str, bool] = field(default_factory=dict)      # trashed path -> is_dir
    _undo: list[tuple[str, object]] = field(default_factory=list)

    # -- helpers
    def _rewrite_prefix(self, old: str, new: str) -> None:
        def rw(p: str) -> str:
            return new + p[len(old):] if p == old or p.startswith(old + "/") else p
        self.files = {rw(p): d for p, d in self.files.items()}
        self.pins = [rw(p) for p in self.pins]          # pin follows the file
        self.tags = {rw(p): t for p, t in self.tags.items()}  # tags follow too

    def apply(self, decision: Decision, sources: list[str], target: Target,
              conflict: str = "prompt") -> str:
        """Returns status: done | conflict | noop | invalid.
        conflict='prompt' refuses to overwrite (never silent overwrite);
        'keep-both' renames to 'name 2'; 'skip' leaves conflicting items."""
        v = decision.verb
        if v in (Verb.NOOP, Verb.INVALID):
            return v.value
        if v == Verb.PIN:
            added = [s for s in sources if s not in self.pins]
            at = len(self.pins)
            if target.path and target.path in self.pins:
                at = self.pins.index(target.path) + (0 if target.zone == "edge" else 1)
            self.pins[at:at] = added
            self._undo.append(("unpin", added))
            return "done"
        if v == Verb.REORDER:
            before = list(self.pins)
            moving = [s for s in sources if s in self.pins]
            rest = [p for p in self.pins if p not in moving]
            at = len(rest)
            if target.path and target.path in rest:
                at = rest.index(target.path)
            self.pins = rest[:at] + moving + rest[at:]
            self._undo.append(("pins", before))
            return "done"
        if v == Verb.ADD_TAG:
            tag = normalize_tag(target.name or "")
            changed = []
            for s in sources:
                cur = self.tags.setdefault(s, [])
                if tag and tag not in cur:
                    cur.append(tag); changed.append(s)
            self._undo.append(("untag", (tag, changed)))
            return "done"
        if v == Verb.TRASH:
            moved = []
            for s in sources:
                if s in self.files:
                    self.trash[s] = self.files.pop(s); moved.append(s)
            self._undo.append(("untrash", moved))
            return "done"
        if v in (Verb.MOVE, Verb.COPY):
            dest_dir = (target.path or "").rstrip("/")
            plan = []
            for s in sources:
                name = posixpath.basename(s.rstrip("/"))
                dest = f"{dest_dir}/{name}"
                if dest in self.files:
                    if conflict == "prompt":
                        return "conflict"   # nothing applied; UI asks first
                    if conflict == "skip":
                        continue
                    stem, dot, ext = name.rpartition(".")
                    i = 2
                    while dest in self.files:
                        dest = f"{dest_dir}/{stem} {i}.{ext}" if dot else f"{dest_dir}/{name} {i}"
                        i += 1
                plan.append((s, dest))
            done = []
            for s, dest in plan:
                is_dir = self.files.get(s, False)
                if v == Verb.MOVE:
                    self._rewrite_prefix(s, dest)
                else:
                    self.files[dest] = is_dir
                    if s in self.tags:
                        self.tags[dest] = list(self.tags[s])
                done.append((s, dest))
            self._undo.append(("move-back" if v == Verb.MOVE else "remove-copies", done))
            return "done"
        return "invalid"

    def unpin(self, path: str) -> bool:
        """Removing a pin never deletes the file."""
        if path not in self.pins:
            return False
        idx = self.pins.index(path)
        self.pins.pop(idx)
        self._undo.append(("repin", (path, idx)))
        return True

    def undo(self) -> str | None:
        """Inverse of the last applied verb; returns what was undone."""
        if not self._undo:
            return None
        kind, payload = self._undo.pop()
        if kind == "unpin":
            self.pins = [p for p in self.pins if p not in payload]
        elif kind == "repin":
            path, idx = payload  # type: ignore[misc]
            self.pins.insert(min(idx, len(self.pins)), path)
        elif kind == "pins":
            self.pins = list(payload)  # type: ignore[arg-type]
        elif kind == "untag":
            tag, changed = payload  # type: ignore[misc]
            for s in changed:
                if tag in self.tags.get(s, []):
                    self.tags[s].remove(tag)
        elif kind == "untrash":
            for s in payload:  # type: ignore[union-attr]
                self.files[s] = self.trash.pop(s)
        elif kind == "move-back":
            for s, dest in reversed(payload):  # type: ignore[union-attr]
                self._rewrite_prefix(dest, s)
        elif kind == "remove-copies":
            for _s, dest in payload:  # type: ignore[union-attr]
                self.files.pop(dest, None); self.tags.pop(dest, None)
        return kind

    def tag_counts(self, excluded_roots: list[str] | None = None) -> dict[str, int]:
        """Sidebar counts. Excluded roots (Personal/Important) never leak
        counts or filter hits from outside themselves."""
        excluded = [r.rstrip("/") for r in (excluded_roots or [])]
        counts: dict[str, int] = {}
        for path, tags in self.tags.items():
            if any(path == r or path.startswith(r + "/") for r in excluded):
                continue
            for t in tags:
                counts[t] = counts.get(t, 0) + 1
        return counts

    def rename_tag(self, old: str, new: str) -> bool:
        """Rename merges into an existing tag; never duplicates on a file."""
        old_n, new_n = normalize_tag(old), normalize_tag(new)
        if not old_n or not new_n or old_n == new_n:
            return False
        for path, tags in self.tags.items():
            if old_n in tags:
                tags.remove(old_n)
                if new_n not in tags:
                    tags.append(new_n)
        return True


# ---------------------------------------------------------------- quick look + keys

AUDIO_EXTS = {".flac", ".mp3", ".wav", ".ogg", ".m4a", ".opus"}


def quicklook_actions(path: str, default_app: str | None, *,
                      localsend_available: bool = True) -> dict:
    """One Open + at most two quiet secondaries. Everything else is Mod+K.
    Audio previews in-panel; double-click/Open goes to the default player
    (Hermes music player UI is parked, not deleted)."""
    ext = posixpath.splitext(path)[1].lower()
    secondaries = []
    if localsend_available:
        secondaries.append("Share via LocalSend")
    secondaries.append("Reveal in folder")
    return {
        "primary": f"Open in {default_app}" if default_app else "Open",
        "secondaries": secondaries[:2],
        "audio_preview": ext in AUDIO_EXTS,
        "overflow": "Mod+K actions",
    }


# Hermes today: Ctrl+K search, Ctrl+Shift+K music search, Ctrl+M music.
# Matcha: Mod+K page actions. Super may be eaten by Umbriel, so Ctrl+K is
# bound to the same actions as the in-app alias; search moves to
# Ctrl+Shift+F + the visible search field. Music keys parked with player.
KEYMAP = {
    "page_actions": ["<Super>k", "<Control>k"],
    "search": ["<Control><Shift>f"],
    "search_music": [],          # parked
    "music_player": [],          # parked
    "quicklook": ["space"],
    "undo": ["<Control>z"],
}
