//! Background worker that runs the hidden recorder OBS and talks to it over its WebSocket.

use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use obws::Client;

use crate::config::Config;
use crate::save_flow::{self, Save, Stage, Step};
use crate::{autopause, blank, clips, display, log, media, perf, recorder, remind, sleep, toast};

/// Whether to show the "Clip saved" popup; the UI keeps it in sync with the setting.
pub static SAVE_POPUP: AtomicBool = AtomicBool::new(true);
/// Sort saved clips and screenshots into a folder per game; play a soft sound on save.
pub static SORT_BY_GAME: AtomicBool = AtomicBool::new(false);
pub static SAVE_SOUND: AtomicBool = AtomicBool::new(false);
/// Even out a saved clip that's louder on one side (experimental, off unless turned on).
pub static CENTER_SOUND: AtomicBool = AtomicBool::new(false);

/// The slow-drive hint was given (once per run of the app).
static SLOW_HINTED: AtomicBool = AtomicBool::new(false);
/// The replay buffer's run (`save_flow::Buffer`): what the worker and OBS's own events saw of it,
/// read at each press. Locked only to read or update it.
static BUFFER: Mutex<save_flow::Buffer> = Mutex::new(save_flow::Buffer::new());

fn buffer_now() -> save_flow::Buffer {
    *BUFFER.lock().unwrap()
}

/// The buffer was seen on or off, with the recorder `reached` or not.
fn buffer_seen(on: bool, reached: bool) {
    BUFFER.lock().unwrap().seen(on, reached);
}

/// The recorder's state as the worker sees it (a recorder that's gone or restarting is off).
fn state_seen(connected: bool, buffer: bool) {
    crate::REPLAY_ON.store(connected && buffer, Ordering::Relaxed);
    buffer_seen(connected && buffer, connected);
}

/// The app turned the buffer on or off, and OBS did it.
fn buffer_set(on: bool) {
    BUFFER.lock().unwrap().set(on);
}

/// The last save asked for and the clips that landed lately, from the worker (which starts a save
/// when one is asked for) to the listener's save thread (which matches a clip that lands to it).
/// Locked only to copy in or out, never across I/O. `HANDLED` is only locked inside it, or alone.
struct Saves {
    press: Option<Press>,
    landings: save_flow::Landings,
}

static SAVES: Mutex<Saves> = Mutex::new(Saves { press: None, landings: save_flow::Landings::new() });

#[derive(Clone)]
struct Press {
    /// When it was asked for (it stands for the save), and the game in front then, so the clip's
    /// folder and name don't depend on what's in front when it lands.
    at: Instant,
    game: String,
    /// When its file first showed up.
    file_seen: Option<Instant>,
    /// The recorder's files there when it was asked for: none of them is its clip.
    before: save_flow::Before,
    /// The files the save before it saw as its own (`Landings::take_since`).
    known: save_flow::Before,
    /// The save before it, if that one had failed by this press (`Landings::take_since`).
    after_failed: Option<Instant>,
    /// Its clip landed; how many of its found files turned out not to play; it failed.
    landed: bool,
    unfinished: u32,
    failed: bool,
}

/// A clip in the clips folder just landed at `path`: marked handled (`claim`; None if it was
/// already) and matched to a save (`save_flow::landed`; the save's press when it's the waiting
/// one's), in one go, so a save begun meanwhile sees it either handled and landed or neither. A
/// save waits for its clip until it lands, as long as the save flow follows one. A reported clip
/// (not `found`) has landed now; a found one once it plays (`found_checked`).
fn landing(path: &std::path::Path, found: bool) -> Option<Option<Press>> {
    let mut saves = SAVES.lock().unwrap();
    if !claim(path) {
        return None;
    }
    let Saves { press, landings } = &mut *saves;
    let open = press.as_mut().filter(|p| !p.landed && p.at.elapsed() < save_flow::WRITING_CAP);
    let who = save_flow::landed(open.as_ref().map(|p| &p.before), path);
    landings.push(Instant::now(), path, who, open.as_ref().map(|p| p.at), found);
    let ours = open.filter(|_| who == save_flow::Landed::Ours).map(|p| {
        p.landed |= !found;
        p.clone()
    });
    Some(ours)
}

/// A found clip (`press` when it was the waiting save's) played or didn't: one that plays has
/// landed.
fn found_checked(path: &std::path::Path, press: Option<Instant>, plays: bool) {
    let mut saves = SAVES.lock().unwrap();
    saves.landings.checked(path, plays);
    if let Some(p) = saves.press.as_mut().filter(|p| Some(p.at) == press) {
        if plays {
            p.landed = true;
        } else {
            p.unfinished += 1;
        }
    }
}

/// Whether the clip of the save pressed `at` landed (also one no save took that landed after the
/// press: `Landings::take_since`), and how many of its found files didn't play.
fn press_outcome(at: Instant) -> (bool, u32) {
    let mut saves = SAVES.lock().unwrap();
    let Saves { press, landings } = &mut *saves;
    let Some(p) = press.as_mut().filter(|p| p.at == at) else { return (false, 0) };
    if !p.landed && landings.take_since(at, &p.known, p.after_failed).is_some() {
        p.landed = true;
    }
    (p.landed, p.unfinished)
}

/// Audio tracks the recorder writes into each clip (1 to 6), to check saved clips against.
static TRACKS: AtomicU8 = AtomicU8::new(1);
/// The app is quitting or removing itself: a recorder that's gone stays gone.
pub static QUITTING: AtomicBool = AtomicBool::new(false);
/// recorder::mic_mixed_tracks of the settings the recorder runs with.
static MIC_MIXED: AtomicU8 = AtomicU8::new(0);
/// The mic is muted with its key: kept through recorder restarts, not past this run of the app.
/// Changed only by the recorder thread (`run`); `recorder::write_config` reads it, so a restarted
/// recorder starts with the mic muted.
pub static MIC_MUTED: AtomicBool = AtomicBool::new(false);

/// The clips folder of the running config, last, after the ones it had before in this run of the
/// app: a clip can still be on its way to one when it's changed. Saved-clip paths from the
/// recorder must be inside one of them (`clip_root`).
static FOLDERS: Mutex<Vec<std::path::PathBuf>> = Mutex::new(Vec::new());

fn clips_folder() -> std::path::PathBuf {
    FOLDERS.lock().unwrap().last().cloned().unwrap_or_default()
}

fn set_clips_folder(folder: &str) {
    let mut folders = FOLDERS.lock().unwrap();
    folders.retain(|f| f != std::path::Path::new(folder));
    folders.push(folder.into());
}

/// Where a new clip or screenshot from `game` belongs in the clips folder `root`: its folder when
/// sorting, else `root` itself.
fn destination(root: std::path::PathBuf, game: &str) -> std::path::PathBuf {
    if SORT_BY_GAME.load(Ordering::Relaxed) { root.join(game) } else { root }
}

/// Moves a just-saved clip to where it belongs in its clips folder `root` (the game's folder when sorting, else the clips
/// folder; a replay saved during a full recording lands in the Recordings folder at first) and
/// puts the game in front of its name, in place of OBS's "Replay" (`clips::placed_stem`): `game`
/// when the save was asked for, else what's in front now (OBS saved on its own). Keeps it where it
/// is if the move fails.
fn place(path: &std::path::Path, root: std::path::PathBuf, game: Option<String>) -> std::path::PathBuf {
    let game = game.unwrap_or_else(clips::saving_folder_name);
    autopause::saved_from(&game);
    match clips::move_into(path, &destination(root, &game), &game) {
        Ok(p) => p,
        Err(e) => {
            log::write(&format!("Couldn't move {} into its folder: {e}", path.display()));
            path.to_path_buf()
        }
    }
}

fn feedback(title: &str, detail: String, clip: Option<&std::path::Path>) {
    if SAVE_SOUND.load(Ordering::Relaxed) {
        toast::chime();
    }
    if SAVE_POPUP.load(Ordering::Relaxed) {
        match clip {
            Some(clip) => toast::show_clip(title, detail, clip),
            None => toast::show(toast::Kind::Saved, title, detail),
        }
    }
}

/// The clips folder (the current one, or one from before a change) the video file `path` is inside.
/// The path comes over the WebSocket, so anything else (another program on the port, a confused
/// recorder) is never cut or moved.
fn clip_root(path: &std::path::Path) -> Option<std::path::PathBuf> {
    let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let real = std::fs::canonicalize(path).ok().filter(|_| matches!(ext.as_str(), "mp4" | "mkv" | "mov"))?;
    let folders = FOLDERS.lock().unwrap().clone();
    folders.into_iter().rev().find(|f| std::fs::canonicalize(f).is_ok_and(|f| real.starts_with(f)))
}

/// Below this much free space on the clips drive, warn (OBS fails quietly on a full disk).
const LOW_DISK: u64 = 5 * 1024 * 1024 * 1024;

/// Frame counters from OBS's stats; they restart from zero whenever the recorder restarts.
#[derive(Default, Clone, Copy)]
struct Frames {
    rendered: u64,
    render_lagged: u64,
    encoded: u64,
    encode_skipped: u64,
}

impl Frames {
    fn add(self, o: Frames) -> Frames {
        Frames {
            rendered: self.rendered + o.rendered,
            render_lagged: self.render_lagged + o.render_lagged,
            encoded: self.encoded + o.encoded,
            encode_skipped: self.encode_skipped + o.encode_skipped,
        }
    }

    fn less(self, o: Frames) -> Frames {
        Frames {
            rendered: self.rendered.saturating_sub(o.rendered),
            render_lagged: self.render_lagged.saturating_sub(o.render_lagged),
            encoded: self.encoded.saturating_sub(o.encoded),
            encode_skipped: self.encode_skipped.saturating_sub(o.encode_skipped),
        }
    }

    /// The encoder can't keep up: at least half a second of frames, and 1% or more, skipped.
    fn encoder_struggling(self) -> bool {
        self.encode_skipped >= 30 && self.encode_skipped * 100 >= self.encoded
    }
}

/// One stretch of recording, from the replay buffer going on to it going off or the app closing.
struct Session {
    started: Instant,
    clips: u32,
    restarts: u32,
    errors: u32,
    /// Frames from recorder runs that have ended, plus the live run.
    done: Frames,
    live: Frames,
    /// Encoder efforts (bit per level) already warned about for skipped frames.
    skip_warned: u8,
    /// The recorder's CPU, GPU and video encoder use, sampled every few seconds.
    load: perf::Load,
}

static SESSION: Mutex<Option<Session>> = Mutex::new(None);

fn begin_session() {
    let mut s = SESSION.lock().unwrap();
    if s.is_none() {
        *s = Some(Session { started: Instant::now(), clips: 0, restarts: 0, errors: 0, done: Frames::default(), live: Frames::default(), skip_warned: 0, load: perf::Load::default() });
        drop(s);
        log::write("Session started.");
    }
}

fn with_session(f: impl FnOnce(&mut Session)) {
    if let Some(s) = SESSION.lock().unwrap().as_mut() {
        f(s);
    }
}

/// The recorder restarted: its frame counters start over.
fn recorder_restarted(s: &mut Session) {
    s.done = s.done.add(s.live);
    s.live = Frames::default();
}

/// OBS's frame counters without what they went up by while the PC slept, which OBS takes for frames
/// it missed. Kept also while there's no session, as the next one counts from the recorder's start.
#[derive(Default)]
struct Awake {
    /// As OBS last gave them, and how much of that was the sleep's.
    seen: Frames,
    slept: Frames,
}

impl Awake {
    /// The counters are at `now`; `after_sleep`: they went up as the PC slept.
    fn count(&mut self, now: Frames, after_sleep: bool) -> Frames {
        // Another recorder run: it counts from zero.
        if now.rendered < self.seen.rendered {
            *self = Awake::default();
        }
        if after_sleep {
            self.slept = self.slept.add(now.less(self.seen));
        }
        self.seen = now;
        now.less(self.slept)
    }
}

fn summary(s: &Session) -> String {
    let f = s.done.add(s.live);
    let pct = |part: u64, all: u64| if all == 0 { 0.0 } else { part as f64 * 100.0 / all as f64 };
    let (lag, skip) = (pct(f.render_lagged, f.rendered), pct(f.encode_skipped, f.encoded));
    let mins = s.started.elapsed().as_secs() / 60;
    let ok = s.restarts == 0 && s.errors == 0 && lag < 1.0 && skip < 1.0;
    format!(
        "{}h {:02}m, clips saved: {}, recorder restarts: {}, errors: {}, render lag {lag:.2}% ({} of {} frames), \
         encoder skipped {skip:.2}% ({} of {} frames), recorder load {}. Health: {}",
        mins / 60,
        mins % 60,
        s.clips,
        s.restarts,
        s.errors,
        f.render_lagged,
        f.rendered,
        f.encode_skipped,
        f.encoded,
        s.load.summary(),
        if ok { "OK" } else { "CHECK (see the lines above and the OBS log)" },
    )
}

/// Writes the end-of-session health report to the app log.
pub fn end_session(reason: &str) {
    let Some(s) = SESSION.lock().unwrap().take() else { return };
    log::write(&format!("SESSION REPORT ({reason}): {}", summary(&s)));
    if let Some(p) = recorder::obs_log() {
        log::write(&format!("OBS log for this session: {}", p.display()));
    }
}

/// How long the mouse stays on another monitor before the capture moves there.
const FOLLOW_DELAY: Duration = Duration::from_secs(2);

/// Follow the mouse: the monitor the capture shows, and another one the pointer has been on
/// since when.
struct Follow {
    showing: String,
    since: Option<(String, Instant)>,
}

impl Follow {
    fn new(showing: String) -> Self {
        Follow { showing, since: None }
    }

    /// Given the monitor under the pointer now, the monitor to move the capture to, once the
    /// pointer has stayed on it for FOLLOW_DELAY. Off every monitor (a gap) changes nothing.
    fn step(&mut self, under: Option<&str>, now: Instant) -> Option<String> {
        let under = under?;
        if under == self.showing {
            self.since = None;
            return None;
        }
        match &self.since {
            Some((id, at)) if id == under => {
                if now.duration_since(*at) < FOLLOW_DELAY {
                    return None;
                }
                self.showing = under.to_string();
                self.since = None;
                Some(self.showing.clone())
            }
            _ => {
                self.since = Some((under.to_string(), now));
                None
            }
        }
    }
}

/// How long one request to the recorder may take. obws has no timeout of its own and every command
/// waits its turn on one thread, so a recorder that's running but stuck would hold every key and
/// button forever.
const ANSWER_WITHIN: Duration = Duration::from_secs(10);
/// How long a command (a few requests) may take before the recorder counts as gone.
const COMMAND_WITHIN: Duration = Duration::from_secs(15);
/// How long connecting may take; a recorder that's up answers in well under a second.
const CONNECT_WITHIN: Duration = Duration::from_secs(5);
/// A recorder that's running but hasn't answered for this long is stuck: it's closed and started again.
const HUNG_FOR: Duration = Duration::from_secs(60);
/// Looks at whether the recorder's process is there (tasklist) while it can't be reached: this
/// often at first, twice as long each time after, up to `LOOK_MAX`.
const LOOK_FIRST: Duration = Duration::from_secs(2);
const LOOK_MAX: Duration = Duration::from_secs(30);
/// Restarts of a recorder that runs but doesn't work: at most this often, further apart after
/// each one that didn't help, up to `RESCUE_GAP_MAX`.
const RESCUE_GAP: Duration = Duration::from_secs(180);
const RESCUE_GAP_MAX: Duration = Duration::from_secs(1800);

/// The recorder took too long to answer; handled like a recorder that went away.
#[derive(Debug)]
struct NoAnswer;

impl std::fmt::Display for NoAnswer {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("The recorder didn't answer")
    }
}

impl std::error::Error for NoAnswer {}

