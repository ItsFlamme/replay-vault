//! Sound settings follow the device, not Windows' ID for it: a mixer plugged into another USB port
//! comes back with new IDs and "2- " in its names. This finds where each saved device went and
//! what to tell the user; `App::take_devices` has it done, and `devices::watch` says when to look.

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

use crate::config::{Config, DeviceSel};
use crate::devices::Device;
use crate::pages::audio::device_parts;

type Devices = BTreeMap<String, DeviceSel>;

/// Hardware as Windows names it, without the "2- " it puts in front of a second one (and of the
/// same one on another port).
pub fn hardware(name: &str) -> &str {
    let hw = device_parts(name).1;
    match hw.split_once("- ") {
        Some((n, rest)) if !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) => rest,
        _ => hw,
    }
}

/// The hardware a device is told of as: its own name when Windows gives none.
fn whole(name: &str) -> &str {
    Some(hardware(name)).filter(|hw| !hw.is_empty()).unwrap_or(name)
}

/// What a device is by everything but its ID: "out" or "in", its channel and its hardware. None
/// for the default devices, which aren't one device, and for one with no name.
fn identity<'a>(key: &'a str, name: &'a str) -> Option<(&'a str, &'a str, &'a str)> {
    let (kind, id) = key.split_once(':')?;
    (id != "default" && !name.is_empty()).then(|| (kind, device_parts(name).0, hardware(name)))
}

/// It's set up: on any track, past the track count too (those come back with it).
pub fn set_up(d: &DeviceSel) -> bool {
    d.tracks.contains(&true)
}

/// It's on in settings with `n` tracks. A mic is on when it's recorded: one left on tracks past the
/// count would come back with them unasked. Playback may wait there.
fn on(key: &str, d: &DeviceSel, n: usize) -> bool {
    d.tracks[..if key.starts_with("in:") { n } else { 6 }].contains(&true)
}

fn connected(now: &[Device], key: &str) -> bool {
    now.iter().any(|d| d.key == key)
}

/// A device's ID before and after (from, to).
type Pair = (String, String);

/// Whether two devices of the same name are the same model, by their USB maker and model.
#[derive(PartialEq)]
enum Model {
    Same,
    /// Not known for one of them (a virtual device has none), or only the maker is the same: some
    /// give another model number on a slower USB port.
    Maybe,
    /// Another maker's: names like "Microphone (USB Audio Device)" are shared by many.
    Other,
}

fn model(a: &str, b: &str) -> Model {
    match (a.split_once('&'), b.split_once('&')) {
        _ if !a.is_empty() && a == b => Model::Same,
        (Some((maker, _)), Some((other, _))) if maker != other => Model::Other,
        _ => Model::Maybe,
    }
}

/// The device `d`, saved as `key`, could be the connected one `to` by its name and model.
fn alike(key: &str, d: &DeviceSel, to: &Device) -> bool {
    let id = identity(key, &d.name);
    id.is_some() && id == identity(&to.key, &to.name) && model(&d.hw, &to.hw) != Model::Other
}

/// `alike`, and not known to be two devices (`Replug::twins`).
fn same(twins: &BTreeSet<String>, key: &str, d: &DeviceSel, to: &Device) -> bool {
    alike(key, d, to) && !(twins.contains(key) && twins.contains(&to.key))
}

/// Moves the setup of the device `from` to `to`, which is the same one, unless `to` has its own by
/// now. Whether there was one.
pub fn move_setup(devices: &mut Devices, from: &str, to: &str) -> bool {
    let Some(old) = devices.remove(from) else { return false };
    let new = devices.entry(to.into()).or_insert_with(|| DeviceSel { name: old.name.clone(), ..Default::default() });
    if !set_up(new) {
        (new.tracks, new.untouched) = (old.tracks, false);
    }
    if new.hw.is_empty() {
        new.hw = old.hw;
    }
    (new.twin, new.seen) = (new.twin || old.twin, new.seen.max(old.seen));
    true
}

/// The device `key` is on in `c`.
fn is_on(c: &Config, key: &str) -> bool {
    c.devices.get(key).is_some_and(|d| on(key, d, c.tracks()))
}

/// Where the setups that are on in the settings being edited are, by the ID each has there now.
type Began = BTreeMap<String, Word>;

/// What the user did to one of them.
#[derive(Clone, Copy, Default)]
struct Word {
    /// They turned the mic on or picked it, took an offer for the device, or turned it on before a
    /// saved setup moved there.
    by_hand: bool,
    count: Count,
}

const BY_HAND: Word = Word { by_hand: true, count: Count::Same };

/// What another track count did to a mic.
#[derive(Clone, Copy, Default, PartialEq)]
enum Count {
    /// Nothing: it's on, or it was turned off.
    #[default]
    Same,
    /// It's off only because its tracks went. Nobody turned it off.
    Fewer,
    /// It was turned off, and is on only because there are more tracks.
    More,
}

/// All that's on in `c`.
fn all_on(c: &Config) -> Began {
    c.devices.keys().filter(|k| is_on(c, k)).map(|k| (k.clone(), Word::default())).collect()
}

/// The device `key` was turned off in the edits `c`.
fn just_off(began: &Began, c: &Config, key: &str) -> bool {
    began.get(key).is_some_and(|w| w.count != Count::Fewer) && !is_on(c, key)
}

/// The mics that are on in `c` and weren't in `was`.
pub fn mics_turned_on(was: &Config, c: &Config) -> Vec<String> {
    all_on(c).into_keys().filter(|k| k.starts_with("in:") && !is_on(was, k)).collect()
}

/// The setup under `from` is under `to` now.
fn went(began: &mut Began, from: &str, to: &str) {
    if let Some(old) = began.remove(from) {
        let new = began.entry(to.into()).or_insert(old);
        new.by_hand |= old.by_hand;
        if new.count != old.count {
            new.count = Count::Same;
        }
    }
}

/// What to tell the user about a piece of hardware.
#[derive(Clone, Debug, PartialEq)]
pub enum News {
    Lost(String),
    Back(String),
    /// Connected again, but its channels couldn't be matched.
    Check(String),
    /// Some of its channels are connected again, the others still aren't.
    Partly(String),
}

impl News {
    /// The hardware it's about.
    pub fn hardware(&self) -> &str {
        match self {
            News::Lost(hw) | News::Back(hw) | News::Check(hw) | News::Partly(hw) => hw,
        }
    }

    /// The device called `name` is part of the hardware it's about.
    pub fn is_about(&self, name: &str) -> bool {
        self.hardware() == whole(name)
    }

    /// The popup: its kind, title and text.
    pub fn popup(&self) -> (crate::toast::Kind, String, &'static str) {
        use crate::toast::Kind;
        match self {
            News::Lost(hw) => (Kind::Warning, format!("{} disconnected", short(hw)), "Clips won't have its sound until it's back"),
            News::Back(hw) => (Kind::Info, format!("{} is back", short(hw)), "Your channels are set again"),
            News::Check(hw) => (Kind::Warning, format!("{} is back", short(hw)), "Check your channels on the Audio page"),
            News::Partly(hw) => (Kind::Warning, format!("{} is partly back", short(hw)), "Some of its channels are still missing"),
        }
    }
}

/// `hw` short enough for a popup's title: without its maker, where people call it by its name.
fn short(hw: &str) -> String {
    let hw = hw.strip_prefix("TC-Helicon ").unwrap_or(hw);
    if hw.chars().count() <= 20 { hw.into() } else { format!("{}...", hw.chars().take(18).collect::<String>().trim_end()) }
}

/// After a device's "is back", its next popup waits this long: one that flaps (a loose cable, the
/// PC waking up) is told of once, then only how it ended up.
const QUIET: Duration = Duration::from_secs(60);

/// How long some of a device's channels may take longer than the others before it's told.
const REST: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Told {
    #[default]
    Here,
    Lost,
    Check,
    Partly,
}

/// One piece of hardware, as last told.
#[derive(Default)]
struct Seen {
    told: Told,
    /// Recorded devices of it that weren't connected when all was well: old setups, not news.
    old: BTreeSet<String>,
    /// The most of its channels that were gone at once since then.
    most: usize,
    /// When some of them, not all, were first seen back.
    partly: Option<Instant>,
    quiet_until: Option<Instant>,
}

/// How soon after a device's new ID came its old one goes, when it only moved to another port.
const MOVING: Duration = Duration::from_secs(10);

/// A device that came while another just like it was connected.
struct Met {
    old: String,
    new: String,
    /// Those of the two not known to be one of two devices before.
    marked: Vec<String>,
    at: Instant,
}

/// What's remembered between looks, while the app runs.
#[derive(Default)]
pub struct Replug {
    /// The keys of the devices connected at the last look.
    here: BTreeSet<String>,
    met: Vec<Met>,
    /// The keys of devices that are, or once were, connected together with another just like them
    /// (`DeviceSel::twin`): any two of them are two devices.
    twins: BTreeSet<String>,
    /// None until the first look: a device that isn't there when the app starts isn't news.
    seen: Option<BTreeMap<String, Seen>>,
    /// The record of where setups went in the edits (see `impl Replug`). None while each is under
    /// the ID it has in the saved settings.
    began: Option<Began>,
}

/// A saved setup and the connected device it's for, under a new ID.
struct Match {
    from: String,
    to: String,
    /// It may be moved without asking.
    sure: bool,
}

/// One rule: a Save is the user's word on a device, under every ID it has.
/// - Turned off, it goes off under every other ID that could be it, whatever tracks those were on,
///   but for one turned on in the same Save, and for playback one known to be another device's.
/// - Turned on, its other IDs being off is nobody's choice anymore, but for one known to be another
///   device's.
///
/// What was turned off is told by a record, `began`: the devices that were on when the edits began and
/// the mics turned on since, each under the ID its setup has in the edits now. Turned off is one in it
/// that's off at the Save, but for a mic whose tracks went with a lower track count (`Count`): that one
/// is off alone, and its other IDs stay as the page shows them.
/// So an ID whose setup went on to another, or that an import has none for, wasn't turned off,
/// also when it's connected and listed again.
/// - The edits begin as the saved settings: nothing is recorded then (None), and a move in both alike
///   needs none, but where the user turned the new ID on by hand before. So it is after a Save and Discard (`settled`), and when the app starts, as edits
///   don't outlast it. A Save that fails leaves the edits and the record as they were.
/// - A mic the user turns on on the Audio page is in the record from then on, by hand (`edited`), and so
///   is the one they pick, also when it was on already beside others (`by_hand`). By hand, it stays on
///   when another ID of it is turned off, and turned off again, it's off like any other. One that's
///   back with a higher track count is in it too, but that's nobody's word on it.
/// - A move in the edits only, by itself (`follow_edits`) or by an offer (`take_offers`), starts the
///   record from the saved settings, and it and every later move give the setup its new ID there.
///   Taking an offer turns the device on, so it's in the record from then on. Where several setups
///   move to one ID, one of them turned off turns it off there, as a Save would have.
/// - Restore defaults for Audio and an import are new edits (`replaced`): the record starts over from
///   what's on in them. Defaults for another page leave it alone.
/// - The sound of the user's own OBS (`obs_import`) goes on connected IDs and takes the others off
///   their tracks, by hand: no ID goes, and the record stays.
///
/// For playback it doesn't know what was changed and changed back between two Saves. Ticked and unticked
/// again is no choice, for an imported or moved setup either. Unticked and ticked again, a device that
/// isn't connected still goes off with another ID of it that was turned off.
///
/// An ID that's connected is on the screen as itself: it stays as it was saved there, and off there is
/// a choice. So is the default mic: on, it records the one Windows uses, whichever that is.
///
/// So a setup moves to a new ID without asking when
/// - its device isn't connected, and exactly one that is has its name and could be its model,
/// - that one has no setup, and the device isn't off by choice, or maybe so, under any ID
///   (`DeviceSel::untouched`; settings from older versions never say),
/// - no two of its kind were ever connected together,
/// - no other setup of it could as well be the last one, and
/// - for a mic, Windows gives the same USB maker and model for both.
///
/// Else it's only offered.
impl Replug {
    /// The devices connected are the ones in `now`: `saved` and the settings being edited (`cfg`)
    /// follow. The setups moved in the saved ones (from, to), and whether those have to be written.
    pub fn follow(&mut self, saved: &mut Config, cfg: &mut Config, now: &[Device], at: Instant) -> (Vec<Pair>, bool) {
        let one = self.look(&mut [&mut saved.devices, &mut cfg.devices], now, at);
        let moves = self.moves(&saved.devices, now);
        // Several with the same setup can go to one ID, or it has one of its own in the edits: turned
        // off under one of them, the device is off there.
        let began = self.began(saved);
        let just_off = |key: &String| just_off(&began, cfg, key);
        let off: Vec<&String> = moves.iter().filter(|(from, to)| just_off(from) || just_off(to)).map(|(_, to)| to).collect();
        for key in moves.iter().filter(|(_, to)| off.contains(&to)).flat_map(|(from, to)| [from, to]) {
            if began.get(key).is_some_and(|w| !w.by_hand) && is_on(cfg, key) {
                cfg.devices.get_mut(key).unwrap().tracks = [false; 6];
            }
        }
        let by_hand: Vec<&String> = moves.iter().map(|(_, to)| to).filter(|to| is_on(cfg, to) && !began.contains_key(*to)).collect();
        for to in by_hand {
            self.began.get_or_insert_with(|| began.clone()).insert(to.clone(), BY_HAND);
        }
        for (from, to) in &moves {
            move_setup(&mut saved.devices, from, to);
            // One that's on goes over one that's only on tracks past the count.
            if is_on(cfg, from) && !is_on(cfg, to) && let Some(d) = cfg.devices.get_mut(to) {
                d.tracks = [false; 6];
            }
            if move_setup(&mut cfg.devices, from, to)
                && let Some(began) = &mut self.began
            {
                went(began, from, to);
            }
        }
        let noted = self.note(&mut saved.devices, now);
        self.follow_edits(saved, cfg, now);
        let keep = one || noted || !moves.is_empty();
        (moves, keep)
    }

