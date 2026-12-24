//! Daemon verb registry additions spec for the desktop surfaces:
//! control-center, notifications, settings, wallpaper, lock, app-grid,
//! overview.
//!
//! This is data plus validation, not daemon code: `daemon/` is not
//! touched by this piece. Each surface lists its subcommands with
//! status (`Existing` = already in the daemon registry today,
//! `Addition` = proposed here), reply fields, and error codes, in the
//! daemon's wire style (`matcha-shell msg VERB [ARGS...]`, tab fields,
//! `E_*` codes, delegation replies with `executed=false`).
//!
//! Rules encoded and tested:
//! - One registry row per verb; additions extend a verb's subcommands
//!   instead of minting near-duplicate verbs.
//! - Panel surfaces are mutually exclusive: opening one closes the
//!   others (launcher and clipboard included). The daemon does not
//!   enforce this yet; the spec says it must.
//! - Lock has no unlock verb, ever. Unlocking belongs to the lock
//!   screen itself, not to a socket any local process can write to.
//! - Key hints use Mod language only. Unassigned hints stay empty:
//!   keybinds for app-grid/overview/settings are Brayan's pick, not
//!   invented here.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Surface {
    ControlCenter,
    Notifications,
    Settings,
    Wallpaper,
    Lock,
    AppGrid,
    Overview,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// Already implemented in `daemon/src/state.rs` COMMANDS.
    Existing,
    /// Proposed by this spec; not in the daemon yet.
    Addition,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Subcommand {
    /// Argument pattern after the verb, `|` for alternatives,
    /// empty for the bare verb. First token decides matching.
    pub args: &'static str,
    pub status: Status,
    /// Successful reply fields, daemon style.
    pub reply: &'static [&'static str],
    pub errors: &'static [&'static str],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VerbSpec {
    pub surface: Surface,
    pub verb: &'static str,
    pub description: &'static str,
    /// Empty when unassigned. Mod language only, never Cmd.
    pub key_hint: &'static str,
    /// Process the daemon delegates to without executing, if any.
    pub delegated: Option<&'static str>,
    /// Member of the mutually exclusive panel group.
    pub panel: bool,
    pub subcommands: &'static [Subcommand],
}

const VIS: Subcommand = Subcommand {
    args: "toggle|show|hide",
    status: Status::Existing,
    reply: &["shown|hidden"],
    errors: &["E_BAD_ARGS"],
};
const VIS_NEW: Subcommand = Subcommand { status: Status::Addition, ..VIS };