/// One request to the recorder, given up on after `ANSWER_WITHIN`.
async fn ask<T, E: std::error::Error + Send + Sync + 'static>(request: impl Future<Output = Result<T, E>>) -> anyhow::Result<T> {
    Ok(tokio::time::timeout(ANSWER_WITHIN, request).await.map_err(|_| NoAnswer)??)
}

/// `work`, given up on after `limit` (None: no limit) as if the recorder had stopped answering.
async fn within<T>(limit: Option<Duration>, work: impl Future<Output = anyhow::Result<T>>) -> anyhow::Result<T> {
    match limit {
        Some(limit) => tokio::time::timeout(limit, work).await.unwrap_or_else(|_| Err(NoAnswer.into())),
        None => work.await,
    }
}

/// When to look next whether the recorder's process is there, while it can't be reached.
struct Backoff {
    next: Option<Instant>,
    step: Duration,
}

impl Backoff {
    fn new() -> Self {
        Backoff { next: None, step: LOOK_FIRST }
    }

    fn due(&self, now: Instant) -> bool {
        self.next.is_none_or(|n| now >= n)
    }

    fn looked(&mut self, now: Instant) {
        self.next = Some(now + self.step);
        self.step = (self.step * 2).min(LOOK_MAX);
    }
}

/// Restarts of a recorder that's running but not working (stuck, or instant replay won't start
/// again): the last one, and how many since it last worked.
#[derive(Default)]
struct Rescue {
    last: Option<Instant>,
    tries: u32,
}

impl Rescue {
    /// 3 minutes after the first, then twice as long after each one, up to 30 minutes.
    fn gap(&self) -> Duration {
        (RESCUE_GAP * (1 << self.tries.saturating_sub(1).min(4))).min(RESCUE_GAP_MAX)
    }

    fn due(&self, now: Instant) -> bool {
        self.last.is_none_or(|l| now.saturating_duration_since(l) >= self.gap())
    }

    /// Whether to close a recorder that's running but hasn't answered since `since`, and start it again.
    fn hung(&self, since: Instant, now: Instant) -> bool {
        now.saturating_duration_since(since) >= HUNG_FOR && self.due(now)
    }

    fn restarted(&mut self, now: Instant) {
        self.last = Some(now);
        self.tries += 1;
    }

    /// The recorder works again: the next restart, if one is ever needed, waits the shortest gap.
    fn worked(&mut self) {
        self.tries = 0;
    }
}

/// What the watchdog does about instant replay that should be on but is off.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Revive {
    Wait,
    /// Ask the recorder to turn it on again.
    TurnOn,
    /// Restart the recorder.
    Restart,
}

/// The watchdog's next step after `tries` tries at turning instant replay back on, the last one
/// `since_try` ago: up to 3 tries 20 s apart, then a recorder restart when `restart_due` (which
/// starts the tries over once it's back).
fn revive_step(tries: u32, since_try: Duration, restart_due: bool) -> Revive {
    match tries {
        0..3 if since_try > Duration::from_secs(20) => Revive::TurnOn,
        0..3 => Revive::Wait,
        _ if restart_due => Revive::Restart,
        _ => Revive::Wait,
    }
}

/// What's still to be done since the PC woke.
struct Wake {
    /// When it woke, and when the recorder thread heard.
    at: Instant,
    heard: Instant,
    tries: u32,
}

/// The next step after the PC slept.
#[derive(Clone, Copy, PartialEq, Debug)]
enum WakeStep {
    /// Nothing is left to do.
    Done,
    Wait,
    /// Stop instant replay and start it again, which clears what it kept.
    StartOver,
    /// It doesn't stop: restart the recorder.
    Restart,
}

/// How long a clip still being saved from before the sleep is waited for.
const WAKE_SAVE_WAIT: Duration = Duration::from_secs(30);

/// `WakeStep` after `tries` tries, the PC having woken `since` ago: instant replay is to be on
/// (`want`) and runs (`on`), and a clip is still being `saving`. Turned off or paused it kept
/// nothing and stays so; off although it's wanted, the watchdog turns it on.
fn wake_step(want: bool, on: bool, saving: bool, since: Duration, tries: u32) -> WakeStep {
    match tries {
        _ if !want => WakeStep::Done,
        0 if !on => WakeStep::Done,
        _ if saving && since < WAKE_SAVE_WAIT => WakeStep::Wait,
        // Also when it's off by now: the last try stopped it.
        0..3 => WakeStep::StartOver,
        _ if on => WakeStep::Restart,
        _ => WakeStep::Done,
    }
}

/// Stops instant replay (`stop`), waits until OBS has it no longer `running` and starts it again
/// (`start`). False if it was still stopping after `STOP_LOOKS` looks.
async fn start_over(stop: impl AsyncFnOnce() -> anyhow::Result<()>, mut running: impl AsyncFnMut() -> anyhow::Result<bool>, start: impl AsyncFnOnce() -> anyhow::Result<()>) -> anyhow::Result<bool> {
    if let Err(e) = stop().await
        && !e.downcast_ref().is_some_and(|e| already(false, e))
    {
        return Err(e);
    }
    let mut looks = 1;
    while running().await? {
        if looks == STOP_LOOKS {
            return Ok(false);
        }
        looks += 1;
        tokio::time::sleep(STOP_LOOK).await;
    }
    start().await?;
    Ok(true)
}

const STOP_LOOKS: u32 = 20;
const STOP_LOOK: Duration = Duration::from_millis(250);

/// Whether OBS refused to turn instant replay `on` (or off) only because it already is.
fn already(on: bool, e: &obws::error::Error) -> bool {
    use obws::responses::StatusCode;
    matches!(e, obws::error::Error::Api { code, .. } if *code == if on { StatusCode::OutputRunning } else { StatusCode::OutputNotRunning })
}

/// The full recording, as OBS says it is. OBS takes a request to start one without waiting for it
/// to start, and one can stop by itself (a full drive, an encoder error), so this follows OBS's own
/// events (the listener) and what the health check sees, never the request alone.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Rec {
    Off,
    /// Asked for `at`; `begun` once OBS said it's starting it.
    Asked { at: Instant, begun: bool },
    On,
    /// The app asked OBS to stop it.
    Stopping,
}

/// What OBS said about the full recording: its events, or whether it runs when asked.
#[derive(Clone, Copy, PartialEq, Debug)]
enum RecSeen {
    Starting,
    Started,
    Stopped,
    Running(bool),
}

/// A change in the full recording the user hears of.
#[derive(Clone, Copy, PartialEq, Debug)]
enum RecNews {
    Started,
    /// It was asked for and didn't start.
    NotStarted,
    /// It stopped, and the app didn't ask for that.
    StoppedItself,
}

/// What a press of the recording key does.
#[derive(Clone, Copy, PartialEq, Debug)]
enum RecPress {
    Start,
    Stop,
    /// The last press is still starting it.
    Wait,
}

/// A recording OBS said nothing about this long after it was asked for was refused (OBS shows only
/// itself why: no folder, no space). One it began starting gets longer, for a slow drive.
const REC_TAKEN_WITHIN: Duration = Duration::from_secs(4);
const REC_STARTED_WITHIN: Duration = Duration::from_secs(10);

impl Rec {
    /// OBS said `what`: the state follows, and the change to tell the user of, if any.
    fn seen(&mut self, what: RecSeen, now: Instant) -> Option<RecNews> {
        let (next, news) = match (*self, what) {
            (Rec::Asked { at, .. }, RecSeen::Starting) => (Rec::Asked { at, begun: true }, None),
            // Still running while it's being stopped isn't news.
            (Rec::On | Rec::Stopping, RecSeen::Started | RecSeen::Running(true)) => return None,
            (_, RecSeen::Started | RecSeen::Running(true)) => (Rec::On, Some(RecNews::Started)),
            // Before OBS began starting this one, a stop is the last one's.
            (Rec::Asked { begun: false, .. }, RecSeen::Stopped) => return None,
            (Rec::Asked { .. }, RecSeen::Stopped) => (Rec::Off, Some(RecNews::NotStarted)),
            (Rec::Asked { at, begun }, RecSeen::Running(false)) => {
                let within = if begun { REC_STARTED_WITHIN } else { REC_TAKEN_WITHIN };
                if now.saturating_duration_since(at) < within {
                    return None;
                }
                (Rec::Off, Some(RecNews::NotStarted))
            }
            (Rec::On, RecSeen::Stopped | RecSeen::Running(false)) => (Rec::Off, Some(RecNews::StoppedItself)),
            (Rec::Stopping, RecSeen::Stopped | RecSeen::Running(false)) => (Rec::Off, None),
            (Rec::Off, _) | (_, RecSeen::Starting) => return None,
        };
        *self = next;
        news
    }

    /// The recorder was reached again and says it's `active`: a stop it never answered didn't take.
    fn reached(&mut self, active: bool) {
        if active && *self == Rec::Stopping {
            *self = Rec::On;
        }
    }

    /// What a press does now, with OBS saying whether one is `running`.
    fn press(self, running: bool) -> RecPress {
        match self {
            _ if running => RecPress::Stop,
            Rec::Asked { .. } => RecPress::Wait,
            _ => RecPress::Start,
        }
    }
}

/// The full recording, for the worker, the listener and `recorder::finish_recording`. Locked only
/// to read or update it.
static REC: Mutex<Rec> = Mutex::new(Rec::Off);
/// Where OBS's log ended when a recording was last asked for: a reason is looked for after it.
static REC_LOG: Mutex<Option<recorder::LogMark>> = Mutex::new(None);
/// OBS's folder was set to Recordings for a full recording and not back to the clips folder yet.
static REC_FOLDER_SET: AtomicBool = AtomicBool::new(false);

fn rec_now() -> Rec {
    *REC.lock().unwrap()
}

fn rec_set(rec: Rec) {
    *REC.lock().unwrap() = rec;
}

/// The app is about to stop the full recording: its end isn't a surprise.
pub fn recording_ending() {
    rec_set(Rec::Stopping);
}

/// OBS said `what` about the full recording: the app and the user are told what changed.
fn rec_seen(what: RecSeen, send: &dyn Fn(Event)) {
    let news = REC.lock().unwrap().seen(what, Instant::now());
    if let Some(news) = news {
        rec_news(news, None, send);
    }
}

/// Tells the app and the user of `news`, with `why` it isn't recording or what OBS logged about it.
fn rec_news(news: RecNews, why: Option<&str>, send: &dyn Fn(Event)) {
    send(Event::Recording(news == RecNews::Started));
    let title = match news {
        RecNews::Started => {
            feedback("Recording", "Press the key again to stop".into(), None);
            return send(Event::Status("Recording started.".into()));
        }
        RecNews::NotStarted => "Recording didn't start",
        RecNews::StoppedItself => "Recording stopped",
    };
    with_session(|s| s.errors += 1);
    let mark = REC_LOG.lock().unwrap().clone().unwrap_or_default();
    let why = why.map(str::to_string).or_else(|| recorder::obs_error_since(&mark, recorder::About::Recording).map(|l| format!("OBS says: {}", without_source(&l))));
    toast::show(toast::Kind::Warning, title, why.clone().unwrap_or_else(|| "Open Replay Vault to see more".into()));
    let by_itself = if news == RecNews::StoppedItself { " by itself. What it recorded until then is in the Recordings folder" } else { "" };
    send(Event::Status(format!("{title}{by_itself}. {}", why.unwrap_or_else(|| "Check the free space on the clips drive and the OBS log.".into()))));
}

/// An OBS log line without the "[part of OBS] " in front, which leaves no room in a popup.
fn without_source(line: &str) -> &str {
    if line.starts_with('[') { line.split_once("] ").map_or(line, |(_, rest)| rest) } else { line }
}

/// The recorder is gone or was closed: so is a full recording it was making (`why`, when that's
/// news to the user).
fn rec_lost(why: Option<&str>, send: &dyn Fn(Event)) {
    let was = std::mem::replace(&mut *REC.lock().unwrap(), Rec::Off);
    // A new recorder starts with the clips folder set.
    REC_FOLDER_SET.store(false, Ordering::Relaxed);
    if why.is_some() && matches!(was, Rec::On | Rec::Asked { .. }) {
        rec_news(if was == Rec::On { RecNews::StoppedItself } else { RecNews::NotStarted }, why, send);
    }
}

/// Asks OBS whether a full recording runs, for a start or stop whose event didn't come, and sets
/// OBS's folder back to the clips folder after one that ended by itself. `reached`: OBS was just
/// connected to (`Rec::reached`).
async fn check_recording(c: &Client, reached: bool, send: &dyn Fn(Event)) {
    let before = rec_now();
    let Ok(status) = ask(c.recording().status()).await else { return };
    if reached {
        REC.lock().unwrap().reached(status.active);
    }
    let before = if reached { rec_now() } else { before };
    // An event that came meanwhile is newer than this answer.
    if rec_now() == before {
        rec_seen(RecSeen::Running(status.active), send);
    }
    if !status.active && rec_now() == Rec::Off && REC_FOLDER_SET.load(Ordering::Relaxed) && ask(c.config().set_record_directory(&clips_folder().display().to_string())).await.is_ok() {
        REC_FOLDER_SET.store(false, Ordering::Relaxed);
    }
}

/// What the key that flips instant replay asks for: the other way from how it runs (`buffer`), or
/// with no recorder `connected` from how it's wanted (`want`), as it then never runs.
fn toggled(connected: bool, buffer: bool, want: bool) -> bool {
    if connected { !buffer } else { !want }
}

/// Turns instant replay `on` or off, `by_hand` or by auto-pause. What's asked for is remembered in
/// `want` first: with no recorder to ask (false), or one that fails, it's carried out once the
/// recorder is there (the connect and the health check in `run`). A pause while it's to be off
/// already does nothing, so replay the user turned off isn't taken for paused.
async fn set_replay(client: Option<&Client>, on: bool, by_hand: bool, want: &mut bool) -> anyhow::Result<bool> {
    if !by_hand && !on && !*want {
        return Ok(client.is_some());
    }
    *want = on;
    autopause::replay_set(on, by_hand);
    let Some(c) = client else { return Ok(false) };
    let done = if on { c.replay_buffer().start().await } else { c.replay_buffer().stop().await };
    // Already on (or off) is what was asked for.
    match done {
        Err(e) if !already(on, &e) => return Err(e.into()),
        Err(_) => buffer_seen(on, true),
        Ok(()) => buffer_set(on),
    }
    Ok(true)
}

/// Turns instant replay off if it's on (`buffer`) but not wanted: the recorder always starts with
/// it on, sometimes a moment after it can be reached, and a request to turn it off can fail.
/// Whether it's on after.
async fn keep_off(c: &Client, buffer: bool, want: bool) -> bool {
    if buffer && !want && ask(c.replay_buffer().stop()).await.is_ok() {
        buffer_set(false);
        return false;
    }
    buffer
}

pub type Repaint = Arc<dyn Fn() + Send + Sync>;

pub enum Cmd {
    /// Write the recorder config and (re)start the hidden OBS.
    Start(Box<Config>),
    /// Save the replay into the clips folder.
    Save,
    /// Turn instant replay on or off (by the user: the switch, the tray menu).
    SetReplay(bool),
    /// Auto-pause turns instant replay on or off (a game opened, or none for a while).
    AutoReplay(bool),
    /// Flip instant replay, start/stop a full recording, mute/unmute the mic (hotkeys).
    ToggleReplay,
    ToggleRecord,
    ToggleMic,
    /// Sound devices came or went: the device settings now, and the ones that got a new ID (from,
    /// to). The running recorder follows without a restart, so the replay so far is kept.
    Devices { devices: std::collections::BTreeMap<String, crate::config::DeviceSel>, moves: Vec<(String, String)> },
    /// Save a PNG of the screen next to the clips.
    Screenshot,
    /// OBS's save key was pressed `at` (when the hotkey thread noticed it), in the replay buffer's
    /// run `run`. OBS saves on it by itself; this only follows the save (`Saving`), the way Save
    /// clip does. Made by `save_key_pressed`.
    SaveKeyPressed { run: u32, at: Instant },
}

