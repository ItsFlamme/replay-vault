//! "Remind me in a game when instant replay is off" (General, on by default): one popup when a game
//! is in front and nothing is being kept, so it isn't first noticed when a save does nothing.
//! Looked at by auto-pause's thread (`autopause::start`) with its own check for a game: only the
//! window in front and its title, never the game's process.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::toast::Kind;

/// Whether clips are being kept, as the recorder thread sees it.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Standing {
    /// No recorder was asked for yet: setup isn't done, or OBS isn't there.
    Unset,
    On,
    /// Off for now: the recorder is starting or restarting, or replay is being turned on.
    Starting,
    /// Auto-pause paused it, and turns it on again by itself.
    Paused,
    /// The user turned it off.
    Off,
    /// The recorder isn't running, and doesn't come back by itself either.
    NotRunning,
    /// The recorder runs but didn't turn it on. The recorder thread shows a popup of its own then.
    Stuck,
}

/// How long the recorder may be out of reach before it counts as not running: a start or a restart
/// takes a few seconds, and one that died is started again within half a minute.
const START_WITHIN: Duration = Duration::from_secs(60);

/// What the recorder thread knows, for `Standing::of`.
pub struct Seen {
    pub connected: bool,
    /// How long it hasn't been, since it was last started by the app or lost.
    pub down: Duration,
    /// The replay buffer runs; it's to run; auto-pause paused it.
    pub buffer: bool,
    pub want: bool,
    pub paused: bool,
    /// The watchdog gave up turning it on, and said so.
    pub gave_up: bool,
}

impl Standing {
    pub fn of(s: &Seen) -> Standing {
        match s {
            Seen { connected: false, down, .. } if *down < START_WITHIN => Standing::Starting,
            Seen { connected: false, .. } => Standing::NotRunning,
            Seen { buffer: true, .. } => Standing::On,
            Seen { want: false, paused: true, .. } => Standing::Paused,
            Seen { want: false, .. } => Standing::Off,
            Seen { gave_up: true, .. } => Standing::Stuck,
            _ => Standing::Starting,
        }
    }

    fn failed(self) -> bool {
        matches!(self, Standing::NotRunning | Standing::Stuck)
    }
}

static NOW: Mutex<(Standing, bool)> = Mutex::new((Standing::Unset, false));

/// The recorder thread says how it stands, and whether replay is to be on (`want`).
pub fn stands(now: Standing, want: bool) {
    *NOW.lock().unwrap_or_else(|e| e.into_inner()) = (now, want);
}

/// Replay is to be on, whether it is or not.
pub fn wanted() -> bool {
    NOW.lock().unwrap_or_else(|e| e.into_inner()).1
}

/// How it stands now. Without a recorder although setup is done, OBS is what's missing.
pub fn standing(setup_done: bool) -> Standing {
    // What the recorder thread last said is from before the PC slept.
    if crate::sleep::waking() {
        return Standing::Starting;
    }
    match NOW.lock().unwrap_or_else(|e| e.into_inner()).0 {
        Standing::Unset if setup_done && crate::obs_install::find().is_none() => Standing::NotRunning,
        now => now,
    }
}

/// The window in front, when it isn't Windows' own or this app's.
#[derive(Clone, Debug, PartialEq)]
pub struct Front {
    pub window: isize,
    /// The name its clips would get (`clips::folder_name_from_title`).
    pub name: String,
}

/// How long a game stays in front before the popup: auto-pause and a recorder that's just coming
/// back get their time, and a window only passed on the way to another isn't told.
const SETTLE: Duration = Duration::from_secs(10);
/// A game that closed and is back within this is still the same session (a crash, a rejoin, or it
/// made a new window).
const AWAY: Duration = Duration::from_secs(600);

/// A game's session: from when it's first in front until its window is gone for `AWAY`.
struct Game {
    front: Front,
    seen: Instant,
    /// The user knows that replay is off, or that it failed (or wouldn't care: they turned it off).
    told_off: bool,
    told_failed: bool,
    /// They turned it off in this game, and it hasn't been on or asked for since: a failure takes nothing
    /// from them.
    by_hand: bool,
}

