//! Whether a clip just saved has a picture at all, and what likely went wrong when it's black. Only
//! black is told: a frozen picture looks the same as a paused game, a menu or a still desktop.

use std::path::Path;
use std::sync::Mutex;

use crate::config::Config;
use crate::display::{self, Monitor};
use crate::{autopause, media, recorder};

/// Shorter clips are never called black: a loading screen can be all of one.
const MIN_SECS: f64 = 15.0;

/// What the running recorder films.
#[derive(Clone, Default)]
struct Source {
    game_capture: bool,
    monitor_id: String,
    follow_mouse: bool,
}

static SOURCE: Mutex<Option<Source>> = Mutex::new(None);

/// The recorder starts with these settings, maybe changed for a black clip: the next one is told again.
pub fn recording_with(cfg: &Config) {
    tell_again();
    *SOURCE.lock().unwrap() = Some(Source { game_capture: cfg.capture == "game", monitor_id: recorder::chosen_monitor(cfg).map(|m| m.id).unwrap_or_default(), follow_mouse: cfg.follows_mouse() });
}

/// The game in front as a clip was saved.
#[derive(Clone, Copy)]
pub struct Game {
    /// It has the screen to itself (exclusive fullscreen), as Windows says.
    exclusive: bool,
    /// The middle of its window on the desktop.
    at: (i32, i32),
}

/// The game in front now, if one is (`autopause::game_in_front`).
pub fn game_now(folder: &Path) -> Option<Game> {
    use windows::Win32::UI::Shell::{QUNS_RUNNING_D3D_FULL_SCREEN, SHQueryUserNotificationState};
    use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;
    if !autopause::game_in_front(folder) {
        return None;
    }
    let mut r = Default::default();
    unsafe { GetWindowRect(crate::overlay::window_in_front(), &mut r) }.ok()?;
    let exclusive = unsafe { SHQueryUserNotificationState() }.is_ok_and(|s| s == QUNS_RUNNING_D3D_FULL_SCREEN);
    Some(Game { exclusive, at: ((r.left + r.right) / 2, (r.top + r.bottom) / 2) })
}

/// Where to look in a clip `secs` long, in seconds: nine places from a tenth in to a tenth before
/// the end, the middle first, as one place with a picture settles it.
fn spots(secs: f64) -> [f64; 9] {
    [5, 1, 9, 3, 7, 2, 4, 6, 8].map(|i| secs * i as f64 / 10.0)
}

/// Whether the clip at `path` is black all through; None when there's no telling: a short one with no
/// picture found.
fn is_black(path: &Path) -> anyhow::Result<Option<bool>> {
    let secs = media::duration(path)?;
    let black = media::all_black(path, &spots(secs));
    if secs < MIN_SECS { Ok(black.ok().filter(|black| !black)) } else { black.map(Some) }
}

/// The likely reason for a black clip recorded from `source`, with `game` in front, and what to try.
fn advice(source: &Source, monitors: &[Monitor], game: Option<Game>) -> String {
    let recorded = monitors.iter().find(|m| m.id == source.monitor_id);
    let on = game.and_then(|g| display::at(monitors, g.at.0, g.at.1));
    let hdr = monitors.iter().any(|m| m.hdr.is_some() && (source.follow_mouse || m.id == source.monitor_id));
    if let (Some(recorded), Some(on), false) = (recorded, on, source.follow_mouse)
        && recorded.id != on.id
    {
        return format!("The game was on another monitor than the one that's recorded. Recorded: {}. The game: {}. Pick that one as the monitor under More options here and Save.", recorded.label(), on.label());
    }
    match game {
        Some(g) if g.exclusive => "The game likely had the screen to itself (exclusive fullscreen), which often can't be recorded. In the game's display settings, pick borderless or windowed fullscreen.".into(),
        // The desktop is recorded under it, so it's only this when the game was what's in front there.
        Some(_) if source.game_capture => "Game capture likely got no picture from the game; some games and anti-cheats block it. Under More options here, set Mode to Desktop and Save.".into(),
        Some(_) if hdr => "HDR is on for the recorded monitor, which can keep a game out of recordings. Pick borderless in the game's display settings, or turn HDR off in the game or in Windows.".into(),
        Some(_) => "The recorder likely lost the screen. Use Restart recorder on Help. If it happens again, pick borderless in the game's display settings.".into(),
        None => "Protected video, like films in a browser or a streaming app, is always black in recordings, and so is a screen that's off. If it was neither, use Restart recorder on Help.".into(),
    }
}

