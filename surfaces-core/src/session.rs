//! Session/power menu model: the macOS Apple-menu tail (Lock, Sleep,
//! Log Out, Restart, Shut Down) as one Matcha panel.
//!
//! Safety contract: destructive actions (log out, restart, shut
//! down) require an explicit second confirmation in the panel;
//! lock and sleep are immediate. Execution itself is the shell's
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
            SessionAction::Lock => "Require password to return",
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
    /// Destructive actions confirm first (macOS dialog behavior);
    /// lock/sleep are reversible and immediate.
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
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SessionMenu {
    pub selected: usize,
    pub armed: Option<SessionAction>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionOutcome {
    /// Row armed; UI shows the confirm state, nothing ran.
    Armed(SessionAction),
    /// Run this action now (shell gates live execution).
    Execute(SessionAction),
}

impl SessionMenu {
    pub fn action(self) -> SessionAction {
        SessionAction::ALL[self.selected.min(SessionAction::ALL.len() - 1)]
    }
    pub fn move_selection(&mut self, delta: i32) {
        let len = SessionAction::ALL.len() as i32;
        let cur = self.selected.min(SessionAction::ALL.len() - 1) as i32;
        self.selected = (cur + delta).clamp(0, len - 1) as usize;
        if self.armed != Some(self.action()) {
            self.armed = None;
        }
    }
    pub fn select(&mut self, idx: usize) {
        self.selected = idx.min(SessionAction::ALL.len() - 1);
        if self.armed != Some(self.action()) {
            self.armed = None;
        }
    }
    /// Enter/click on the selected row.
    pub fn activate(&mut self) -> SessionOutcome {
        let action = self.action();
        if action.needs_confirm() && self.armed != Some(action) {
            self.armed = Some(action);
            SessionOutcome::Armed(action)
        } else {
            self.armed = None;
            SessionOutcome::Execute(action)
        }
    }
    pub fn reset(&mut self) {
        self.selected = 0;
        self.armed = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn destructive_actions_confirm_first() {
        let mut m = SessionMenu::default();
        // Lock is immediate.
        assert_eq!(m.activate(), SessionOutcome::Execute(SessionAction::Lock));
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
        // Selection clamps at both ends.
        m.move_selection(99);
        assert_eq!(m.action(), SessionAction::ShutDown);
        m.move_selection(-99);
        assert_eq!(m.action(), SessionAction::Lock);
    }
}
