//! Calendar panel: month grid, today, read-only event model.
//! Events are display data fed by the daemon (ICS/CalDAV later); this
//! crate deliberately exposes no event mutation API.

use crate::geometry::Rect;
use crate::tokens::metric;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Date {
    pub year: i32,
    pub month: u32, // 1..=12
    pub day: u32,   // 1..=31
}

pub fn is_leap(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

pub fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => if is_leap(year) { 29 } else { 28 },
        _ => 0,
    }
}

/// Days since 1970-01-01 (Howard Hinnant's days_from_civil).
pub fn days_from_civil(y: i32, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y } as i64;
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = ((m + 9) % 12) as i64;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

impl Date {
    pub fn new(year: i32, month: u32, day: u32) -> Option<Date> {
        if (1..=12).contains(&month) && day >= 1 && day <= days_in_month(year, month) {
            Some(Date { year, month, day })
        } else {
            None
        }
    }
    /// 0 = Sunday .. 6 = Saturday. 1970-01-01 was a Thursday.
    pub fn weekday(&self) -> u32 {
        ((days_from_civil(self.year, self.month, self.day) + 4).rem_euclid(7)) as u32
    }
    pub fn add_months(&self, delta: i32) -> Date {
        let total = self.year * 12 + (self.month as i32 - 1) + delta;
        let year = total.div_euclid(12);
        let month = (total.rem_euclid(12) + 1) as u32;
        let day = self.day.min(days_in_month(year, month));
        Date { year, month, day }
    }
}

#[derive(Clone, Debug)]
pub struct Event {
    pub title: String,
    pub date: Date,
    /// Minutes from midnight; None = all day.
    pub start_min: Option<u32>,
    pub duration_min: u32,
    /// Palette index for the dot/bar; renderer maps to a color.
    pub color: u8,
}

#[derive(Clone, Debug)]
pub struct CalendarPanel {
    pub today: Date,
    pub visible_month: Date, // any date in the shown month; day ignored
    pub selected: Date,
    events: Vec<Event>, // read-only: set wholesale by the data source
}