/// What to do about a clip that was looked at.
#[derive(PartialEq, Debug)]
pub enum News {
    /// Black, for the likely reason and with what to try given here: tell the user.
    Black(String),
    /// The clip has a picture, so a note about an earlier black one can go.
    Back,
}

/// The advice for the last black clip, until one has a picture or `tell_again`.
static TOLD: Mutex<Option<String>> = Mutex::new(None);

/// The next black clip is told, also with the same advice as the last.
pub fn tell_again() {
    *TOLD.lock().unwrap() = None;
}

/// What's new about a clip that's `black` (with its advice) or has a picture, given what was `told`
/// last: black clips one after another with the same advice are told once.
fn news(told: &mut Option<String>, black: Option<String>) -> Option<News> {
    match black {
        Some(why) if told.as_ref() == Some(&why) => None,
        Some(why) => {
            *told = Some(why.clone());
            Some(News::Black(why))
        }
        None => {
            *told = None;
            Some(News::Back)
        }
    }
}

/// Looks at the clip at `path`, saved with `game` in front. One clip at a time, whoever asks. The
/// file is only open while its few frames are read, and can be renamed or deleted meanwhile.
pub fn look(path: &Path, game: Option<Game>) -> Option<News> {
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let black = match is_black(path) {
        Ok(black) => black?,
        Err(e) => {
            crate::log::write(&format!("Couldn't look at a clip's picture: {e:#} ({})", path.display()));
            return None;
        }
    };
    let why = black.then(|| {
        let why = advice(&SOURCE.lock().unwrap().clone().unwrap_or_default(), &display::list(), game);
        crate::log::write(&format!("A saved clip is black: {} ({why})", path.display()));
        why
    });
    news(&mut TOLD.lock().unwrap(), why)
}

#[cfg(test)]
mod tests {
    use super::*;
    use media::tests::{Scene, synth_scene};

    fn monitor(id: &str, x: i32, hdr: Option<u32>) -> Monitor {
        Monitor { id: id.into(), width: 1920, height: 1080, hz: 60, x, y: 0, primary: x == 0, hdr, name: id.into() }
    }

    /// The advice goes by what's most likely: a game on the monitor that isn't recorded, exclusive
    /// fullscreen, game capture, HDR, then the recorder itself; without a game, protected video.
    #[test]
    fn advice_by_what_is_known() {
        let both = |hdr| [monitor("Left", 0, hdr), monitor("Right", 1920, None)];
        let source = |game_capture, follow_mouse| Source { game_capture, monitor_id: "Left".into(), follow_mouse };
        let game = |x, exclusive| Some(Game { exclusive, at: (x, 500) });
        let desktop = source(false, false);
        for (want, got) in [
            ("set Mode to Desktop", advice(&source(true, false), &both(Some(200)), game(500, false))),
            ("The game: Right", advice(&source(true, false), &both(None), game(2000, false))),
            ("exclusive fullscreen", advice(&source(true, false), &both(None), game(500, true))),
            ("Protected video", advice(&source(true, false), &both(None), None)),
            ("The game: Right", advice(&desktop, &both(Some(200)), game(2000, true))),
            ("exclusive fullscreen", advice(&desktop, &both(Some(200)), game(500, true))),
            ("exclusive fullscreen", advice(&source(false, true), &both(None), game(2000, true))),
            ("HDR is on", advice(&desktop, &both(Some(200)), game(500, false))),
            ("lost the screen", advice(&desktop, &both(None), game(500, false))),
            ("lost the screen", advice(&desktop, &[], game(500, false))),
            ("Protected video", advice(&desktop, &both(Some(200)), None)),
        ] {
            assert!(got.contains(want), "{want}: {got}");
        }
    }

