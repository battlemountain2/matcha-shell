//! Session/power menu model: the macOS Apple-menu tail (Lock, Sleep,
//! Log Out, Restart, Shut Down) as one Matcha panel.
//!
//! Safety contract: destructive actions (log out, restart, shut
//! down) require an explicit second confirmation in the panel;
//! sleep is immediate. Lock is DISABLED until a PAM unlock path
//! exists: the lock surface renders but nothing can unlock it, so
//! offering Lock would trap the user (Astra blocker). Execution
//! itself is the shell's
//! job and stays gated behind `MATCHA_CONTROLS=live` like every
//! other real system control — this model only decides what a
//! selection means, never runs anything.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionAction {
    Lock,
    Sleep,
    LogOut,
    Restart,
    ShutDown,
}

impl SessionAction {
    pub const ALL: [SessionAction; 5] = [
        SessionAction::Lock,
        SessionAction::Sleep,
        SessionAction::LogOut,
        SessionAction::Restart,
        SessionAction::ShutDown,
    ];
    pub fn label(self) -> &'static str {
        match self {
            SessionAction::Lock => "Lock Screen",
            SessionAction::Sleep => "Sleep",
            SessionAction::LogOut => "Log Out",
            SessionAction::Restart => "Restart",
            SessionAction::ShutDown => "Shut Down",
        }
    }
    pub fn subtitle(self) -> &'static str {
        match self {
            SessionAction::Lock => "Unavailable until PAM unlock lands",
            SessionAction::Sleep => "Suspend to RAM",
            SessionAction::LogOut => "Close all apps and sign out",
            SessionAction::Restart => "Close all apps and restart",
            SessionAction::ShutDown => "Close all apps and power off",
        }
    }
    pub fn icon(self) -> &'static str {
        match self {
            SessionAction::Lock => "session-lock.svg",
            SessionAction::Sleep => "session-sleep.svg",
            SessionAction::LogOut => "session-logout.svg",
            SessionAction::Restart => "session-restart.svg",
            SessionAction::ShutDown => "session-power.svg",
        }
    }
    /// Lock stays disabled until PAM authentication can unlock the
    /// lock surface. Every other row is available (execution is
    /// still live-gated by the shell).
    pub fn enabled(self) -> bool {
        self != SessionAction::Lock
    }
    /// Destructive actions confirm first (macOS dialog behavior);
    /// sleep is reversible and immediate.
    pub fn needs_confirm(self) -> bool {
        matches!(self, SessionAction::LogOut
            | SessionAction::Restart | SessionAction::ShutDown)
    }
    pub fn confirm_label(self) -> String {
        format!("{}?", self.label())
    }
}

/// Panel state: selection + armed confirmation. Selecting a
/// different row disarms; confirming the armed row executes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SessionMenu {
    pub selected: usize,
    pub armed: Option<SessionAction>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionOutcome {
    /// Disabled row (Lock until PAM): nothing ran, UI explains why.
    Disabled(SessionAction),
    /// Row armed; UI shows the confirm state, nothing ran.
    Armed(SessionAction),
    /// Run this action now (shell gates live execution).
    Execute(SessionAction),
}

impl Default for SessionMenu {
    fn default() -> Self {
        // First enabled row (Sleep); Lock is disabled until PAM.
        Self { selected: 1, armed: None }
    }
}

impl SessionMenu {
    pub fn action(self) -> SessionAction {
        SessionAction::ALL[self.selected.min(SessionAction::ALL.len() - 1)]
    }
    pub fn move_selection(&mut self, delta: i32) {
        // Step row by row, skipping disabled rows, clamped at the
        // first/last enabled row (never lands on Lock).
        let step = delta.signum();
        for _ in 0..delta.unsigned_abs() {
            let mut next = self.selected as i32 + step;
            while next >= 0 && (next as usize) < SessionAction::ALL.len()
                && !SessionAction::ALL[next as usize].enabled()
            {
                next += step;
            }
            if next < 0 || next as usize >= SessionAction::ALL.len() {
                break;
            }
            self.selected = next as usize;
        }
        if self.armed != Some(self.action()) {
            self.armed = None;
        }
    }
    pub fn select(&mut self, idx: usize) {
        let idx = idx.min(SessionAction::ALL.len() - 1);
        if !SessionAction::ALL[idx].enabled() {
            return; // disabled rows are not selectable
        }
        self.selected = idx;
        if self.armed != Some(self.action()) {
            self.armed = None;
        }
    }
    /// Enter/click on the selected row.
    pub fn activate(&mut self) -> SessionOutcome {
        let action = self.action();
        if !action.enabled() {
            self.armed = None;
            SessionOutcome::Disabled(action)
        } else if action.needs_confirm() && self.armed != Some(action) {
            self.armed = Some(action);
            SessionOutcome::Armed(action)
        } else {
            self.armed = None;
            SessionOutcome::Execute(action)
        }
    }
    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn destructive_actions_confirm_first() {
        let mut m = SessionMenu::default();
        // Lock is disabled until PAM unlock exists: default selection
        // is Sleep, Lock cannot be selected or activated (no trap).
        assert_eq!(m.action(), SessionAction::Sleep);
        assert!(!SessionAction::Lock.enabled());
        assert_eq!(SessionAction::Lock.subtitle(),
                   "Unavailable until PAM unlock lands");
        m.select(0);
        assert_eq!(m.action(), SessionAction::Sleep, "disabled row not selectable");
        m.selected = 0; // even if forced, activation refuses
        assert_eq!(m.activate(), SessionOutcome::Disabled(SessionAction::Lock));
        m.reset();
        assert_eq!(m.activate(), SessionOutcome::Execute(SessionAction::Sleep));
        // Shut Down arms, then executes on second activation.
        m.select(4);
        assert_eq!(m.activate(), SessionOutcome::Armed(SessionAction::ShutDown));
        assert_eq!(m.activate(), SessionOutcome::Execute(SessionAction::ShutDown));
        // Moving away disarms: Restart must arm again, not execute.
        m.select(3);
        assert_eq!(m.activate(), SessionOutcome::Armed(SessionAction::Restart));
        m.move_selection(-1);
        m.move_selection(1);
        assert_eq!(m.armed, None);
        assert_eq!(m.activate(), SessionOutcome::Armed(SessionAction::Restart));
        // Selection clamps at both ends, skipping disabled Lock.
        m.move_selection(99);
        assert_eq!(m.action(), SessionAction::ShutDown);
        m.move_selection(-99);
        assert_eq!(m.action(), SessionAction::Sleep);
    }
}
