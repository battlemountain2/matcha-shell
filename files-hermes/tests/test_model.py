import pathlib, sys, unittest
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent.parent / "model"))
from matcha_files_model import *  # noqa
from matcha_files_model import Target, Decision

HOME = "/home/bry"
PIC = f"{HOME}/Pictures"
GIS = f"{HOME}/GIS"
DOC = f"{HOME}/Documents"


def state():
    return FilesState(
        files={PIC: True, GIS: True, DOC: True,
               f"{HOME}/Downloads/report.pdf": False,
               f"{GIS}/map.geojson": False,
               f"{PIC}/report.pdf": False},
        pins=[GIS],
        tags={f"{GIS}/map.geojson": ["gis"]},
    )


class Glass(unittest.TestCase):
    def test_no_blur_no_glass(self):
        self.assertIs(resolve_glass(blur_confirmed=False), GlassMode.SOLID)
    def test_blur_confirmed_glass(self):
        self.assertIs(resolve_glass(blur_confirmed=True), GlassMode.GLASS)
    def test_solid_forces_win(self):
        for kw in ("opacity_toggle_solid", "game_mode", "reduce_transparency", "increase_contrast"):
            self.assertIs(resolve_glass(blur_confirmed=True, **{kw: True}), GlassMode.SOLID, kw)
    def test_blur_regions_exclude_content(self):
        r = blur_regions(1600, 1000, 260, 54)
        self.assertEqual(r, [(0, 0, 1600, 54), (0, 54, 260, 946)])
        self.assertEqual(blur_regions(1600, 1000, 260, 54, sidebar_visible=False),
                         [(0, 0, 1600, 54)])


class Views(unittest.TestCase):
    def test_default_details_order(self):
        self.assertIs(ViewState().global_mode, ViewMode.DETAILS)
        self.assertEqual([m.label for m in VIEW_ORDER], ["Details", "Gallery", "Columns"])
    def test_hermes_aliases_migrate(self):
        self.assertIs(parse_view_mode("explorer"), ViewMode.DETAILS)
        self.assertIs(parse_view_mode("grid"), ViewMode.GALLERY)
        self.assertIs(parse_view_mode("columns"), ViewMode.COLUMNS)  # kept, not yanked
        self.assertIs(parse_view_mode("list"), ViewMode.COLUMNS)
    def test_corrupt_falls_back_details(self):
        for raw in (None, "", "banana"):
            self.assertIs(parse_view_mode(raw), ViewMode.DETAILS)
        self.assertIs(ViewState.from_json("{nope").global_mode, ViewMode.DETAILS)
    def test_per_folder_persist_roundtrip(self):
        v = ViewState(); v.set_mode(PIC, ViewMode.GALLERY); v.set_mode(GIS, ViewMode.COLUMNS)
        w = ViewState.from_json(v.to_json())
        self.assertIs(w.mode_for(PIC), ViewMode.GALLERY)
        self.assertIs(w.mode_for(GIS), ViewMode.COLUMNS)
        self.assertIs(w.mode_for(DOC), ViewMode.DETAILS)
    def test_switch_preserves_selection_filter_sort(self):
        v = ViewState(selection=["a"], tag_filter=["gis"], sort_key="size")
        v.set_mode(PIC, ViewMode.COLUMNS)
        self.assertEqual((v.selection, v.tag_filter, v.sort_key), (["a"], ["gis"], "size"))


class Tags(unittest.TestCase):
    def test_normalize(self):
        self.assertEqual(normalize_tag("  School   Work "), "school work")
        for bad in ("", "a/b", "a:b", "x" * 33):
            self.assertIsNone(normalize_tag(bad), bad)
    def test_chips_max3_overflow(self):
        shown, over = visible_chips(["a", "b", "c", "d", "e"])
        self.assertEqual((shown, over), (["a", "b", "c"], 2))
    def test_chips_matched_filter_first(self):
        shown, over = visible_chips(["a", "b", "c", "gis"], active_filter=["gis"])
        self.assertEqual(shown[0], "gis"); self.assertEqual(over, 1)
    def test_and_filter_and_toggle(self):
        self.assertTrue(matches_tag_filter(["gis", "school"], ["gis", "school"]))
        self.assertFalse(matches_tag_filter(["gis"], ["gis", "school"]))
        self.assertEqual(toggle_tag_filter([], "gis", additive=False), ["gis"])
        self.assertEqual(toggle_tag_filter(["gis"], "gis", additive=False), [])
        self.assertEqual(toggle_tag_filter(["gis"], "school", additive=True), ["gis", "school"])
    def test_counts_exclude_private_roots(self):
        s = state(); s.tags[f"{HOME}/Personal/secret.md"] = ["gis"]
        self.assertEqual(s.tag_counts([f"{HOME}/Personal"]), {"gis": 1})
        self.assertEqual(s.tag_counts(), {"gis": 2})
    def test_rename_merges(self):
        s = state(); s.tags[f"{GIS}/map.geojson"] = ["gis", "school"]
        self.assertTrue(s.rename_tag("gis", "School"))
        self.assertEqual(s.tags[f"{GIS}/map.geojson"], ["school"])