/// What's remembered between looks, while the app runs.
#[derive(Default)]
pub struct Reminder {
    games: Vec<Game>,
    /// How it last stood, but for `Starting`, which is on the way to something.
    was: Option<Standing>,
    /// Replay was to be on at the last look.
    wanted: bool,
    /// The window in front and since when replay hasn't been running with it there.
    since: Option<(isize, Instant)>,
}

impl Reminder {
    /// One look, with the game in front (None: no game), whether replay is to be on (`want`) and `open`
    /// telling whether a window still exists. What to tell the user now, if anything: once a session
    /// that replay is off, and once that it failed.
    pub fn look(&mut self, game: Option<Front>, now: Standing, want: bool, open: impl Fn(isize) -> bool, at: Instant) -> Option<Standing> {
        self.games.retain(|g| open(g.front.window) || at.saturating_duration_since(g.seen) < AWAY);
        let was = self.was;
        if now != Standing::Starting && self.was.replace(now) != Some(now) {
            // Turned off with the game open, also from the app or the tray: the user knows. The
            // recorder thread's own popup just said the other.
            let by_hand = now == Standing::Off && matches!(was, Some(Standing::On | Standing::Paused));
            for g in &mut self.games {
                g.told_off |= now == Standing::Off;
                g.told_failed |= now == Standing::Stuck;
                g.by_hand = by_hand || (g.by_hand && now != Standing::On);
            }
        }
        // Asked for again, it's missed when it doesn't come, also before it was ever on. Turned off again
        // before it came on, it isn't. (After auto-pause, a game in front asks for it again.)
        if want || (self.wanted && !now.failed()) {
            self.games.iter_mut().for_each(|g| g.by_hand = !want);
        }
        self.wanted = want;
        let Some(front) = game else {
            self.since = None;
            return None;
        };
        let window = front.window;
        let same = |g: &Game| g.front.window == window || (g.front.name == front.name && front.name != "Desktop");
        let at_game = self.games.iter().position(same).unwrap_or_else(|| {
            self.games.push(Game { front: front.clone(), seen: at, told_off: false, told_failed: false, by_hand: false });
            self.games.len() - 1
        });
        let game = &mut self.games[at_game];
        (game.front, game.seen) = (front, at);
        if now != Standing::Off && !now.failed() {
            self.since = None;
            return None;
        }
        let since = match self.since {
            Some((w, since)) if w == window => since,
            _ => at,
        };
        self.since = Some((window, since));
        if at.saturating_duration_since(since) < SETTLE || game.told_failed || game.by_hand || (game.told_off && !now.failed()) {
            return None;
        }
        (game.told_off, game.told_failed) = (true, now.failed());
        Some(now)
    }
}

/// The popup for `now`, with the `key` that turns replay on (empty: none set).
pub fn popup(now: Standing, key: &str, obs_missing: bool) -> (Kind, &'static str, String) {
    let detail = match now {
        Standing::NotRunning if obs_missing => "OBS is missing. Open Replay Vault".into(),
        Standing::NotRunning => "The recorder isn't running. Open Replay Vault".into(),
        Standing::Stuck => "It didn't start. Open Replay Vault to see why".into(),
        _ if key.is_empty() => "Turn it on in Replay Vault".into(),
        _ => format!("Press {key} to turn it on"),
    };
    (if now.failed() { Kind::Warning } else { Kind::Info }, "Instant replay is off", detail)
}

#[cfg(test)]
mod tests {
    use super::*;
    use Standing::*;

    fn front(window: isize, name: &str) -> Option<Front> {
        Some(Front { window, name: name.into() })
    }

    /// `r` looked at every 5 s from `from` to `to` with the same things to see; what it told.
    fn told(r: &mut Reminder, t0: Instant, when: (u64, u64), game: Option<Front>, now: Standing) -> Vec<Standing> {
        told_wanting(r, t0, when, game, now, now == On)
    }