    /// The settings being edited were replaced (Restore defaults, Import). What the saved ones know of
    /// a device outlasts that: that it's off by choice, or one of two. Then they follow as well.
    pub fn replaced(&mut self, saved: &Config, cfg: &mut Config, now: &[Device]) {
        self.began = Some(all_on(cfg));
        for (key, s) in saved.devices.iter().filter(|(_, s)| !set_up(s) && (!s.untouched || s.twin)) {
            let d = cfg.devices.entry(key.clone()).or_insert_with(|| s.clone());
            d.untouched &= s.untouched;
        }
        self.follow_edits(saved, cfg, now);
    }

    /// The settings being edited are the saved ones again (Save, Discard).
    pub fn settled(&mut self) {
        self.began = None;
    }

    /// The user turned the mic `key` on in the edits, or picked it as the only one: their word on it.
    pub fn by_hand(&mut self, saved: &Config, key: &str) {
        self.began.get_or_insert_with(|| all_on(saved)).insert(key.into(), BY_HAND);
    }

    /// The Audio page was drawn, and the edits are `cfg` where they were `was`: a mic turned on or off
    /// there was so by hand, but for one that only came or went with the track count.
    pub fn edited(&mut self, saved: &Config, was: &Config, cfg: &Config) {
        // The user takes no ID off the list. A setup that was on and is gone moved, and turned the
        // other one on (Refresh devices, or an offer taken).
        if all_on(was).keys().any(|k| !cfg.devices.contains_key(k)) {
            return;
        }
        let by_count = was.track_count != cfg.track_count;
        for key in mics_turned_on(was, cfg) {
            let began = self.began.get_or_insert_with(|| all_on(saved));
            match began.get_mut(&key) {
                _ if !by_count => _ = began.insert(key, BY_HAND),
                Some(w) if w.count == Count::Fewer => w.count = Count::Same,
                Some(w) => *w = Word { by_hand: false, count: Count::More },
                None => _ = began.insert(key, Word::default()),
            }
        }
        for key in mics_turned_on(cfg, was) {
            if let Some(w) = self.began.get_or_insert_with(|| all_on(saved)).get_mut(&key) {
                w.count = if by_count && w.count != Count::More { Count::Fewer } else { Count::Same };
            }
        }
    }

    /// The record as it is now.
    fn began(&self, saved: &Config) -> Began {
        self.began.clone().unwrap_or_else(|| all_on(saved))
    }

    /// A setup that isn't saved yet goes to its device's ID as well, in the edits only.
    fn follow_edits(&mut self, saved: &Config, cfg: &mut Config, now: &[Device]) {
        for (from, to) in self.moves(&cfg.devices, now) {
            move_setup(&mut cfg.devices, &from, &to);
            went(self.began.get_or_insert_with(|| all_on(saved)), &from, &to);
        }
        self.note(&mut cfg.devices, now);
        // What's known of a device is the same in both, or it would look like an unsaved change.
        for (key, d) in &mut cfg.devices {
            if let Some(s) = saved.devices.get(key) {
                (d.hw, d.twin, d.seen) = (s.hw.clone(), s.twin, s.seen);
            }
        }
    }

    /// The devices connected `now`: remembers which of the same kind are two devices. One that moves
    /// to another port can be there under both IDs for a moment: when the old one goes right after
    /// the new one came, that's taken back, in `settings` (the saved ones first) too. Whether it was.
    fn look(&mut self, settings: &mut [&mut Devices], now: &[Device], at: Instant) -> bool {
        let mut one: Vec<String> = Vec::new();
        self.met.retain_mut(|m| {
            let moved = !connected(now, &m.old) && connected(now, &m.new);
            if at < m.at + MOVING && moved {
                one.append(&mut m.marked);
            }
            at < m.at + MOVING && !moved
        });
        for d in settings.iter_mut().flat_map(|s| s.iter_mut()).filter(|(k, _)| one.contains(k)) {
            d.1.twin = false;
        }
        self.twins.retain(|k| !one.contains(k));
        self.twins.extend(settings[0].iter().filter(|(_, d)| d.twin).map(|(k, _)| k.clone()));
        for (i, a) in now.iter().enumerate() {
            let id = identity(&a.key, &a.name);
            for b in now[i + 1..].iter().filter(|b| id.is_some() && identity(&b.key, &b.name) == id && model(&a.hw, &b.hw) != Model::Other) {
                let marked: Vec<String> = [a, b].iter().map(|d| d.key.clone()).filter(|k| !self.twins.contains(k)).collect();
                self.twins.extend(marked.iter().cloned());
                // The one that was here already is the old one. At the first look nobody knows.
                for (old, new) in [(a, b), (b, a)] {
                    if !marked.is_empty() && self.here.contains(&old.key) && !self.here.contains(&new.key) {
                        self.met.push(Met { old: old.key.clone(), new: new.key.clone(), marked: marked.clone(), at });
                    }
                }
            }
        }
        self.here = now.iter().map(|d| d.key.clone()).collect();
        !one.is_empty()
    }

    /// Setups in `saved` to move to the ID their device has now (from, to).
    fn moves(&self, saved: &Devices, now: &[Device]) -> Vec<Pair> {
        self.matches(saved, now).into_iter().filter(|m| m.sure).map(|m| (m.from, m.to)).collect()
    }

    /// Setups in `cfg`, the settings being edited, to offer instead, where the device has another one
    /// under its new ID, or none (from, to). Not for one just turned off: that's off under its old
    /// IDs too once it's saved.
    pub fn offers(&self, saved: &Config, cfg: &Config, now: &[Device]) -> Vec<Pair> {
        let other = |m: &Match| cfg.devices.get(&m.to).is_none_or(|to| to.tracks != cfg.devices[&m.from].tracks);
        self.to_take(&self.began(saved), cfg, now).into_iter().filter(other).map(|m| (m.from, m.to)).collect()
    }

    /// What `offers` goes by, with the setups that are the same. Nor for a mic's setup that's only on
    /// tracks past the count: taking it would turn the mic off.
    fn to_take(&self, began: &Began, cfg: &Config, now: &[Device]) -> Vec<Match> {
        self.matches(&cfg.devices, now).into_iter().filter(|m| is_on(cfg, &m.from) && !just_off(began, cfg, &m.to)).collect()
    }

    /// The setups in `saved` whose device is connected under a new ID. Of several for one device,
    /// the one connected last, and those with the same tracks. When that can't be told it's the
    /// likelier one, only to offer: surely the same model, then on the most tracks.
    fn matches(&self, saved: &Devices, now: &[Device]) -> Vec<Match> {
        let mut found = Vec::new();
        for to in now {
            if now.iter().filter(|d| identity(&d.key, &d.name) == identity(&to.key, &to.name) && model(&d.hw, &to.hw) != Model::Other).count() != 1 {
                continue;
            }
            let mut gone: Vec<_> = saved.iter().filter(|(k, d)| set_up(d) && !connected(now, k) && same(&self.twins, k, d, to)).collect();
            let likely = |d: &DeviceSel| (d.seen, model(&d.hw, &to.hw) == Model::Same, d.tracks.iter().filter(|&&t| t).count());
            let Some((_, last)) = gone.iter().copied().max_by_key(|(_, d)| likely(d)) else { continue };
            let ask = gone.iter().any(|(_, d)| d.seen == last.seen && d.tracks != last.tracks)
                || saved.get(&to.key).is_some_and(set_up)
                || saved.iter().any(|(k, d)| alike(k, d, to) && (d.twin || (!set_up(d) && !d.untouched)));
            gone.retain(|(_, d)| d.tracks == last.tracks);
            found.extend(gone.into_iter().map(|(from, d)| {
                let known = match model(&d.hw, &to.hw) {
                    Model::Same => true,
                    // Playback goes by name when there's no model to go by.
                    _ => !from.starts_with("in:") && (d.hw.is_empty() || to.hw.is_empty()),
                };
                Match { from: from.clone(), to: to.key.clone(), sure: known && !ask }
            }));
        }
        found
    }

    /// Notes in `devices` what's known of the ones connected `now`, new ones included. Whether
    /// that's something to keep on disk: a device that's not set up is listed again anyway.
    fn note(&self, devices: &mut Devices, now: &[Device]) -> bool {
        let mut keep = false;
        for d in now {
            let last = devices.iter().filter(|(k, o)| set_up(o) && !connected(now, k) && alike(k, o, d)).map(|(_, o)| o.seen).max();
            // Off by choice under another ID, the device is off by choice under a new one too.
            let chosen = devices.iter().any(|(k, o)| !set_up(o) && !o.untouched && same(&self.twins, k, o, d));
            let sel = devices.entry(d.key.clone()).or_insert_with(|| DeviceSel { untouched: !chosen, ..Default::default() });
            // Windows sometimes has no name for one that's just coming up, and gives its ID.
            if sel.name.is_empty() || !d.key.ends_with(&d.name) {
                sel.name = d.name.clone();
            }
            let hw = if d.hw.is_empty() { &sel.hw } else { &d.hw }.clone();
            let twin = sel.twin || self.twins.contains(&d.key);
            // The last one connected, where there's another setup it could be mixed up with.
            let seen = last.filter(|&n| set_up(sel) && n >= sel.seen).map_or(sel.seen, |n| n.saturating_add(1));
            keep |= set_up(sel) && (&hw, twin, seen) != (&sel.hw, sel.twin, sel.seen);
            (sel.hw, sel.twin, sel.seen) = (hw, twin, seen);
        }
        keep
    }

    /// The user saves `cfg` over `saved`: from here on that's their word on the devices (see above).
    pub fn decide(&self, saved: &Config, cfg: &mut Config, now: &[Device]) {
        let n = cfg.tracks();
        for (_, d) in cfg.devices.iter_mut().filter(|(k, d)| !on(k, d, n)) {
            d.tracks = [false; 6];
        }
        let device = |(k, d): (&String, &DeviceSel)| Device { key: k.clone(), name: d.name.clone(), hw: d.hw.clone() };
        let began = self.began(saved);
        let by_hand = |k: &str| began.get(k).is_none_or(|w| w.by_hand);
        let off: Vec<Device> = cfg.devices.iter().filter(|(k, _)| just_off(&began, cfg, k)).map(device).collect();
        for (k, d) in &mut cfg.devices {
            let could_be = |o: &Device| if k.starts_with("in:") { alike(k, d, o) } else { same(&self.twins, k, d, o) };
            if !connected(now, k) && !by_hand(k) && off.iter().any(could_be) {
                d.tracks = [false; 6];
            }
        }
        let on: Vec<Device> = cfg.devices.iter().filter(|(k, d)| set_up(d) && (!is_on(saved, k) || by_hand(k))).map(device).collect();
        for (k, d) in &mut cfg.devices {
            if set_up(d) || is_on(saved, k) {
                d.untouched = false;
            }
            if !set_up(d) && on.iter().any(|o| same(&self.twins, k, d, o)) {
                d.untouched = !connected(now, k);
            }
        }
        // One set up by hand is the last one connected from now on, not from the next look.
        self.note(&mut cfg.devices, now);
    }

    /// The user takes what's in `offers`, in the settings being edited: the devices go on the tracks
    /// they were on before. The old setups go, also those that were the same, and so does an old ID
    /// that's on no track, where something was offered: it's all one device now. Turned off again,
    /// it's off by choice.
    pub fn take_offers(&mut self, saved: &Config, cfg: &mut Config, now: &[Device]) {
        let mut began = self.began(saved);
        for m in self.to_take(&began, cfg, now) {
            let Some(old) = cfg.devices.remove(&m.from) else { continue };
            let new = cfg.devices.entry(m.to.clone()).or_default();
            let offered = new.tracks != old.tracks;
            went(&mut began, &m.from, &m.to);
            if offered {
                began.insert(m.to.clone(), BY_HAND);
            }
            (new.tracks, new.twin, new.untouched) = (old.tracks, new.twin || old.twin, false);
            if let Some(to) = now.iter().find(|d| offered && d.key == m.to) {
                cfg.devices.retain(|k, d| set_up(d) || d.twin || connected(now, k) || !alike(k, d, to));
            }
        }
        began.retain(|k, _| cfg.devices.contains_key(k));
        self.began = Some(began);
    }