impl Cmd {
    /// `SaveKeyPressed` for a press noticed `at`.
    pub fn save_key_pressed(at: Instant) -> Cmd {
        Cmd::SaveKeyPressed { run: buffer_now().run, at }
    }
}

pub enum Event {
    Status(String),
    State { connected: bool, buffer: bool },
    /// The encoder skipped `frames` this recorder run, at Encoder effort `effort` (not the lightest).
    EncoderSkipped { frames: u64, effort: u8 },
    /// A full recording started or stopped (OBS said so, `Rec`).
    Recording(bool),
    /// The mic was muted or unmuted (for this session, through recorder restarts).
    MicMuted(bool),
    /// The recorder follows the sound devices as they are now (`Cmd::Devices`).
    DevicesFollowed,
    /// A save failed and the moment can be saved again until then (the status box and the tray
    /// offer it); None once a new save starts or a clip lands.
    SaveAgain(Option<Instant>),
    /// A saved clip is black: which one, the likely reason and what to try. None once one has a
    /// picture again.
    Black(Option<String>),
}

/// Mutes or unmutes every mic the recorder records, all alike so none is left half muted. Errs if
/// no mic is recorded.
async fn set_mics(c: &Client, mute: bool) -> anyhow::Result<()> {
    let mics = ask(c.inputs().list(Some("wasapi_input_capture"))).await?;
    anyhow::ensure!(!mics.is_empty(), "No mic is being recorded (pick one on the Audio page)");
    for m in &mics {
        ask(c.inputs().set_muted((&m.id).into(), mute)).await?;
    }
    Ok(())
}

/// Runs `follow` with the device moves the recorder doesn't follow yet, if there are any (none may
/// have a new ID). They're done once that worked, and stay for the next try if not. Whether it's
/// done now.
async fn follow_pending(pending: &mut Option<Vec<(String, String)>>, follow: impl AsyncFnOnce(&[(String, String)]) -> anyhow::Result<()>) -> anyhow::Result<bool> {
    let Some(moves) = pending else { return Ok(false) };
    follow(moves).await?;
    *pending = None;
    Ok(true)
}

/// Runs `step` for each of `list`, going on past one that fails; the first error comes back at the
/// end. A recorder that doesn't answer at all isn't asked again for each.
async fn each<T>(list: impl IntoIterator<Item = T>, mut step: impl AsyncFnMut(T) -> anyhow::Result<()>) -> anyhow::Result<()> {
    let mut failed = Ok(());
    for item in list {
        if let Err(e) = step(item).await {
            let stop = e.is::<NoAnswer>();
            failed = failed.and(Err(e));
            if stop {
                break;
            }
        }
    }
    failed
}

/// Brings the running recorder's sound sources in line with the devices there are now
/// (`recorder::sound_changes`). A device back under the same ID needs nothing: OBS's own source
/// tries it again every 3 s, for as long as it's gone.
async fn follow_devices(c: &Client, cfg: &Config, moves: &[(String, String)]) -> anyhow::Result<()> {
    let mut inputs = Vec::new();
    for (kind, input) in [("out", "wasapi_output_capture"), ("in", "wasapi_input_capture")] {
        inputs.extend(ask(c.inputs().list(Some(input))).await?.into_iter().map(|i| (kind, i.id)));
    }
    let (mut ids, mut sources) = (Vec::new(), Vec::new());
    let read = each(inputs, async |(kind, id)| {
        let set = ask(c.inputs().settings::<serde_json::Value>((&id).into())).await?.settings;
        let tracks = ask(c.inputs().audio_tracks((&id).into())).await?;
        let mixers = (0..6).filter(|&t| tracks[t]).map(|t| 1 << t).sum();
        sources.push((format!("{kind}:{}", set["device_id"].as_str().unwrap_or("default")), mixers));
        ids.push(id);
        Ok(())
    }).await;
    let mut changes = recorder::sound_changes(cfg, &crate::devices::defaults(), &sources, moves);
    // Those that go silent first, so nothing is recorded twice in between.
    changes.sort_by_key(|change| change.mixers != Some(0));
    let done = each(&changes, async |change| {
        let id = &ids[change.at];
        if let Some(mixers) = change.mixers {
            ask(c.inputs().set_audio_tracks(id.into(), std::array::from_fn(|t| Some(mixers & 1 << t != 0)))).await?;
        }
        if let Some(device) = &change.device_id {
            ask(c.inputs().set_settings(obws::requests::inputs::SetSettings { input: id.into(), settings: &serde_json::json!({ "device_id": device }), overlay: Some(true) })).await?;
        }
        Ok(())
    }).await;
    read.and(done)?;
    if !changes.is_empty() {
        log::write(&format!("Sound devices changed: {} of the recorder's {} sound sources follow.", changes.len(), sources.len()));
    }
    Ok(())
}

/// How long a save asked for waits for OBS to say whether instant replay is on (a recorder that
/// answers does so at once; a stuck one shouldn't hold up the press).
const STATE_WITHIN: Duration = Duration::from_secs(1);

/// Whether instant replay is on, for a save asked for now: as last seen (`seen_on`) when that's
/// on; when it was seen off, OBS is asked, as it may have just come on (the health check looks
/// only every 2 s). On found that way is sent on like any state.
async fn replay_on(c: Option<&Client>, seen_on: bool, send: &dyn Fn(Event)) -> bool {
    let Some(c) = c else { return false };
    if seen_on {
        return true;
    }
    let on = tokio::time::timeout(STATE_WITHIN, c.replay_buffer().status()).await.is_ok_and(|r| r.is_ok_and(|on| on));
    if on {
        send(Event::State { connected: true, buffer: true });
    }
    on
}

/// Why a save can't be made now: the popup's title and detail, and a few words for the status
/// line. The recorder isn't connected (starting, or not running), or instant replay is off
/// (`paused` by auto-pause, or by hand). None when it can.
fn refusal(connected: bool, buffer: bool, starting: bool, paused: bool) -> Option<(&'static str, &'static str, &'static str)> {
    match (connected, buffer) {
        (false, _) if starting => Some(("Clip not saved", "The recorder is starting. Try again in a few seconds", "the recorder is starting")),
        (false, _) => Some(("Clip not saved", "The recorder isn't running", "the recorder isn't running")),
        (true, false) if paused => Some(("Instant replay is paused", "Nothing was saved: no game is open", "instant replay is off")),
        (true, false) => Some(("Instant replay is paused", "Nothing was saved. Turn it on in Replay Vault", "instant replay is off")),
        (true, true) => None,
    }
}

/// The recorder's replay files (as it named them) in `folder` that can be `flow`'s, with their size
/// and whether a writer still has them open: what a save in progress has on disk.
fn save_files(flow: &Save, folder: &std::path::Path) -> Vec<save_flow::Seen> {
    recorder_files(folder)
        .into_iter()
        .filter(|path| recorder_named(path) == Some(Named::Replay))
        .map(|path| save_flow::Seen { len: std::fs::metadata(&path).map_or(0, |m| m.len()), held: false, replay: true, path })
        .filter(|f| flow.belongs(f))
        .map(|f| save_flow::Seen { held: recorder::held_for_writing(&f.path), ..f })
        .collect()
}

/// The recorder's own clips in `folder` (`recorder_files`), with their size, whether a writer
/// still has them open and whether they're named as a replay.
fn recorder_seen(folder: &std::path::Path) -> Vec<save_flow::Seen> {
    recorder_files(folder)
        .into_iter()
        .map(|path| save_flow::Seen { len: std::fs::metadata(&path).map_or(0, |m| m.len()), held: recorder::held_for_writing(&path), replay: recorder_named(&path) == Some(Named::Replay), path })
        .collect()
}

/// Splits `found` into the files the app's own recorder finished writing (`written`) and the rest:
/// another OBS's, old ones, or one cut off. The rest is never renamed, moved or announced.
fn by_our_recorder(found: Vec<std::path::PathBuf>, written: &recorder::ReplaysWritten) -> (Vec<std::path::PathBuf>, Vec<std::path::PathBuf>) {
    let (ours, others): (Vec<_>, Vec<_>) = found.into_iter().partition(|p| written.has(p));
    if !others.is_empty() {
        log::write(&format!("Left {} as they are, not known to be written by this app's recorder.", crate::count(others.len(), "video")));
    }
    (ours, others)
}

/// The files a save `since_press` ago seemed to have written are let go: why it failed, if it did.
/// Not with one of them the recorder's own (`ours`), nor while its real file may still show up;
/// after that, one that doesn't play (`broken`) is taken for what's left of it.
fn not_written(ours: bool, since_press: Duration, broken: impl FnOnce() -> bool) -> Option<save_flow::Failure> {
    if ours || since_press < save_flow::NO_FILE_FOR {
        return None;
    }
    Some(if broken() { save_flow::Failure::Unfinished } else { save_flow::Failure::NoFile })
}

/// The recorder's files that are new to the listener when it connects: `files` in the clips folder
/// `folder` now, but the ones `known` (the folder looked at last time, and what was there). After a
/// change of folder nothing in the new one is known, and the old one is looked at once more, for a
/// clip that was still on its way there. Nothing the first time.
fn new_since(known: Option<&(std::path::PathBuf, save_flow::Before)>, folder: &std::path::Path, files: &[save_flow::Seen]) -> Vec<save_flow::Seen> {
    let Some((was, before)) = known else { return Vec::new() };
    if was == folder {
        return files.iter().filter(|f| !before.has(f)).cloned().collect();
    }
    recorder_seen(was).into_iter().filter(|f| !before.has(f)).chain(files.iter().cloned()).collect()
}

/// What came of `Saving::begin`.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Begun {
    /// A new save is followed.
    New,
    /// One was on its way already: it's the same save.
    OnItsWay,
    /// Its clip landed before it was followed: nothing to follow.
    Landed,
}

/// The worker's side of the save flow (`save_flow`): the save on its way (or the last one, while
/// it can be saved again) and the clips folder it's written to (which may change meanwhile), when it
/// was last looked at, whether the app offers to save it again, and where OBS's log ended at its press (only what OBS logged after is quoted with a failure).
struct Saving {
    flow: Option<Save>,
    folder: std::path::PathBuf,
    looked: Instant,
    offered: bool,
    log: recorder::LogMark,
}

impl Default for Saving {
    fn default() -> Self {
        Saving { flow: None, folder: Default::default(), looked: Instant::now(), offered: false, log: recorder::LogMark::default() }
    }
}

impl Saving {
    /// A save OBS took was asked for `at` (the key noticed, or just before Save clip asked OBS),
    /// in the replay buffer's run `run`, with `game` in front: followed from now, unless one is on
    /// its way already (it is the same save then). The recorder's files are looked at now, however
    /// late this runs after the press (`Before::at_press`: a replay file still being written can
    /// be this save's own, and one finished then is if OBS reports it; the save before's own files
    /// never are), and a clip that landed since the press and that no save took is this one's, so
    /// it's saved already. The caller shows the "Saving clip..." popup.
    fn begin(&mut self, at: Instant, run: u32, game: String, send: &dyn Fn(Event)) -> Begun {
        if !save_flow::starts_new(self.flow.as_ref()) {
            log::write("A save was asked for while one is on its way; following that one.");
            return Begun::OnItsWay;
        }
        // OBS took it: an earlier failed save's offer goes.
        self.withdraw_offer(send);
        self.folder = clips_folder();
        let before = save_flow::Before::at_press(&recorder_seen(&self.folder), self.flow.as_ref());
        let known = self.flow.as_ref().map(|f| f.own().clone()).unwrap_or_default();
        let landed = {
            let mut saves = SAVES.lock().unwrap();
            // If the failed save's own late clip lands after this press, this press takes it and its own
            // clip, when it lands, shows Clip saved with no press: two real clips, no false message.
            let after_failed = saves.press.as_ref().filter(|p| p.failed).map(|p| p.at);
            let landed = saves.landings.take_since(at, &known, after_failed);
            saves.press = Some(Press { at, game, file_seen: None, before: before.clone(), known, after_failed, landed: landed.is_some(), unfinished: 0, failed: false });
            landed
        };
        if let Some(path) = landed {
            recorder::save_done();
            self.flow = None;
            log::write(&format!("The clip of this save landed before it was followed: {}", path.display()));
            return Begun::Landed;
        }
        // What the replay really keeps, which is shorter than the clip length when that doesn't fit.
        self.flow = Some(Save::new(at, run, before, recorder::replay_length()));
        (self.looked, self.log) = (Instant::now(), recorder::log_mark());
        Begun::New
    }

    /// Whether to look at the save now: about once a second while there is one.
    fn due(&self) -> bool {
        self.flow.is_some() && self.looked.elapsed() >= Duration::from_millis(900)
    }

    fn withdraw_offer(&mut self, send: &dyn Fn(Event)) {
        if std::mem::take(&mut self.offered) {
            send(Event::SaveAgain(None));
        }
    }

    /// One look at the save: its files on disk (only while it's on its way), then the counters,
    /// and the flow's step acted on. A failure comes back as the error for the status line.
    fn tick(&mut self, cfg: Option<&Config>, events: &Sender<Event>, repaint: &Repaint, send: &dyn Fn(Event)) -> anyhow::Result<Option<String>> {
        self.looked = Instant::now();
        let Some(flow) = self.flow.as_mut() else { return Ok(None) };
        let files = if flow.is_active() { save_files(flow, &self.folder) } else { Vec::new() };
        // Read after the files: a clip moved into place in between is counted already.
        let (landed, unfinished) = press_outcome(flow.at);
        let look = save_flow::Look { now: Instant::now(), landed, unfinished, buffer: buffer_now(), files: &files };
        let step = flow.step(&look);
        let at = flow.at;
        match step {
            Step::Nothing => {
                // Gone from the replay: nothing more to offer (the UI hides it by itself).
                if let Stage::Failed { saveable_until, .. } = flow.stage
                    && Instant::now() >= saveable_until
                {
                    (self.flow, self.offered) = (None, false);
                }
                return Ok(None);
            }
            Step::FileSeen => {
                if let Some(p) = SAVES.lock().unwrap().press.as_mut().filter(|p| p.at == at) {
                    p.file_seen = flow.file_seen;
                }
                return Ok(None);
            }
            Step::Adopt(paths) => {
                let (ours, others) = by_our_recorder(paths, &recorder::replays_written());
                match not_written(!ours.is_empty(), flow.at.elapsed(), || others.iter().any(|p| unplayable(p).is_some())) {
                    None => {
                        let taken = handle_found(ours, events, repaint) > 0;
                        flow.adopted(taken, Instant::now());
                        return Ok(None);
                    }
                    Some(why) => {
                        flow.fail(why);
                    }
                }
            }
            Step::Saved => {
                self.flow = None;
                self.withdraw_offer(send);
                return Ok(None);
            }
            Step::Withdrawn { unsure } => {
                self.flow = None;
                self.withdraw_offer(send);
                let why = if unsure {
                    "The clip wasn't saved, and it can't be saved again: the recorder stopped answering or restarted since, so the moment may no longer be in the replay."
                } else {
                    "The clip wasn't saved, and it's no longer in the replay: instant replay stopped or started over since."
                };
                return Ok(Some(why.into()));
            }
            Step::GaveUp => log::write(&format!("A clip was still being written {} s after the save was asked for; no longer waiting for it.", save_flow::WRITING_CAP.as_secs())),
            Step::Failed => {}
        }
        self.failed(cfg, send)
    }

