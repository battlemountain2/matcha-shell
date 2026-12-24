//! Lock screen model: pretty wallpaper, blur, tinted glass, clock, user,
//! password dots. No real authentication lives here and none should:
//! the model holds a dot count, never the typed characters, and submit
//! returns a request the daemon/compositor answers. Wiring that answer
//! to PAM or any credential check is explicitly out of scope for this
//! piece (see README stubs).

use crate::wallpaper::{Palette, Rgb};

/// Blur over the wallpaper, compositor-side in the real shell.
pub const LOCK_BLUR_PX: f32 = 64.0;
/// Tinted glass field opacity over the blurred wallpaper.
pub const LOCK_GLASS_OPACITY: f32 = 0.42;
/// Dots cap: past this the field stops growing dots (input still counts
/// as "long" for submit purposes, it just stops advertising length).
pub const MAX_DOTS: usize = 24;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Submit {
    /// Nothing typed; submit is a no-op, not a failed attempt.
    Empty,
    /// Hand this to the authenticator. Carries no secret: the real
    /// password never enters this model, the compositor owns the buffer.
    RequestAuth { dots: usize },
}

#[derive(Clone, Debug)]
pub struct LockScreen {
    pub user_name: String,
    pub avatar_initials: String,
    /// Minutes since midnight, local. The front end ticks this.
    pub minutes: u32,
    pub date_label: String,
    pub wallpaper: &'static str,
    pub palette: Palette,
    dots: usize,
    pub attempts: u32,
    /// Shake/error affordance after a rejected attempt.
    pub rejected: bool,
    pub caps_lock: bool,
}

impl LockScreen {
    pub fn new(user_name: &str, minutes: u32, date_label: &str, wallpaper: &'static str, palette: Palette) -> Self {
        let initials: String = user_name
            .split_whitespace()
            .filter_map(|w| w.chars().next())
            .take(2)
            .collect::<String>()
            .to_uppercase();
        LockScreen {
            user_name: user_name.to_string(),
            avatar_initials: initials,
            minutes: minutes % (24 * 60),
            date_label: date_label.to_string(),
            wallpaper,
            palette,
            dots: 0,
            attempts: 0,
            rejected: false,
            caps_lock: false,
        }
    }

    /// "1:52" style, 12-hour, no leading zero. Tabular in the renderer.
    pub fn clock_label(&self) -> String {
        let h24 = self.minutes / 60;
        let m = self.minutes % 60;
        let h = match h24 % 12 {
            0 => 12,
            h => h,
        };
        format!("{h}:{m:02}")
    }

    pub fn dots(&self) -> usize {
        self.dots
    }

    /// One typed character: count it, store nothing.
    pub fn type_char(&mut self) {
        self.dots = (self.dots + 1).min(MAX_DOTS);
        self.rejected = false;
    }

    pub fn backspace(&mut self) {
        self.dots = self.dots.saturating_sub(1);
    }

    pub fn clear(&mut self) {
        self.dots = 0;
    }

    /// Field placeholder shows only when empty and not rejected.
    pub fn show_placeholder(&self) -> bool {
        self.dots == 0 && !self.rejected
    }

    pub fn submit(&mut self) -> Submit {
        if self.dots == 0 {
            return Submit::Empty;
        }
        let dots = self.dots;
        self.dots = 0;
        Submit::RequestAuth { dots }
    }

    /// Authenticator said no: count it, flag the shake, field stays empty.
    pub fn reject(&mut self) {
        self.attempts += 1;
        self.rejected = true;
        self.dots = 0;
    }

    /// Glass tint: wallpaper dominant pulled dark, so white clock text
    /// holds contrast on bright wallpapers too.
    pub fn glass_tint(&self) -> Rgb {
        self.palette.tint_dark
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wallpaper::wallpaper;

    fn lock() -> LockScreen {
        let w = wallpaper("matcha-dusk").unwrap();
        LockScreen::new("Brayan", 1 * 60 + 52, "Thursday, December 24", w.id, w.palette())
    }

    #[test]
    fn clock_labels() {
        let mut l = lock();
        assert_eq!(l.clock_label(), "1:52");
        l.minutes = 0;
        assert_eq!(l.clock_label(), "12:00");
        l.minutes = 12 * 60 + 5;
        assert_eq!(l.clock_label(), "12:05");
        l.minutes = 23 * 60 + 59;
        assert_eq!(l.clock_label(), "11:59");
        assert_eq!(l.avatar_initials, "B");
    }

    #[test]
    fn dots_count_without_storing_and_cap() {
        let mut l = lock();
        assert!(l.show_placeholder());
        for _ in 0..30 {
            l.type_char();
        }
        assert_eq!(l.dots(), MAX_DOTS);
        assert!(!l.show_placeholder());
        l.backspace();
        assert_eq!(l.dots(), MAX_DOTS - 1);
        l.clear();
        assert_eq!(l.dots(), 0);
        l.backspace(); // saturates, never panics
        assert_eq!(l.dots(), 0);
    }

    #[test]
    fn submit_empty_is_noop_and_reject_counts() {
        let mut l = lock();
        assert_eq!(l.submit(), Submit::Empty);
        assert_eq!(l.attempts, 0);
        for _ in 0..6 {
            l.type_char();
        }
        assert_eq!(l.submit(), Submit::RequestAuth { dots: 6 });
        assert_eq!(l.dots(), 0);
        l.reject();
        assert_eq!(l.attempts, 1);
        assert!(l.rejected);
        assert!(!l.show_placeholder());
        l.type_char(); // typing clears the error state
        assert!(!l.rejected);
    }

    #[test]
    fn glass_tint_is_dark_enough_for_white_text() {
        // Even on the brightest catalog wallpaper.
        for id in ["matcha-dusk", "sandstone", "first-light"] {
            let w = wallpaper(id).unwrap();
            let l = LockScreen::new("Brayan", 600, "Thursday, December 24", w.id, w.palette());
            assert!(l.glass_tint().luminance() < 0.30, "{id}");
        }
        assert_eq!(LOCK_BLUR_PX, 64.0);
        assert!(LOCK_GLASS_OPACITY < 0.88); // lock glass is clearer than shell frost
    }
}
