//! Whether the island should be hidden, slim or normal, and hover dwell.
//! Pure logic; the Win32 side lives in `app.rs`.

use crate::config::{Dodge, Idle, IslandCfg};
use crate::layout::{RectI, SizeClass};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Presence {
    /// Not shown at all (fullscreen app, with `hide_in_fullscreen`).
    Hidden,
    /// A thin line at the top edge (a maximized window is under the island).
    Slim,
    Normal,
}

/// Decides how the island shows given what is on its monitor.
pub fn presence(fullscreen: bool, maximized: bool, cfg: &IslandCfg) -> Presence {
    if fullscreen && cfg.hide_in_fullscreen {
        return Presence::Hidden;
    }
    if (fullscreen || maximized) && cfg.dodge == Dodge::Slim {
        return Presence::Slim;
    }
    Presence::Normal
}

/// Whether the cursor poll runs. Normally only while the island shows; but
/// when it follows the pointer over several screens and a fullscreen app
/// hides it, the poll must go on, or it never sees the pointer reach a free
/// screen and stays hidden.
pub fn needs_poll(paused: bool, presence: Presence, follows_pointer: bool, screens: usize) -> bool {
    !paused && (presence != Presence::Hidden || (follows_pointer && screens > 1))
}

/// The size the island takes while closed; `live` is whether something
/// (music) is going on, and `music_line` keeps the thin line through it.
/// `dots` is whether a Claude session has a dot to show: those need the pill.
pub fn rest_size(presence: Presence, live: bool, idle: Idle, music_line: bool, dots: bool) -> SizeClass {
    if dots && presence != Presence::Slim {
        return SizeClass::Collapsed;
    }
    match (presence, live, idle) {
        (Presence::Slim, _, _) | (_, false, Idle::Line) => SizeClass::Slim,
        (_, true, _) if music_line => SizeClass::Slim,
        (_, false, Idle::Clock) => SizeClass::Idle,
        _ => SizeClass::Collapsed,
    }
}

/// Tracks how long the pointer has rested on the closed island.
#[derive(Default)]
pub struct HoverDwell {
    since: Option<u64>,
    fired: bool,
    /// Set after the island closes: the pointer must leave before it can
    /// open again (otherwise a pointer resting on the closed island would
    /// reopen it straight away, over and over).
    blocked: bool,
}

impl HoverDwell {
    /// Feed the pointer state at `now_ms`; returns true once per stay, when
    /// the pointer has been inside for at least `delay_ms`.
    pub fn update(&mut self, inside: bool, now_ms: u64, delay_ms: u32) -> bool {
        if !inside {
            *self = Self::default();
            return false;
        }
        if self.blocked {
            return false;
        }
        let since = *self.since.get_or_insert(now_ms);
        if !self.fired && now_ms - since >= delay_ms as u64 {
            self.fired = true;
            return true;
        }
        false
    }

    pub fn block_until_leave(&mut self) {
        self.blocked = true;
    }
}