    /// What changed for the user, with the devices recorded (`recorded`) after
    /// `moved` were moved to new IDs. Say it once; a change that has to wait is told by a later
    /// call, at `next`.
    pub fn news(&mut self, recorded: &[(String, DeviceSel)], now: &[Device], moved: &[Pair], at: Instant) -> Vec<News> {
        let first = self.seen.is_none();
        let seen = self.seen.get_or_insert_default();
        let mut by_hw: BTreeMap<String, Vec<(&str, &DeviceSel)>> = BTreeMap::new();
        for (key, d) in recorded.iter().filter(|(k, d)| identity(k, &d.name).is_some()) {
            by_hw.entry(whole(&d.name).to_string()).or_default().push((key, d));
        }
        // Nothing of it is recorded anymore.
        seen.retain(|hw, _| by_hw.contains_key(hw));
        let mut news = Vec::new();
        for (hw, list) in by_hw {
            let gone: BTreeSet<&str> = list.iter().map(|(k, _)| *k).filter(|k| !connected(now, k)).collect();
            let s = seen.entry(hw.clone()).or_insert_with(|| Seen { old: gone.iter().map(|k| k.to_string()).collect(), ..Default::default() });
            let lost: Vec<_> = list.iter().filter(|(k, _)| gone.contains(k) && !s.old.contains(*k)).collect();
            s.most = if lost.is_empty() { 0 } else { s.most.max(lost.len()) };
            let state = if lost.is_empty() {
                Told::Here
            } else if lost.iter().all(|(k, d)| now.iter().any(|to| same(&self.twins, k, d, to))) {
                Told::Check
            } else if matches!(s.told, Told::Lost | Told::Partly) && lost.len() < s.most {
                Told::Partly
            } else {
                Told::Lost
            };
            s.partly = (state == Told::Partly).then(|| s.partly.unwrap_or(at));
            let here = gone.len() < list.len();
            if state == Told::Here {
                s.old.retain(|k| gone.contains(k.as_str()));
            }
            // Out and in again between two looks, or before the app started.
            let moved = state == Told::Here && s.told == Told::Here && moved.iter().any(|(_, to)| list.iter().any(|(k, _)| k == to));
            let early = s.partly.is_some_and(|p| at < p + REST);
            if (state == s.told && !moved) || early || (s.quiet_until.is_some_and(|q| at < q) && !first) {
                continue;
            }
            match (s.told, state) {
                (_, Told::Lost) => news.push(News::Lost(hw)),
                (_, Told::Check) => news.push(News::Check(hw)),
                (_, Told::Partly) => news.push(News::Partly(hw)),
                // Taken off the tracks meanwhile, or set right by hand: nothing to say.
                (Told::Lost, Told::Here) if !here => {}
                (Told::Check, Told::Here) => {}
                (_, Told::Here) => news.push(News::Back(hw)),
            }
            if state != Told::Lost {
                s.quiet_until = Some(at + QUIET);
            }
            s.told = state;
        }
        news
    }

    /// Popups wait until `until` (the PC just woke): a device that's back by then was never gone, for
    /// the user.
    pub fn quiet(&mut self, until: Instant) {
        for s in self.seen.iter_mut().flat_map(|s| s.values_mut()) {
            s.quiet_until = s.quiet_until.max(Some(until));
        }
    }