    /// Tells the user the save failed: the popup with what to do and how long is left, the offer
    /// to save again while the moment is still in the replay, and the reason for the status line.
    /// The app never asks OBS again by itself. With no file at all, the clips folder is made
    /// again if it's gone (OBS drops a save quietly then), so the next press can work.
    fn failed(&mut self, cfg: Option<&Config>, send: &dyn Fn(Event)) -> anyhow::Result<Option<String>> {
        let Some(flow) = self.flow.as_ref() else { return Ok(None) };
        let Stage::Failed { reason, saveable_until } = flow.stage else { return Ok(None) };
        // Before anything else: the next press's `begin` (on this thread) then knows it failed.
        if let Some(p) = SAVES.lock().unwrap().press.as_mut().filter(|p| p.at == flow.at) {
            p.failed = true;
        }
        let unsure = flow.gone_unsure();
        recorder::save_done();
        let folder = match cfg {
            Some(cfg) if reason == save_flow::Failure::NoFile => std::fs::create_dir_all(&cfg.folder).err().map(|e| format!(" The clips folder {} isn't there and couldn't be made ({e}), so saves can't work until it's back.", cfg.folder)),
            _ => None,
        };
        let left = saveable_until.saturating_duration_since(Instant::now());
        toast::show(toast::Kind::Warning, "Clip not saved", save_flow::not_saved_detail(cfg.map_or("", |c| c.hotkey.as_str()), left, reason, unsure));
        if !left.is_zero() {
            self.offered = true;
            send(Event::SaveAgain(Some(saveable_until)));
        }
        let says = recorder::obs_error_since(&self.log, recorder::About::Save).map_or_else(|| "Check the clips folder and the OBS log.".to_string(), |l| format!("OBS says: {l}"));
        anyhow::bail!("{}{} {says}", save_flow::reason_text(reason), folder.unwrap_or_default())
    }
}