/// The area that counts as "on the island" while it is open: its window
/// plus the strip above it up to the monitor's top edge (where the slim line
/// and the screen edge are), so resting there doesn't close it.
pub fn hover_zone(window: RectI, monitor_top: i32) -> RectI {
    RectI { top: monitor_top.min(window.top), ..window }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg(hide: bool, dodge: Dodge) -> IslandCfg {
        IslandCfg { hide_in_fullscreen: hide, dodge, ..IslandCfg::default() }
    }

    #[test]
    fn fullscreen_hides_when_enabled() {
        assert_eq!(presence(true, false, &cfg(true, Dodge::Slim)), Presence::Hidden);
    }

    #[test]
    fn fullscreen_without_hide_falls_back_to_dodge() {
        assert_eq!(presence(true, false, &cfg(false, Dodge::Slim)), Presence::Slim);
        assert_eq!(presence(true, false, &cfg(false, Dodge::Off)), Presence::Normal);
    }

    #[test]
    fn hidden_by_fullscreen_it_still_watches_the_pointer_when_following_it() {
        assert!(needs_poll(false, Presence::Hidden, true, 2));
        assert!(!needs_poll(false, Presence::Hidden, true, 1));
        assert!(!needs_poll(false, Presence::Hidden, false, 2));
        assert!(!needs_poll(true, Presence::Hidden, true, 2));
        assert!(!needs_poll(true, Presence::Normal, true, 2));
        assert!(needs_poll(false, Presence::Slim, false, 1));
    }

    #[test]
    fn each_screen_decides_for_itself_where_the_pointer_is() {
        use crate::config::FollowMode;
        use crate::monitors::{MonitorInfo, pick_monitor};
        let screen = |id: &str, left, primary| MonitorInfo {
            id: id.into(),
            rect: RectI { left, top: 0, right: left + 1920, bottom: 1080 },
            scale: 1.0,
            primary,
        };
        let screens = [screen("1", 0, true), screen("2", 1920, false)];
        // A game fills screen 2 only.
        let fullscreen = |id: &str| id == "2";
        let c = cfg(true, Dodge::Slim);
        let at = |pointer: &str| {
            let m = pick_monitor(FollowMode::Follow, None, Some(pointer), &screens).unwrap();
            (m.id.clone(), presence(fullscreen(&m.id), false, &c))
        };
        assert_eq!(at("2"), ("2".into(), Presence::Hidden));
        assert_eq!(at("1"), ("1".into(), Presence::Normal));
    }

    #[test]
    fn with_nothing_going_on_the_empty_pill_goes() {
        assert_eq!(rest_size(Presence::Normal, false, Idle::Clock, false, false), SizeClass::Idle);
        assert_eq!(rest_size(Presence::Normal, false, Idle::Line, false, false), SizeClass::Slim);
        assert_eq!(rest_size(Presence::Normal, false, Idle::Pill, false, false), SizeClass::Collapsed);
        assert_eq!(rest_size(Presence::Normal, true, Idle::Line, false, false), SizeClass::Collapsed);
        assert_eq!(rest_size(Presence::Slim, true, Idle::Clock, false, false), SizeClass::Slim);
    }

    #[test]
    fn music_can_keep_the_thin_line() {
        assert_eq!(rest_size(Presence::Normal, true, Idle::Line, true, false), SizeClass::Slim);
        assert_eq!(rest_size(Presence::Normal, true, Idle::Clock, true, false), SizeClass::Slim);
        // Without music the idle choice still decides.
        assert_eq!(rest_size(Presence::Normal, false, Idle::Clock, true, false), SizeClass::Idle);
        assert_eq!(rest_size(Presence::Normal, true, Idle::Line, false, false), SizeClass::Collapsed);
    }

    #[test]
    fn claude_dots_bring_the_pill_back() {
        assert_eq!(rest_size(Presence::Normal, false, Idle::Clock, false, true), SizeClass::Collapsed);
        assert_eq!(rest_size(Presence::Normal, false, Idle::Line, false, true), SizeClass::Collapsed);
        assert_eq!(rest_size(Presence::Normal, true, Idle::Line, true, true), SizeClass::Collapsed);
        // Dodging a maximized window still wins: the line shows them.
        assert_eq!(rest_size(Presence::Slim, false, Idle::Clock, false, true), SizeClass::Slim);
    }

    #[test]
    fn maximized_goes_slim_unless_dodge_off() {
        assert_eq!(presence(false, true, &cfg(true, Dodge::Slim)), Presence::Slim);
        assert_eq!(presence(false, true, &cfg(true, Dodge::Off)), Presence::Normal);
        assert_eq!(presence(false, false, &cfg(true, Dodge::Slim)), Presence::Normal);
    }

    #[test]
    fn dwell_fires_once_after_delay_and_resets_on_leave() {
        let mut d = HoverDwell::default();
        assert!(!d.update(true, 1000, 250));
        assert!(!d.update(true, 1200, 250));
        assert!(d.update(true, 1250, 250));
        assert!(!d.update(true, 1400, 250), "fires once per stay");
        assert!(!d.update(false, 1500, 250));
        assert!(!d.update(true, 1600, 250));
        assert!(d.update(true, 1850, 250));
    }

    #[test]
    fn blocked_dwell_needs_a_leave_before_firing_again() {
        let mut d = HoverDwell::default();
        d.block_until_leave();
        assert!(!d.update(true, 0, 0));
        assert!(!d.update(true, 1000, 250), "still blocked while the pointer never left");
        assert!(!d.update(false, 1100, 250));
        assert!(!d.update(true, 1200, 250));
        assert!(d.update(true, 1450, 250));
    }

    #[test]
    fn hover_zone_reaches_the_monitor_top() {
        let w = RectI { left: 600, top: 10, right: 1300, bottom: 335 };
        let z = hover_zone(w, 0);
        assert_eq!(z, RectI { left: 600, top: 0, right: 1300, bottom: 335 });
        assert!(z.contains(900, 3), "pointer on the slim line counts as inside the open island");
    }

    #[test]
    fn zero_delay_fires_immediately() {
        let mut d = HoverDwell::default();
        assert!(d.update(true, 5, 0));
    }
}