class DropResolution(unittest.TestCase):
    def test_section_drop_pins_file_stays(self):
        d = resolve_drop([f"{HOME}/Downloads/report.pdf"], Target("favorites_section"))
        self.assertIs(d.verb, Verb.PIN); self.assertEqual(d.label, "Pin to Favorites")
    def test_edge_zone_pins_center_moves(self):
        edge = resolve_drop([DOC], Target("sidebar_folder", path=PIC, name="Pictures", zone="edge"))
        center = resolve_drop([f"{HOME}/Downloads/report.pdf"],
                              Target("sidebar_folder", path=PIC, name="Pictures"))
        self.assertIs(edge.verb, Verb.PIN)
        self.assertIs(center.verb, Verb.MOVE); self.assertEqual(center.label, "Move into Pictures")
    def test_pin_tag_reorder_never_negotiate_move(self):
        # GTK MOVE tells the source to delete the original. Pin/tag must be LINK.
        for d in (resolve_drop([GIS], Target("favorites_section")),
                  resolve_drop([GIS], Target("tag", name="gis")),
                  resolve_drop([GIS], Target("favorites_section"), source_is_pin_row=True)):
            self.assertEqual(d.gtk_action, "link", d)
    def test_pinned_row_drag_only_reorders(self):
        d = resolve_drop([GIS], Target("sidebar_folder", path=DOC, name="Documents"),
                         source_is_pin_row=True)
        self.assertIs(d.verb, Verb.INVALID)  # never nest Pictures into Documents by accident
    def test_ctrl_copies_cross_volume_copies(self):
        src = [f"{HOME}/Downloads/report.pdf"]
        t = Target("sidebar_folder", path=PIC, name="Pictures")
        self.assertIs(resolve_drop(src, t, ctrl=True).verb, Verb.COPY)
        d = resolve_drop(src, t, same_volume=False)
        self.assertIs(d.verb, Verb.COPY); self.assertIn("Copy into", d.label)
    def test_invalid_targets(self):
        src = [f"{HOME}/Downloads/report.pdf"]
        self.assertIs(resolve_drop(src, Target("sidebar_file", path=f"{HOME}/x.pdf")).verb, Verb.INVALID)
        self.assertIs(resolve_drop([GIS], Target("sidebar_folder", path=f"{GIS}/sub")).verb, Verb.INVALID)
        self.assertIs(resolve_drop(src, Target("sidebar_folder", path=PIC, exists=False)).verb, Verb.INVALID)
        self.assertIs(resolve_drop([], Target("trash")).verb, Verb.INVALID)
    def test_noops(self):
        self.assertIs(resolve_drop([GIS], Target("favorites_section"),
                                   pinned_paths={GIS}).verb, Verb.NOOP)
        self.assertIs(resolve_drop([PIC], Target("favorites_section"),
                                   standard_places={PIC}).verb, Verb.NOOP)
        self.assertIs(resolve_drop([f"{PIC}/report.pdf"],
                                   Target("sidebar_folder", path=PIC, name="Pictures")).verb, Verb.NOOP)
    def test_multi_labels_and_trash_tag(self):
        src = [f"{HOME}/a.pdf", f"{HOME}/b.pdf"]
        self.assertEqual(resolve_drop(src, Target("sidebar_folder", path=PIC, name="Pictures")).label,
                         "Move 2 into Pictures")
        self.assertIs(resolve_drop(src, Target("trash")).verb, Verb.TRASH)
        d = resolve_drop(src, Target("tag", name="GIS"))
        self.assertIs(d.verb, Verb.ADD_TAG); self.assertIn("gis", d.label)