pub const REGISTRY: &[VerbSpec] = &[
    VerbSpec {
        surface: Surface::ControlCenter,
        verb: "control-center",
        description: "Control center panel (toggles, sliders, tiles)",
        key_hint: "",
        delegated: None,
        panel: true,
        subcommands: &[
            VIS,
            Subcommand {
                args: "tile TILE on|off|toggle",
                status: Status::Addition,
                reply: &["tile=TILE", "state=on|off"],
                errors: &["E_BAD_ARGS", "E_NOT_FOUND"],
            },
            Subcommand {
                args: "status",
                status: Status::Addition,
                reply: &["shown|hidden"],
                errors: &["E_BAD_ARGS"],
            },
        ],
    },
    VerbSpec {
        surface: Surface::Notifications,
        verb: "notifications",
        description: "Notification center and do-not-disturb",
        key_hint: "",
        delegated: None,
        panel: true,
        subcommands: &[
            VIS,
            Subcommand {
                args: "post TEXT",
                status: Status::Existing,
                reply: &["COUNT"],
                errors: &["E_BAD_ARGS", "E_INTERNAL"],
            },
            Subcommand {
                args: "clear",
                status: Status::Existing,
                reply: &["0"],
                errors: &["E_BAD_ARGS"],
            },
            Subcommand {
                args: "list [LIMIT]",
                status: Status::Addition,
                reply: &["ID APP SUMMARY"],
                errors: &["E_BAD_ARGS", "E_FRAME"],
            },
            Subcommand {
                args: "dismiss ID",
                status: Status::Addition,
                reply: &["ID"],
                errors: &["E_BAD_ARGS", "E_NOT_FOUND"],
            },
            Subcommand {
                args: "dnd on|off|toggle",
                status: Status::Addition,
                reply: &["dnd=on|off"],
                errors: &["E_BAD_ARGS"],
            },
        ],
    },
    VerbSpec {
        surface: Surface::Settings,
        verb: "settings",
        description: "Open Settings, optionally at a page or search",
        key_hint: "",
        delegated: Some("matcha-settings"),
        panel: false,
        subcommands: &[
            Subcommand {
                args: "open [PAGE]",
                status: Status::Addition,
                reply: &["delegated=matcha-settings", "executed=false"],
                errors: &["E_BAD_ARGS", "E_NOT_FOUND"],
            },
            Subcommand {
                args: "search QUERY",
                status: Status::Addition,
                reply: &["delegated=matcha-settings", "executed=false"],
                errors: &["E_BAD_ARGS"],
            },
        ],
    },
    VerbSpec {
        surface: Surface::Wallpaper,
        verb: "wallpaper",
        description: "Wallpaper picker, advance, set, and tint",
        key_hint: "",
        delegated: None,
        panel: true,
        subcommands: &[
            VIS,
            Subcommand {
                args: "next",
                status: Status::Existing,
                reply: &["COUNT"],
                errors: &["E_INTERNAL"],
            },
            Subcommand {
                args: "set PATH",
                status: Status::Addition,
                reply: &["wallpaper=PATH", "accent=HEX"],
                errors: &["E_BAD_ARGS", "E_NOT_FOUND"],
            },
            Subcommand {
                args: "list",
                status: Status::Addition,
                reply: &["PATH"],
                errors: &["E_BAD_ARGS", "E_FRAME"],
            },
            Subcommand {
                // Daemon extracts the clamped wallpaper accent that
                // tints glass; surfaces read it, never compute their own.
                args: "tint",
                status: Status::Addition,
                reply: &["accent=HEX"],
                errors: &["E_BAD_ARGS"],
            },
        ],
    },
    VerbSpec {
        surface: Surface::Lock,
        verb: "lock",
        description: "Delegate locking to the lock screen",
        key_hint: "",
        delegated: Some("matcha-lock"),
        panel: false,
        subcommands: &[
            Subcommand {
                args: "",
                status: Status::Existing,
                reply: &["delegated=matcha-lock", "executed=false"],
                errors: &["E_BAD_ARGS"],
            },
            Subcommand {
                args: "status",
                status: Status::Addition,
                reply: &["locked|unlocked"],
                errors: &["E_BAD_ARGS"],
            },
            // Deliberately no "unlock": see module docs.
        ],
    },
    VerbSpec {
        surface: Surface::AppGrid,
        verb: "app-grid",
        description: "App grid from the dock launcher button",
        key_hint: "",
        delegated: None,
        panel: true,
        subcommands: &[VIS_NEW],
    },
    VerbSpec {
        surface: Surface::Overview,
        verb: "overview",
        description: "Workspace overview (Umbriel/niri overview, kept)",
        key_hint: "",
        delegated: Some("umbriel"),
        panel: true,
        subcommands: &[
            VIS_NEW,
            Subcommand {
                args: "workspace N",
                status: Status::Addition,
                reply: &["workspace=N"],
                errors: &["E_BAD_ARGS", "E_NOT_FOUND"],
            },
        ],
    },
];

/// Verbs already in the daemon registry (`daemon/src/state.rs`
/// COMMANDS), recorded so additions can be checked for collisions
/// without depending on the daemon crate.
pub const EXISTING_DAEMON_VERBS: &[&str] = &[
    "ping", "status", "help", "commands", "launcher", "clipboard",
    "control-center", "notifications", "wallpaper", "dock", "lock",
    "files", "calculator", "translate", "panel-toggle", "panel-show",
    "panel-hide", "dock-toggle", "dock-show", "dock-hide", "wallpaper-next",
];