pub fn run(cmds: Receiver<Cmd>, events: Sender<Event>, repaint: Repaint) {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");
    let mut client: Option<Client> = None;
    let mut cfg: Option<Config> = None;
    let mut last_launch = Instant::now();
    let mut watching = false;
    // Devices that came or went and the running recorder doesn't follow yet, with their moves.
    let mut devices_moved: Option<Vec<(String, String)>> = None;
    // Whether the replay buffer should be on, and when we connected (to spot a buffer that never
    // starts), with where OBS's log ended then (what it logged since is quoted when it doesn't).
    let mut want_buffer = false;
    let (mut connected_at, mut connected_log) = (Instant::now(), recorder::LogMark::default());
    let mut reported_stuck = false;
    // Watchdog: tries at turning a buffer back on that went off by itself, when the last one was,
    // and whether the user was told it stopped (so they hear when it's back).
    // `seen_on`: the buffer ran since replay was last turned on, so it going off is news (a first
    // start that's just slow isn't).
    let (mut revive_tries, mut revived_at, mut told_stopped, mut seen_on) = (0u32, ago(60), false, false);
    let mut last_checkin = Instant::now();
    // The save on its way, from the press to a saved clip or a failure.
    let mut saving = Saving::default();
    let mut reported_no_connect = false;
    let (mut disk_checked, mut disk_low) = (ago(60), false);
    let (mut sampler, mut sampled) = (perf::Sampler::recorder_only(), Instant::now());
    let last_state = Cell::new((false, false));
    // Follow the mouse: checked every second, while the health check stays at every 2 s.
    let mut follow: Option<Follow> = None;
    let mut checked = Instant::now();
    // Since when the recorder hasn't answered (None while it does or was just started), when to
    // look next whether its process is there, and restarts of one that runs but doesn't work.
    let (mut unreachable_since, mut look, mut rescue): (Option<Instant>, _, Rescue) = (None, Backoff::new(), Rescue::default());
    // The PC woke, and what instant replay kept still holds the time it slept.
    let mut woke: Option<Wake> = None;
    let mut awake = Awake::default();
    // Since when there's been no recorder to talk to, whatever was tried meanwhile (`remind`).
    let mut down_since: Option<Instant> = None;

    // Everything shown in the footer also goes to the app log, along with on/off changes.
    // State is only sent when it changes: the window drains events only while it's open, so
    // a repeat every 2 s would pile up while the app sits in the tray.
    let send = |e: Event| {
        match &e {
            Event::Status(s) => log::write(s),
            &Event::State { connected, buffer } => {
                // Every change the worker sees in the buffer passes here.
                state_seen(connected, buffer);
                let (was_connected, was_buffer) = last_state.replace((connected, buffer));
                if (connected, buffer) == (was_connected, was_buffer) {
                    return;
                }
                if connected != was_connected {
                    log::write(if connected { "Recorder connected." } else { "Recorder disconnected." });
                }
                if connected && buffer != was_buffer {
                    log::write(if buffer { "Replay buffer on." } else { "Replay buffer off." });
                }
            }
            Event::EncoderSkipped { frames, .. } => log::write(&format!("The encoder skipped {frames} frames; suggesting a lighter Encoder effort.")),
            Event::Recording(_) | Event::MicMuted(_) | Event::DevicesFollowed | Event::SaveAgain(_) | Event::Black(_) => {}
        }
        let _ = events.send(e);
        repaint();
    };
    let report = |result: anyhow::Result<Option<String>>| match result {
        Ok(Some(msg)) => send(Event::Status(msg)),
        Ok(None) => {}
        Err(e) => {
            with_session(|s| s.errors += 1);
            send(Event::Status(format!("Error: {e:#}")))
        }
    };

    loop {
        let tick = if follow.is_some() { 1 } else { 2 };
        let cmd = match cmds.recv_timeout(Duration::from_secs(tick)) {
            Ok(cmd) => Some(cmd),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => break,
        };
        if let (Some(Cmd::Start(c)), false) = (&cmd, watching) {
            let (password, events, repaint) = (c.recorder_password.clone(), events.clone(), repaint.clone());
            std::thread::spawn(move || watch_saves(password, events, repaint));
            watching = true;
        }
        let cmd = match cmd {
            Some(Cmd::ToggleReplay) => Some(Cmd::SetReplay(toggled(client.is_some(), last_state.get().1, want_buffer))),
            c => c,
        };
        if let Some(w) = sleep::take_woke()
            && cfg.is_some()
        {
            log::write(&format!("The PC woke{}; checking the recorder.", w.slept.map(|t| format!(" after {} min", t.as_secs() / 60)).unwrap_or_default()));
            let now = Instant::now();
            woke = Some(Wake { at: w.at, heard: now, tries: 0 });
            // Waits from before counted the sleep too: a recorder that's just waking isn't stuck.
            (connected_at, look) = (now, Backoff::new());
            (unreachable_since, down_since) = (unreachable_since.map(|_| now), down_since.map(|_| now));
        }
        let starts = matches!(cmd, Some(Cmd::Start(_)));
        if starts {
            // Closing the last one and starting this one can take a while.
            remind::stands(remind::Standing::Starting, want_buffer);
        }
        // Turned on or off by the user (the switch, the tray, the key), not by auto-pause.
        let by_hand = matches!(cmd, Some(Cmd::SetReplay(_)));
        // A command that hangs counts as a recorder that's gone. A start has its own limits, and
        // the health check gives up on each request by itself, so it can go on to reconnect.
        let limit = (!matches!(cmd, None | Some(Cmd::Start(_)))).then_some(COMMAND_WITHIN);
        let result: anyhow::Result<Option<String>> = rt.block_on(within(limit, async {
            match cmd {
                Some(Cmd::Start(new_cfg)) => {
                    // New settings restart OBS: a full recording is finished and kept first.
                    if let Some(c) = client.take() {
                        let finished = tokio::time::timeout(Duration::from_secs(15), recorder::finish_recording(&c)).await;
                        match finished.unwrap_or_else(|_| Err(anyhow::anyhow!("the recorder didn't answer"))) {
                            Ok(Some(path)) => {
                                send(Event::Recording(false));
                                feedback("Recording saved", std::path::Path::new(&path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), None);
                                send(Event::Status(format!("Recording saved before the recorder restarted: {path}")));
                            }
                            Ok(None) => {}
                            Err(e) => log::write(&format!("Couldn't stop the full recording before restarting the recorder: {e:#}")),
                        }
                    }
                    follow = None;
                    send(Event::State { connected: false, buffer: false });
                    send(Event::Recording(false));
                    begin_session();
                    with_session(recorder_restarted);
                    set_clips_folder(&new_cfg.folder);
                    blank::recording_with(&new_cfg);
                    TRACKS.store(new_cfg.track_count.clamp(1, 6), Ordering::Relaxed);
                    MIC_MIXED.store(recorder::mic_mixed_tracks(&new_cfg), Ordering::Relaxed);
                    // Instant replay starts on at first; after that new settings keep it as it
                    // was (turned off, or paused with no game open).
                    want_buffer = want_buffer || cfg.is_none();
                    // Set first, so a start that fails is tried again by the health check, every 20 s.
                    (last_launch, unreachable_since) = (Instant::now(), None);
                    // It starts with the devices as they are in these settings; whoever waits for
                    // them hears so once it's connected.
                    if let Some(moves) = &mut devices_moved {
                        moves.clear();
                    }
                    let new_cfg = cfg.insert(*new_cfg);
                    let restarted = recorder::restart(new_cfg);
                    rec_lost(None, &send);
                    restarted?;
                    (reported_stuck, reported_no_connect, revive_tries, told_stopped, seen_on) = (false, false, 0, false, false);
                    Ok(Some("Starting the recorder...".into()))
                }
                Some(Cmd::Save) => {
                    let buffer = replay_on(client.as_ref(), last_state.get().1, &send).await;
                    let starting = cfg.is_some() && last_launch.elapsed() < Duration::from_secs(60);
                    if let Some((title, detail, why)) = refusal(client.is_some(), buffer, starting, autopause::PAUSED.load(Ordering::Relaxed)) {
                        toast::show(toast::Kind::Warning, title, detail.into());
                        anyhow::bail!("Nothing was saved: {why}.");
                    }
                    let c = client.as_ref().ok_or_else(|| anyhow::anyhow!("The recorder is still starting, try again in a few seconds"))?;
                    // OBS drops the save without a word if the clip folder is gone (e.g. a removed drive).
                    if let Some(cfg) = &cfg {
                        let _ = std::fs::create_dir_all(&cfg.folder);
                    }
                    // Marked first, so a recorder closed right after the click waits for the clip.
                    recorder::save_asked();
                    // The press is now, before OBS is asked: a clip that lands before `begin` is its.
                    // The popup too (it claims nothing), though the save is followed only once
                    // OBS took it.
                    let (at, run, game) = (Instant::now(), buffer_now().run, clips::saving_folder_name());
                    if SAVE_POPUP.load(Ordering::Relaxed) {
                        toast::show_saving("Saving clip...", game.clone(), at);
                    }
                    if let Err(e) = ask(c.replay_buffer().save()).await {
                        recorder::save_done();
                        toast::show(toast::Kind::Warning, "Clip not saved", "The recorder didn't take the save. Open Replay Vault to see why".into());
                        return Err(e);
                    }
                    // Its clip landed already: Clip saved says so (and the status line).
                    Ok((saving.begin(at, run, game, &send) != Begun::Landed).then(|| "Saving clip...".into()))
                }
                Some(Cmd::SaveKeyPressed { run, at }) => {
                    let buffer = replay_on(client.as_ref(), last_state.get().1, &send).await;
                    let starting = cfg.is_some() && last_launch.elapsed() < Duration::from_secs(60);
                    if let Some((title, detail, why)) = refusal(client.is_some(), buffer, starting, autopause::PAUSED.load(Ordering::Relaxed)) {
                        // Pressed just before the recorder closed, and seen only now: it was saved.
                        if SAVES.lock().unwrap().landings.take_since(at, &save_flow::Before::default(), None).is_some() {
                            return Ok(None);
                        }
                        toast::show(toast::Kind::Warning, title, detail.into());
                        return Ok(Some(format!("The save key was pressed while {why}; nothing was saved.")));
                    }
                    // OBS drops the save without a word if the clip folder is gone; the next press works.
                    if let Some(cfg) = &cfg {
                        let _ = std::fs::create_dir_all(&cfg.folder);
                    }
                    // Followed like a click on Save clip (`begin` finds a clip that landed already).
                    recorder::save_asked();
                    let game = clips::saving_folder_name();
                    if saving.begin(at, run, game.clone(), &send) == Begun::New && SAVE_POPUP.load(Ordering::Relaxed) {
                        toast::show_saving("Saving clip...", game, at);
                    }
                    Ok(None)
                }
                Some(Cmd::SetReplay(on) | Cmd::AutoReplay(on)) => {
                    // The watchdog starts over with what's wanted now, also when this try fails.
                    (reported_stuck, connected_at, revive_tries, seen_on) = (false, Instant::now(), 0, false);
                    connected_log = recorder::log_mark();
                    if !set_replay(client.as_ref(), on, by_hand, &mut want_buffer).await? {
                        return Ok(Some(if on { "Instant replay turns on once the recorder is running." } else { "Instant replay stays off once the recorder is running." }.into()));
                    }
                    told_stopped = false;
                    if on {
                        begin_session();
                    } else {
                        end_session("replay turned off");
                    }
                    send(Event::State { connected: true, buffer: on });
                    Ok(Some(if on { "Instant replay is on." } else { "Instant replay is off." }.into()))
                }
                Some(Cmd::ToggleRecord) => {
                    let c = client.as_ref().ok_or_else(|| anyhow::anyhow!("The recorder is still starting"))?;
                    let root = clips_folder();
                    let running = c.recording().status().await?.active;
                    // One that stopped by itself a moment ago: said first, then this press starts.
                    if !running && rec_now() == Rec::On {
                        rec_seen(RecSeen::Running(false), &send);
                    }
                    let press = rec_now().press(running);
                    if press == RecPress::Wait {
                        Ok(Some("The recording is still starting.".into()))
                    } else if press == RecPress::Stop {
                        recording_ending();
                        let path = match c.recording().stop().await {
                            Ok(path) => path,
                            Err(e) => {
                                // Still running, as far as OBS said; the health check looks again.
                                rec_set(Rec::On);
                                return Err(e.into());
                            }
                        };
                        recorder::recording_stopped(&path);
                        // Stopped and saved, whatever happens to the folder change below.
                        send(Event::Recording(false));
                        feedback("Recording saved", std::path::Path::new(&path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), None);
                        // Replays go back to the clips folder. OBS refuses the change ("OutputRunning")
                        // until it has finished closing the file, which takes a moment.
                        let dir = root.display().to_string();
                        let mut tries = 0;
                        while let Err(e) = c.config().set_record_directory(&dir).await {
                            tries += 1;
                            if tries > 20 {
                                return Err(anyhow::Error::from(e).context(format!("Recording saved: {path}, but replays couldn't be pointed back at the clips folder")));
                            }
                            tokio::time::sleep(Duration::from_millis(250)).await;
                        }
                        REC_FOLDER_SET.store(false, Ordering::Relaxed);
                        Ok(Some(format!("Recording saved: {path}")))
                    } else {
                        // OBS has one output folder for recordings and replays alike; replays saved
                        // meanwhile are moved back out when they land.
                        let dir = root.join("Recordings");
                        std::fs::create_dir_all(&dir)?;
                        *REC_LOG.lock().unwrap() = Some(recorder::log_mark());
                        REC_FOLDER_SET.store(true, Ordering::Relaxed);
                        c.config().set_record_directory(&dir.display().to_string()).await?;
                        // Set first: OBS's events can come before its answer. The app and the user
                        // hear of it once OBS says it started (`rec_seen`).
                        rec_set(Rec::Asked { at: Instant::now(), begun: false });
                        if let Err(e) = c.recording().start().await {
                            // Not recording after all: the health check points replays back at the
                            // clips folder.
                            rec_set(Rec::Off);
                            return Err(e.into());
                        }
                        Ok((rec_now() != Rec::On).then(|| "Starting the recording...".into()))
                    }
                }
                Some(Cmd::Devices { devices, moves }) => {
                    let Some(cfg) = &mut cfg else { return Ok(None) };
                    cfg.devices = devices;
                    // Kept until it's done: with no recorder to ask it's done once connected, and
                    // with one that fails the health check tries again.
                    devices_moved.get_or_insert_default().extend(moves);
                    if let Some(c) = &client
                        && follow_pending(&mut devices_moved, async |moves| follow_devices(c, cfg, moves).await).await.map_err(|e| e.context("The recorder couldn't follow the sound devices yet; trying again"))?
                    {
                        send(Event::DevicesFollowed);
                    }
                    Ok(None)
                }
                Some(Cmd::Screenshot) => {
                    let c = client.as_ref().ok_or_else(|| anyhow::anyhow!("The recorder is still starting"))?;
                    let game = clips::saving_folder_name();
                    autopause::saved_from(&game);
                    let dir = destination(clips_folder(), &game);
                    std::fs::create_dir_all(&dir)?;
                    let path = dir.join(format!("Screenshot {}.png", clips::stamp(std::time::SystemTime::now())));
                    c.sources()
                        .save_screenshot(obws::requests::sources::SaveScreenshot {
                            source: obws::requests::sources::SourceId::Name("Replay"),
                            format: "png",
                            width: None,
                            height: None,
                            compression_quality: None,
                            file_path: &path,
                        })
                        .await?;
                    feedback("Screenshot saved", path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), None);
                    Ok(Some(format!("Screenshot saved: {}", path.display())))
                }
                Some(Cmd::ToggleMic) => {
                    let c = client.as_ref().ok_or_else(|| anyhow::anyhow!("The recorder is still starting"))?;
                    let mute = !MIC_MUTED.load(Ordering::Relaxed);
                    set_mics(c, mute).await?;
                    MIC_MUTED.store(mute, Ordering::Relaxed);
                    send(Event::MicMuted(mute));
                    toast::show(toast::Kind::Info, if mute { "Mic muted" } else { "Mic on" }, "In clips and recordings".into());
                    Ok(Some(if mute { "Mic muted." } else { "Mic unmuted." }.into()))
                }
                // Turned into SetReplay above.
                Some(Cmd::ToggleReplay) => Ok(None),
                // Health check: keep the connection alive and the recorder running.
                None => {
                    let Some(cfg) = &cfg else { return Ok(None) };
                    if let Some(c) = &client {
                        if let Some(f) = follow.as_mut()
                            && let Some(id) = f.step(display::under_pointer().map(|m| m.id).as_deref(), Instant::now())
                        {
                            let moved = ask(c.inputs().set_settings(obws::requests::inputs::SetSettings {
                                input: obws::requests::inputs::InputId::Name("Screen"),
                                settings: &serde_json::json!({ "monitor_id": id }),
                                overlay: Some(true),
                            }))
                            .await;
                            // Not fatal: the health check below still runs and notices a gone recorder.
                            if let Err(e) = moved {
                                log::write(&format!("Couldn't move the capture to the monitor under the mouse: {e}"));
                            }
                        }
                        if checked.elapsed() < Duration::from_millis(1900) {
                            return Ok(None);
                        }
                        checked = Instant::now();
                        if let Ok(st) = ask(c.general().stats()).await
                            && let Ok(buffer) = ask(c.replay_buffer().status()).await.or_else(|e| if e.is::<NoAnswer>() { Err(e) } else { Ok(false) })
                        {
                            let buffer = keep_off(c, buffer, want_buffer).await;
                            send(Event::State { connected: true, buffer });
                            if buffer || !want_buffer {
                                rescue.worked();
                            }
                            check_recording(c, false, &send).await;
                            // It didn't work when they changed (said then).
                            if follow_pending(&mut devices_moved, async |moves| follow_devices(c, cfg, moves).await).await.unwrap_or(false) {
                                send(Event::DevicesFollowed);
                            }
                            // Skipped frames in this run (these settings): suggest a lighter Encoder
                            // effort, once per effort per session.
                            let effort = cfg.encoder_effort.min(2);
                            let mut skipped = None;
                            // One started since has nothing from before the sleep.
                            woke = woke.take().filter(|w| last_launch <= w.at);
                            let frames = awake.count(Frames {
                                rendered: st.render_total_frames.into(),
                                render_lagged: st.render_skipped_frames.into(),
                                encoded: st.output_total_frames.into(),
                                encode_skipped: st.output_skipped_frames.into(),
                            }, woke.is_some() || sleep::waking());
                            with_session(|s| {
                                s.live = frames;
                                if s.live.encoder_struggling() && s.skip_warned & 1 << effort == 0 {
                                    s.skip_warned |= 1 << effort;
                                    skipped = Some(s.live.encode_skipped);
                                }
                            });
                            if let Some(frames) = skipped
                                && recorder::lighter_effort(effort).is_some()
                            {
                                send(Event::EncoderSkipped { frames, effort });
                            }
                            if sampled.elapsed() > Duration::from_secs(5) {
                                sampled = Instant::now();
                                sampler.tick(recorder::pid());
                                if let Some(u) = sampler.recorder {
                                    with_session(|s| s.load.add(u));
                                }
                            }
                            if last_checkin.elapsed() > Duration::from_secs(3600) {
                                last_checkin = Instant::now();
                                with_session(|s| log::write(&format!("Hourly check: {}", summary(s))));
                            }
                            // The PC slept: instant replay starts over, and the recorder stays unless
                            // that doesn't work. A full recording goes on either way.
                            if let Some(w) = &mut woke {
                                let saving = saving.flow.as_ref().is_some_and(Save::is_active);
                                match wake_step(want_buffer, buffer, saving, w.heard.elapsed(), w.tries) {
                                    WakeStep::Done => woke = None,
                                    WakeStep::Wait => return Ok(None),
                                    WakeStep::StartOver => {
                                        w.tries += 1;
                                        let replay = c.replay_buffer();
                                        let done = start_over(
                                            async || ask(replay.stop()).await,
                                            async || {
                                                let on = ask(replay.status()).await?;
                                                if !on {
                                                    buffer_set(false);
                                                }
                                                Ok(on)
                                            },
                                            async || ask(replay.start()).await,
                                        );
                                        match done.await {
                                            Ok(true) => {
                                                buffer_set(true);
                                                (woke, connected_at) = (None, Instant::now());
                                                connected_log = recorder::log_mark();
                                                return Ok(Some("Instant replay is on. It started over, as the PC was asleep.".into()));
                                            }
                                            Ok(false) => log::write("Instant replay is still stopping after the PC woke; trying again."),
                                            Err(e) if e.is::<NoAnswer>() => return Err(e),
                                            Err(e) => log::write(&format!("Couldn't start instant replay over after the PC woke: {e:#}")),
                                        }
                                        return Ok(None);
                                    }
                                    WakeStep::Restart => {
                                        woke = None;
                                        if ask(c.recording().status()).await.is_ok_and(|s| s.active) {
                                            log::write("Instant replay couldn't start over after the PC woke, and a full recording is running, so the recorder isn't restarted.");
                                            return Ok(None);
                                        }
                                        // The app is closing, and the recorder with it.
                                        if QUITTING.load(Ordering::Relaxed) {
                                            return Ok(None);
                                        }
                                        let now = Instant::now();
                                        rescue.restarted(now);
                                        with_session(|s| {
                                            s.restarts += 1;
                                            recorder_restarted(s);
                                        });
                                        last_launch = now;
                                        rec_lost(None, &send);
                                        recorder::restart(cfg)?;
                                        (last_launch, unreachable_since) = (Instant::now(), None);
                                        return Ok(Some("Instant replay couldn't start over after the PC woke. Restarting the recorder...".into()));
                                    }
                                }
                            }
                            // Watchdog: replay should be on but isn't (it never started, or stopped
                            // by itself). Turn it back on, up to 3 times 20 s apart, and say so; then
                            // restart the recorder (spaced out by `rescue`) and start over.
                            if want_buffer && buffer {
                                if told_stopped {
                                    toast::show(toast::Kind::Info, "Instant replay is back on", "Clips are being kept again".into());
                                }
                                (revive_tries, told_stopped, reported_stuck, seen_on) = (0, false, false, true);
                                // However it came on (a request that timed out, a recorder that
                                // restarted after it was turned on), unless one is open.
                                begin_session();
                            } else if want_buffer && connected_at.elapsed() > Duration::from_secs(10) {
                                let step = revive_step(revive_tries, revived_at.elapsed(), rescue.due(Instant::now()) && !QUITTING.load(Ordering::Relaxed));
                                // A restart would end a full recording: it waits until that's stopped.
                                let step = match step {
                                    Revive::Restart if ask(c.recording().status()).await.is_ok_and(|s| s.active) => Revive::Wait,
                                    s => s,
                                };
                                let obs_says = || match recorder::obs_error_since(&connected_log, recorder::About::Output) {
                                    Some(line) => format!("Instant replay is off and didn't start again. OBS says: {line}"),
                                    None => "Instant replay is off and didn't start again. Check the OBS log.".into(),
                                };
                                if step == Revive::Restart {
                                    let first = !reported_stuck;
                                    reported_stuck = true;
                                    if first {
                                        toast::show(toast::Kind::Warning, "Instant replay is off", "It didn't start again. Restarting the recorder".into());
                                    }
                                    let msg = format!("{} Restarting the recorder...", obs_says());
                                    let now = Instant::now();
                                    rescue.restarted(now);
                                    with_session(|s| {
                                        s.restarts += 1;
                                        recorder_restarted(s);
                                    });
                                    last_launch = now;
                                    rec_lost(None, &send);
                                    recorder::restart(cfg)?;
                                    (last_launch, unreachable_since) = (Instant::now(), None);
                                    return Ok(Some(msg));
                                }
                                if step == Revive::TurnOn {
                                    if seen_on && !told_stopped {
                                        told_stopped = true;
                                        toast::show(toast::Kind::Warning, "Instant replay stopped", "Turning it back on".into());
                                    }
                                    revive_tries += 1;
                                    revived_at = Instant::now();
                                    log::write(&format!("Instant replay is off but should be on; turning it back on (try {revive_tries} of 3)."));
                                    match ask(c.replay_buffer().start()).await {
                                        Ok(()) => {
                                            buffer_set(true);
                                            // Turning it off by hand or by auto-pause ended the last one.
                                            begin_session();
                                        }
                                        Err(e) => log::write(&format!("Couldn't turn instant replay back on: {e}")),
                                    }
                                } else if revive_tries >= 3 && !reported_stuck {
                                    // OBS refuses (bad folder, encoder error) and only says why in its
                                    // own log. Said once per stretch; a restart comes when it's due.
                                    reported_stuck = true;
                                    toast::show(toast::Kind::Warning, "Instant replay is off", "It didn't start again. Open Replay Vault to see why.".into());
                                    anyhow::bail!(obs_says());
                                }
                            }
                            // A full disk makes OBS fail quietly; warn once while it stays low.
                            if disk_checked.elapsed() > Duration::from_secs(60) {
                                disk_checked = Instant::now();
                                if let Some(free) = clips::free_space(&cfg.folder) {
                                    if free < LOW_DISK && !disk_low {
                                        disk_low = true;
                                        let msg = format!("Low disk space: {} left for clips in {}. Clips may fail to save.", clips::size(free), cfg.folder);
                                        toast::show(toast::Kind::Warning, "Low disk space", format!("{} left for clips", clips::size(free)));
                                        return Ok(Some(msg));
                                    }
                                    // A little above the line, so it doesn't flap.
                                    disk_low = disk_low && free < LOW_DISK + LOW_DISK / 5;
                                }
                            }
                            return Ok(None);
                        }
                        client = None;
                        send(Event::State { connected: false, buffer: false });
                    }
                    // Connected counts once a request is answered: a stuck recorder may still let us connect.
                    let reached = async {
                        let c = tokio::time::timeout(CONNECT_WITHIN, Client::connect("127.0.0.1", recorder::PORT, Some(cfg.recorder_password.as_str()))).await.map_err(|_| NoAnswer)??;
                        let buffer = ask(c.replay_buffer().status()).await.or_else(|e| if e.is::<NoAnswer>() { Err(e) } else { Ok(false) })?;
                        anyhow::Ok((c, buffer))
                    };
                    let now = Instant::now();
                    match reached.await {
                        Ok((c, buffer)) => {
                            let buffer = keep_off(&c, buffer, want_buffer).await;
                            // A restarted recorder starts with the mic muted already (its scene says
                            // so); muted again here in case that didn't take.
                            if MIC_MUTED.load(Ordering::Relaxed)
                                && let Err(e) = set_mics(&c, true).await
                            {
                                log::write(&format!("Couldn't mute the mic again on the restarted recorder: {e:#}"));
                            }
                            match follow_pending(&mut devices_moved, async |moves| follow_devices(&c, cfg, moves).await).await {
                                Ok(true) => send(Event::DevicesFollowed),
                                Ok(false) => {}
                                Err(e) => log::write(&format!("The recorder couldn't follow the sound devices yet; trying again: {e:#}")),
                            }
                            send(Event::State { connected: true, buffer });
                            // The app took a recorder out of reach for one that isn't recording.
                            check_recording(&c, true, &send).await;
                            send(Event::Recording(rec_now() == Rec::On));
                            client = Some(c);
                            // A new recorder run: instant replay failing to start again is news again.
                            (connected_at, revive_tries, reported_stuck, unreachable_since, look) = (Instant::now(), 0, false, None, Backoff::new());
                            connected_log = recorder::log_mark();
                            // A (re)started recorder shows the chosen monitor again.
                            follow = cfg.follows_mouse().then(|| recorder::chosen_monitor(cfg)).flatten().map(|m| Follow::new(m.id));
                            reported_no_connect = false;
                            // The buffer often starts a moment after OBS connects; the header shows its live state.
                            Ok(Some("Connected to the recorder.".into()))
                        }
                        Err(_) => {
                            let since = *unreachable_since.get_or_insert(now);
                            // Whether the recorder's process is gone, looked at less often the longer
                            // it can't be reached (each look starts tasklist).
                            let gone = (!QUITTING.load(Ordering::Relaxed) && last_launch.elapsed() > Duration::from_secs(20) && look.due(now)).then(|| {
                                look.looked(now);
                                !recorder::is_running()
                            });
                            match gone {
                                // Recorder died (or was closed from its tray icon): bring it back, at most every 20 s.
                                Some(true) => {
                                    with_session(|s| {
                                        s.restarts += 1;
                                        recorder_restarted(s);
                                    });
                                    if want_buffer && !told_stopped {
                                        told_stopped = true;
                                        toast::show(toast::Kind::Warning, "Instant replay stopped", "The recorder closed. Restarting it".into());
                                    }
                                    rec_lost(Some("The recorder closed"), &send);
                                    // Set first: a restart that fails waits 20 s before the next try.
                                    (last_launch, unreachable_since) = (Instant::now(), None);
                                    recorder::restart(cfg)?;
                                    Ok(Some("Recorder stopped, restarting it...".into()))
                                }
                                // Running but stuck: closed (after a save or recording it was writing
                                // is finished, up to recorder::SAVE_WAIT) and started again.
                                Some(false) if rescue.hung(since, now) => {
                                    rescue.restarted(now);
                                    with_session(|s| {
                                        s.restarts += 1;
                                        recorder_restarted(s);
                                    });
                                    if want_buffer && !told_stopped {
                                        told_stopped = true;
                                        toast::show(toast::Kind::Warning, "Instant replay stopped", "The recorder stopped answering. Restarting it".into());
                                    }
                                    rec_lost(Some("The recorder stopped answering"), &send);
                                    log::write(&format!("The recorder is running but hasn't answered for {} s; closing it and starting it again.", now.saturating_duration_since(since).as_secs()));
                                    last_launch = Instant::now();
                                    recorder::restart(cfg)?;
                                    // Closing a stuck recorder can take a while; its replacement gets its own start time.
                                    (last_launch, unreachable_since) = (Instant::now(), None);
                                    Ok(Some("The recorder stopped answering, restarting it...".into()))
                                }
                                // Running but never answering: usually another app holds the port.
                                _ if !reported_no_connect && last_launch.elapsed() > Duration::from_secs(30) => {
                                    reported_no_connect = true;
                                    let why = recorder::obs_error_since(&recorder::launch_log(), recorder::About::Reach).map(|l| format!(" OBS says: {l}")).unwrap_or_default();
                                    anyhow::bail!("Can't reach the recorder on port {}. Another app may be using that port, or the recorder didn't start.{why}", recorder::PORT)
                                }
                                _ => Ok(None),
                            }
                        }
                    }
                }
            }
        }));
        if let Err(e) = &result
            && e.is::<NoAnswer>()
        {
            client = None;
            unreachable_since.get_or_insert_with(Instant::now);
            send(Event::State { connected: false, buffer: false });
        }
        report(result);
        if client.is_some() {
            down_since = None;
        } else if starts || down_since.is_none() {
            down_since = Some(Instant::now());
        }
        if cfg.is_some() {
            remind::stands(if woke.is_some() { remind::Standing::Starting } else { remind::Standing::of(&remind::Seen {
                connected: client.is_some(),
                down: down_since.map_or(Duration::ZERO, |d| d.elapsed()),
                buffer: last_state.get().1,
                want: want_buffer,
                paused: autopause::PAUSED.load(Ordering::Relaxed),
                gave_up: reported_stuck,
            }) }, want_buffer);
        }
        // The save on its way, looked at about once a second while there is one.
        if saving.due() {
            report(saving.tick(cfg.as_ref(), &events, &repaint, &send));
        }
    }
}