class ApplyUndo(unittest.TestCase):
    def test_pin_then_unpin_file_untouched(self):
        s = state(); src = [f"{HOME}/Downloads/report.pdf"]
        d = resolve_drop(src, Target("favorites_section"))
        self.assertEqual(s.apply(d, src, Target("favorites_section")), "done")
        self.assertIn(src[0], s.pins); self.assertIn(src[0], s.files)
        self.assertTrue(s.unpin(src[0])); self.assertIn(src[0], s.files)
        s.undo(); self.assertIn(src[0], s.pins)  # undo unpin re-pins
    def test_move_into_pinned_folder_pin_and_tags_follow(self):
        s = state(); s.pins.append(f"{GIS}/map.geojson")
        src = [GIS]; t = Target("sidebar_folder", path=DOC, name="Documents")
        d = resolve_drop(src, t)
        self.assertEqual(s.apply(d, src, t), "done")
        self.assertIn(f"{DOC}/GIS/map.geojson", s.files)
        self.assertIn(f"{DOC}/GIS/map.geojson", s.pins)
        self.assertEqual(s.tags[f"{DOC}/GIS/map.geojson"], ["gis"])
        self.assertEqual(s.undo(), "move-back")
        self.assertIn(f"{GIS}/map.geojson", s.files); self.assertIn(GIS, s.pins)
    def test_conflict_never_silent_overwrite(self):
        s = state(); src = [f"{HOME}/Downloads/report.pdf"]
        t = Target("sidebar_folder", path=PIC, name="Pictures")
        d = resolve_drop(src, t)
        self.assertEqual(s.apply(d, src, t), "conflict")
        self.assertIn(src[0], s.files)  # nothing moved
        self.assertEqual(s.apply(d, src, t, conflict="keep-both"), "done")
        self.assertIn(f"{PIC}/report 2.pdf", s.files)
        s.undo(); self.assertIn(src[0], s.files); self.assertNotIn(f"{PIC}/report 2.pdf", s.files)
    def test_copy_undo_removes_copy_only(self):
        s = state(); src = [f"{GIS}/map.geojson"]
        t = Target("sidebar_folder", path=DOC, name="Documents")
        d = resolve_drop(src, t, ctrl=True)
        s.apply(d, src, t)
        self.assertIn(f"{DOC}/map.geojson", s.files); self.assertIn(src[0], s.files)
        s.undo(); self.assertNotIn(f"{DOC}/map.geojson", s.files); self.assertIn(src[0], s.files)
    def test_tag_drop_and_undo(self):
        s = state(); src = [f"{HOME}/Downloads/report.pdf"]
        t = Target("tag", name="School")
        s.apply(resolve_drop(src, t), src, t)
        self.assertEqual(s.tags[src[0]], ["school"])
        s.undo(); self.assertEqual(s.tags[src[0]], [])
    def test_trash_and_undo(self):
        s = state(); src = [f"{HOME}/Downloads/report.pdf"]
        t = Target("trash"); s.apply(resolve_drop(src, t), src, t)
        self.assertNotIn(src[0], s.files)
        s.undo(); self.assertIn(src[0], s.files)
    def test_reorder_and_undo(self):
        s = state(); s.pins = [GIS, DOC, PIC]
        t = Target("favorites_section", path=GIS, zone="edge")
        d = resolve_drop([PIC], t, source_is_pin_row=True)
        s.apply(d, [PIC], t)
        self.assertEqual(s.pins, [PIC, GIS, DOC])
        s.undo(); self.assertEqual(s.pins, [GIS, DOC, PIC])
    def test_undo_empty(self):
        self.assertIsNone(state().undo())


class QuickLookKeys(unittest.TestCase):
    def test_one_open_two_quiet(self):
        a = quicklook_actions(f"{HOME}/song.flac", "mpv")
        self.assertEqual(a["primary"], "Open in mpv")
        self.assertLessEqual(len(a["secondaries"]), 2)
        self.assertIn("Share via LocalSend", a["secondaries"])
        self.assertTrue(a["audio_preview"])
    def test_no_localsend_no_dead_button(self):
        a = quicklook_actions(f"{HOME}/a.pdf", None, localsend_available=False)
        self.assertEqual(a["secondaries"], ["Reveal in folder"])
        self.assertFalse(a["audio_preview"])
    def test_keymap(self):
        self.assertIn("<Super>k", KEYMAP["page_actions"])
        self.assertIn("<Control>k", KEYMAP["page_actions"])  # alias if Umbriel eats Super
        self.assertNotIn("<Control>k", KEYMAP["search"])
        self.assertEqual(KEYMAP["music_player"], [])  # parked


if __name__ == "__main__":
    unittest.main()