    fn told_wanting(r: &mut Reminder, t0: Instant, (from, to): (u64, u64), game: Option<Front>, now: Standing, want: bool) -> Vec<Standing> {
        (from..=to).step_by(5).filter_map(|s| r.look(game.clone(), now, want, |_| true, t0 + Duration::from_secs(s))).collect()
    }

    #[test]
    fn how_it_stands() {
        let seen = |connected, down, buffer, want| Seen { connected, down: Duration::from_secs(down), buffer, want, paused: false, gave_up: false };
        assert_eq!(Standing::of(&seen(false, 5, false, true)), Starting);
        assert_eq!(Standing::of(&seen(false, 59, false, false)), Starting, "restarting, whatever it does after");
        assert_eq!(Standing::of(&seen(false, 60, false, true)), NotRunning);
        assert_eq!(Standing::of(&seen(false, 60, false, false)), NotRunning, "the key couldn't turn it on");
        assert_eq!(Standing::of(&seen(true, 0, true, true)), On);
        assert_eq!(Standing::of(&seen(true, 0, false, true)), Starting, "just asked for, or the watchdog is on it");
        assert_eq!(Standing::of(&seen(true, 0, false, false)), Off);
        assert_eq!(Standing::of(&Seen { paused: true, ..seen(true, 0, false, false) }), Paused);
        assert_eq!(Standing::of(&Seen { paused: true, ..seen(true, 0, false, true) }), Starting, "a game opened: it's coming back");
        assert_eq!(Standing::of(&Seen { gave_up: true, ..seen(true, 0, false, true) }), Stuck);
    }

    /// Off before the game opened: told once, 10 s in, and not again on alt-tab, in a menu whose
    /// window has another title, or when the game made a new window.
    #[test]
    fn off_is_told_once_a_session() {
        let (t0, mut r) = (Instant::now(), Reminder::default());
        assert_eq!(told(&mut r, t0, (0, 60), None, Off), [], "no game");
        assert_eq!(told(&mut r, t0, (65, 70), front(1, "Halo"), Off), [], "just opened");
        assert_eq!(told(&mut r, t0, (75, 300), front(1, "Halo"), Off), [Off]);
        for i in 0..5 {
            let from = 300 + i * 100;
            assert_eq!(told(&mut r, t0, (from, from + 40), None, Off), []);
            assert_eq!(told(&mut r, t0, (from + 45, from + 95), front(1, "Halo - Menu"), Off), []);
        }
        assert_eq!(told(&mut r, t0, (900, 1000), front(2, "Halo - Menu"), Off), [], "a new window, the same game");
        assert_eq!(told(&mut r, t0, (1005, 1100), front(3, "Portal"), Off), [Off], "another game");
        assert_eq!(told(&mut r, t0, (1105, 1200), front(2, "Halo - Menu"), Off), [], "back to the first, still open");
    }

    /// A game closed for 10 minutes is a new session when it's back; one still open never is.
    #[test]
    fn a_session_ends_with_the_game() {
        let (t0, mut r) = (Instant::now(), Reminder::default());
        let s = |s| t0 + Duration::from_secs(s);
        assert_eq!(told(&mut r, t0, (0, 20), front(1, "Halo"), Off), [Off]);
        assert_eq!(r.look(None, Off, false, |_| true, s(9000)), None);
        assert_eq!(told(&mut r, t0, (9005, 9050), front(1, "Halo"), Off), [], "open in the background all along");
        assert_eq!(r.look(None, Off, false, |_| false, s(9100)), None);
        assert_eq!(told(&mut r, t0, (9105, 9150), front(2, "Halo"), Off), [], "back after a crash");
        assert_eq!(r.look(None, Off, false, |_| false, s(9150 + 601)), None);
        assert_eq!(told(&mut r, t0, (9800, 9850), front(3, "Halo"), Off), [Off]);
    }