    /// Black clips in a row are told once, again when the advice is another, and again after a clip
    /// with a picture. That one always says so, as the note can be from before the recorder started.
    #[test]
    fn told_once() {
        let mut told = None;
        let mut next = |why: Option<&str>| news(&mut told, why.map(String::from));
        assert_eq!(next(None), Some(News::Back));
        assert_eq!(next(Some("a")), Some(News::Black("a".into())));
        assert_eq!(next(Some("a")), None);
        assert_eq!(next(Some("b")), Some(News::Black("b".into())));
        assert_eq!(next(None), Some(News::Back));
        assert_eq!(next(Some("b")), Some(News::Black("b".into())));
    }

    /// The next black clip is told again once the recorder starts with settings, as the advice may have
    /// been tried, and after Dismiss.
    #[test]
    fn told_again_after_a_try() {
        use egui_kittest::kittest::Queryable;
        *TOLD.lock().unwrap() = Some("why".into());
        recording_with(&Config::default());
        assert_eq!(*TOLD.lock().unwrap(), None);
        let mut h = crate::testing::page(|app| app.black_clip = Some("why".into()), |ui, app| app.black_note(ui));
        *TOLD.lock().unwrap() = Some("why".into());
        h.run_steps(2);
        h.get_by_label(&crate::icon::CANCEL.to_string()).click();
        h.run_steps(2);
        assert!(h.state().black_clip.is_none() && TOLD.lock().unwrap().is_none());
    }

    #[test]
    fn spots_are_all_over_the_clip() {
        let s = spots(30.0);
        assert_eq!((s.len(), s[0]), (9, 15.0));
        assert!(s.iter().all(|s| (3.0..=27.0).contains(s)));
    }