/// The mutually exclusive panel group, existing panels included.
/// Opening any one closes the rest; the dock and menu bar are chrome,
/// not panels, and stay.
pub const PANEL_GROUP: &[&str] = &[
    "launcher", "clipboard", "control-center", "notifications",
    "wallpaper", "app-grid", "overview",
];

pub fn spec_for(verb: &str) -> Option<&'static VerbSpec> {
    REGISTRY.iter().find(|s| s.verb == verb)
}

/// Match an invocation (`["notifications", "dnd", "on"]`) against the
/// spec. Error codes match the daemon's: unknown verb vs bad args.
pub fn parse_invocation<'a>(
    argv: &[&str],
) -> Result<(&'static VerbSpec, &'static Subcommand), &'static str> {
    let (verb, args) = argv.split_first().ok_or("E_FRAME")?;
    let spec = spec_for(verb).ok_or("E_UNKNOWN_VERB")?;
    let first = args.first().copied();
    for sub in spec.subcommands {
        let pattern_first = sub.args.split_whitespace().next();
        match (pattern_first, first) {
            (None, None) => return Ok((spec, sub)),
            (Some(pattern), Some(got)) if pattern.split('|').any(|alt| alt == got) => {
                return Ok((spec, sub));
            }
            _ => {}
        }
    }
    Err("E_BAD_ARGS")
}