    /// Turned off by hand while the game is open, in it or after an alt-tab to the app: the user
    /// knows. The next game is told, once.
    #[test]
    fn turned_off_during_a_game_is_known() {
        for from_the_app in [false, true] {
            let (t0, mut r) = (Instant::now(), Reminder::default());
            assert_eq!(told(&mut r, t0, (0, 60), front(1, "Halo"), On), []);
            if from_the_app {
                assert_eq!(told(&mut r, t0, (65, 100), None, Off), []);
            }
            assert_eq!(told(&mut r, t0, (105, 200), front(1, "Halo"), Off), [], "{from_the_app}");
            assert_eq!(told(&mut r, t0, (205, 240), front(1, "Halo"), Starting), [], "settings saved: a restart");
            assert_eq!(told(&mut r, t0, (245, 300), front(1, "Halo"), Off), [], "still off by hand");
            assert_eq!(told(&mut r, t0, (305, 400), front(2, "Portal"), Off), [Off]);
        }
    }

    /// Turned off by hand in this game, a recorder that fails later isn't told in it either. In the next
    /// game it is.
    #[test]
    fn turned_off_by_hand_is_quiet_about_a_failure() {
        for failure in [NotRunning, Stuck] {
            let (t0, mut r) = (Instant::now(), Reminder::default());
            assert_eq!(told(&mut r, t0, (0, 60), front(1, "Halo"), On), []);
            assert_eq!(told(&mut r, t0, (65, 100), front(1, "Halo"), Off), []);
            assert_eq!(told(&mut r, t0, (105, 150), front(1, "Halo"), Starting), []);
            assert_eq!(told(&mut r, t0, (155, 300), front(1, "Halo"), failure), [], "{failure:?}");
            assert_eq!(told(&mut r, t0, (305, 400), front(2, "Portal"), failure), [failure]);
        }
        // Off since before the game: a failure is news.
        let (t0, mut r) = (Instant::now(), Reminder::default());
        assert_eq!(told(&mut r, t0, (0, 5), front(1, "Halo"), Off), []);
        assert_eq!(told(&mut r, t0, (10, 100), front(1, "Halo"), NotRunning), [NotRunning]);
    }

    /// Turned on again in that game, a recorder that fails after is told: once, as ever.
    #[test]
    fn turned_on_again_a_failure_is_told() {
        let (t0, mut r) = (Instant::now(), Reminder::default());
        for (from, now) in [(0, On), (65, Off), (105, Starting), (125, On)] {
            assert_eq!(told(&mut r, t0, (from, from + 15), front(1, "Halo"), now), []);
        }
        assert_eq!(told(&mut r, t0, (145, 300), front(1, "Halo"), NotRunning), [NotRunning]);
        // That one was told: on and off once more doesn't have it told again.
        assert_eq!(told(&mut r, t0, (305, 320), front(1, "Halo"), On), []);
        assert_eq!(told(&mut r, t0, (325, 400), front(1, "Halo"), NotRunning), []);
    }

    /// Turned off in that game and asked for again, a recorder that fails before it's on is told, also
    /// when it had failed before they asked.
    #[test]
    fn asked_for_again_a_failure_is_told() {
        for before in [Starting, NotRunning] {
            let (t0, mut r) = (Instant::now(), Reminder::default());
            assert_eq!(told(&mut r, t0, (0, 60), front(1, "Halo"), On), []);
            assert_eq!(told(&mut r, t0, (65, 100), front(1, "Halo"), Off), []);
            assert_eq!(told(&mut r, t0, (105, 150), front(1, "Halo"), before), [], "{before:?}");
            assert_eq!(told_wanting(&mut r, t0, (155, 160), front(1, "Halo"), Starting, true), [], "{before:?}");
            assert_eq!(told_wanting(&mut r, t0, (165, 300), front(1, "Halo"), NotRunning, true), [NotRunning], "{before:?}");
        }
    }