    /// Only a clip that's black all through is: with a little sound or none, and with a picture for
    /// just its first second. Not one with dark noise, a dim still, a black loading screen with a
    /// small light in a corner, a still desktop, a normal clip, one black for its first half or up to
    /// the last fifth, or one that's cut off or damaged. A short one is never called black, but one with a
    /// picture has it. Made-up clips, 640x360.
    #[test]
    fn only_black_is_black() {
        let dir = std::env::temp_dir().join(format!("instant-replay-black-{}", crate::config::random_hex()));
        std::fs::create_dir_all(&dir).unwrap();
        let make = |name: &str, secs, scene: Scene| {
            let p = dir.join(format!("{name}.mp4"));
            synth_scene(&p, (640, 360), secs, 10, name == "black", scene);
            p
        };
        // Brightness and colour of a pixel at (x, y) of frame `f`, ten a second.
        let noise = |f: usize, x: usize, y: usize| ((f * 7919 + x * 31 + y * 17) ^ (x * y + f)) % 7;
        let cases: [(&str, u32, Scene, Option<bool>); 12] = [
            ("black", 20, &|_, _, _| (16, 128), Some(true)),
            ("first second", 30, &|f, _, _| (if f < 10 { 120 } else { 16 }, 128), Some(true)),
            ("dark noise", 20, &|f, x, y| (16 + noise(f, x, y) as u8, 128), Some(false)),
            ("dim still", 20, &|_, _, _| (22, 128), Some(false)),
            ("dark blue", 20, &|_, _, _| (18, 140), Some(false)),
            ("loading", 20, &|f, x, y| (if x > 600 && y > 330 && (x + f * 4) % 40 < 20 { 180 } else { 16 }, 128), Some(false)),
            ("still desktop", 20, &|_, x, y| (if y > 340 { 60 } else { 90 + (x / 80) as u8 }, 120), Some(false)),
            ("normal", 20, &|f, x, y| (40 + ((x + y + f * 8) % 160) as u8, 128), Some(false)),
            ("black at first", 20, &|f, _, _| (if f < 100 { 16 } else { 90 }, 128), Some(false)),
            ("lit at the end", 20, &|f, _, _| (if f < 160 { 16 } else { 90 }, 128), Some(false)),
            ("short", 10, &|_, _, _| (16, 128), None),
            ("short with a picture", 10, &|_, _, _| (90, 128), Some(false)),
        ];
        for (name, secs, scene, want) in cases {
            assert_eq!(is_black(&make(name, secs, scene)).unwrap(), want, "{name}");
        }
        let whole = std::fs::read(dir.join("black.mp4")).unwrap();
        let bad = dir.join("bad.mp4");
        let mut holed = whole.clone();
        let at = holed.windows(4).position(|w| w == b"mdat").unwrap() + 4;
        let end = holed.windows(4).position(|w| w == b"moov").filter(|&m| m > at).unwrap_or(holed.len()) - 4;
        holed[at + 200..end].fill(0x5a);
        for (what, bytes) in [("cut off", &whole[..whole.len() / 2]), ("holed", &holed), ("junk", &b"not a video"[..])] {
            std::fs::write(&bad, bytes).unwrap();
            assert_ne!(is_black(&bad).ok().flatten(), Some(true), "{what}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A clip can be renamed and deleted while it's looked at.
    #[test]
    fn a_clip_being_looked_at_isnt_held() {
        let dir = std::env::temp_dir().join(format!("instant-replay-black-held-{}", crate::config::random_hex()));
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b) = (dir.join("a.mp4"), dir.join("b.mp4"));
        synth_scene(&a, (640, 360), 20, 10, false, &|_, _, _| (16, 128));
        let mut n = 0;
        let black = media::all_black_with(&a, &spots(20.0), &mut || {
            n += 1;
            match n {
                2 => std::fs::rename(&a, &b).unwrap(),
                4 => std::fs::remove_file(&b).unwrap(),
                _ => {}
            }
        });
        assert!(black.unwrap() && n > 4 && !a.exists() && !b.exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// What looking at a clip costs, in time and in all of the app's CPU time, for made-up 30 s clips
    /// at 60 fps. Run on demand: cargo test --release black_cost -- --ignored --nocapture
    #[test]
    #[ignore]
    fn black_cost() {
        use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
        let cpu = || {
            let (mut a, mut b, mut kernel, mut user) = Default::default();
            unsafe { GetProcessTimes(GetCurrentProcess(), &mut a, &mut b, &mut kernel, &mut user) }.unwrap();
            [kernel, user].map(|t| ((t.dwHighDateTime as u64) << 32 | t.dwLowDateTime as u64) as f64 / 1e4).iter().sum::<f64>()
        };
        let p = std::env::temp_dir().join("instant-replay-black-cost.mp4");
        for size in [(1920, 1080), (2560, 1440), (3840, 2160)] {
            let scenes: [(&str, Scene); 2] = [("normal", &|f, x, y| (40 + ((x + y + f * 8) % 160) as u8, 128)), ("black", &|_, _, _| (16, 128))];
            for (name, scene) in scenes {
                synth_scene(&p, size, 30, 60, false, scene);
                for _ in 0..3 {
                    let (t, c) = (std::time::Instant::now(), cpu());
                    let black = is_black(&p).unwrap();
                    println!("{size:?} {name}: {:.0} ms, {:.0} ms of CPU, {black:?}", t.elapsed().as_secs_f64() * 1e3, cpu() - c);
                }
            }
        }
        let _ = std::fs::remove_file(&p);
    }
}