/// Structural checks over the spec itself. Returns every problem found;
/// an empty vec is the only acceptable state.
pub fn validate_registry() -> Vec<String> {
    let mut problems = Vec::new();
    let mut seen: Vec<&str> = Vec::new();
    for spec in REGISTRY {
        if seen.contains(&spec.verb) {
            problems.push(format!("duplicate verb row: {}", spec.verb));
        }
        seen.push(spec.verb);
        if spec.description.is_empty() {
            problems.push(format!("{}: empty description", spec.verb));
        }
        if spec.key_hint.contains("Cmd") || spec.key_hint.contains('\u{2318}') {
            problems.push(format!("{}: Cmd key language is banned, use Mod", spec.verb));
        }
        // A verb that is new to the daemon must be all-Addition; a verb
        // the daemon already has must keep at least one Existing row so
        // the spec never silently drops shipped behavior.
        let in_daemon = EXISTING_DAEMON_VERBS.contains(&spec.verb);
        let has_existing = spec.subcommands.iter().any(|s| s.status == Status::Existing);
        if in_daemon && !has_existing {
            problems.push(format!("{}: in daemon but no Existing subcommand", spec.verb));
        }
        if !in_daemon && has_existing {
            problems.push(format!("{}: claims Existing but daemon has no such verb", spec.verb));
        }
        if spec.panel && !PANEL_GROUP.contains(&spec.verb) {
            problems.push(format!("{}: panel surface missing from PANEL_GROUP", spec.verb));
        }
        if !spec.panel && PANEL_GROUP.contains(&spec.verb) {
            problems.push(format!("{}: in PANEL_GROUP but not marked panel", spec.verb));
        }
        for sub in spec.subcommands {
            if sub.reply.is_empty() {
                problems.push(format!("{} {}: no reply fields", spec.verb, sub.args));
            }
            if sub.errors.is_empty() {
                problems.push(format!("{} {}: no error codes", spec.verb, sub.args));
            }
            for code in sub.errors {
                if !code.starts_with("E_") {
                    problems.push(format!("{} {}: bad error code {code}", spec.verb, sub.args));
                }
            }
            if spec.verb == "lock" && sub.args.starts_with("unlock") {
                problems.push("lock must never gain an unlock verb".to_string());
            }
        }
        // Delegated surfaces must say so in every reply that hands off.
        if let Some(delegated) = spec.delegated {
            let marker = format!("delegated={delegated}");
            for sub in spec.subcommands {
                if sub.args.starts_with("open") || sub.args.starts_with("search") || sub.args.is_empty() {
                    if !sub.reply.iter().any(|f| *f == marker) {
                        problems.push(format!("{} {}: missing {marker} reply", spec.verb, sub.args));
                    }
                    if !sub.reply.contains(&"executed=false") {
                        problems.push(format!("{} {}: missing executed=false", spec.verb, sub.args));
                    }
                }
            }
        }
    }
    for verb in PANEL_GROUP {
        if !EXISTING_DAEMON_VERBS.contains(verb) && spec_for(verb).is_none() {
            problems.push(format!("panel {verb}: neither in daemon nor in spec"));
        }
    }
    problems
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_spec_is_structurally_valid() {
        assert_eq!(validate_registry(), Vec::<String>::new());
    }

    #[test]
    fn all_seven_desktop_surfaces_are_covered() {
        let surfaces: Vec<Surface> = REGISTRY.iter().map(|s| s.surface).collect();
        for surface in [
            Surface::ControlCenter,
            Surface::Notifications,
            Surface::Settings,
            Surface::Wallpaper,
            Surface::Lock,
            Surface::AppGrid,
            Surface::Overview,
        ] {
            assert!(surfaces.contains(&surface), "{surface:?} missing");
        }
        assert_eq!(REGISTRY.len(), 7);
    }

    #[test]
    fn existing_behavior_is_preserved_and_additions_are_marked() {
        // Shipped today: control-center/notifications/wallpaper panels,
        // notifications post/clear, wallpaper next, bare lock.
        for argv in [
            &["control-center", "toggle"][..],
            &["notifications", "post", "hi"][..],
            &["notifications", "clear"][..],
            &["wallpaper", "next"][..],
            &["lock"][..],
        ] {
            let (_, sub) = parse_invocation(argv).unwrap();
            assert_eq!(sub.status, Status::Existing, "{argv:?}");
        }
        for argv in [
            &["settings", "open", "appearance"][..],
            &["app-grid", "toggle"][..],
            &["overview", "show"][..],
            &["notifications", "dnd", "on"][..],
            &["wallpaper", "tint"][..],
            &["lock", "status"][..],
        ] {
            let (_, sub) = parse_invocation(argv).unwrap();
            assert_eq!(sub.status, Status::Addition, "{argv:?}");
        }
    }

    #[test]
    fn lock_has_no_unlock_and_unknowns_get_daemon_error_codes() {
        assert_eq!(parse_invocation(&["lock", "unlock"]), Err("E_BAD_ARGS"));
        assert_eq!(parse_invocation(&["bogus", "toggle"]), Err("E_UNKNOWN_VERB"));
        assert_eq!(parse_invocation(&["app-grid", "explode"]), Err("E_BAD_ARGS"));
        assert_eq!(parse_invocation(&[]), Err("E_FRAME"));
    }

    #[test]
    fn panel_group_is_exclusive_and_complete() {
        for verb in ["control-center", "notifications", "wallpaper", "app-grid", "overview"] {
            assert!(spec_for(verb).unwrap().panel, "{verb}");
            assert!(PANEL_GROUP.contains(&verb), "{verb}");
        }
        for verb in ["settings", "lock"] {
            assert!(!spec_for(verb).unwrap().panel, "{verb}");
            assert!(!PANEL_GROUP.contains(&verb), "{verb}");
        }
        // Existing launcher/clipboard panels are in the group too.
        assert!(PANEL_GROUP.contains(&"launcher"));
        assert!(PANEL_GROUP.contains(&"clipboard"));
    }

    #[test]
    fn no_invented_keybinds_and_no_cmd_language() {
        for spec in REGISTRY {
            assert!(!spec.key_hint.contains("Cmd"), "{}", spec.verb);
            // Unassigned stays empty until Brayan picks; Mod+E/Mod+K
            // belong to files/launcher and are not reused here.
            assert!(spec.key_hint.is_empty(), "{} invented a keybind", spec.verb);
        }
    }
}