impl CalendarPanel {
    pub fn new(today: Date, events: Vec<Event>) -> Self {
        Self { today, visible_month: today, selected: today, events }
    }
    /// Replace the whole event set (daemon refresh). No per-event editing.
    pub fn set_events(&mut self, events: Vec<Event>) {
        self.events = events;
    }
    pub fn next_month(&mut self) {
        self.visible_month = self.visible_month.add_months(1);
    }
    pub fn prev_month(&mut self) {
        self.visible_month = self.visible_month.add_months(-1);
    }
    pub fn go_today(&mut self) {
        self.visible_month = self.today;
        self.selected = self.today;
    }
    pub fn select(&mut self, date: Date) {
        self.selected = date;
        if (date.year, date.month) != (self.visible_month.year, self.visible_month.month) {
            self.visible_month = date;
        }
    }
    pub fn events_on(&self, date: Date) -> Vec<&Event> {
        let mut out: Vec<&Event> = self.events.iter().filter(|e| e.date == date).collect();
        out.sort_by_key(|e| e.start_min.unwrap_or(0));
        out
    }
    pub fn has_events(&self, date: Date) -> bool {
        self.events.iter().any(|e| e.date == date)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct DayCell {
    pub date: Date,
    pub in_month: bool,
    pub is_today: bool,
    pub is_selected: bool,
    pub has_events: bool,
    pub rect: Rect,
}

pub const WEEKDAY_H: f32 = 22.0;
pub const HEADER_H: f32 = 40.0;

/// 6 rows x 7 cols always (stable panel height across months), weeks
/// starting Sunday, leading/trailing days from adjacent months included.
pub fn month_grid(panel: &CalendarPanel) -> Vec<DayCell> {
    let (y, m) = (panel.visible_month.year, panel.visible_month.month);
    let first = Date { year: y, month: m, day: 1 };
    let lead = first.weekday() as i64; // cells borrowed from previous month
    let start_days = days_from_civil(y, m, 1) - lead;

    let inner_w = metric::CALENDAR_WIDTH - 2.0 * metric::PAD;
    let cell_w = inner_w / 7.0;
    let cell_h = 40.0;
    let grid_y = metric::PAD + HEADER_H + WEEKDAY_H;

    (0..42)
        .map(|i| {
            let date = civil_from_days(start_days + i);
            DayCell {
                date,
                in_month: date.month == m && date.year == y,
                is_today: date == panel.today,
                is_selected: date == panel.selected,
                has_events: panel.has_events(date),
                rect: Rect::new(
                    metric::PAD + (i % 7) as f32 * cell_w,
                    grid_y + (i / 7) as f32 * cell_h,
                    cell_w,
                    cell_h,
                ),
            }
        })
        .collect()
}

/// Inverse of days_from_civil.
pub fn civil_from_days(z: i64) -> Date {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    Date { year: (if m <= 2 { y + 1 } else { y }) as i32, month: m, day: d }
}

pub fn panel_height(event_rows: usize) -> f32 {
    metric::PAD + HEADER_H + WEEKDAY_H + 6.0 * 40.0
        + if event_rows > 0 { metric::GAP + event_rows as f32 * 44.0 } else { 0.0 }
        + metric::PAD
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weekday_known_dates() {
        // 2026-12-24 is a Thursday; 1970-01-01 Thursday; 2000-01-01 Saturday.
        assert_eq!(Date::new(2026, 12, 24).unwrap().weekday(), 4);
        assert_eq!(Date::new(1970, 1, 1).unwrap().weekday(), 4);
        assert_eq!(Date::new(2000, 1, 1).unwrap().weekday(), 6);
        assert_eq!(Date::new(2024, 2, 29).unwrap().weekday(), 4);
    }

    #[test]
    fn civil_roundtrip() {
        for (y, m, d) in [(2026, 12, 24), (2024, 2, 29), (1900, 3, 1), (2100, 1, 1)] {
            assert_eq!(civil_from_days(days_from_civil(y, m, d)), Date::new(y, m, d).unwrap());
        }
        assert!(Date::new(2023, 2, 29).is_none());
        assert!(Date::new(2026, 13, 1).is_none());
    }

    #[test]
    fn add_months_clamps_day() {
        let jan31 = Date::new(2026, 1, 31).unwrap();
        assert_eq!(jan31.add_months(1), Date::new(2026, 2, 28).unwrap());
        assert_eq!(jan31.add_months(-1), Date::new(2025, 12, 31).unwrap());
        assert_eq!(jan31.add_months(13), Date::new(2027, 2, 28).unwrap());
    }

    #[test]
    fn december_2026_grid() {
        let today = Date::new(2026, 12, 24).unwrap();
        let panel = CalendarPanel::new(today, vec![]);
        let grid = month_grid(&panel);
        assert_eq!(grid.len(), 42);
        // Dec 1 2026 is a Tuesday: 2 leading cells (Nov 29, 30).
        assert_eq!(grid[0].date, Date::new(2026, 11, 29).unwrap());
        assert!(!grid[0].in_month);
        assert_eq!(grid[2].date, Date::new(2026, 12, 1).unwrap());
        let today_cell = grid.iter().find(|c| c.is_today).unwrap();
        assert_eq!(today_cell.date, today);
        assert!(today_cell.is_selected);
        assert_eq!(grid.iter().filter(|c| c.in_month).count(), 31);
        // Columns flush: first at PAD, last right edge at width - PAD.
        assert_eq!(grid[0].rect.x, metric::PAD);
        assert!((grid[6].rect.right() - (metric::CALENDAR_WIDTH - metric::PAD)).abs() < 0.01);
        // Day numbers centered: equal cell widths, no overlap.
        for pair in grid.windows(2) {
            assert!((pair[0].rect.w - pair[1].rect.w).abs() < 0.001);
        }
    }

    #[test]
    fn navigation_and_events() {
        let today = Date::new(2026, 12, 24).unwrap();
        let ev = |title: &str, start: Option<u32>| Event {
            title: title.into(),
            date: today,
            start_min: start,
            duration_min: 60,
            color: 0,
        };
        let mut panel = CalendarPanel::new(today, vec![ev("Late", Some(900)), ev("Early", Some(540))]);
        let titles: Vec<&str> = panel.events_on(today).iter().map(|e| e.title.as_str()).collect();
        assert_eq!(titles, ["Early", "Late"]);
        assert!(panel.has_events(today));
        panel.next_month();
        assert_eq!(panel.visible_month.month, 1);
        assert_eq!(panel.visible_month.year, 2027);
        panel.go_today();
        assert_eq!(panel.visible_month, today);
        panel.select(Date::new(2027, 1, 5).unwrap());
        assert_eq!(panel.visible_month.month, 1, "selecting adjacent month follows it");
    }
}