    /// When a popup held back may be due.
    pub fn next(&self, at: Instant) -> Option<Duration> {
        self.seen.iter().flat_map(|s| s.values()).flat_map(|s| [s.quiet_until, s.partly.map(|p| p + REST)]).filter_map(|t| t?.checked_duration_since(at)).filter(|d| !d.is_zero()).min()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::devices::Defaults;
    use crate::pages::audio::{preset_layout, set_mic, set_sound_preset};
    use crate::recorder::{device_sources, sound_changes};

    const HW: &str = "TC-Helicon GoXLR Mini";
    const USB: &str = "VID_1220&PID_8FE4";
    const CHANNELS: [(&str, u8); 5] = [("out:Game", 0b101), ("out:Chat", 0b001), ("out:Music", 0b100001), ("out:System", 0b11), ("in:Chat Mic", 0b10001)];

    fn tracks(bits: u8) -> [bool; 6] {
        std::array::from_fn(|i| bits & 1 << i != 0)
    }

    /// The mixer on a port: its IDs end in `port`, its hardware starts with `count` ("2- ").
    fn mixer(port: &str, count: &str) -> Vec<Device> {
        CHANNELS.iter().map(|(c, _)| Device { key: format!("{c}{port}"), name: format!("{} ({count}{HW})", c.split_once(':').unwrap().1), hw: USB.into() }).collect()
    }

    fn saved(port: &str) -> Devices {
        CHANNELS.iter().zip(mixer(port, "")).map(|((_, t), d)| (d.key, DeviceSel { name: d.name, tracks: tracks(*t), hw: d.hw, ..Default::default() })).collect()
    }

    /// The setups of the devices, without what `note` keeps on them.
    fn setups(d: &Devices) -> BTreeMap<&str, [bool; 6]> {
        d.iter().filter(|(_, d)| set_up(d)).map(|(k, d)| (k.as_str(), d.tracks)).collect()
    }

    /// A device as an older version saved it.
    fn old_sel(d: &Device, bits: u8) -> (String, DeviceSel) {
        (d.key.clone(), DeviceSel { name: d.name.clone(), tracks: tracks(bits), ..Default::default() })
    }

    /// Those on `from`'s and `to`'s port.
    fn ports(pairs: &[Pair]) -> BTreeSet<(&str, &str)> {
        pairs.iter().map(|(f, t)| (&f[f.len() - 1..], &t[t.len() - 1..])).collect()
    }

    /// One look, as the app does it: what moved is moved, and what's told.
    fn look(r: &mut Replug, saved: &mut Devices, now: &[Device], at: Instant) -> Vec<News> {
        r.look(&mut [&mut *saved], now, at);
        let moves = r.moves(saved, now);
        for (from, to) in &moves {
            assert!(move_setup(saved, from, to));
        }
        r.note(saved, now);
        let recorded: Vec<_> = saved.iter().filter(|(_, d)| set_up(d)).map(|(k, d)| (k.clone(), d.clone())).collect();
        r.news(&recorded, now, &moves, at)
    }

    /// Settings with six tracks and these devices.
    fn cfg(devices: &Devices) -> Config {
        Config { track_count: 6, devices: devices.clone(), ..Default::default() }
    }

    /// The user saves `new` over `old`.
    fn save(r: &Replug, old: &Devices, new: &mut Devices, now: &[Device]) {
        let mut c = cfg(new);
        r.decide(&cfg(old), &mut c, now);
        *new = c.devices;
    }

    fn offers(r: &Replug, saved: &Devices, now: &[Device]) -> Vec<Pair> {
        r.offers(&cfg(saved), &cfg(saved), now)
    }

    fn after(t: Instant, s: u64) -> Instant {
        t + Duration::from_secs(s)
    }

    #[test]
    fn names_without_windows_count() {
        assert_eq!(hardware("Game (2- TC-Helicon GoXLR Mini)"), HW);
        assert_eq!(hardware("Game (12- TC-Helicon GoXLR Mini)"), HW);
        assert_eq!(hardware("Speakers (A- B)"), "A- B");
        assert_eq!(hardware("Default playback device"), "");
        // Playback and mic, and two channels, are never the same device.
        assert_ne!(identity("out:a", "Chat (X)"), identity("in:a", "Chat (X)"));
        assert_ne!(identity("out:a", "Chat (X)"), identity("out:a", "Game (X)"));
        assert_eq!(identity("out:default", "Default playback device"), None);
    }

    /// Unplugged and back on the same port: nothing moves, one popup each way.
    #[test]
    fn same_ids() {
        let (t, mut r, mut s) = (Instant::now(), Replug::default(), saved("A"));
        assert_eq!(look(&mut r, &mut s, &mixer("A", ""), t), []);
        assert_eq!(look(&mut r, &mut s, &[], after(t, 5)), [News::Lost(HW.into())]);
        assert_eq!(look(&mut r, &mut s, &[], after(t, 6)), [], "told once");
        assert_eq!(look(&mut r, &mut s, &mixer("A", ""), after(t, 9)), [News::Back(HW.into())]);
        assert_eq!(setups(&s), setups(&saved("A")));
    }

    /// Another port and back to the first: every channel's tracks go along, the same both ways.
    #[test]
    fn new_ids_and_back_to_the_first_port() {
        let (t, mut r, mut s) = (Instant::now(), Replug::default(), saved("A"));
        look(&mut r, &mut s, &mixer("A", ""), t);
        look(&mut r, &mut s, &[], after(t, 5));
        assert_eq!(look(&mut r, &mut s, &mixer("B", "2- "), after(t, 9)), [News::Back(HW.into())]);
        assert_eq!(setups(&s), setups(&saved("B")));
        // Out and in between two looks: told all the same, once the last popup is a while ago.
        assert_eq!(look(&mut r, &mut s, &mixer("A", ""), after(t, 100)), [News::Back(HW.into())]);
        assert_eq!(setups(&s), setups(&saved("A")));
    }

    /// The channels show up over a few seconds, some of them later still: moved as they come, and
    /// told once they're all there.
    #[test]
    fn partial_return() {
        let (t, mut r, mut s) = (Instant::now(), Replug::default(), saved("A"));
        look(&mut r, &mut s, &mixer("A", ""), t);
        look(&mut r, &mut s, &[], after(t, 5));
        let back = mixer("B", "2- ");
        assert_eq!(look(&mut r, &mut s, &back[..2], after(t, 9)), []);
        assert!(s["out:GameB"].tracks == tracks(0b101) && s["out:MusicA"].tracks == tracks(0b100001));
        assert_eq!(look(&mut r, &mut s, &back, after(t, 12)), [News::Back(HW.into())]);
        assert_eq!(setups(&s), setups(&saved("B")));
    }

    /// Two of the same mixer: which one came back can't be known, so nothing moves.
    #[test]
    fn two_identical_ones() {
        let (t, mut r, mut s) = (Instant::now(), Replug::default(), saved("A"));
        let both: Vec<Device> = mixer("B", "").into_iter().chain(mixer("C", "2- ")).collect();
        assert_eq!(look(&mut r, &mut s, &both, t), []);
        assert!(setups(&s) == setups(&saved("A")) && offers(&r, &s, &both).is_empty());
        // One recorded, the other not: with the recorded one unplugged, the other isn't it.
        let (mut r, mut s) = (Replug::default(), saved("B"));
        look(&mut r, &mut s, &both, t);
        assert_eq!(look(&mut r, &mut s, &mixer("C", "2- "), after(t, 5)), [News::Lost(HW.into())]);
        look(&mut r, &mut s, &mixer("C", "2- "), after(t, 90));
        assert_eq!(setups(&s), setups(&saved("B")));
        // Nor after a restart, also when the other one was never on any track.
        let mut r = Replug::default();
        look(&mut r, &mut s, &mixer("C", "2- "), after(t, 200));
        assert_eq!(setups(&s), setups(&saved("B")));
        assert!(offers(&r, &s, &mixer("C", "2- ")).is_empty(), "known to be another one");
        // On a third port it could be either: the user says.
        look(&mut r, &mut s, &mixer("D", ""), after(t, 300));
        assert_eq!(setups(&s), setups(&saved("B")));
        assert_eq!(offers(&r, &s, &mixer("D", "")).len(), 5);
    }

    /// Two old setups and a third ID: the one connected last goes along, and the older one is
    /// offered where it's different. The same tracks count as one setup.
    #[test]
    fn two_old_setups_and_a_third_id() {
        let (t, c) = (Instant::now(), mixer("C", "3- "));
        let mut s: Devices = saved("A").into_iter().chain(mixer("B", "2- ").iter().map(|d| old_sel(d, 1))).collect();
        // Not known which was last: not guessed, unless they're the same (Chat). The fuller one is
        // offered.
        let r = Replug::default();
        assert_eq!(offers(&r, &s, &c).iter().map(|(f, _)| f.as_str()).collect::<Vec<_>>(), ["out:GameA", "out:ChatA", "out:ChatB", "out:MusicA", "out:SystemA", "in:Chat MicA"]);
        assert_eq!(r.moves(&s, &c), [("out:ChatA".into(), "out:ChatC".into()), ("out:ChatB".into(), "out:ChatC".into())]);
        look(&mut Replug::default(), &mut s, &mixer("B", "2- "), t);
        // After a restart too.
        let mut r = Replug::default();
        assert_eq!(look(&mut r, &mut s, &c, after(t, 9)), [News::Back(HW.into())]);
        assert!(c.iter().all(|d| s[&d.key].tracks == tracks(1)), "as it was last");
        assert_eq!(setups(&s).keys().filter(|k| k.ends_with('A')).count(), 4, "Chat's old one went along");
        assert_eq!(ports(&offers(&r, &s, &c)), [("A", "C")].into());
        let mut taken = cfg(&s);
        r.take_offers(&cfg(&s), &mut taken, &c);
        s = taken.devices;
        assert_eq!(setups(&s), setups(&saved("C")));
        assert!(s.keys().all(|k| k.ends_with('C')), "nothing left to ask about");
        look(&mut r, &mut s, &mixer("A", ""), after(t, 100));
        assert_eq!(setups(&s), setups(&saved("A")), "by itself from here on");
    }

    /// What the user turned off, or may have, stays off: under the ID they did it on, a port seen
    /// before and a new one. It's offered. Listed by the app only, the setup goes along.
    #[test]
    fn off_by_choice_stays_off() {
        let (t, b) = (Instant::now(), mixer("B", "2- "));
        // From an older version: on no track, and nobody knows why.
        let mut s: Devices = saved("A").into_iter().chain(b.iter().map(|d| old_sel(d, 0))).collect();
        let mut r = Replug::default();
        assert_eq!(look(&mut r, &mut s, &b, t), []);
        assert_eq!(setups(&s), setups(&saved("A")));
        assert_eq!(offers(&r, &s, &b).len(), 5);
        look(&mut r, &mut s, &mixer("C", "3- "), after(t, 9));
        assert_eq!(setups(&s), setups(&saved("A")), "not around it either");
        assert_eq!(offers(&r, &s, &mixer("C", "3- ")).len(), 5);
        // Listed by this version while the mixer was recorded on another port: goes along.
        let mut s = saved("A");
        s.extend(b.iter().map(|d| (d.key.clone(), DeviceSel { untouched: true, ..old_sel(d, 0).1 })));
        look(&mut r, &mut s, &b, t);
        assert_eq!(setups(&s), setups(&saved("B")));

        // The mic turned off on the new ID, an old setup of it still there: off for good, on that
        // port, the old one and a new one, also after a restart.
        let mut s: Devices = saved("A").into_iter().chain(b.iter().map(|d| old_sel(d, 1))).collect();
        look(&mut r, &mut s, &b, t);
        let before = s.clone();
        s.get_mut("in:Chat MicB").unwrap().tracks = tracks(0);
        save(&r, &before, &mut s, &b);
        assert!(!set_up(&s["in:Chat MicA"]) && set_up(&s["out:GameA"]));
        assert!(!offers(&r, &s, &b).iter().any(|(f, _)| f.starts_with("in:")), "not offered right after");
        for now in [mixer("C", ""), mixer("A", ""), mixer("B", ""), mixer("D", "")] {
            look(&mut Replug::default(), &mut s, &now, t);
            assert!(!setups(&s).keys().any(|k| k.starts_with("in:")));
        }
    }

    /// Ticked and saved, the setup is a choice; ticking and unticking without a Save isn't one.
    /// Turned off, a mic is off under its other ID as well.
    #[test]
    fn saving_decides() {
        let (mut r, a, mut s) = (Replug::default(), mixer("A", ""), Devices::new());
        look(&mut r, &mut s, &a, Instant::now());
        assert!(s.values().all(|d| d.untouched && d.hw == USB));
        let listed = s.clone();
        save(&r, &listed, &mut s, &a);
        assert!(s == listed);
        s.get_mut("in:Chat MicA").unwrap().tracks = tracks(1);
        save(&r, &listed, &mut s, &a);
        let on = s.clone();
        s.get_mut("in:Chat MicA").unwrap().tracks = tracks(0);
        save(&r, &on, &mut s, &a);
        assert!(!s["in:Chat MicA"].untouched && s["out:GameA"].untouched);

        let before: Devices = saved("A").into_iter().chain(saved("B")).collect();
        let mut s = before.clone();
        s.get_mut("in:Chat MicB").unwrap().tracks = tracks(0);
        s.get_mut("in:Chat MicA").unwrap().tracks = tracks(2);
        let mut moved = s.clone();
        save(&r, &before, &mut s, &mixer("B", ""));
        assert!(!set_up(&s["in:Chat MicA"]), "other tracks don't say it's another mic");
        // One they turned on in the same go stays.
        let mut before = before;
        before.get_mut("in:Chat MicA").unwrap().tracks = tracks(0);
        save(&r, &before, &mut moved, &mixer("B", ""));
        assert_eq!(moved["in:Chat MicA"].tracks, tracks(2));
    }

    /// Off means off: also where the ID turned off isn't connected, where the other setup is on other
    /// tracks, and where the mic was only on a track past the count, which doesn't bring it back.
    #[test]
    fn a_mic_turned_off_is_off_under_every_id() {
        let mic = |port: &str| format!("in:Chat Mic{port}");
        let two = |a: u8, b: u8| -> Devices {
            let dev = |port: &str, bits| (mic(port), DeviceSel { hw: USB.into(), ..old_sel(&mixer(port, "")[4], bits).1 });
            [dev("A", a), dev("B", b)].into()
        };
        let on = |c: &Config, port: &str| set_up(&c.devices[&mic(port)]);
        for (now, count) in [(mixer("B", ""), 6), (Vec::new(), 6), (mixer("B", ""), 2)] {
            let saved = Config { track_count: count, ..cfg(&two(0b1, 0b10)) };
            let mut c = saved.clone();
            // As the Custom track boxes do it: only the one shown.
            c.devices.get_mut(&mic("B")).unwrap().tracks = tracks(if count == 2 { 0b100 } else { 0 });
            Replug::default().decide(&saved, &mut c, &now);
            assert!(!on(&c, "A") && !on(&c, "B"), "{} connected, {count} tracks", now.len());
        }
        // Fewer tracks take it off its only one: off, and more tracks don't bring it back.
        let saved = Config { track_count: 3, ..cfg(&two(0, 0b100)) };
        let mut c = Config { track_count: 1, ..saved.clone() };
        Replug::default().decide(&saved, &mut c, &mixer("B", ""));
        assert!(!on(&c, "B"));
        // Playback waits for its track.
        let game = "out:GameA";
        let saved = Config { track_count: 3, devices: [(game.to_string(), old_sel(&mixer("A", "")[0], 0b100).1)].into(), ..Default::default() };
        let mut c = Config { track_count: 1, ..saved.clone() };
        Replug::default().decide(&saved, &mut c, &mixer("A", ""));
        assert_eq!(c.devices[game].tracks, tracks(0b100));
    }

    /// Two old setups of a mic on different tracks, the offered one taken on a third port and then
    /// turned off, with one Save: the mic is off, and the other old setup doesn't come back for it.
    #[test]
    fn an_offer_taken_and_turned_off_is_off() {
        let sel = |port: &str, bits| (format!("in:Chat Mic{port}"), DeviceSel { hw: USB.into(), ..old_sel(&mixer(port, "")[4], bits).1 });
        // Saved right away, or with the mixer unplugged or on another port by then.
        for later in [mixer("C", ""), Vec::new(), mixer("D", "")] {
            let (t, mut r, mut saved) = (Instant::now(), Replug::default(), cfg(&[sel("A", 1), sel("B", 2)].into()));
            let mut c = saved.clone();
            r.follow(&mut saved, &mut c, &mixer("C", ""), t);
            r.take_offers(&saved, &mut c, &mixer("C", ""));
            let mic = c.devices.get_mut("in:Chat MicC").unwrap();
            assert!(set_up(mic));
            mic.tracks = tracks(0);
            r.follow(&mut saved, &mut c, &later, after(t, 30));
            r.decide(&saved, &mut c, &later);
            for port in ["A", "B", "C", "D", "E"] {
                r.follow(&mut c.clone(), &mut c, &mixer(port, ""), after(t, 60));
                assert!(!c.devices.iter().any(|(k, d)| k.starts_with("in:") && set_up(d)), "on {port}, {} connected", later.len());
            }
        }
    }

    /// An offer taken moves a setup, it turns nothing off, whatever else is off by choice.
    #[test]
    fn an_offer_taken_loses_no_setup() {
        let sel = |i: usize, port: &str, bits| old_sel(&mixer(port, "")[i], bits);
        // The mic is the same on both ports and only Game is offered; it's off on a third port. The
        // mixer is unplugged by the Save.
        let mut saved = cfg(&[sel(0, "A", 1), sel(0, "C", 0), sel(4, "A", 1), sel(4, "C", 1), sel(4, "D", 0)].into());
        let (t, mut r, mut c) = (Instant::now(), Replug::default(), saved.clone());
        r.follow(&mut saved, &mut c, &mixer("C", ""), t);
        r.take_offers(&saved, &mut c, &mixer("C", ""));
        r.follow(&mut saved, &mut c, &[], after(t, 30));
        r.decide(&saved, &mut c, &[]);
        assert_eq!(setups(&c.devices), [("in:Chat MicC", tracks(1)), ("out:GameC", tracks(1))].into());
    }

    /// Two of the same mixer: the one from A is on C now, the other was off on D and is on on B. The
    /// offer for the first leaves the other's setup alone.
    #[test]
    fn an_offer_taken_leaves_the_other_mixer_alone() {
        let twin = |port: &str, bits, seen| (format!("in:Chat Mic{port}"), DeviceSel { hw: USB.into(), twin: true, seen, ..old_sel(&mixer(port, "")[4], bits).1 });
        let mut saved = cfg(&[twin("A", 1, 1), twin("B", 2, 0), twin("D", 0, 0)].into());
        let (mut r, mut c, now) = (Replug::default(), saved.clone(), &mixer("C", "")[4..]);
        r.follow(&mut saved, &mut c, now, Instant::now());
        r.take_offers(&saved, &mut c, now);
        r.decide(&saved, &mut c, now);
        assert_eq!(setups(&c.devices), [("in:Chat MicB", tracks(2)), ("in:Chat MicC", tracks(1))].into());
    }

    /// The ID a setup went from is listed again, off, as the mixer is back on that port: nobody turned
    /// the mic off, so it stays on where its setup is, and is offered here. The same goes for the
    /// connected ID that an import has no setup for.
    #[test]
    fn listed_again_is_not_turned_off() {
        let (t, [a, c]) = (Instant::now(), ["A", "C"].map(|p| Device { hw: String::new(), ..mixer(p, "")[4].clone() }));
        let (mic_a, mic_c) = (old_sel(&a, 1), old_sel(&c, 1));
        let (a, c) = (&[a][..], &[c][..]);
        for import in [false, true] {
            let mut saved = cfg(&[mic_a.clone()].into());
            let (mut r, mut e) = (Replug::default(), saved.clone());
            r.follow(&mut saved, &mut e, if import { a } else { c }, t);
            if import {
                e.devices = [mic_c.clone()].into();
                r.replaced(&saved, &mut e, a);
            } else {
                r.take_offers(&saved, &mut e, c);
                r.follow(&mut saved, &mut e, a, after(t, 30));
            }
            assert_eq!(r.offers(&saved, &e, a).len(), 1, "import: {import}");
            r.decide(&saved, &mut e, a);
            assert_eq!(setups(&e.devices), [("in:Chat MicC", tracks(1))].into(), "import: {import}");
        }
    }

    /// A mic with the same setup on two ports, turned off on one and not saved yet: both go to a third
    /// port together, and it's off there, whichever of them goes first.
    #[test]
    fn turned_off_before_two_setups_move_into_one() {
        let sel = |port: &str| (format!("in:Chat Mic{port}"), DeviceSel { hw: USB.into(), ..old_sel(&mixer(port, "")[4], 1).1 });
        for off in ["A", "B"] {
            let (t, mut r, mut saved) = (Instant::now(), Replug::default(), cfg(&[sel("A"), sel("B")].into()));
            let mut c = saved.clone();
            r.follow(&mut saved, &mut c, &[], t);
            c.devices.get_mut(&format!("in:Chat Mic{off}")).unwrap().tracks = tracks(0);
            r.follow(&mut saved, &mut c, &mixer("C", "")[4..], after(t, 30));
            assert!(is_on(&saved, "in:Chat MicC") && !is_on(&c, "in:Chat MicC"), "off on {off}");
        }
        // An offer taken on the third port and turned off there, before the other setup goes there.
        let (t, mut r, mut saved) = (Instant::now(), Replug::default(), cfg(&[sel("A"), (sel("B").0, DeviceSel { tracks: tracks(2), ..sel("B").1 })].into()));
        let (mut c, now) = (saved.clone(), &mixer("C", "")[4..]);
        r.follow(&mut saved, &mut c, now, t);
        r.take_offers(&saved, &mut c, now);
        c.devices.get_mut("in:Chat MicC").unwrap().tracks = tracks(0);
        // Connected last, the setup left is surely the one to go.
        r.follow(&mut saved, &mut c, &mixer("A", "")[4..], after(t, 30));
        r.follow(&mut saved, &mut c, now, after(t, 60));
        assert!(is_on(&saved, "in:Chat MicC") && !is_on(&c, "in:Chat MicC"));
        // The third port has a setup in the import that's being edited.
        let (mut r, mut saved, mut c) = (Replug::default(), cfg(&[sel("A")].into()), cfg(&[sel("A"), sel("C")].into()));
        r.replaced(&saved, &mut c, &[]);
        c.devices.get_mut("in:Chat MicA").unwrap().tracks = tracks(0);
        r.follow(&mut saved, &mut c, &mixer("C", "")[4..], Instant::now());
        assert!(is_on(&saved, "in:Chat MicC") && !is_on(&c, "in:Chat MicC"));
    }

    /// Turned on by hand under one ID and off under the others, before a saved setup of it moves to the
    /// first: it's still the one turned on by hand, and stays on when it's unplugged by the Save.
    #[test]
    fn turned_on_by_hand_stays_so_through_a_move() {
        let sel = |port: &str, bits, seen, untouched| (format!("in:Chat Mic{port}"), DeviceSel { hw: USB.into(), seen, untouched, ..old_sel(&mixer(port, "")[4], bits).1 });
        let (t, mut r, mut saved) = (Instant::now(), Replug::default(), cfg(&[sel("A", 0, 0, true), sel("B", 1, 1, false), sel("C", 2, 0, false)].into()));
        let mut c = saved.clone();
        r.follow(&mut saved, &mut c, &[], t);
        set_mic(&mut c, Some("in:Chat MicA"), tracks(4));
        r.follow(&mut saved, &mut c, &mixer("A", "")[4..], after(t, 30));
        assert!(is_on(&saved, "in:Chat MicA"), "the one from B went there");
        r.follow(&mut saved, &mut c, &[], after(t, 60));
        r.decide(&saved, &mut c, &[]);
        assert_eq!(setups(&c.devices), [("in:Chat MicA", tracks(4))].into());
    }

    /// A mic that's on in the edits goes to a port where its setup there is only on a track past the count,
    /// and stays on.
    #[test]
    fn on_goes_over_a_track_past_the_count() {
        let sel = |port: &str, bits| (format!("in:Chat Mic{port}"), DeviceSel { hw: USB.into(), ..old_sel(&mixer(port, "")[4], bits).1 });
        let (t, mut r, mut saved) = (Instant::now(), Replug::default(), cfg(&[sel("B", 1)].into()));
        let mut c = saved.clone();
        r.follow(&mut saved, &mut c, &mixer("B", "")[4..], t);
        c.devices.extend([sel("A", 0b10)]);
        c.track_count = 1;
        r.follow(&mut saved, &mut c, &mixer("A", "")[4..], after(t, 30));
        assert_eq!(setups(&c.devices), [("in:Chat MicA", tracks(1))].into());
    }

    /// The setup of an offer that was taken is saved from another port, with the port the mic is on
    /// shown as off: a choice, so it doesn't go there by itself.
    #[test]
    fn off_beside_an_offer_taken_is_a_choice() {
        let sel = |port: &str, bits| (format!("in:Chat Mic{port}"), DeviceSel { hw: USB.into(), ..old_sel(&mixer(port, "")[4], bits).1 });
        let [a, c] = ["A", "C"].map(|p| mixer(p, "")[4].clone());
        let (t, mut r, mut saved) = (Instant::now(), Replug::default(), cfg(&[sel("A", 0), sel("B", 1), sel("C", 2)].into()));
        let mut e = saved.clone();
        r.follow(&mut saved, &mut e, std::slice::from_ref(&c), t);
        r.take_offers(&saved, &mut e, std::slice::from_ref(&c));
        // Off while it moves, there under both IDs for a moment, and on again after.
        let was = std::mem::take(&mut e.devices.get_mut(&c.key).unwrap().tracks);
        r.follow(&mut saved, &mut e, &[c.clone(), a.clone()], after(t, 30));
        r.follow(&mut saved, &mut e, std::slice::from_ref(&a), after(t, 33));
        e.devices.get_mut(&c.key).unwrap().tracks = was;
        r.decide(&saved, &mut e, std::slice::from_ref(&a));
        assert!(is_on(&e, &c.key) && !e.devices[&a.key].untouched);
    }

    /// Two saved setups of a mic are on ("2 mics") and the one that isn't connected is picked: it stays
    /// on, and the other goes off.
    #[test]
    fn the_mic_picked_stays_on() {
        let sel = |port: &str, bits| (format!("in:Chat Mic{port}"), DeviceSel { hw: USB.into(), ..old_sel(&mixer(port, "")[4], bits).1 });
        let (mut r, mut saved, now) = (Replug::default(), cfg(&[sel("A", 1), sel("B", 2)].into()), &mixer("B", "")[4..]);
        let mut c = saved.clone();
        r.follow(&mut saved, &mut c, now, Instant::now());
        set_mic(&mut c, Some("in:Chat MicA"), tracks(1));
        r.by_hand(&saved, "in:Chat MicA");
        r.decide(&saved, &mut c, now);
        assert_eq!(setups(&c.devices), [("in:Chat MicA", tracks(1))].into());
    }

    /// A mic is on under an ID that isn't connected, and this one is ticked and unticked again, or only
    /// back for a moment with more tracks: it was turned off last, so it's off under the other as well.
    /// Unticked and ticked again, it stays on when this one is turned off.
    #[test]
    fn changed_and_changed_back() {
        let sel = |port: &str, bits| (format!("in:Chat Mic{port}"), DeviceSel { hw: USB.into(), ..old_sel(&mixer(port, "")[4], bits).1 });
        let (a, b, now) = ("in:Chat MicA", "in:Chat MicB", &mixer("B", "")[4..]);
        // The bits of A and B as saved, then each change to one of them, or to the track count.
        let run = |first: [u8; 2], changes: &[(&str, u8)]| {
            let (mut r, mut saved) = (Replug::default(), cfg(&[sel("A", first[0]), sel("B", first[1])].into()));
            let mut c = saved.clone();
            r.follow(&mut saved, &mut c, now, Instant::now());
            for &(what, to) in changes {
                let was = c.clone();
                match c.devices.get_mut(what) {
                    Some(d) => d.tracks = tracks(to),
                    None => c.track_count = to,
                }
                r.edited(&saved, &was, &c);
            }
            r.decide(&saved, &mut c, now);
            setups(&c.devices).into_keys().map(String::from).collect::<Vec<_>>()
        };
        assert!(run([1, 0], &[(b, 1), (b, 0)]).is_empty(), "ticked and unticked");
        assert_eq!(run([1, 1], &[(a, 0), (a, 1), (b, 0)]), [a], "unticked and ticked");
        assert!(run([4, 1], &[("tracks", 1), ("tracks", 3), (b, 0)]).is_empty(), "back with more tracks");
        assert_eq!(run([0, 1], &[(a, 4), ("tracks", 1), ("tracks", 3), (b, 0)]), [a], "ticked, and back with more tracks");
    }

    /// Fewer tracks take a mic off without a click: that's no choice, so its other setup, which isn't
    /// connected and is shown as on, stays on. Also when a sound choice is picked after that, or it was
    /// back for a moment. One that was turned off before more tracks brought it back is off again.
    #[test]
    fn fewer_tracks_turn_no_mic_off() {
        let sel = |port: &str, bits| (format!("in:Chat Mic{port}"), DeviceSel { hw: USB.into(), ..old_sel(&mixer(port, "")[4], bits).1 });
        let (a, b, now) = ("in:Chat MicA", "in:Chat MicB", &mixer("B", "")[4..]);
        // A is on track 1 and B on 3. Each change is B's bits, a track count or a sound choice.
        let run = |changes: &[(&str, u8)]| {
            let (mut r, mut saved) = (Replug::default(), Config { track_count: 3, ..cfg(&[sel("A", 1), sel("B", 4)].into()) });
            let mut c = saved.clone();
            r.follow(&mut saved, &mut c, now, Instant::now());
            for &(what, to) in changes {
                let was = c.clone();
                match what {
                    "tracks" => c.track_count = to,
                    "choice" => set_sound_preset(&mut c, to.into()),
                    _ => c.devices.get_mut(what).unwrap().tracks = tracks(to),
                }
                r.edited(&saved, &was, &c);
            }
            r.decide(&saved, &mut c, now);
            setups(&c.devices).into_keys().filter(|k| k.starts_with("in:")).map(String::from).collect::<Vec<_>>()
        };
        assert_eq!(run(&[("tracks", 1)]), [a]);
        assert_eq!(run(&[("tracks", 1), ("choice", 0)]), [a], "then a sound choice");
        assert_eq!(run(&[("tracks", 1), ("tracks", 3), ("tracks", 2)]), [a], "back for a moment");
        assert_eq!(run(&[("tracks", 1), ("tracks", 3)]), [a, b], "and back");
        assert!(run(&[("tracks", 1), ("tracks", 3), (b, 0)]).is_empty(), "back and turned off");
        // Its box on track 1 unticked with two tracks, it's still on 3.
        assert!(run(&[(b, 5), ("tracks", 2), (b, 4), ("tracks", 3), ("tracks", 2)]).is_empty(), "turned off, then back for a moment");
    }

    /// A setup that moves while the Audio page is drawn (Refresh devices) wasn't turned on by hand.
    #[test]
    fn a_move_is_not_by_hand() {
        let (t, mut r, mut saved) = (Instant::now(), Replug::default(), cfg(&saved("A")));
        let mut c = saved.clone();
        r.follow(&mut saved, &mut c, &mixer("A", ""), t);
        let was = c.clone();
        r.follow(&mut saved, &mut c, &mixer("B", ""), after(t, 30));
        assert_eq!(mics_turned_on(&was, &c), ["in:Chat MicB"]);
        r.edited(&saved, &was, &c);
        assert!(r.began.is_none());
    }

    /// With fewer tracks picked, a mic's old setup that's on none of them isn't offered: taking it would
    /// turn off the mic, which is on.
    #[test]
    fn no_offer_turns_a_mic_off() {
        let (now, sel) = (&mixer("B", "")[4..], |port: &str, bits| old_sel(&mixer(port, "")[4], bits));
        let (mut r, saved) = (Replug::default(), Config { track_count: 2, ..cfg(&[sel("A", 0b10), sel("B", 0b1)].into()) });
        let mut c = saved.clone();
        assert_eq!(r.offers(&saved, &c, now).len(), 1);
        c.track_count = 1;
        assert!(r.offers(&saved, &c, now).is_empty());
        r.take_offers(&saved, &mut c, now);
        assert!(is_on(&c, "in:Chat MicB"));
    }

    /// Of two setups an import brings for a mic, turning one off turns off the other, which isn't
    /// connected.
    #[test]
    fn an_imported_mic_turned_off_is_off() {
        let (a, b) = (&mixer("A", "")[4..], &mixer("B", "")[4..]);
        let (saved, mut c) = (cfg(&Devices::new()), cfg(&[old_sel(&a[0], 1), old_sel(&b[0], 2)].into()));
        let mut r = Replug::default();
        r.replaced(&saved, &mut c, b);
        c.devices.get_mut(&b[0].key).unwrap().tracks = tracks(0);
        r.decide(&saved, &mut c, b);
        assert!(setups(&c.devices).is_empty());
    }

    /// Settings imported from before a mic was turned off on one port don't forget that it was, and
    /// neither does a port whose setup came from one of two mixers.
    #[test]
    fn off_outlasts_an_import_and_an_offer() {
        let (t, a, b) = (Instant::now(), &mixer("A", "")[4..], &mixer("B", "2- ")[4..]);
        let sel = |d: &Device, bits| (d.key.clone(), DeviceSel { hw: USB.into(), ..old_sel(d, bits).1 });
        let mut saved = cfg(&[sel(&a[0], 0), sel(&b[0], 1)].into());
        for older in [vec![sel(&b[0], 1)], vec![sel(&b[0], 1), (a[0].key.clone(), DeviceSel { untouched: true, ..sel(&a[0], 0).1 })]] {
            let (mut r, mut c) = (Replug::default(), cfg(&older.into_iter().collect()));
            r.replaced(&saved, &mut c, b);
            r.decide(&saved, &mut c, b);
            r.follow(&mut c.clone(), &mut c, a, t);
            assert!(!set_up(&c.devices[&a[0].key]));
        }
        // Both flagged as one of two, though not of each other.
        for d in saved.devices.values_mut() {
            (d.twin, d.tracks) = (true, tracks(1));
        }
        let (mut r, mut c) = (Replug::default(), saved.clone());
        r.follow(&mut saved, &mut c, b, t);
        c.devices.get_mut(&b[0].key).unwrap().tracks = tracks(0);
        r.decide(&saved, &mut c, b);
        assert!(!set_up(&c.devices[&a[0].key]));
    }

    /// A mic that's off by choice is so on a port it's first seen on too: it stays off there when the
    /// ID it was turned off under is gone from the settings.
    #[test]
    fn off_by_choice_on_a_new_port_as_well() {
        let [a, b, c] = ["A", "B", "C"].map(|p| mixer(p, "")[4].clone());
        let sel = |d: &Device, bits| (d.key.clone(), DeviceSel { hw: USB.into(), ..old_sel(d, bits).1 });
        let (mut r, mut s) = (Replug::default(), Devices::from([sel(&b, 1), sel(&c, 0)]));
        look(&mut r, &mut s, std::slice::from_ref(&a), Instant::now());
        s.remove(&c.key);
        look(&mut r, &mut s, &[a], Instant::now());
        assert_eq!(setups(&s).into_keys().collect::<Vec<_>>(), [&b.key]);
    }

    /// Of two mixers known to be two, a playback channel turned off on one stays on on the other,
    /// unplugged. A mic goes off on both.
    #[test]
    fn playback_off_on_one_of_two() {
        let (mut r, mut s) = (Replug::default(), saved("A"));
        s.extend(saved("B"));
        look(&mut r, &mut s, &[mixer("A", ""), mixer("B", "2- ")].concat(), Instant::now());
        let before = s.clone();
        for key in ["out:GameB", "in:Chat MicB"] {
            s.get_mut(key).unwrap().tracks = tracks(0);
        }
        save(&r, &before, &mut s, &mixer("B", "2- "));
        assert!(set_up(&s["out:GameA"]) && !set_up(&s["in:Chat MicA"]));
    }

    /// An offer for one channel says nothing of a mic that's the same on both ports: that it was turned
    /// off on a third one is still so.
    #[test]
    fn an_offer_for_another_channel_keeps_a_mic_off() {
        let (mut r, c) = (Replug::default(), mixer("C", ""));
        let mut s: Devices = saved("A").into_iter().chain(saved("C")).collect();
        s.get_mut("out:GameC").unwrap().tracks = tracks(1);
        let (key, off) = old_sel(&mixer("B", "")[4], 0);
        s.insert(key.clone(), off);
        let mut taken = cfg(&s);
        r.take_offers(&cfg(&s), &mut taken, &c);
        assert!(taken.devices["out:GameC"].tracks == tracks(0b101) && taken.devices.contains_key(&key));
    }

    /// Set up again by hand, a mixer is the last one from that Save on: unplugged before another
    /// look, its setup is the one that goes along.
    #[test]
    fn set_up_by_hand_is_the_last_one() {
        let (t, b, mut r) = (Instant::now(), mixer("B", "2- "), Replug::default());
        let mut s = saved("A");
        s.get_mut("out:GameA").unwrap().seen = 3;
        s.extend(b.iter().map(|d| (d.key.clone(), DeviceSel { hw: USB.into(), twin: false, ..old_sel(d, 0).1 })));
        look(&mut r, &mut s, &b, t);
        let before = s.clone();
        s.get_mut("out:GameB").unwrap().tracks = tracks(0b10);
        save(&r, &before, &mut s, &b);
        look(&mut r, &mut s, &mixer("C", "3- "), after(t, 9));
        assert_eq!(s["out:GameC"].tracks, tracks(0b10));
    }

    /// A mixer on its way to another port can be there under both IDs for a moment: still one
    /// device. Both there for longer are two.
    #[test]
    fn both_ids_for_a_moment() {
        for (gone_after, moves) in [(3, true), (60, false)] {
            let (t, mut r, mut s) = (Instant::now(), Replug::default(), saved("A"));
            let (a, b) = (mixer("A", ""), mixer("B", "2- "));
            look(&mut r, &mut s, &a, t);
            look(&mut r, &mut s, &[a, b.clone()].concat(), after(t, 5));
            assert_eq!(setups(&s), setups(&saved("A")), "nothing moves while both are there");
            look(&mut r, &mut s, &b, after(t, 5 + gone_after));
            assert_eq!(setups(&s), setups(&saved(if moves { "B" } else { "A" })));
            assert_eq!(s.values().any(|d| d.twin), !moves);
        }
        // Both there when the app starts: nobody knows which was first.
        let (t, mut r, mut s) = (Instant::now(), Replug::default(), saved("A"));
        look(&mut r, &mut s, &[mixer("A", ""), mixer("B", "2- ")].concat(), t);
        look(&mut r, &mut s, &mixer("B", "2- "), after(t, 3));
        assert_eq!(setups(&s), setups(&saved("A")));
    }

    /// Many makers' devices are called the same: another maker's never takes a setup over, and a mic
    /// that can't be told apart for sure is only offered.
    #[test]
    fn generic_names() {
        let dev = |key: &str, name: &str, hw: &str| Device { key: key.into(), name: name.into(), hw: hw.into() };
        let went = |key: &str, name: &str, old: &str, new: &str| {
            let to = dev(&format!("{key}2"), name, new);
            let s: Devices = [(format!("{key}1"), DeviceSel { name: name.into(), tracks: tracks(1), hw: old.into(), ..Default::default() })].into();
            let (r, now) = (Replug::default(), [to]);
            (r.moves(&s, &now).len(), offers(&r, &s, &now).len())
        };
        const MIC: &str = "Microphone (USB Audio Device)";
        assert_eq!(went("in:", MIC, "VID_0D8C&PID_0014", "VID_046D&PID_0A8F"), (0, 0), "another maker's");
        assert_eq!(went("in:", MIC, "VID_0D8C&PID_0014", "VID_0D8C&PID_0014"), (1, 1), "the same");
        assert_eq!(went("in:", MIC, "VID_0FD9&PID_00AE", "VID_0FD9&PID_00AF"), (0, 1), "perhaps on a slower port");
        assert_eq!(went("in:", MIC, "", "VID_0D8C&PID_0014"), (0, 1));
        assert_eq!(went("in:", "Microphone (Virtual Desktop Audio)", "", ""), (0, 1));
        assert_eq!(went("out:", "Speakers (USB Audio Device)", "VID_0D8C&PID_0014", "VID_046D&PID_0A8F"), (0, 0));
        assert_eq!(went("out:", "Speakers (Virtual Desktop Audio)", "", ""), (1, 1));
        // Another maker's isn't the lost one back, either.
        let (t, mut r) = (Instant::now(), Replug::default());
        let mut s: Devices = [("in:1".into(), DeviceSel { name: MIC.into(), tracks: tracks(1), ..Default::default() })].into();
        look(&mut r, &mut s, &[dev("in:1", MIC, "VID_0D8C&PID_0014")], t);
        assert_eq!(look(&mut r, &mut s, &[dev("in:2", MIC, "VID_046D&PID_0A8F")], after(t, 5)), [News::Lost("USB Audio Device".into())]);
    }

    /// Part of a mixer that stays away is told, once: also when it's gone altogether again, or
    /// whole after all.
    #[test]
    fn the_rest_stays_away() {
        let (t, mut r, mut s) = (Instant::now(), Replug::default(), saved("A"));
        let a = mixer("A", "");
        look(&mut r, &mut s, &a, t);
        look(&mut r, &mut s, &[], after(t, 5));
        assert_eq!(look(&mut r, &mut s, &a[..3], after(t, 9)), []);
        assert_eq!(r.next(after(t, 9)), Some(REST));
        assert_eq!(look(&mut r, &mut s, &a[..3], after(t, 19)), [News::Partly(HW.into())]);
        assert_eq!(look(&mut r, &mut s, &a[..3], after(t, 90)), [], "told once");
        assert_eq!(look(&mut r, &mut s, &[], after(t, 100)), [News::Lost(HW.into())]);
        assert_eq!(look(&mut r, &mut s, &a, after(t, 110)), [News::Back(HW.into())]);
    }

    /// The new IDs have their own setup already: kept, and the old one is offered where it differs.
    /// Unplugging it later and plugging it back in is told as usual, whatever old setups remain.
    #[test]
    fn a_setup_of_its_own_is_kept() {
        let (t, mut r, mut s) = (Instant::now(), Replug::default(), saved("A"));
        let now = mixer("B", "2- ");
        s.extend(now.iter().map(|d| (d.key.clone(), old_sel(d, 1).1)));
        let before = s.clone();
        assert_eq!(look(&mut r, &mut s, &now, t), []);
        assert_eq!(setups(&s), setups(&before));
        let offers = offers(&r, &s, &now);
        assert_eq!(offers.iter().map(|(f, _)| f.as_str()).collect::<BTreeSet<_>>(), ["in:Chat MicA", "out:GameA", "out:MusicA", "out:SystemA"].into(), "Chat is the same on both");
        assert_eq!(look(&mut r, &mut s, &[], after(t, 5)), [News::Lost(HW.into())]);
        assert_eq!(look(&mut r, &mut s, &now, after(t, 9)), [News::Back(HW.into())]);
        // Plugged into the first port with both set up: that one's setup is its own.
        look(&mut r, &mut s, &[], after(t, 100));
        assert_eq!(look(&mut r, &mut s, &mixer("A", ""), after(t, 110)), [News::Check(HW.into())]);
    }

    /// At the app's start a new ID is moved to and told; one that's just not there isn't news, and
    /// neither is its coming back while the PC starts.
    #[test]
    fn app_start() {
        let (t, mut s) = (Instant::now(), saved("A"));
        assert_eq!(look(&mut Replug::default(), &mut s, &mixer("B", "2- "), t), [News::Back(HW.into())]);
        assert_eq!(setups(&s), setups(&saved("B")));
        let mut r = Replug::default();
        assert_eq!(look(&mut r, &mut s, &[], t), []);
        assert_eq!(look(&mut r, &mut s, &mixer("B", "2- "), after(t, 5)), []);
        assert_eq!(look(&mut r, &mut s, &[], after(t, 20)), [News::Lost(HW.into())]);
    }

    /// A flapping device is told of once, and then how it ended up.
    #[test]
    fn flapping_is_told_once() {
        let (t, mut r, mut s) = (Instant::now(), Replug::default(), saved("A"));
        let on = mixer("A", "");
        look(&mut r, &mut s, &on, t);
        assert_eq!(look(&mut r, &mut s, &[], after(t, 5)).len(), 1);
        assert_eq!(look(&mut r, &mut s, &on, after(t, 10)).len(), 1);
        for i in 0..5 {
            assert_eq!(look(&mut r, &mut s, &[], after(t, 15 + i * 6)), []);
            assert_eq!(look(&mut r, &mut s, &on, after(t, 18 + i * 6)), []);
        }
        assert_eq!(look(&mut r, &mut s, &[], after(t, 50)), []);
        assert_eq!(r.next(after(t, 50)), Some(Duration::from_secs(20)));
        assert_eq!(look(&mut r, &mut s, &[], after(t, 71)), [News::Lost(HW.into())], "still gone");
        assert_eq!(r.next(after(t, 71)), None, "at rest nothing is due");
    }

    /// A mixer that goes as the PC sleeps and starts up again after it woke isn't news, also on a new
    /// ID; one that stays away is, once.
    #[test]
    fn a_sleep_is_no_news() {
        let (t, mut r, mut s) = (Instant::now(), Replug::default(), saved("A"));
        let on = mixer("A", "");
        look(&mut r, &mut s, &on, t);
        r.quiet(after(t, 30));
        assert_eq!(look(&mut r, &mut s, &[], after(t, 10)), []);
        assert_eq!(r.next(after(t, 10)), Some(Duration::from_secs(20)));
        assert_eq!(look(&mut r, &mut s, &on, after(t, 15)), []);
        assert_eq!(look(&mut r, &mut s, &on, after(t, 31)), []);
        r.quiet(after(t, 60));
        assert_eq!(look(&mut r, &mut s, &[], after(t, 40)), []);
        assert_eq!(look(&mut r, &mut s, &[], after(t, 61)), [News::Lost(HW.into())], "still gone");
    }

    /// Popup titles keep what happened in sight, whatever the device is called.
    #[test]
    fn popup_titles_fit() {
        assert_eq!(News::Lost(HW.into()).popup().1, "GoXLR Mini disconnected");
        assert_eq!(News::Lost("Steinberg UR22mkII Recording Interface".into()).popup().1, "Steinberg UR22mkII... disconnected");
    }

    /// The mixers of `Sim`: a playback channel and a mic each, with keys ending in their port.
    const CLASSES: [&str; 2] = ["out:Game", "in:Mic"];

    fn class(key: &str) -> &str {
        key.trim_end_matches(['A', 'B', 'C'])
    }

    /// What the user last did to a device since the last Save. Ticked and unticked again is nothing for
    /// playback, and off for a mic.
    #[derive(Clone, Copy, PartialEq)]
    enum Hand {
        Ticked,
        /// Took an offer for it.
        Taken,
        Off,
        /// A mic that's on again with more tracks: nobody's word on it.
        Counted,
        /// The same, but it was turned off before: it's `Off` again once the tracks go.
        OffCounted,
    }

    /// The app and its recorder with one or two of the same mixer, three ports and a mic that stays,
    /// as the user and Windows push them around at random.
    struct Sim {
        rng: u64,
        r: Replug,
        saved: Config,
        cfg: Config,
        now: Vec<Device>,
        /// The port each mixer is on.
        units: [Option<usize>; 2],
        hw: &'static str,
        at: Instant,
        defaults: Defaults,
        exported: Config,
        /// The recorder: its sources, and the moves it doesn't follow yet.
        sources: Vec<(String, u32)>,
        pending: Option<Vec<Pair>>,
        /// What the user would say: the IDs they last turned off, and those of two mixers.
        off: BTreeSet<String>,
        met: BTreeSet<String>,
        /// The IDs in the offers taken since the last Save.
        taken: Vec<String>,
        /// Since then too: the ID each one went to that isn't listed in the edits anymore.
        went: BTreeMap<String, String>,
        /// Since then too: what the user did by hand to an ID, under the ID its setup has now.
        hand: BTreeMap<String, Hand>,
        /// A setup that was on in the edits and is gone, though nobody turned it off.
        lost: Option<String>,
        /// `off` when the settings were exported, and that of the ones imported since the last Save.
        exported_off: BTreeSet<String>,
        imported_off: BTreeSet<String>,
        imported: Config,
        /// Settings came from elsewhere, so whose choice they hold isn't known here.
        foreign: bool,
        /// How many channels had to go along by themselves.
        followed: usize,
        steps: Vec<String>,
    }

    impl Sim {
        fn new(seed: u64) -> Self {
            let mut s = Sim {
                rng: seed,
                r: Replug::default(),
                saved: Config { devices: Devices::new(), ..Default::default() },
                cfg: Config::default(),
                now: Vec::new(),
                units: [None; 2],
                hw: "",
                at: Instant::now(),
                defaults: Defaults::default(),
                exported: Config::default(),
                sources: Vec::new(),
                pending: None,
                off: BTreeSet::new(),
                met: BTreeSet::new(),
                taken: Vec::new(),
                went: BTreeMap::new(),
                hand: BTreeMap::new(),
                lost: None,
                exported_off: BTreeSet::new(),
                imported_off: BTreeSet::new(),
                imported: Config::default(),
                foreign: false,
                followed: 0,
                steps: Vec::new(),
            };
            s.hw = if s.below(5) == 0 { "" } else { USB };
            // Settings from an older version, with setups on several ports.
            if s.below(3) == 0 {
                s.foreign = true;
                for port in 0..3 {
                    for d in s.mixer(port) {
                        if s.below(2) == 0 {
                            let bits = s.below(8) as u8;
                            let (key, sel) = old_sel(&d, bits);
                            s.saved.devices.insert(key, sel);
                        }
                    }
                }
                s.saved.track_count = 1 + s.below(3) as u8;
                // One that's off there may be so by choice: then it's off on the ports not seen yet too.
                for c in CLASSES {
                    let keys = ["A", "B", "C"].map(|p| format!("{c}{p}"));
                    let off = |k: &String| s.saved.devices.get(k).is_some_and(|d| !super::on(k, d, s.saved.tracks()));
                    if keys.iter().any(off) {
                        s.off.extend(keys.iter().filter(|k| off(k) || !s.saved.devices.contains_key(*k)).cloned());
                    }
                }
            }
            s.units[0] = Some(s.below(3));
            s.start();
            s
        }

        /// A number below `n` (splitmix64).
        fn below(&mut self, n: usize) -> usize {
            self.rng = self.rng.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mut z = self.rng;
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            ((z ^ (z >> 31)) % n as u64) as usize
        }

        fn mixer(&self, port: usize) -> Vec<Device> {
            let count = ["", "2- ", "3- "][port];
            CLASSES.map(|c| Device { key: format!("{c}{}", ["A", "B", "C"][port]), name: format!("{} ({count}{HW})", &c[c.find(':').unwrap() + 1..]), hw: self.hw.into() }).into()
        }

        fn plugged(&self, ports: &[usize]) -> Vec<Device> {
            let mut now = crate::devices::default_ones();
            now.push(Device { key: "in:Desk".into(), name: "Desk (Other)".into(), hw: "VID_0D8C&PID_0014".into() });
            now.extend(ports.iter().flat_map(|&p| self.mixer(p)));
            now
        }

        /// Windows tells of the devices there are, `secs` after the last time.
        fn look(&mut self, ports: &[usize], secs: u64) {
            self.at += Duration::from_secs(secs);
            self.now = self.plugged(ports);
            let id = |k: &str| k.split_once(':').unwrap().1.to_string();
            for (kind, d) in [("out:", 0), ("in:", 1)] {
                let of: Vec<String> = self.now.iter().filter(|d| d.key.starts_with(kind) && !d.key.ends_with(":default")).map(|d| id(&d.key)).collect();
                let pick = self.below(of.len() + 1);
                *[&mut self.defaults.out, &mut self.defaults.mic][d] = of.get(pick).cloned();
            }
            // As the app does it: Windows still knows the models of devices that are gone.
            for (_, d) in self.saved.devices.iter_mut().filter(|(k, d)| set_up(d) && d.hw.is_empty() && CLASSES.iter().any(|c| k.starts_with(c))) {
                d.hw = self.hw.into();
            }
            let (listed, saved) = (self.cfg.clone(), self.saved.clone());
            let (moves, _) = self.r.follow(&mut self.saved, &mut self.cfg, &self.now, self.at);
            self.note_went(&listed);
            let by_hand = |k: &str| self.hand.iter().any(|(o, h)| class(o) == class(k) && *h != Hand::Off);
            if let Some((k, _)) = self.hand.iter().find(|(k, h)| **h == Hand::Off && is_on(&self.cfg, k) && !by_hand(k)) {
                self.lost.get_or_insert(format!("{k} was turned off in the edits, and is on as devices changed"));
            }
            self.note_lost(&listed, &self.cfg.clone(), "the edits, as devices changed");
            self.note_lost(&saved, &self.saved.clone(), "the saved settings, as devices changed");
            self.pending.get_or_insert_default().extend(moves);
            self.recorder_follows();
        }

        /// Those of `listed`, the edits before, that aren't there now went to the ID that's connected, and
        /// so did those that went to them before.
        fn note_went(&mut self, listed: &Config) {
            for k in listed.devices.keys().filter(|k| !self.cfg.devices.contains_key(*k)) {
                let to = self.now.iter().find(|d| class(&d.key) == class(k)).unwrap();
                self.went.values_mut().filter(|v| *v == k).for_each(|v| *v = to.key.clone());
                self.went.insert(k.clone(), to.key.clone());
                // One that was on goes there too: turning it off is a choice from now on.
                if let Some(hand @ Hand::Ticked) = self.hand.get_mut(&to.key) {
                    *hand = Hand::Taken;
                }
                if let Some(hand) = self.hand.remove(k) {
                    // Turned on by hand, it's on where it went as well.
                    if matches!(self.hand.get(&to.key), None | Some(Hand::Off)) {
                        self.hand.insert(to.key.clone(), hand);
                    }
                }
            }
        }

        /// What's on in `was` is on in `is` as well, there or under another ID.
        fn note_lost(&mut self, was: &Config, is: &Config, where_: &str) {
            let off = |k: &str| self.hand.iter().any(|(o, h)| class(o) == class(k) && *h == Hand::Off);
            let gone = was.devices.keys().find(|k| is_on(was, k) && !off(k) && !is.devices.keys().any(|o| class(o) == class(k) && is_on(is, o)));
            if let Some(k) = gone {
                self.lost.get_or_insert(format!("the setup of {k} is lost from {where_}"));
            }
        }

        /// The user changed the edits by hand, from `was`. A mic that only goes with fewer tracks wasn't
        /// turned off, and what was done to it before counts again when it's back.
        fn note_hand(&mut self, was: &Config) {
            let taken = |k: &String| self.taken.iter().any(|t| self.went.get(t).unwrap_or(t) == k);
            let counted = was.track_count != self.cfg.track_count;
            for k in self.cfg.devices.keys() {
                let mic = k.starts_with("in:");
                match (is_on(was, k), is_on(&self.cfg, k), self.hand.get(k)) {
                    (false, true, Some(Hand::Off)) if mic && counted => _ = self.hand.insert(k.clone(), Hand::OffCounted),
                    (false, true, None) if mic && counted => _ = self.hand.insert(k.clone(), Hand::Counted),
                    (true, false, Some(Hand::OffCounted)) if mic && counted => _ = self.hand.insert(k.clone(), Hand::Off),
                    _ if mic && counted => {}
                    (false, true, Some(Hand::Off)) if taken(k) => _ = self.hand.insert(k.clone(), Hand::Taken),
                    (true, false, Some(Hand::Ticked)) | (false, true, Some(Hand::Off)) if !mic => _ = self.hand.remove(k),
                    (true, false, _) => _ = self.hand.insert(k.clone(), Hand::Off),
                    (false, true, _) => _ = self.hand.insert(k.clone(), Hand::Ticked),
                    _ => {}
                }
            }
        }

        /// The edits are others now: what was done in the ones before is gone.
        fn forget_edits(&mut self) {
            self.taken.clear();
            self.went.clear();
            self.hand.clear();
            self.imported_off.clear();
        }

        /// The running recorder takes what changed. Now and then a source fails: the others go on,
        /// and it's all tried again later.
        fn recorder_follows(&mut self) {
            let Some(moves) = self.pending.take() else { return };
            let mut failed = false;
            for c in sound_changes(&self.saved, &self.defaults, &self.sources, &moves) {
                if self.below(8) == 0 {
                    failed = true;
                    continue;
                }
                let (key, on) = &mut self.sources[c.at];
                *on = c.mixers.unwrap_or(*on);
                if let Some(id) = c.device_id {
                    *key = format!("{}:{id}", key.split_once(':').unwrap().0);
                }
            }
            self.pending = failed.then_some(moves);
        }

        /// The recorder's sources as it would start now.
        fn started(&self) -> Vec<(String, u32)> {
            device_sources(&self.saved.devices, self.saved.tracks(), &self.defaults).into_iter().map(|(k, _, on)| (k.to_string(), on)).collect()
        }

        /// The app starts with the saved settings.
        fn start(&mut self) {
            (self.r, self.cfg, self.pending) = (Replug::default(), self.saved.clone(), None);
            self.forget_edits();
            let ports: Vec<usize> = self.units.into_iter().flatten().collect();
            self.look(&ports, 30);
            self.save();
            (self.sources, self.pending) = (self.started(), None);
        }

        fn save(&mut self) {
            let (before, shown) = (self.saved.clone(), self.cfg.clone());
            self.r.decide(&self.saved, &mut self.cfg, &self.now);
            self.saved = self.cfg.clone();
            self.r.settled();
            if (before.track_count, &before.devices) != (self.saved.track_count, &self.saved.devices) {
                (self.sources, self.pending) = (self.started(), None);
            }
            // What the user did, by what was on the screen.
            let on = is_on;
            let mut keys: Vec<String> = CLASSES.iter().flat_map(|c| ["A", "B", "C"].map(|p| format!("{c}{p}"))).collect();
            keys.push("in:Desk".into());
            // One that's not listed anymore is on as the ID it went to is.
            let went = |k: &String| self.went.get(k).filter(|_| !shown.devices.contains_key(k)).unwrap_or(k).clone();
            // Taking an offer turns the device on, on the ID it's on since.
            let taken: Vec<String> = self.taken.iter().map(went).collect();
            let by_hand = |k: &String| matches!(self.hand.get(k), Some(Hand::Ticked | Hand::Taken));
            let mut turned_on: Vec<&String> = keys.iter().filter(|k| on(&shown, &went(k)) && (!on(&before, k) || taken.contains(k) || by_hand(k))).collect();
            // By hand, or with everything of its kind (Restore defaults).
            let turned_off: Vec<&String> = keys.iter().filter(|k| {
                self.hand.get(*k) == Some(&Hand::Off) && !on(&shown, k) || on(&before, k) && !keys.iter().any(|o| class(o) == class(k) && on(&shown, o))
            }).collect();
            // What the user turned on by hand in the same go stays on, and the rest too when they
            // turned nothing of its kind off.
            let lost = keys.iter().find(|k| on(&shown, k) && !on(&self.saved, k) && (by_hand(k) || !turned_off.iter().any(|o| class(o) == class(k))));
            if let Some(k) = lost {
                self.lost.get_or_insert(format!("{k} was on in the edits and not turned off, and is off once saved"));
            }
            // Off counts for every other port, on only where it can't be the other mixer.
            let gone = |k: &String| -> Vec<String> { keys.iter().filter(|o| class(o) == class(k) && *o != k && !connected(&self.now, o)).cloned().collect() };
            let two = |a: &String, b: &String| self.met.contains(a) && self.met.contains(b);
            let mut off = self.off.clone();
            // What's off in imported settings is off by choice, unless the device was turned on since.
            let since = |k: &str| keys.iter().any(|o| class(o) == class(k) && on(&shown, o) && !on(&self.imported, o));
            off.extend(self.imported_off.iter().filter(|k| shown.devices.contains_key(*k) && !on(&shown, k) && !since(k)).cloned());
            for k in turned_off {
                let others: Vec<String> = gone(k).into_iter().filter(|o| !by_hand(o) && (k.starts_with("in:") || !two(o, k))).collect();
                turned_on.retain(|o| !others.contains(o));
                off.extend(others);
                off.insert(k.clone());
                // On the screen as off: a choice as well.
                off.extend(keys.iter().filter(|o| class(o) == class(k) && connected(&self.now, o) && !on(&shown, o)).cloned());
            }
            for k in turned_on {
                off.remove(k);
                off.retain(|o| two(o, k) || !gone(k).contains(o));
                // Off on the screen, on the port it's on.
                off.extend(keys.iter().filter(|o| class(o) == class(k) && *o != k && connected(&self.now, o) && !on(&shown, o) && !two(o, k)).cloned());
            }
            self.off = off;
            self.forget_edits();
        }

        /// A mixer goes to another port, with nothing about it that would need asking: its setup goes
        /// along by itself. `both`: for a moment it's there under both IDs.
        fn replug(&mut self, to: usize, seen_gone: bool, both: bool) -> Result<(), String> {
            let from = self.units[0].unwrap();
            let (a, b) = (self.mixer(from), self.mixer(to));
            let ours = |c: usize, k: &str| k.starts_with(CLASSES[c]);
            let alone = self.units[1].is_none() && self.met.is_empty() && !self.foreign && !self.hw.is_empty() && self.pending.is_none();
            let auto: Vec<usize> = (0..2).filter(|&c| {
                alone && !self.off.iter().any(|k| ours(c, k)) && self.saved.devices.iter().filter(|(k, d)| ours(c, k) && set_up(d)).map(|(k, _)| k).eq([&a[c].key])
            }).collect();
            self.followed += auto.len();
            let was = self.saved.clone();
            if seen_gone {
                self.look(&[], 30);
            }
            if both {
                self.look(&[from, to], 30);
            }
            self.units[0] = Some(to);
            self.look(&[to], if both { 3 } else { 30 });
            for c in auto {
                let old = was.devices[&a[c].key].tracks;
                if self.saved.devices[&b[c].key].tracks != old || self.saved.devices.get(&a[c].key).is_some_and(set_up) {
                    return Err(format!("{} didn't go along to {}", a[c].key, b[c].key));
                }
                if self.pending.is_none() && old[..self.saved.tracks()].contains(&true) && !self.sources.iter().any(|(k, _)| *k == b[c].key) {
                    return Err(format!("the recorder doesn't follow to {}", b[c].key));
                }
            }
            Ok(())
        }

        fn step(&mut self) -> Result<(), String> {
            let listed: Vec<String> = self.cfg.devices.iter().filter(|(k, d)| connected(&self.now, k) || set_up(d) || self.saved.devices.get(*k).is_some_and(set_up)).map(|(k, _)| k.clone()).collect();
            // Often one just taken in an offer: changed again before the Save is where it's easy to slip.
            let just: Vec<String> = self.taken.iter().filter(|k| listed.contains(k)).cloned().collect();
            let of = if just.is_empty() || self.below(2) == 0 { listed } else { just };
            let key = of[self.below(of.len())].clone();
            let free: Vec<usize> = (0..3).filter(|p| !self.units.contains(&Some(*p))).collect();
            let port = free[self.below(free.len())];
            let ports = |s: &Self| s.units.into_iter().flatten().collect::<Vec<_>>();
            let n = self.cfg.tracks();
            let offered = !self.r.offers(&self.saved, &self.cfg, &self.now).is_empty();
            let what = if offered && self.below(4) == 0 { 14 } else { self.below(20) };
            let say = |s: &mut Self, t: String| s.steps.push(t);
            let was = self.cfg.clone();
            let mut picked = None;
            match what {
                0..=2 => {
                    let (at, layout) = (self.below(n), preset_layout(self.below(3)));
                    let tracks = [std::array::from_fn(|i| i == at), if key.starts_with("in:") { layout.2 } else { layout.1 }][self.below(2)];
                    let d = self.cfg.devices.get_mut(&key).unwrap();
                    d.tracks = if d.tracks[..n].contains(&true) { [false; 6] } else { tracks };
                    let t = format!("tick {key}: {:?}", d.tracks);
                    say(self, t);
                }
                3 => {
                    let at = self.below(n);
                    let d = self.cfg.devices.get_mut(&key).unwrap();
                    if d.tracks[..n].contains(&true) {
                        d.tracks[at] = !d.tracks[at];
                    }
                    let t = format!("box {} of {key}: {:?}", at + 1, d.tracks);
                    say(self, t);
                }
                4 if self.below(4) == 0 => {
                    // As `obs_import::import_audio`: connected ones on, as new, and the rest off.
                    self.cfg.devices.values_mut().for_each(|d| d.tracks = [false; 6]);
                    let at = self.below(self.now.len());
                    let found: Vec<Device> = self.now[at..].iter().take(2).cloned().collect();
                    self.cfg.devices.extend(found.iter().map(|d| old_sel(d, 0b1)));
                    say(self, format!("sound from OBS: {:?}", found.iter().map(|d| &d.key).collect::<Vec<_>>()));
                }
                4 => {
                    let pick = Some(key.as_str()).filter(|k| k.starts_with("in:"));
                    set_mic(&mut self.cfg, pick, preset_layout(self.steps.len() % 3).2);
                    say(self, format!("pick mic {pick:?}"));
                    picked = pick.map(String::from);
                    if let Some(k) = pick {
                        self.r.by_hand(&self.saved, k);
                    }
                }
                5 => {
                    let p = self.below(3);
                    set_sound_preset(&mut self.cfg, p);
                    say(self, format!("preset {p}"));
                }
                6 => {
                    self.cfg.track_count = 1 + self.below(4) as u8;
                    say(self, format!("{} tracks", self.cfg.track_count));
                }
                7..=10 => {
                    say(self, "save".into());
                    self.save();
                    let mut again = self.cfg.clone();
                    self.r.decide(&self.saved, &mut again, &self.now);
                    if again != self.saved {
                        return Err("a Save without a change changes something".into());
                    }
                }
                11 => {
                    say(self, "discard".into());
                    self.cfg = self.saved.clone();
                    self.r.settled();
                    self.forget_edits();
                }
                12 => {
                    let d = if self.below(2) == 0 { Config::default() } else { self.exported.clone() };
                    let import = d.devices != Config::default().devices;
                    self.foreign |= import;
                    say(self, if import { "import" } else { "restore defaults" }.into());
                    self.forget_edits();
                    if import {
                        self.imported_off = self.exported_off.clone();
                    }
                    (self.cfg.devices, self.cfg.track_count) = (d.devices, d.track_count);
                    let listed = self.cfg.clone();
                    self.r.replaced(&self.saved, &mut self.cfg, &self.now);
                    self.note_went(&listed);
                    self.imported = self.cfg.clone();
                }
                13 => {
                    say(self, "export".into());
                    (self.exported, self.exported_off) = (self.saved.clone(), self.off.clone());
                }
                14 => {
                    let offers = self.r.offers(&self.saved, &self.cfg, &self.now);
                    say(self, format!("take offers {offers:?}"));
                    let to: Vec<String> = offers.into_iter().map(|(_, to)| to).collect();
                    self.taken.extend(to.iter().cloned());
                    // With none there's nothing to click.
                    if offered {
                        let listed = self.cfg.clone();
                        self.r.take_offers(&self.saved, &mut self.cfg, &self.now);
                        self.hand.extend(to.into_iter().map(|k| (k, Hand::Taken)));
                        self.note_went(&listed);
                        self.note_lost(&listed, &self.cfg.clone(), "the edits, with an offer taken");
                    }
                }
                15 => {
                    say(self, "app restarts".into());
                    self.start();
                }
                16 if self.units[1].is_some() || self.below(3) == 0 => {
                    let unit = self.below(2);
                    self.units[unit] = if self.units[unit].is_some() { None } else { Some(port) };
                    if self.units.iter().all(|u| u.is_some()) {
                        let both: Vec<String> = ports(self).into_iter().flat_map(|p| self.mixer(p)).map(|d| d.key).collect();
                        self.met.extend(both);
                    }
                    say(self, format!("mixers on {:?}", self.units));
                    let now = ports(self);
                    self.look(&now, 30);
                }
                17..=19 if self.units[0].is_some() && self.units[1].is_none() => {
                    let how = self.below(4);
                    say(self, format!("replug to {port} ({how})"));
                    self.replug(port, how == 0, how == 1)?;
                }
                _ => {
                    say(self, "another default device, or a retry".into());
                    let now = ports(self);
                    self.look(&now, 30);
                }
            }
            if what <= 6 {
                self.note_hand(&was);
            }
            // The sound from OBS isn't the Audio page's.
            if what <= 6 && self.steps.last().is_some_and(|s| s.starts_with("sound from OBS")) {
                for k in mics_turned_on(&was, &self.cfg) {
                    self.r.by_hand(&self.saved, &k);
                }
            } else if what <= 6 {
                self.r.edited(&self.saved, &was, &self.cfg);
            }
            // The one picked is turned on by hand, also when it was on already beside others.
            if let Some(k) = picked {
                self.hand.insert(k, Hand::Ticked);
            }
            self.check()
        }

        /// What's on in the settings (saved, edited) and in the recorder, for a failure's report.
        fn state(&self) -> String {
            let list = |c: &Config| {
                let bits = |d: &DeviceSel| d.tracks.map(|t| if t { '1' } else { '0' }).iter().collect::<String>();
                let mark = |d: &DeviceSel| [(d.untouched, "listed"), (d.twin, "twin")].iter().filter(|m| m.0).map(|m| m.1).collect::<Vec<_>>().join(" ");
                c.devices.iter().map(|(k, d)| format!("{k}={} {} {}", bits(d), d.seen, mark(d))).collect::<Vec<_>>().join(", ")
            };
            format!("      saved {}: {}\n      edits {}: {}\n      off {:?}, live {:?}\n", self.saved.track_count, list(&self.saved), self.cfg.track_count, list(&self.cfg), self.off, self.sources)
        }

        /// No mic the user last turned off is recorded, now or after a restart, no device twice on a
        /// track, and no setup is lost.
        fn check(&self) -> Result<(), String> {
            if let Some(lost) = &self.lost {
                return Err(lost.clone());
            }
            for (when, list) in [("live", self.sources.clone()), ("after a restart", self.started())] {
                if let Some((k, _)) = list.iter().find(|(k, on)| *on != 0 && k.starts_with("in:") && self.off.contains(k)) {
                    return Err(format!("{k} is off and recorded, {when}"));
                }
                if when == "live" && self.pending.is_some() {
                    continue;
                }
                let device = |k: &str| match k {
                    "out:default" => self.defaults.out.as_ref().map(|id| format!("out:{id}")),
                    "in:default" => self.defaults.mic.as_ref().map(|id| format!("in:{id}")),
                    _ => None,
                }.unwrap_or(k.into());
                for (i, (a, on)) in list.iter().enumerate() {
                    if list[i + 1..].iter().any(|(b, too)| device(a) == device(b) && on & too != 0) {
                        return Err(format!("{a} is recorded twice, {when}"));
                    }
                }
            }
            Ok(())
        }
    }

    /// Whatever the user and Windows do, in any order: a mic last turned off is never recorded, live
    /// or after a restart, a device that's on and wasn't turned off stays on, nothing is recorded
    /// twice, and a mixer with one setup is followed to
    /// another port by itself. Short runs first, so that what fails is easy to read. AT_RANDOM=50 in
    /// the environment makes it 50 times as many.
    #[test]
    fn at_random() {
        let times: u64 = std::env::var("AT_RANDOM").map_or(1, |n| n.parse().unwrap());
        let mut followed = 0;
        for (runs, len) in [(3000, 6), (3000, 14), (1500, 60)] {
            for seed in 0..runs * times {
                let mut s = Sim::new(seed);
                for _ in 0..len {
                    if let Err(e) = s.step() {
                        // Once more, with what the settings are after each step.
                        let mut again = Sim::new(seed);
                        let mut told = format!("seed {seed}, {len} steps: {e}\n  start\n{}", again.state());
                        while again.steps.len() < s.steps.len() {
                            let _ = again.step();
                            told += &format!("  {}\n{}", again.steps.last().unwrap(), again.state());
                        }
                        panic!("{told}");
                    }
                }
                followed += s.followed;
            }
        }
        assert!(followed > 1000, "only {followed} channels had to follow");
    }
}