/// Brings a just-saved clip's sound back to the middle if a track is louder on one side all the
/// way through (a balance setting in Windows or another app, a one-sided mic), so it plays even
/// for whoever it's shared with. Stays stereo. On any failure the clip is kept as it was.
/// `energy` is the clip's channel_energy.
fn center_clip(path: &std::path::Path, energy: &[(f64, f64)]) {
    // The fixed copy is an MP4; never put one under another kind's name (our recorder writes MP4).
    if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("mp4")) {
        return;
    }
    // Under a name the clip list never shows, so a copy a crash leaves is never taken for a clip.
    // Claimed first, as the writer writes over a file at its name: one that's there (a clip
    // renamed to it in capitals is the same file to Windows) is left as it is, and so is the clip.
    let tmp = crate::clips::centering_temp(path);
    if let Err(e) = crate::clips::claim(&tmp) {
        log::write(&format!("Didn't center a clip's sound, kept it as saved: couldn't make {} ({e})", tmp.display()));
        return;
    }
    let swap = || replace_checked(&tmp, path, crate::clips::flush, differs);
    match media::center(path, &tmp, energy, MIC_MIXED.load(Ordering::Relaxed)).and_then(|fixed| if fixed { swap().map(|()| true) } else { Ok(false) }) {
        Ok(true) => log::write(&format!("Centered a clip's sound (one side was louder): {}", path.display())),
        Ok(false) => {
            let _ = std::fs::remove_file(&tmp);
        }
        Err(e) => {
            if path.exists() {
                let _ = std::fs::remove_file(&tmp);
            }
            log::write(&format!("Couldn't center a clip's sound, kept it as saved: {e:#} ({})", path.display()));
        }
    }
}

/// Puts `tmp` in place of the clip at `path`, once `flush` has it on the disk and `differs` finds
/// nothing wrong with it against the clip. Otherwise the clip stays as it is.
fn replace_checked(tmp: &std::path::Path, path: &std::path::Path, flush: impl Fn(&std::path::Path) -> std::io::Result<()>, differs: impl Fn(&std::path::Path, &std::path::Path) -> Option<String>) -> anyhow::Result<()> {
    flush(tmp)?;
    if let Some(why) = differs(tmp, path) {
        anyhow::bail!("the new copy isn't right: {why}");
    }
    // rename replaces the original in one step on Windows, so there's never a moment with neither.
    // Something can hold the new clip for a moment (antivirus, Explorer's thumbnails), so retry.
    let mut tries = 0;
    loop {
        match std::fs::rename(tmp, path) {
            Err(e) if tries < 10 && e.kind() == std::io::ErrorKind::PermissionDenied => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(500));
            }
            r => return Ok(r?),
        }
    }
}

/// What the centered copy `tmp` lacks of the clip at `path`, if anything: it doesn't play, or its
/// length or number of sound tracks isn't the clip's.
pub(crate) fn differs(tmp: &std::path::Path, path: &std::path::Path) -> Option<String> {
    if let Some(why) = unplayable(tmp) {
        return Some(why);
    }
    let read = |p: &std::path::Path| Some((media::audio_tracks(p).ok()?, media::duration(p).ok()?));
    match (read(tmp), read(path)) {
        (Some((a, secs)), Some((b, of))) if a == b && (secs - of).abs() < 1.0 => None,
        (new, old) => Some(format!("tracks and seconds {new:?}, not {old:?}")),
    }
}

/// `secs` before now, or now if the PC hasn't been on that long (Instant can't go before boot).
fn ago(secs: u64) -> Instant {
    Instant::now().checked_sub(Duration::from_secs(secs)).unwrap_or_else(Instant::now)
}

fn clip_saved(path: &std::path::Path, events: &Sender<Event>, repaint: &Repaint) {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    feedback("Clip saved", name, Some(path));
    let msg = format!("Clip saved: {}", path.display());
    log::write(&msg);
    let _ = events.send(Event::Status(msg));
    repaint();
}

/// What's wrong with a just-saved clip, if anything: missing or empty, unreadable, under a second,
/// fewer sound tracks than the recorder writes, or track 1 (the full mix) silent from start to
/// end (no sound at all reached the recorder; quiet sound still counts). `energy` is the clip's
/// channel_energy, when it could be read.
fn check_clip(path: &std::path::Path, tracks: usize, energy: Option<&[(f64, f64)]>) -> Option<String> {
    if let Some(problem) = unplayable(path) {
        return Some(problem);
    }
    let got = media::audio_tracks(path).unwrap_or(0);
    if got < tracks {
        return Some(format!("it has {got} of {tracks} sound tracks."));
    }
    if energy.is_some_and(|e| e.first().is_none_or(|&(l, r)| l + r == 0.0)) {
        return Some("it has no sound at all. If something was playing, check the Audio page.".into());
    }
    None
}

/// Why a clip doesn't play, if it doesn't: missing or empty, can't be opened, or under a second.
fn unplayable(path: &std::path::Path) -> Option<String> {
    if std::fs::metadata(path).map_or(0, |m| m.len()) == 0 {
        return Some("the file is missing or empty.".into());
    }
    let Ok(len) = media::duration(path) else { return Some("it can't be opened.".into()) };
    (len < 1.0).then(|| "it's under a second long.".into())
}

/// File names (lowercase) of the last saved clips handled, as the recorder named them.
static HANDLED: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Marks the clip the recorder saved at `path` as handled; false if it already was (reported, and
/// found in the clips folder too).
fn claim(path: &std::path::Path) -> bool {
    let name = path.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    let mut handled = HANDLED.lock().unwrap();
    if handled.contains(&name) {
        return false;
    }
    if handled.len() >= 64 {
        handled.remove(0);
    }
    handled.push(name);
    true
}

/// How the recorder names a replay it saved: OBS's "Replay" prefix and the date in one of
/// `recorder::NAME_STYLES` ("Replay 11-15-2026 12-05-20 AM.mp4"; OBS puts the prefix in front
/// although the recorder's settings leave it empty), or the date alone ("2026-11-06 18-42-33.mp4",
/// also how a full recording is named).
#[derive(Clone, Copy, PartialEq, Debug)]
enum Named {
    Replay,
    DateOnly,
}

/// How the recorder named the video at `path`, if it did and `place` hasn't put a game in front yet.
fn recorder_named(path: &std::path::Path) -> Option<Named> {
    let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    if !matches!(ext.as_str(), "mp4" | "mkv" | "mov") {
        return None;
    }
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let (named, date) = match stem.strip_prefix(recorder::REPLAY_PREFIX) {
        Some(date) => (Named::Replay, date),
        None => (Named::DateOnly, stem.as_ref()),
    };
    recorder::is_stamp(date).then_some(named)
}

/// Clips in `folder` that are still as the recorder named them: what a missed saved-clip report
/// leaves, and what a save in progress is writing. Which of them are new is told by what was there
/// before (`save_flow::Before`), not by file times, which a drive with another clock (a NAS) gets
/// wrong. The clips folder itself is looked at, where the recorder writes, and its Recordings
/// folder, where replays land during a full recording (only "Replay ..." names there: the
/// recording is named by the date alone). Game folders only get clips that were handled already.
fn recorder_files(folder: &std::path::Path) -> Vec<std::path::PathBuf> {
    let look = |dir: &std::path::Path, only_replays: bool| {
        std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter(move |e| recorder_named(&e.path()).is_some_and(|n| !only_replays || n == Named::Replay) && e.metadata().is_ok_and(|m| m.is_file()))
            .map(|e| e.path())
    };
    let mut found: Vec<_> = look(folder, false).chain(look(&folder.join("Recordings"), true)).collect();
    found.sort();
    found
}

/// A clip the recorder saved, reported by OBS or `found` on disk (its report missed): moved into
/// place with the popup, then checked. A found clip is first checked to play (off the listener's
/// event loop): one that doesn't is kept as it is and counts as a failed save. Handled once
/// however often it turns up. It's the waiting save's (its game, its flow) unless its file was
/// there before that save was asked for (`landing`). Returns whether it was handed on (a video in
/// the clips folder, not handled already). One that isn't resolves no save.
fn handle_saved(path: std::path::PathBuf, found: bool, events: &Sender<Event>, repaint: &Repaint) -> bool {
    let reported = Instant::now();
    let Some(root) = clip_root(&path) else {
        recorder::save_done();
        log::write(&format!("Ignored a saved-clip report that isn't a video in the clips folder (or is gone): {}", path.display()));
        return false;
    };
    let Some(press) = landing(&path, found) else { return false };
    recorder::save_done();
    if !found {
        with_session(|s| s.clips += 1);
    }
    let (events, repaint) = (events.clone(), repaint.clone());
    // Moving and checking take a moment; don't hold up the event stream.
    std::thread::spawn(move || {
        if found {
            let problem = unplayable(&path);
            found_checked(&path, press.as_ref().map(|p| p.at), problem.is_none());
            if let Some(problem) = problem {
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                toast::show(toast::Kind::Warning, "Found an unfinished clip", name);
                log::write(&format!("Found an unfinished clip, kept as it is: {problem} ({})", path.display()));
                return;
            }
            with_session(|s| s.clips += 1);
        }
        let game = blank::game_now(&root);
        let path = place(&path, root, press.as_ref().map(|p| p.game.clone()));
        let moved = Instant::now();
        clip_saved(&path, &events, &repaint);
        log::write(&save_flow::timing_line(press.as_ref().map(|p| (p.at, p.file_seen)), reported, moved, Instant::now()));
        if let Some(took) = press.as_ref().and_then(|p| save_flow::slow_write(p.at, p.file_seen, reported)) {
            log::write(&format!("This clip took {:.1} s to write.", took.as_secs_f32()));
            // Once per run, in the status line only (no popup during a game).
            if !SLOW_HINTED.swap(true, Ordering::Relaxed) {
                let hint = format!("Clips take about {} s to save on this drive. A faster drive, like an SSD, saves them quicker.", took.as_secs_f32().round());
                log::write(&hint);
                let _ = events.send(Event::Status(hint));
                repaint();
            }
        }
        // After the popup, so a long clip doesn't hold it up. One pass over
        // the sound serves both centering and the check, at background
        // priority (CPU and disk) so a game in front keeps its frames.
        unsafe {
            use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_MODE_BACKGROUND_BEGIN};
            let _ = SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN);
        }
        let energy = media::channel_energy(&path).inspect_err(|e| log::write(&format!("Couldn't read a clip's sound: {e:#} ({})", path.display()))).ok();
        if let Some(e) = &energy
            && CENTER_SOUND.load(Ordering::Relaxed)
        {
            center_clip(&path, e);
        }
        if let Some(problem) = check_clip(&path, TRACKS.load(Ordering::Relaxed) as usize, energy.as_deref()) {
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            toast::show(toast::Kind::Warning, "Check this clip", format!("{name}: {problem}"));
            let _ = events.send(Event::Status(format!("Check this clip: {problem} ({})", path.display())));
            log::write(&format!("Saved clip problem: {problem} ({})", path.display()));
            repaint();
        }
        if let Some(news) = blank::look(&path, game) {
            let _ = events.send(Event::Black(match news {
                blank::News::Black(why) => {
                    toast::show(toast::Kind::Warning, "This clip is black", "Open Replay Vault to see why".into());
                    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    Some(format!("{name} has no picture, it's black. {why}"))
                }
                blank::News::Back => None,
            }));
            repaint();
        }
    });
    true
}

/// Handles the clips in `found` (its own: `by_our_recorder`) the recorder has finished writing, as saved clips whose report was
/// missed (those it's still writing are reported when done, or followed by the save flow).
/// Returns how many it handed on.
fn handle_found(found: Vec<std::path::PathBuf>, events: &Sender<Event>, repaint: &Repaint) -> usize {
    let mut taken = 0;
    for path in found.into_iter().filter(|p| !recorder::held_for_writing(p)) {
        log::write(&format!("Found a clip whose saved report was missed: {}", path.display()));
        taken += usize::from(handle_saved(path, true, events, repaint));
    }
    taken
}