    /// Turned off in that game, asked for again and turned off before it came on: a failure after that
    /// isn't told in it. In the next game it is. Paused by auto-pause and back on its way, it still is.
    #[test]
    fn turned_off_before_it_came_on_is_quiet_about_a_failure() {
        for failure in [NotRunning, Stuck] {
            let (t0, mut r) = (Instant::now(), Reminder::default());
            assert_eq!(told(&mut r, t0, (0, 60), front(1, "Halo"), On), []);
            assert_eq!(told(&mut r, t0, (65, 100), front(1, "Halo"), Off), []);
            assert_eq!(told_wanting(&mut r, t0, (105, 120), front(1, "Halo"), Starting, true), []);
            assert_eq!(told(&mut r, t0, (125, 150), front(1, "Halo"), Starting), []);
            assert_eq!(told(&mut r, t0, (155, 300), front(1, "Halo"), failure), [], "{failure:?}");
            assert_eq!(told(&mut r, t0, (305, 400), front(2, "Portal"), failure), [failure]);
        }
        let (t0, mut r) = (Instant::now(), Reminder::default());
        assert_eq!(told(&mut r, t0, (0, 60), front(1, "Halo"), On), []);
        assert_eq!(told(&mut r, t0, (65, 100), None, Paused), []);
        assert_eq!(told_wanting(&mut r, t0, (105, 160), front(1, "Halo"), Starting, true), []);
        assert_eq!(told_wanting(&mut r, t0, (165, 300), front(1, "Halo"), NotRunning, true), [NotRunning]);
    }

    /// Nothing while the recorder starts or auto-pause is about to turn replay on, however long, and
    /// the 10 s start only after.
    #[test]
    fn whats_coming_back_isnt_told() {
        for on_its_way in [Starting, Paused, On, Unset] {
            let (t0, mut r) = (Instant::now(), Reminder::default());
            assert_eq!(told(&mut r, t0, (0, 100), front(1, "Halo"), on_its_way), [], "{on_its_way:?}");
            assert_eq!(told(&mut r, t0, (105, 110), front(1, "Halo"), NotRunning), []);
            assert_eq!(told(&mut r, t0, (115, 200), front(1, "Halo"), NotRunning), [NotRunning]);
        }
    }

    /// A failure is told once, also after the game was told replay is off, and not when the recorder
    /// thread just said so with the game open. After it, "off" is nothing new.
    #[test]
    fn a_failure_is_told_once() {
        let (t0, mut r) = (Instant::now(), Reminder::default());
        assert_eq!(told(&mut r, t0, (0, 50), front(1, "Halo"), Off), [Off]);
        assert_eq!(told(&mut r, t0, (55, 100), front(1, "Halo"), NotRunning), [NotRunning]);
        assert_eq!(told(&mut r, t0, (105, 150), front(1, "Halo"), Stuck), []);
        assert_eq!(told(&mut r, t0, (155, 200), front(1, "Halo"), Off), []);
        let mut r = Reminder::default();
        assert_eq!(told(&mut r, t0, (0, 50), front(1, "Halo"), Starting), []);
        assert_eq!(told(&mut r, t0, (55, 100), front(1, "Halo"), Stuck), [], "its own popup said so");
        assert_eq!(told(&mut r, t0, (105, 150), front(2, "Portal"), Stuck), [Stuck], "this one opened after");
    }

    #[test]
    fn popup_words() {
        assert_eq!(popup(Off, "Alt+Shift+F11", false).2, "Press Alt+Shift+F11 to turn it on");
        assert_eq!(popup(Off, "", false).2, "Turn it on in Replay Vault");
        assert!(popup(NotRunning, "Alt+X", true).2.starts_with("OBS is missing"));
        assert!(popup(NotRunning, "Alt+X", false).2.starts_with("The recorder isn't running"));
        assert!(popup(Off, "", false).0 == Kind::Info && popup(Stuck, "", false).0 == Kind::Warning);
    }
}