/// Listens for saved clips, whether from OBS's own hotkey or the Save button, and shows the popup.
fn watch_saves(password: String, events: Sender<Event>, repaint: Repaint) {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");
    rt.block_on(async move {
        // The recorder's files when the listener last connected (`Before::at_press`): every clip
        // it saved since was reported to us, or is new on disk when we connect again.
        let mut known: Option<(std::path::PathBuf, save_flow::Before)> = None;
        loop {
            if let Ok(Ok(client)) = tokio::time::timeout(CONNECT_WITHIN, Client::connect("127.0.0.1", recorder::PORT, Some(password.as_str()))).await
                && let Ok(mut stream) = client.events().map(Box::pin) {
                // Clips saved while nobody listened (the recorder restarting, say): the ones that
                // weren't there before. Replays still being written are looked at again every 5 s
                // and taken once they're let go (claim keeps one reported meanwhile from being
                // handled twice); a file named by the date alone that's still written isn't a
                // replay to wait for. Finished ones named by the date alone are still taken, in
                // case OBS ever leaves out "Replay" (`recorder_named`). Only what the recorder's
                // own log says it wrote is taken (`by_our_recorder`).
                let take = |done: Vec<std::path::PathBuf>| {
                    if !done.is_empty() {
                        handle_found(by_our_recorder(done, &recorder::replays_written()).0, &events, &repaint);
                    }
                };
                let folder = clips_folder();
                let files = recorder_seen(&folder);
                let (held, done): (Vec<_>, Vec<_>) = new_since(known.as_ref(), &folder, &files).into_iter().partition(|f| f.held);
                let mut writing: Vec<std::path::PathBuf> = held.into_iter().filter(|f| f.replay).map(|f| f.path).collect();
                take(done.into_iter().map(|f| f.path).collect());
                known = Some((folder, save_flow::Before::at_press(&files, None)));
                let mut health = tokio::time::interval(Duration::from_secs(5));
                loop {
                    tokio::select! {
                        ev = stream.next() => match ev {
                            Some(obws::events::Event::ReplayBufferSaved { path }) => { handle_saved(path, false, &events, &repaint); }
                            // Seen as it happens, not at the next health check.
                            Some(obws::events::Event::ReplayBufferStateChanged { state, .. }) => match state {
                                obws::events::OutputState::Started => buffer_seen(true, true),
                                obws::events::OutputState::Stopping | obws::events::OutputState::Stopped => buffer_seen(false, true),
                                _ => {}
                            },
                            // A full recording that started, didn't, or stopped by itself.
                            Some(obws::events::Event::RecordStateChanged { state, .. }) => {
                                let what = match state {
                                    obws::events::OutputState::Starting => Some(RecSeen::Starting),
                                    obws::events::OutputState::Started => Some(RecSeen::Started),
                                    obws::events::OutputState::Stopped => Some(RecSeen::Stopped),
                                    _ => None,
                                };
                                if let Some(what) = what {
                                    rec_seen(what, &|e| {
                                        if let Event::Status(s) = &e {
                                            log::write(s);
                                        }
                                        let _ = events.send(e);
                                        repaint();
                                    });
                                }
                            }
                            Some(_) => {}
                            None => break,
                        },
                        // The stream stays open after OBS goes away (e.g. a restart); notice and reconnect.
                        _ = health.tick() => {
                            if ask(client.general().version()).await.is_err() {
                                break;
                            }
                            if !writing.is_empty() {
                                let (done, still): (Vec<_>, Vec<_>) = std::mem::take(&mut writing).into_iter().filter(|p| p.exists()).partition(|p| !recorder::held_for_writing(p));
                                writing = still;
                                take(done);
                            }
                        }
                    }
                }
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::{Backoff, FOLLOW_DELAY, Follow, Frames, Rescue, Revive, revive_step};
    use std::time::{Duration, Instant};

    /// Instant replay that won't come back on gets 3 tries 20 s apart, then a recorder restart
    /// whenever one is due (never giving up), and the tries start over after it.
    #[test]
    fn watchdog_restarts_after_three_tries() {
        let s = Duration::from_secs;
        assert_eq!(revive_step(0, s(60), false), Revive::TurnOn);
        assert_eq!(revive_step(1, s(5), true), Revive::Wait, "20 s between tries");
        assert_eq!(revive_step(2, s(21), true), Revive::TurnOn);
        assert_eq!(revive_step(3, s(21), true), Revive::Restart);
        assert_eq!(revive_step(3, s(21), false), Revive::Wait, "a restart only when one is due");
        assert_eq!(revive_step(7, s(3600), true), Revive::Restart);
        // With the spacing of restarts: the first at once, the next 3 minutes later.
        let t0 = Instant::now();
        let mut r = Rescue::default();
        assert_eq!(revive_step(3, s(30), r.due(t0)), Revive::Restart);
        r.restarted(t0);
        assert_eq!(revive_step(3, s(30), r.due(t0 + s(60))), Revive::Wait);
        assert_eq!(revive_step(3, s(30), r.due(t0 + s(180))), Revive::Restart);
    }

    /// While the recorder can't be reached, its process is looked at after 2, 4, 8, 16 s, then
    /// every 30 s; not again before each look is due.
    #[test]
    fn process_looks_back_off() {
        let t0 = Instant::now();
        let mut b = Backoff::new();
        assert!(b.due(t0), "the first look is right away");
        let mut at = t0;
        let mut gaps = Vec::new();
        for _ in 0..7 {
            b.looked(at);
            let next = b.next.unwrap();
            assert!(!b.due(next - Duration::from_millis(1)));
            assert!(b.due(next));
            gaps.push(next.duration_since(at).as_secs());
            at = next;
        }
        assert_eq!(gaps, [2, 4, 8, 16, 30, 30, 30]);
    }

    /// A recorder that's running but silent is restarted once it's been silent for a minute, then
    /// no sooner than 3, 6, 12, 24, 30, 30 minutes after each restart that didn't help; once it
    /// works, the next wait is the shortest again.
    #[test]
    fn stuck_recorder_restarts_spaced_out() {
        let t0 = Instant::now();
        let s = |secs: u64| t0 + Duration::from_secs(secs);
        let mut r = Rescue::default();
        assert!(!r.hung(t0, s(59)), "under a minute silent");
        assert!(r.hung(t0, s(60)));
        // A silence that started after "now" (clock order) never underflows.
        assert!(!r.hung(s(100), s(60)));
        let mut at = s(60);
        let mut gaps = Vec::new();
        for _ in 0..6 {
            r.restarted(at);
            let gap = r.gap();
            assert!(!r.due(at + gap - Duration::from_secs(1)) && r.due(at + gap));
            // Silent again for long enough, but the gap rules.
            assert!(!r.hung(t0, at + gap - Duration::from_secs(1)));
            gaps.push(gap.as_secs() / 60);
            at += gap;
        }
        assert_eq!(gaps, [3, 6, 12, 24, 30, 30]);
        r.restarted(at);
        r.worked();
        assert_eq!(r.gap().as_secs(), 180);
        assert!(!r.due(at + Duration::from_secs(179)), "never more than once in 3 minutes");
        assert!(r.due(at + Duration::from_secs(180)));
    }

    #[test]
    fn follow_switches_after_the_mouse_stays() {
        let t0 = Instant::now();
        let at = |s: u64| t0 + Duration::from_secs(s);
        let mut f = Follow::new("main".into());
        assert_eq!(f.step(Some("main"), at(0)), None);
        // A quick pass over the other monitor and back: no switch.
        assert_eq!(f.step(Some("left"), at(1)), None);
        assert_eq!(f.step(Some("main"), at(2)), None);
        assert_eq!(f.step(Some("left"), at(4)), None);
        // In a gap between monitors: nothing changes, the wait goes on.
        assert_eq!(f.step(None, at(5)), None);
        assert_eq!(f.step(Some("left"), at(4) + FOLLOW_DELAY - Duration::from_millis(1)), None);
        assert_eq!(f.step(Some("left"), at(4) + FOLLOW_DELAY).as_deref(), Some("left"));
        // Already there: no repeat. Moving to a third monitor starts a new wait.
        assert_eq!(f.step(Some("left"), at(10)), None);
        assert_eq!(f.step(Some("right"), at(11)), None);
        assert_eq!(f.step(Some("main"), at(12)), None);
        assert_eq!(f.step(Some("main"), at(14)).as_deref(), Some("main"));
    }

    /// After a sleep instant replay starts over only if it's on and wanted: turned off or paused it
    /// stays so, and one that's off by itself is the watchdog's. A clip still being saved is waited
    /// for, not for good. The recorder is restarted only when it won't stop three times.
    #[test]
    fn a_wake_starts_replay_over() {
        use super::{WakeStep, wake_step};
        let s = Duration::from_secs;
        for on in [false, true] {
            for tries in 0..5 {
                assert_eq!(wake_step(false, on, false, s(1), tries), WakeStep::Done, "off or paused before the sleep");
            }
        }
        assert_eq!(wake_step(true, false, false, s(1), 0), WakeStep::Done, "the watchdog's");
        assert_eq!(wake_step(true, true, false, s(1), 0), WakeStep::StartOver);
        assert_eq!(wake_step(true, true, true, s(29), 0), WakeStep::Wait);
        assert_eq!(wake_step(true, true, true, s(30), 0), WakeStep::StartOver);
        assert_eq!(wake_step(true, false, false, s(9), 1), WakeStep::StartOver, "stopped by the last try");
        assert_eq!(wake_step(true, true, false, s(9), 3), WakeStep::Restart);
        assert_eq!(wake_step(true, false, false, s(9), 3), WakeStep::Done, "stopped, and won't start: the watchdog's");
    }

    /// Instant replay is started again only once it has stopped, also when it had stopped already;
    /// one that takes too long or fails to stop isn't started.
    #[test]
    fn starts_over_once_stopped() {
        use obws::error::Error;
        use obws::responses::StatusCode;
        let rt = tokio::runtime::Builder::new_current_thread().enable_time().build().unwrap();
        let run = |stop: Option<StatusCode>, looks: u32| {
            let (mut left, mut started) = (looks, false);
            let stopped = || stop.map_or(Ok(()), |code| Err(Error::Api { code, message: None }.into()));
            let done = rt.block_on(super::start_over(
                async || stopped(),
                async || {
                    left = left.saturating_sub(1);
                    Ok(left > 0)
                },
                async || {
                    started = true;
                    Ok(())
                },
            ));
            (done.ok(), started)
        };
        assert_eq!(run(None, 3), (Some(true), true));
        assert_eq!(run(Some(StatusCode::OutputNotRunning), 1), (Some(true), true));
        assert_eq!(run(None, 100), (Some(false), false));
        assert_eq!(run(Some(StatusCode::OutputDisabled), 1), (None, false));
    }

    /// The frames OBS takes for missed while the PC slept count neither as skipped nor in the session's
    /// report; the ones before and after do, and a restarted recorder starts from zero.
    #[test]
    fn a_sleep_skips_no_frames() {
        let at = |encoded, encode_skipped| Frames { rendered: encoded, render_lagged: 0, encoded, encode_skipped };
        let mut awake = super::Awake::default();
        let mut count = |encoded, skipped, after_sleep| {
            let f = awake.count(at(encoded, skipped), after_sleep);
            (f.encoded, f.encode_skipped, f.encoder_struggling())
        };
        assert_eq!(count(1000, 2, false), (1000, 2, false));
        assert_eq!(count(90_000, 80_000, true), (1000, 2, false));
        assert_eq!(count(1_700_000, 1_600_000, true), (1000, 2, false));
        assert_eq!(count(1_700_100, 1_600_050, false), (1100, 52, true));
        assert_eq!(count(10, 1, false), (10, 1, false));
    }

    /// Turning instant replay on when it's on (or off when it's off) counts as done; any other
    /// refusal doesn't.
    #[test]
    fn replay_already_in_that_state() {
        use obws::error::Error;
        use obws::responses::StatusCode;
        let api = |code| Error::Api { code, message: None };
        assert!(super::already(true, &api(StatusCode::OutputRunning)));
        assert!(super::already(false, &api(StatusCode::OutputNotRunning)));
        assert!(!super::already(true, &api(StatusCode::OutputNotRunning)));
        assert!(!super::already(false, &api(StatusCode::OutputRunning)));
        assert!(!super::already(true, &api(StatusCode::OutputDisabled)));
        assert!(!super::already(true, &Error::Disconnected));
    }

    /// Whether replay is on is known from the recorder's thread alone, with no window to pass it
    /// on: auto-pause turns it back on by it.
    #[test]
    fn replay_on_without_a_window() {
        let on = || crate::REPLAY_ON.load(super::Ordering::Relaxed);
        super::state_seen(true, true);
        assert!(on());
        super::state_seen(true, false);
        assert!(!on(), "paused");
        super::state_seen(true, true);
        super::state_seen(false, true);
        assert!(!on(), "the recorder is gone");
    }

    /// A game that opens while the recorder restarts gets its replay: what was asked for is
    /// remembered with no recorder to ask. Replay turned off by hand meanwhile stays off, also
    /// for auto-pause.
    #[test]
    fn replay_asked_for_without_a_recorder_is_remembered() {
        let rt = tokio::runtime::Builder::new_current_thread().build().unwrap();
        let paused = || crate::autopause::PAUSED.load(super::Ordering::Relaxed);
        let mut want = true;
        assert!(!rt.block_on(super::set_replay(None, false, false, &mut want)).unwrap(), "not done yet");
        assert!(!want && paused(), "auto-pause");
        rt.block_on(super::set_replay(None, true, false, &mut want)).unwrap();
        assert!(want && !paused(), "a game opened");
        rt.block_on(super::set_replay(None, false, true, &mut want)).unwrap();
        assert!(!want && !paused(), "turned off by hand");
        rt.block_on(super::set_replay(None, false, false, &mut want)).unwrap();
        assert!(!want && !paused(), "a pause queued behind it isn't auto-pause's");
    }

    /// The key that flips replay goes by how it runs, and while the recorder restarts by what was
    /// last asked for, so a second press takes back the first.
    #[test]
    fn replay_key_without_a_recorder() {
        use super::toggled;
        assert!(!toggled(true, true, true));
        assert!(toggled(true, false, true), "off though wanted: on");
        assert!(!toggled(false, false, true), "restarting with replay on: off");
        assert!(toggled(false, false, false));
    }

    /// A stop that OBS never answered: once it's reached again and still records, the next press
    /// stops it, and its end is news again.
    #[test]
    fn a_stop_that_timed_out_is_recording_again() {
        use super::{Rec, RecNews, RecPress, RecSeen};
        let mut rec = Rec::Stopping;
        rec.reached(false);
        assert_eq!(rec, Rec::Stopping, "it stopped; the check says so");
        rec.reached(true);
        assert_eq!((rec, rec.press(true)), (Rec::On, RecPress::Stop));
        assert_eq!(rec.seen(RecSeen::Stopped, Instant::now()), Some(RecNews::StoppedItself));
        let mut asked = Rec::Asked { at: Instant::now(), begun: false };
        asked.reached(true);
        assert_ne!(asked, Rec::On, "its start is still to be told");
    }

    /// A full recording counts as running only once OBS says it started. One that fails to start or
    /// stops by itself is news, and the next press starts a new one; one the app stops isn't.
    #[test]
    fn recording_is_what_obs_says() {
        use super::{Rec, RecNews, RecPress, RecSeen};
        let t0 = Instant::now();
        let at = |s: u64| t0 + Duration::from_secs(s);
        let asked = Rec::Asked { at: t0, begun: false };
        let mut rec = asked;
        assert_eq!(rec.press(false), RecPress::Wait, "a second press while it starts");
        assert_eq!(rec.seen(RecSeen::Starting, at(0)), None, "asked for, not started");
        assert_eq!(rec.seen(RecSeen::Running(false), at(5)), None, "a slow drive");
        assert_eq!(rec.seen(RecSeen::Started, at(6)), Some(RecNews::Started));
        assert_eq!(rec.seen(RecSeen::Running(true), at(7)), None, "told once");
        assert_eq!(rec.press(true), RecPress::Stop);
        // Stopped by itself, by its event or, if that was missed, the health check.
        for what in [RecSeen::Stopped, RecSeen::Running(false)] {
            let mut rec = rec;
            assert_eq!(rec.seen(what, at(60)), Some(RecNews::StoppedItself));
            assert_eq!((rec, rec.press(false)), (Rec::Off, RecPress::Start), "the next press starts");
            assert_eq!(rec.seen(RecSeen::Stopped, at(61)), None, "told once");
        }
        // Stopped with the key: OBS may still say it's running for a moment.
        let mut rec = Rec::Stopping;
        assert_eq!(rec.seen(RecSeen::Running(true), at(60)), None);
        assert_eq!(rec.seen(RecSeen::Stopped, at(61)), None);
        assert_eq!(rec, Rec::Off);
        // OBS began starting it and gave up.
        let mut rec = Rec::Asked { at: t0, begun: true };
        assert_eq!(rec.seen(RecSeen::Stopped, at(1)), Some(RecNews::NotStarted));
        assert_eq!(rec.press(false), RecPress::Start);
        // OBS refused it without a word; the last recording's late end isn't this one's.
        let mut rec = asked;
        assert_eq!(rec.seen(RecSeen::Stopped, at(0)), None);
        assert_eq!(rec.seen(RecSeen::Running(false), at(2)), None);
        assert_eq!(rec.seen(RecSeen::Running(false), at(4)), Some(RecNews::NotStarted));
        // It started after all.
        assert_eq!(rec.seen(RecSeen::Started, at(9)), Some(RecNews::Started));
        // Its event was missed, seen by the health check.
        let mut rec = asked;
        assert_eq!(rec.seen(RecSeen::Running(true), at(2)), Some(RecNews::Started));
    }

    /// A popup has one short line: OBS's reason goes without the part of OBS it came from.
    #[test]
    fn obs_reason_without_its_source() {
        assert_eq!(super::without_source("[ffmpeg muxer: 'adv_file_output'] Error writing to 'D:/a.mp4'"), "Error writing to 'D:/a.mp4'");
        assert_eq!(super::without_source("Failed to open encoder"), "Failed to open encoder");
    }

    /// The recorder's own unplaced clips: OBS's real names ("Replay" and the date, in either name
    /// style) and the date alone; a game in front of the name, a copy or a screenshot isn't.
    #[test]
    fn recorder_names() {
        use super::{Named, recorder_named};
        use std::path::Path;
        for yes in ["Replay 11-15-2026 12-05-20 AM.mp4", "Replay 2026-11-06 18-42-33.mp4", "Replay 11-06-2026 06-42-33 PM.mkv"] {
            assert_eq!(recorder_named(Path::new(yes)), Some(Named::Replay), "{yes}");
        }
        for yes in ["2026-11-06 18-42-33.mp4", "11-06-2026 06-42-33 PM.mp4", "11-06-2026 06-42-33 AM.MKV", "2026-01-02 03-04-05.mov"] {
            assert_eq!(recorder_named(Path::new(yes)), Some(Named::DateOnly), "{yes}");
        }
        for no in [
            "VALORANT 2026-11-06 18-42-33.mp4",
            "VALORANT 11-15-2026 12-05-20 AM.mp4",
            "VALORANT Replay 11-15-2026 12-05-20 AM.mp4",
            "Replay 11-15-2026 12-05-20 AM.png",
            "Replay  2026-11-06 18-42-33.mp4",
            "replay 2026-11-06 18-42-33.mp4",
            "Replay.mp4",
            "2026-11-06 18-42-33 (trim).mp4",
            "2026-11-06 18-42-33.png",
            "2026-11-06 18-42-33.centering.mp4",
            "2026-11-06 18-42-33.rv-centering.mp4",
            "Replay 11-15-2026 12-05-20 AM.rv-centering.mp4",
            "Montage 2026-11-06 18-42-33.mp4",
            "2026-11-06.mp4",
            "",
        ] {
            assert_eq!(recorder_named(Path::new(no)), None, "{no}");
        }
        // Once the game is in front, a clip is never taken for an unplaced one again, also for a
        // game called Replay (or replay).
        for game in ["VALORANT", "Replay", "replay"] {
            for obs in ["Replay 11-15-2026 12-05-20 AM", "Replay 2026-11-06 18-42-33", "2026-11-06 18-42-33", "11-06-2026 06-42-33 PM"] {
                let placed = format!("{}.mp4", crate::clips::placed_stem(obs, game));
                assert_eq!(recorder_named(Path::new(&placed)), None, "{placed}");
            }
        }
    }

    /// A recorder that couldn't follow the devices is asked again with every move so far, until it
    /// worked once.
    #[test]
    fn devices_are_followed_until_it_works() {
        let rt = tokio::runtime::Builder::new_current_thread().build().unwrap();
        let moves = vec![("in:a".to_string(), "in:b".to_string())];
        let mut pending = Some(moves.clone());
        let go = |pending: &mut Option<Vec<(String, String)>>, works: bool| {
            let mut asked = None;
            let done = rt.block_on(super::follow_pending(pending, async |m| {
                asked = Some(m.to_vec());
                anyhow::ensure!(works, "made up");
                Ok(())
            }));
            (asked, done.ok())
        };
        assert_eq!(go(&mut pending, false), (Some(moves.clone()), None));
        assert_eq!(go(&mut pending, true), (Some(moves), Some(true)), "not forgotten");
        assert_eq!(go(&mut pending, true), (None, Some(false)));
        // Only the default device changed.
        assert_eq!(go(&mut Some(Vec::new()), true), (Some(Vec::new()), Some(true)));
    }

    /// One sound source that can't be asked or set leaves the others followed, and it's known.
    #[test]
    fn a_sound_source_that_fails_holds_up_no_other() {
        let rt = tokio::runtime::Builder::new_current_thread().build().unwrap();
        let mut done = Vec::new();
        let failed = rt.block_on(super::each(1..=4, async |n| {
            anyhow::ensure!(n % 2 == 0, "{n} failed");
            done.push(n);
            Ok(())
        }));
        assert_eq!((done, failed.unwrap_err().to_string()), (vec![2, 4], "1 failed".into()));
    }

    /// A save is refused, and the user told why, while the recorder isn't connected or instant
    /// replay is off.
    #[test]
    fn save_refusals() {
        use super::refusal;
        assert_eq!(refusal(true, true, false, false), None);
        assert_eq!(refusal(false, false, true, false).map(|r| r.1), Some("The recorder is starting. Try again in a few seconds"));
        assert_eq!(refusal(false, true, false, false).map(|r| (r.0, r.1)), Some(("Clip not saved", "The recorder isn't running")));
        assert_eq!(refusal(true, false, false, true).map(|r| (r.0, r.1)), Some(("Instant replay is paused", "Nothing was saved: no game is open")));
        assert_eq!(refusal(true, false, false, false).map(|r| r.2), Some("instant replay is off"));
    }

    /// The clips folder is looked at for the recorder's own clips, whatever their file times (a
    /// NAS's clock may be behind): not placed ones (named the old way, with "Replay", or the new),
    /// other files, or game folders. In its Recordings folder only replays count, not the full
    /// recording. Which are new is told by what was there before.
    #[test]
    fn finds_unplaced_clips() {
        use std::time::SystemTime;
        let dir = std::env::temp_dir().join(format!("rv-unplaced-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("VALORANT")).unwrap();
        std::fs::create_dir_all(dir.join("Recordings")).unwrap();
        let new = dir.join("2026-11-06 18-42-33.mp4");
        let old = dir.join("2026-11-06 17-00-00.mp4");
        let replay = dir.join("Replay 11-15-2026 12-05-20 AM.mp4");
        let during = dir.join(r"Recordings\Replay 2026-11-06 18-42-37.mp4");
        for f in [&new, &old, &replay, &during, &dir.join(r"Recordings\2026-11-06 18-40-00.mp4"), &dir.join("VALORANT 2026-11-06 18-42-34.mp4"), &dir.join("VALORANT 11-15-2026 12-05-21 AM.mp4"), &dir.join("VALORANT Replay 11-15-2026 12-05-22 AM.mp4"), &dir.join("2026-11-06 18-42-35.png"), &dir.join("VALORANT").join("2026-11-06 18-42-36.mp4")] {
            std::fs::write(f, b"x").unwrap();
        }
        // Written a day "ago" by a drive whose clock is behind: still found.
        let day_ago = SystemTime::now() - Duration::from_secs(86_400);
        std::fs::File::options().write(true).open(&old).unwrap().set_modified(day_ago).unwrap();
        assert_eq!(super::recorder_files(&dir), [old.clone(), new.clone(), during.clone(), replay.clone()]);
        assert!(super::recorder_files(&dir.join("gone")).is_empty());
        // A save pressed now: none of these is its clip; one written after the press is, however old it looks.
        let before = crate::save_flow::Before::at_press(&super::recorder_seen(&dir), None);
        let next = dir.join("Replay 11-15-2026 12-06-00 AM.mp4");
        std::fs::write(&next, b"x").unwrap();
        std::fs::File::options().write(true).open(&next).unwrap().set_modified(day_ago).unwrap();
        let new_ones: Vec<_> = super::recorder_seen(&dir).into_iter().filter(|f| !before.has(f)).map(|f| f.path).collect();
        assert_eq!(new_ones, [next]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// After a change of clips folder, the videos already in the new one are left alone, however
    /// much they look like the recorder's: only what its log says it wrote is taken, there and in
    /// the old folder. The same for another OBS saving into the clips folder.
    #[test]
    fn only_the_recorders_own_files_are_taken() {
        let dir = std::env::temp_dir().join(format!("rv-own-files-{}", crate::config::random_hex()));
        let (old, new) = (dir.join("old"), dir.join("new"));
        for d in [&old, &new] {
            std::fs::create_dir_all(d).unwrap();
        }
        let file = |p: std::path::PathBuf| {
            std::fs::write(&p, b"x").unwrap();
            p
        };
        file(old.join("Replay 2026-11-06 18-00-00.mp4"));
        let known = (old.clone(), crate::save_flow::Before::at_press(&super::recorder_seen(&old), None));
        let late = file(old.join("Replay 2026-11-06 18-42-33.mp4"));
        for n in ["2024-11-06 18-42-33.mp4", "Replay 2024-11-06 18-42-33.mp4", "11-06-2024 06-42-33 PM.mkv"] {
            file(new.join(n));
        }
        let first = file(new.join("Replay 2026-11-06 18-43-00.mp4"));
        let mut written = crate::recorder::ReplaysWritten::default();
        for p in [&late, &first] {
            written.add(&format!("18:42:36.001: [ffmpeg muxer: 'adv_replay_buffer'] Wrote replay buffer to '{}'\n", p.display().to_string().replace('\\', "/")));
        }
        let taken = |known: Option<&_>, folder: &std::path::Path| {
            let found = super::new_since(known, folder, &super::recorder_seen(folder)).into_iter().map(|f| f.path).collect();
            super::by_our_recorder(found, &written).0
        };
        assert_eq!(taken(Some(&known), &new), [late, first.clone()]);
        // The same folder as last time, with another OBS saving into it meanwhile.
        let known = (new.clone(), crate::save_flow::Before::at_press(&super::recorder_seen(&new), None));
        file(new.join("Replay 2026-11-06 18-50-00.mp4"));
        assert!(taken(Some(&known), &new).is_empty());
        assert!(taken(None, &new).is_empty(), "the first look only learns what's there");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A save followed to a file that isn't the recorder's own waits for the real one for a while,
    /// then fails, as unfinished only when that file doesn't play.
    #[test]
    fn a_save_never_takes_another_programs_file() {
        use super::not_written;
        use crate::save_flow::Failure;
        let s = Duration::from_secs;
        assert_eq!(not_written(true, s(60), || true), None);
        assert_eq!(not_written(false, s(4), || true), None);
        assert_eq!(not_written(false, s(11), || false), Some(Failure::NoFile));
        assert_eq!(not_written(false, s(11), || true), Some(Failure::Unfinished));
    }

    /// A clip that lands in the folder clips went to before a change is still the app's, and stays
    /// in that folder; the save that waits for it looks there. Any other folder's video isn't.
    #[test]
    fn a_clip_on_its_way_to_the_old_folder_is_followed() {
        let dir = std::env::temp_dir().join(format!("rv-old-folder-{}", crate::config::random_hex()));
        let (old, new, other) = (dir.join("old"), dir.join("new"), dir.join("other"));
        for d in [&old, &new, &other] {
            std::fs::create_dir_all(d).unwrap();
        }
        super::set_clips_folder(&old.display().to_string());
        let mut saving = super::Saving::default();
        assert!(saving.begin(Instant::now(), 0, "VALORANT".into(), &|_| {}) == super::Begun::New);
        super::set_clips_folder(&new.display().to_string());
        assert_eq!(super::clips_folder(), new);
        let clip = |d: &std::path::Path| {
            let p = d.join("Replay 2026-11-06 18-42-33.mp4");
            std::fs::write(&p, b"x").unwrap();
            p
        };
        let late = clip(&old);
        assert_eq!(super::clip_root(&late), Some(old.clone()));
        let files = super::save_files(saving.flow.as_ref().unwrap(), &saving.folder);
        assert_eq!(files.iter().map(|f| &f.path).collect::<Vec<_>>(), [&late], "the save sees its file");
        let placed = super::place(&late, old.clone(), Some("VALORANT".into()));
        assert!(placed.starts_with(&old) && placed.exists() && !late.exists(), "{}", placed.display());
        assert_eq!(super::clip_root(&clip(&new)), Some(new.clone()));
        assert_eq!(super::clip_root(&clip(&other)), None);
        super::SAVES.lock().unwrap().press = None;
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A clip both reported and found in the folder is handled once.
    #[test]
    fn saved_clip_handled_once() {
        let p = std::path::Path::new(r"C:\clips\2001-01-01 00-00-01.mp4");
        assert!(super::claim(p));
        assert!(!super::claim(std::path::Path::new(r"C:/clips/2001-01-01 00-00-01.MP4")));
        assert!(super::claim(std::path::Path::new(r"C:\clips\2001-01-01 00-00-02.mp4")));
    }

    #[test]
    fn encoder_struggles_at_one_percent_skipped() {
        let f = |encoded, encode_skipped| Frames { encoded, encode_skipped, ..Default::default() };
        assert!(f(3000, 30).encoder_struggling());
        assert!(!f(3001 * 100, 3000).encoder_struggling());
        // A short hiccup at the start isn't worth a note.
        assert!(!f(100, 29).encoder_struggling());
    }

    /// A clip passes the saved-clip check; an empty file and a missing one don't.
    #[test]
    fn saved_clip_check() {
        let dir = std::env::temp_dir().join("rv-check-clip");
        let _ = std::fs::create_dir_all(&dir);
        let empty = dir.join("empty.mp4");
        std::fs::write(&empty, b"").unwrap();
        assert!(super::check_clip(&empty, 1, None).is_some());
        assert!(super::check_clip(&dir.join("gone.mp4"), 1, None).is_some());
        let junk = dir.join("junk.mp4");
        std::fs::write(&junk, b"not a video").unwrap();
        assert!(super::check_clip(&junk, 1, None).is_some());
        let clip = dir.join("clip.mp4");
        crate::media::tests::synth_clip(&clip, 2, [60, 120, 200]);
        let energy = crate::media::channel_energy(&clip).unwrap();
        assert_eq!(super::check_clip(&clip, 1, Some(&energy)), None);
        assert!(super::check_clip(&clip, 2, None).is_some(), "a track is missing");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A centered copy takes the clip's place only once it's flushed to the disk and found right.
    #[test]
    fn a_centered_copy_is_flushed_and_checked_first() {
        let dir = std::env::temp_dir().join(format!("instant-replay-centering-flush-{}", crate::config::random_hex()));
        std::fs::create_dir_all(&dir).unwrap();
        let (clip, tmp) = (dir.join("a.mp4"), dir.join("a.rv-centering.mp4"));
        std::fs::write(&clip, b"clip").unwrap();
        std::fs::write(&tmp, b"centered").unwrap();
        let no_flush = |_: &std::path::Path| Err(std::io::Error::from_raw_os_error(112));
        assert!(super::replace_checked(&tmp, &clip, no_flush, |_, _| None).is_err());
        assert!(super::replace_checked(&tmp, &clip, crate::clips::flush, super::differs).is_err(), "it doesn't play");
        assert_eq!(std::fs::read(&clip).unwrap(), b"clip");
        super::replace_checked(&tmp, &clip, crate::clips::flush, |_, _| None).unwrap();
        assert_eq!(std::fs::read(&clip).unwrap(), b"centered");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Centering never writes over or removes a file already at its hidden name (one named the
    /// same in capitals, as a clip renamed so before 0.2.4 can be, is the same file to Windows):
    /// the clip is kept as saved. With nothing in the way, a centering that fails leaves nothing.
    #[test]
    fn centering_leaves_a_file_at_its_hidden_name() {
        let dir = std::env::temp_dir().join(format!("instant-replay-centering-claim-{}", crate::config::random_hex()));
        std::fs::create_dir_all(&dir).unwrap();
        let (clip, mine) = (dir.join("Ace.mp4"), dir.join("Ace.RV-CENTERING.mp4"));
        std::fs::write(&clip, b"not a video").unwrap();
        std::fs::write(&mine, b"my clip").unwrap();
        // One side well down: centering would rewrite it.
        super::center_clip(&clip, &[(100.0, 25.0)]);
        assert_eq!(std::fs::read(&mine).unwrap(), b"my clip");
        assert_eq!(std::fs::read(&clip).unwrap(), b"not a video");
        std::fs::remove_file(&mine).unwrap();
        super::center_clip(&clip, &[(100.0, 25.0)]);
        assert_eq!(std::fs::read(&clip).unwrap(), b"not a video");
        assert!(!crate::clips::centering_temp(&clip).exists(), "its own claim is removed");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
