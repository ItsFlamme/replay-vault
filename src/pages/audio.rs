//! The Audio page: devices, apps, tracks and the sound presets.

use crate::ui::strokes;
use crate::*;

/// An app's name as people know it, from the window title it had when picked: "VALORANT", or
/// the part after the last " - " ("#general | Friends - Discord" is "Discord"). The exe's name
/// when the title doesn't give one. Only the title is read: the app itself is never opened.
pub(crate) fn app_label(a: &config::AppSel) -> String {
    let title = a.title.trim();
    let name = title.rsplit(" - ").next().unwrap_or(title).trim();
    if !name.is_empty() && name.chars().count() <= 40 {
        return name.to_string();
    }
    a.exe.strip_suffix(".exe").or(a.exe.strip_suffix(".EXE")).unwrap_or(&a.exe).to_string()
}

/// The program and the window title behind an app's name, for its hover text.
pub(crate) fn app_detail(a: &config::AppSel) -> String {
    format!("{} ({})", a.exe, a.title.trim())
}

/// The Audio page's answers to "How should sound be saved?", with a line on each. Custom comes
/// after them.
pub(crate) const SOUND_PRESETS: [(&str, &str); 3] = [
    ("Everything together", "One track. Plays the same everywhere."),
    ("Game and mic separate", "3 tracks: everything, game and PC, your mic."),
    ("Game, mic and chat separate", "4 tracks: adds Discord voice chat on its own."),
];

/// A sound choice's tracks: how many, then which ones playback devices, mics and voice chat
/// go on. Track 1 always has everything (voice chat is already in the playback sound there).
pub(crate) fn preset_layout(p: usize) -> (u8, [bool; 6], [bool; 6], [bool; 6]) {
    const T: bool = true;
    const F: bool = false;
    match p {
        0 => (1, [T, F, F, F, F, F], [T, F, F, F, F, F], [F; 6]),
        1 => (3, [T, T, F, F, F, F], [T, F, T, F, F, F], [F; 6]),
        _ => (4, [T, T, F, F, F, F], [T, F, T, F, F, F], [F, F, F, T, F, F]),
    }
}

/// Which sound choice the settings match, or None for a custom setup.
pub(crate) fn sound_preset(cfg: &Config) -> Option<usize> {
    let n = cfg.tracks();
    let mut chat = [false; 6];
    chat[..n].copy_from_slice(&cfg.chat_tracks[..n]);
    (0..SOUND_PRESETS.len()).find(|&p| {
        let (count, out, mic, want_chat) = preset_layout(p);
        count as usize == n && chat == want_chat && used_devices(cfg, "out:").all(|(_, t)| t == out) && used_devices(cfg, "in:").all(|(_, t)| t == mic)
    })
}

/// Sets the tracks for a sound choice. The devices already recorded stay recorded; with none, the
/// default playback device is, and the default mic too for the choices that give it a track.
pub(crate) fn set_sound_preset(cfg: &mut Config, p: usize) {
    let (count, out, mic, chat) = preset_layout(p);
    let n = cfg.tracks();
    let used = move |d: &config::DeviceSel| d.tracks[..n].iter().any(|&t| t);
    for (prefix, key, name) in [("out:", "out:default", "Default playback device"), ("in:", "in:default", "Default microphone")] {
        if (prefix == "out:" || p > 0) && !cfg.devices.iter().any(|(k, d)| k.starts_with(prefix) && used(d)) {
            cfg.devices.entry(key.into()).or_insert_with(|| config::DeviceSel { name: name.into(), ..Default::default() }).tracks[0] = true;
        }
    }
    for (k, d) in cfg.devices.iter_mut() {
        d.tracks = if !used(d) {
            [false; 6]
        } else if k.starts_with("in:") {
            mic
        } else {
            out
        };
    }
    cfg.chat_tracks = chat;
    cfg.track_count = count;
    cfg.track_names = Default::default();
    for (i, name) in ["Everything", "Game and PC", "Mic", "Voice chat"].into_iter().take(count as usize).enumerate() {
        cfg.track_names[i] = name.into();
    }
}

/// A Windows sound device's name and its hardware: "Chat (TC-Helicon GoXLR Mini)" is
/// ("Chat", "TC-Helicon GoXLR Mini"); a name without hardware gives "".
pub(crate) fn device_parts(name: &str) -> (&str, &str) {
    match name.split_once(" (") {
        Some((short, rest)) => (short.trim(), rest.strip_suffix(')').unwrap_or(rest).trim()),
        None => (name.trim(), ""),
    }
}

/// Records only this mic (or none), on `tracks`.
pub(crate) fn set_mic(cfg: &mut Config, key: Option<&str>, tracks: [bool; 6]) {
    for (_, d) in cfg.devices.iter_mut().filter(|(k, _)| k.starts_with("in:")) {
        d.tracks = [false; 6];
    }
    if let Some(k) = key {
        cfg.devices.entry(k.into()).or_default().tracks = tracks;
    }
}

/// Devices recorded on any of the clip's tracks.
pub(crate) fn used_devices<'a>(cfg: &'a Config, prefix: &'a str) -> impl Iterator<Item = (&'a String, [bool; 6])> + 'a {
    let n = cfg.tracks();
    cfg.devices.iter().filter(move |(k, _)| k.starts_with(prefix)).filter_map(move |(k, d)| {
        let mut t = [false; 6];
        t[..n].copy_from_slice(&d.tracks[..n]);
        t.iter().any(|&x| x).then_some((k, t))
    })
}

/// What a track is called: the user's name for it, else after the devices recorded on it.
pub(crate) fn track_name(cfg: &Config, i: usize) -> String {
    match cfg.track_names.get(i).map(|n| n.trim()) {
        Some(n) if !n.is_empty() => n.to_string(),
        _ => device_track_name(cfg, i),
    }
}

/// A track named after the Audio tab's devices on it ("Chat + Game"), "Everything" for a track
/// with every recorded device on it (when there's more than one), or "Track N" if it has none.
pub(crate) fn device_track_name(cfg: &Config, i: usize) -> String {
    let used: Vec<&config::DeviceSel> = cfg.devices.values().filter(|d| d.tracks.iter().take(cfg.track_count as usize).any(|&t| t)).collect();
    let on: Vec<&config::DeviceSel> = used.iter().copied().filter(|d| d.tracks.get(i) == Some(&true)).collect();
    if on.is_empty() {
        return format!("Track {}", i + 1);
    }
    if on.len() > 1 && on.len() == used.len() {
        return "Everything".into();
    }
    // "Chat (TC-Helicon GoXLR Mini)" reads as "Chat".
    let short = |d: &&config::DeviceSel| d.name.split(" (").next().unwrap_or(&d.name).trim().to_string();
    on.iter().map(short).collect::<Vec<_>>().join(" + ")
}

/// The Custom track count's hover text: what track 1 is for, and what each track costs.
const TRACKS_ABOUT: &str = "How many separate sound tracks each clip has. Track 1 is what most players and Discord play, so put everything you want heard on it. If one device already carries another's sound (like a mixer's stream mix), leave the other off that track. Each extra track adds about 7 MB of memory per 5 minutes.";

impl App {
    pub(crate) fn refresh_devices(&mut self) {
        self.open_apps = devices::open_apps();
        match devices::list() {
            Some(now) => self.keep_devices(now),
            None if self.devices.is_empty() => self.devices = devices::default_ones(),
            None => {}
        }
    }

    /// Sound devices came or went, or another is Windows' default (`devices::changed`): their
    /// settings follow, and a popup that had to wait is shown when it's due.
    pub(crate) fn follow_devices(&mut self, ctx: &egui::Context) {
        if let Some((now, default)) = devices::changed() {
            self.keep_devices(now);
            if default {
                self.follow_default();
            }
        }
        let Some(due) = self.replug_due else { return };
        let left = due.saturating_duration_since(std::time::Instant::now());
        if left.is_zero() {
            self.tell_replugged(&[]);
        } else {
            ctx.request_repaint_after(left);
        }
    }

    /// Another device is Windows' default: the recorder looks again at which of its sources would
    /// record the same one twice (`recorder::sound_changes`), without a restart.
    pub(crate) fn follow_default(&mut self) {
        if recorder_settings(&self.saved) == self.applied {
            let _ = self.cmds.send(Cmd::Devices { devices: self.saved.devices.clone(), moves: Vec::new() });
        }
    }

    /// `take_devices`, written to disk if the saved settings followed a device.
    fn keep_devices(&mut self, now: Vec<devices::Device>) {
        let in_step = recorder_settings(&self.saved) == self.applied;
        // Setups from before models were noted: Windows still knows those of devices that are gone.
        let mut noted = false;
        for (key, d) in self.saved.devices.iter_mut().filter(|(_, d)| replug::set_up(d) && d.hw.is_empty()) {
            d.hw = devices::usb_model_of(key);
            noted |= !d.hw.is_empty();
        }
        if in_step {
            self.applied = recorder_settings(&self.saved);
        }
        if (self.take_devices(now) || noted)
            && let Err(e) = self.saved.save()
        {
            self.status = format!("Couldn't save settings: {e}");
        }
    }

    /// Takes `now` as the devices connected. A setup whose device has a new ID moves to it, in the
    /// saved settings and the ones being edited alike, so other edits stay unsaved and Discard
    /// goes back to the moved one. The recorder is told, not restarted. Whether anything in the
    /// saved settings has to be written (it's not done here).
    pub(crate) fn take_devices(&mut self, now: Vec<devices::Device>) -> bool {
        let in_step = recorder_settings(&self.saved) == self.applied;
        let (moves, keep) = self.replug.follow(&mut self.saved, &mut self.cfg, &now, std::time::Instant::now());
        let changed = now != self.devices;
        self.devices = now;
        // Not a change that needs a restart, now or at the next Save.
        if in_step {
            self.applied = recorder_settings(&self.saved);
            if changed || !moves.is_empty() {
                let _ = self.cmds.send(Cmd::Devices { devices: self.saved.devices.clone(), moves: moves.clone() });
                self.replug_waits |= !moves.is_empty();
            }
        }
        if self.wizard.is_none() {
            self.tell_replugged(&moves);
        }
        keep
    }

    /// The recorder follows the devices: what waited for that is told.
    pub(crate) fn devices_followed(&mut self) {
        self.replug_waits = false;
        self.tell_held();
    }

    /// Tells what was held back, of the devices that are still there: one gone again meanwhile isn't
    /// back.
    fn tell_held(&mut self) {
        let here = |news: &replug::News| self.devices.iter().any(|d| news.is_about(&d.name));
        let (tell, held) = std::mem::take(&mut self.replug_held).into_iter().partition(here);
        self.replug_held = held;
        for news in Vec::from_iter::<Vec<_>>(tell) {
            show_news(&news);
        }
    }

    /// The popups about recorded devices that went or came back, `moves` of them to new IDs. That
    /// the channels are set again is only said once the recorder has them.
    fn tell_replugged(&mut self, moves: &[(String, String)]) {
        // With "Only these apps", playback devices aren't recorded.
        let recorded: Vec<(String, config::DeviceSel)> = (if self.saved.only_apps { &["in:"][..] } else { &["out:", "in:"] })
            .iter()
            .flat_map(|p| used_devices(&self.saved, p))
            .map(|(k, _)| (k.clone(), self.saved.devices[k].clone()))
            .collect();
        let at = std::time::Instant::now();
        if let Some(until) = crate::sleep::devices_until(at) {
            self.replug.quiet(until);
        }
        for news in self.replug.news(&recorded, &self.devices, moves, at) {
            self.replug_held.retain(|h| h.hardware() != news.hardware());
            if self.replug_waits && matches!(news, replug::News::Back(_)) {
                self.replug_held.push(news);
            } else {
                show_news(&news);
            }
        }
        if !self.replug_waits {
            self.tell_held();
        }
        self.replug_due = self.replug.next(at).map(|left| at + left);
    }

    /// Devices with a setup that aren't connected: listed all the same, as it's kept for when
    /// they're back. One just taken off every track stays until that's saved.
    pub(crate) fn absent(&self) -> Vec<devices::Device> {
        let kept = |k: &String, d: &config::DeviceSel| replug::set_up(d) || self.saved.devices.get(k).is_some_and(replug::set_up);
        self.cfg
            .devices
            .iter()
            .filter(|(k, d)| !k.ends_with(":default") && kept(k, d) && self.gone(k))
            .map(|(k, d)| devices::Device { key: k.clone(), name: d.name.clone(), ..Default::default() })
            .collect()
    }

    /// The device `key` isn't connected.
    fn gone(&self, key: &str) -> bool {
        !self.devices.iter().any(|d| d.key == key)
    }

    /// Setups from before a device got a new ID, where it has another one now, or none (from, to).
    pub(crate) fn offers(&self) -> Vec<(String, String)> {
        self.replug.offers(&self.saved, &self.cfg, &self.devices)
    }

    /// Puts the devices in `offers` on the tracks they were on before. Takes effect on Save.
    pub(crate) fn use_old_channels(&mut self) {
        self.replug.take_offers(&self.saved, &mut self.cfg, &self.devices);
    }

    /// Offers the channels a device had before Windows took it for a new one.
    fn old_channels(&mut self, ui: &mut egui::Ui) {
        let offers = self.offers();
        let mut names: Vec<&str> = offers.iter().map(|(from, _)| replug::hardware(&self.cfg.devices[from].name)).collect();
        names.sort();
        names.dedup();
        if names.is_empty() {
            return;
        }
        // Turning a mic on is said, not left to be found in the clips.
        let tracks = self.cfg.tracks();
        let on = |key: &str| self.cfg.devices.get(key).is_some_and(|d| d.tracks[..tracks].contains(&true));
        let mut mics: Vec<&str> = offers.iter().filter(|(from, to)| to.starts_with("in:") && on(from) && !on(to)).map(|(from, _)| device_parts(&self.cfg.devices[from].name).0).collect();
        mics.dedup();
        let label = match mics[..] {
            [] => format!("{} was set up differently before", names.join(", ")),
            _ => format!("{} was set up differently before, with {} on", names.join(", "), mics.join(" and ")),
        };
        group(ui, said_above("Channels from before"), |ui| {
            let use_them = |ui: &mut egui::Ui| button(ui, "Use the channels you had before");
            let r = if grouped() {
                row(ui, label, use_them)
            } else {
                // Too long for the names' column there.
                ui.label(label);
                use_them(ui)
            };
            if r.on_hover_text("Windows took it for a new device. This puts its channels back on the tracks they were on. Nothing changes until you Save.").clicked() {
                self.use_old_channels();
            }
        });
    }

    /// Game and mic separate: everything, then game and PC sound, then the mic. Takes effect on Save.
    pub(crate) fn split_tracks(&mut self) {
        self.audio_custom = false;
        set_sound_preset(&mut self.cfg, 1);
    }

    /// The Audio page: how sound is saved (one track, or game, mic and chat apart) and the mic,
    /// then under More options the playback devices, per-app sound and the noise filter.
    pub(crate) fn audio_tab(&mut self, ui: &mut egui::Ui) {
        let was = self.cfg.clone();
        self.old_channels(ui);
        let custom_at = SOUND_PRESETS.len();
        let current = sound_preset(&self.cfg).filter(|_| !self.audio_custom);
        let mut pick = current.unwrap_or(custom_at);
        const QUESTION: &str = "How should sound be saved?";
        const CUSTOM: &str = "Pick 1 to 6 tracks, and what goes on each";
        group(ui, said_above(QUESTION), |ui| {
            if grouped() {
                row(ui, QUESTION, |ui| {
                    let (id, (shown, about)) = (ui.scope_id().with("sound"), SOUND_PRESETS.get(pick).copied().unwrap_or(("Custom", CUSTOM)));
                    let r = dropdown(ui, id, QUESTION, shown, 360.0, |ui| {
                        for (i, (name, hint)) in SOUND_PRESETS.into_iter().chain([("Custom", CUSTOM)]).enumerate() {
                            ui.selectable_value(&mut pick, i, name).on_hover_text(hint);
                        }
                    });
                    r.on_hover_text(about);
                });
            } else {
                egui::Grid::new("sound_presets").num_columns(1).spacing([12.0, 6.0]).show(ui, |ui| {
                    for (i, (name, hint)) in SOUND_PRESETS.into_iter().enumerate() {
                        chip(ui, &mut pick, i, name).on_hover_text(hint);
                        ui.end_row();
                    }
                    chip(ui, &mut pick, custom_at, "Custom").on_hover_text(CUSTOM);
                    ui.end_row();
                });
            }
            if pick != current.unwrap_or(custom_at) {
                self.audio_custom = pick == custom_at;
                if !self.audio_custom {
                    set_sound_preset(&mut self.cfg, pick);
                }
            }
            if pick == custom_at {
                if !grouped() {
                    ui.add_space(6.0);
                }
                self.custom_tracks(ui);
            }
            if !grouped() {
                ui.add_space(8.0);
            }
            let mics: Vec<String> = used_devices(&self.cfg, "in:").map(|(k, _)| k.clone()).collect();
            let absent = self.absent();
            let name_of = |k: &String| match self.devices.iter().find(|d| &d.key == k) {
                Some(d) => d.name.clone(),
                None => format!("{} (not connected)", self.cfg.devices[k].name),
            };
            let text = match mics.len() {
                0 => "No mic".to_string(),
                1 => name_of(&mics[0]),
                n => format!("{n} mics"),
            };
            let mut chosen: Option<Option<String>> = None;
            row(ui, "Microphone", |ui| {
                dropdown(ui, egui::Id::NULL.with("mic"), "Microphone", text, 360.0, |ui| {
                    for d in self.devices.iter().filter(|d| d.key.starts_with("in:")) {
                        if ui.selectable_label(mics.len() == 1 && mics[0] == d.key, &d.name).clicked() {
                            chosen = Some(Some(d.key.clone()));
                        }
                    }
                    for d in absent.iter().filter(|d| d.key.starts_with("in:")) {
                        if ui.selectable_label(mics.len() == 1 && mics[0] == d.key, format!("{} (not connected)", d.name)).clicked() {
                            chosen = Some(Some(d.key.clone()));
                        }
                    }
                    if ui.selectable_label(mics.is_empty(), "No mic").clicked() {
                        chosen = Some(None);
                    }
                })
                .on_hover_text("The mic whose voice goes into clips");
            });
            if let Some(key) = chosen {
                let tracks = current.map_or([true, false, false, false, false, false], |p| preset_layout(p).2);
                set_mic(&mut self.cfg, key.as_deref(), tracks);
                if let Some(key) = &key {
                    self.replug.by_hand(&self.saved, key);
                }
            }
            let mut denoise = self.cfg.noise != "off";
            if setting_enabled(ui, !mics.is_empty(), &mut denoise, "Reduce background noise on my mic").on_hover_text("Filters out fans, keyboards and hum from your mic").changed() {
                self.cfg.noise = if denoise { "rnnoise" } else { "off" }.into();
            }
            setting(ui, &mut self.cfg.center_sound, "Even out sound that's louder on one side (experimental)")
                .on_hover_text("After a clip is saved, a track that's louder on one side all the way through is raised on the quiet side, so it plays centered for whoever you share it with. Your mic stays in the middle. Off: clips are kept exactly as recorded.");
            let n = self.cfg.tracks();
            if self.cfg.chat_tracks[..n].iter().any(|&t| t) && !self.open_apps.iter().any(|a| a.exe.eq_ignore_ascii_case(&devices::chat_app().exe)) {
                note(ui, RichText::new("Discord isn't open right now. Its voice chat is saved whenever it is.").small().color(pal().amber));
            }
            if self.cfg.only_apps {
                note(ui, RichText::new("Only the apps picked under More options are recorded.").small().color(pal().amber));
            }
        });
        self.more_options(ui, Tab::Audio, Self::audio_more);
        self.replug.edited(&self.saved, &was, &self.cfg);
    }

    /// Custom sound: how many tracks, a name for each, and what goes on it, track 1 included, so
    /// a device whose sound is already in another (like a mixer's stream mix) can stay off it.
    pub(crate) fn custom_tracks(&mut self, ui: &mut egui::Ui) {
        row(ui, "Tracks", |ui| {
            choices(ui, |ui| {
                for n in 1..=6u8 {
                    chip(ui, &mut self.cfg.track_count, n, n.to_string()).on_hover_text(TRACKS_ABOUT);
                }
            });
        });
        let n = self.cfg.tracks();
        // Every device recorded on any track; one taken off all of them is turned on again
        // under More options.
        let recorded: Vec<(String, String)> = ["out:", "in:"]
            .into_iter()
            .flat_map(|p| used_devices(&self.cfg, p).map(|(k, _)| k.clone()).collect::<Vec<_>>())
            .map(|k| {
                let name = &self.cfg.devices[&k].name;
                let short = name.split(" (").next().unwrap_or(name).trim();
                let short = if self.gone(&k) { format!("{short} (not connected)") } else { short.to_string() };
                (k, short)
            })
            .collect();
        // Like OBS's Advanced Audio Properties: a row per sound, a column per track.
        block(ui, |ui| egui::Grid::new("custom_tracks").num_columns(n + 1).spacing([10.0, 6.0]).min_col_width(28.0).show(ui, |ui| {
            ui.label(RichText::new("Sound").strong());
            for i in 0..n {
                ui.label(RichText::new((i + 1).to_string()).strong());
            }
            ui.end_row();

            for (k, name) in &recorded {
                let glyph = if k.starts_with("in:") { icon::MIC } else { icon::AUDIO };
                ui.horizontal(|ui| {
                    ui.label(icon(glyph, 14.0).color(pal().muted));
                    ui.label(name.as_str());
                });
                for i in 0..n {
                    if let Some(d) = self.cfg.devices.get_mut(k) {
                        let about = format!("Put {name} on track {}", i + 1);
                        let r = tick(ui, &mut d.tracks[i], "");
                        r.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, d.tracks[i], &about));
                        r.on_hover_text(about);
                    }
                }
                ui.end_row();
            }
        }));
        // Discord's own capture is only for "Game, mic and chat separate". Custom has no row for
        // it, and Discord is already in the playback sound, so it's never recorded here.
        self.cfg.chat_tracks = [false; 6];
        if n > 1 {
            if !grouped() {
                ui.add_space(4.0);
            }
            row(ui, "Track names", |ui| {
                ui.horizontal_wrapped(|ui| {
                    for i in 0..n {
                        let auto = device_track_name(&self.cfg, i);
                        let name = |ui: &mut egui::Ui| {
                            ui.label((i + 1).to_string());
                            said(ui.add(egui::TextEdit::singleline(&mut self.cfg.track_names[i]).desired_width(100.0).char_limit(24).hint_text(auto)), &format!("Name of track {}", i + 1)).on_hover_text("A name for this track, shown when trimming");
                        };
                        if grouped() {
                            // The number stays with its box when they wrap.
                            ui.allocate_ui_with_layout(egui::vec2(118.0, H), egui::Layout::left_to_right(egui::Align::Center), name);
                        } else {
                            name(ui);
                        }
                    }
                });
            });
        }
    }

    /// The devices whose keys start with `prefix`, to pick any of: rows in the group they're in, or
    /// a card of chips. Turning one on puts it on `on_tracks`; off takes it off every track.
    fn device_part(&mut self, ui: &mut egui::Ui, title: &str, prefix: &str, hover: &str, on_tracks: [bool; 6]) {
        if grouped() {
            return self.device_rows(ui, title, prefix, hover, on_tracks);
        }
        card(ui, title, |ui| {
            self.device_chips(ui, prefix, hover, on_tracks);
            if prefix == "in:" {
                ui.add_space(4.0);
                self.refresh_devices_button(ui);
            }
        });
    }

    /// A row of boxes for each piece of hardware, Windows' own (the default device) first, beside
    /// `title`.
    fn device_rows(&mut self, ui: &mut egui::Ui, title: &str, prefix: &str, hover: &str, on_tracks: [bool; 6]) {
        let mut groups = by_hardware(&self.devices, prefix);
        groups.sort_by_key(|(hw, _)| !hw.is_empty());
        if groups.first().is_none_or(|(hw, _)| !hw.is_empty()) {
            groups.insert(0, ("", Vec::new()));
        }
        let absent = self.absent();
        let here = groups.len();
        groups.extend(by_hardware(&absent, prefix));
        let tracks = self.cfg.tracks();
        for (i, (hw, list)) in groups.into_iter().enumerate() {
            let gone = i >= here;
            let label = if gone { RichText::new(not_connected(hw)).color(pal().muted) } else if hw.is_empty() { RichText::new(title) } else { RichText::new(hw).color(pal().muted) };
            row(ui, label, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 14.0;
                    // A box that doesn't fit goes to the next line whole.
                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                    for d in list {
                        let hover = if gone { KEPT } else { hover };
                        let sel = selection(&mut self.cfg, d);
                        let mut on = sel.tracks.iter().take(tracks).any(|&t| t);
                        if tick(ui, &mut on, device_parts(&d.name).0).on_hover_text(format!("{}: {hover}", d.name)).clicked() {
                            sel.tracks = if on { on_tracks } else { [false; 6] };
                        }
                    }
                });
            });
        }
    }

    /// A chip for each device, in a row per piece of hardware ("Chat (TC-Helicon GoXLR Mini)" is
    /// Chat on the GoXLR Mini).
    fn device_chips(&mut self, ui: &mut egui::Ui, prefix: &str, hover: &str, on_tracks: [bool; 6]) {
        let mut groups = by_hardware(&self.devices, prefix);
        let absent = self.absent();
        let here = groups.len();
        groups.extend(by_hardware(&absent, prefix));
        let tracks = self.cfg.tracks();
        egui::Grid::new(("device_chips", prefix)).num_columns(2).spacing([14.0, 10.0]).min_col_width(210.0).show(ui, |ui| {
            for (i, (hw, list)) in groups.iter().enumerate() {
                let gone = i >= here;
                let name = |ui: &mut egui::Ui| ui.add(egui::Label::new(RichText::new(if hw.is_empty() { "Windows" } else { hw }).color(pal().muted)).truncate()).on_hover_text(*hw);
                if gone {
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        if !hw.is_empty() {
                            name(ui);
                        }
                        ui.label(RichText::new("Not connected").small().color(pal().muted));
                    });
                } else {
                    name(ui);
                }
                ui.horizontal_wrapped(|ui| {
                    for d in list {
                        let hover = if gone { KEPT } else { hover };
                        let sel = selection(&mut self.cfg, d);
                        let mut on = sel.tracks.iter().take(tracks).any(|&t| t);
                        if toggle_chip(ui, &mut on, device_parts(&d.name).0).on_hover_text(format!("{}: {hover}", d.name)).clicked() {
                            sel.tracks = if on { on_tracks } else { [false; 6] };
                        }
                    }
                });
                ui.end_row();
            }
        });
    }

    /// Looks for sound devices again: under the mics, or at the bottom of the page.
    pub(crate) fn refresh_devices_button(&mut self, ui: &mut egui::Ui) {
        let r = if grouped() { ui.add(line_button(Some(strokes::REFRESH), "Refresh devices")) } else { button(ui, "Refresh devices") };
        if r.on_hover_text("Plugged in a headset or mic? Look for it again.").clicked() {
            self.refresh_devices();
        }
    }

    /// The Audio page's More options: playback devices, mics, per-app sound, and the noise filter.
    pub(crate) fn audio_more(&mut self, ui: &mut egui::Ui) {
        let current = sound_preset(&self.cfg).filter(|_| !self.audio_custom);
        const TRACK_1: [bool; 6] = [true, false, false, false, false, false];
        parts(ui, |ui| {
            self.device_part(ui, "Game and PC sound", "out:", "record what this device plays", current.map_or(TRACK_1, |p| preset_layout(p).1));
            self.device_part(ui, "Microphones", "in:", "record this mic. With Custom sound, give each mic its own track.", current.map_or(TRACK_1, |p| preset_layout(p).2));
            const APPS: &str = "App sound";
            if grouped() {
                row(ui, APPS, |ui| self.app_choice(ui));
                self.picked_apps(ui);
            } else {
                card(ui, APPS, |ui| {
                    self.app_choice(ui);
                    self.picked_apps(ui);
                });
            }
            if self.cfg.noise != "off" {
                part(ui, "Mic noise filter", |ui| {
                    choices(ui, |ui| {
                        for (v, name, about) in [("rnnoise", "RNNoise", "Cleans up your mic's background noise better, but uses more CPU"), ("speex", "Speex", "Cleans up your mic's background noise with less CPU than RNNoise")] {
                            chip(ui, &mut self.cfg.noise, v.to_string(), name).on_hover_text(about);
                        }
                    });
                });
            }
        });
    }

    fn app_choice(&mut self, ui: &mut egui::Ui) {
        choices(ui, |ui| {
            chip(ui, &mut self.cfg.only_apps, false, "Everything (desktop audio)").on_hover_text("Records all the sound your PC plays");
            chip(ui, &mut self.cfg.only_apps, true, "Only these apps")
                .on_hover_text("Records only the apps you pick, so music or calls stay out. Their sound goes on the same tracks as game and PC sound. Apps are matched by program, so a changing window title is fine. Your mic is set above.");
        });
    }

    /// With "Only these apps": the ones picked, and a list of open ones to add.
    fn picked_apps(&mut self, ui: &mut egui::Ui) {
        if !self.cfg.only_apps {
            return;
        }
        let mut remove = None;
        for (i, a) in self.cfg.apps.iter().enumerate() {
            block(ui, |ui| ui.horizontal(|ui| {
                if bare_icon(ui, true, icon::CANCEL, "Stop recording this app's sound") {
                    remove = Some(i);
                }
                ui.add(egui::Label::new(app_label(a)).truncate()).on_hover_text(app_detail(a));
            }));
        }
        if let Some(i) = remove {
            self.cfg.apps.remove(i);
        }
        block(ui, |ui| ui.horizontal(|ui| {
            let mut add = None;
            dropdown(ui, egui::Id::NULL.with("add_app"), "Add an open app", "Add an open app", 260.0, |ui| {
                for a in self.open_apps.iter().filter(|a| !self.cfg.apps.iter().any(|p| p.exe.eq_ignore_ascii_case(&a.exe))) {
                    if ui.add(egui::Button::selectable(false, app_label(a)).truncate()).on_hover_text(app_detail(a)).clicked() {
                        add = Some(a.clone());
                    }
                }
            })
            .on_hover_text("Pick an open game or app to record its sound");
            self.cfg.apps.extend(add);
            if button(ui, "Refresh").on_hover_text("Just opened a game or app? Look for it again.").clicked() {
                self.open_apps = devices::open_apps();
            }
        }));
        if self.cfg.apps.is_empty() {
            note(ui, RichText::new("Pick at least one app, or clips have no game or PC sound.").small().color(pal().amber));
        }
    }
}

/// The popup about a device that went or came back, in the log too.
fn show_news(news: &replug::News) {
    let (kind, title, detail) = news.popup();
    log::write(&format!("{title}: {detail}."));
    toast::show(kind, &title, detail.into());
}

/// Beside the channels of hardware that isn't connected.
fn not_connected(hw: &str) -> String {
    if hw.is_empty() { "Not connected".into() } else { format!("Not connected: {hw}") }
}

/// What a device that isn't connected says on hover.
const KEPT: &str = "not connected. Its setup is kept for when it's back.";

/// `d`'s settings, with its name on new ones: it's told apart by that when its ID changes.
fn selection<'a>(cfg: &'a mut Config, d: &devices::Device) -> &'a mut config::DeviceSel {
    cfg.devices.entry(d.key.clone()).or_insert_with(|| config::DeviceSel { name: d.name.clone(), ..Default::default() })
}

/// The devices whose keys start with `prefix`, by the hardware they're on.
fn by_hardware<'a>(devices: &'a [devices::Device], prefix: &str) -> Vec<(&'a str, Vec<&'a devices::Device>)> {
    let mut groups: Vec<(&str, Vec<&devices::Device>)> = Vec::new();
    for d in devices.iter().filter(|d| d.key.starts_with(prefix)) {
        let hw = device_parts(&d.name).1;
        match groups.iter_mut().find(|(h, _)| *h == hw) {
            Some((_, list)) => list.push(d),
            None => groups.push((hw, vec![d])),
        }
    }
    groups
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A second mic turned on the way the Microphones card does it keeps the sound choice.
    #[test]
    fn two_mics_keep_the_sound_choice() {
        let mut cfg = Config::default();
        set_sound_preset(&mut cfg, 1);
        for key in ["in:headset", "in:desk"] {
            cfg.devices.insert(key.into(), config::DeviceSel { name: key.into(), tracks: preset_layout(1).2, ..Default::default() });
        }
        assert_eq!(sound_preset(&cfg), Some(1));
        // The choice already turned on the default mic; both new ones are recorded with it.
        let mics: Vec<&str> = used_devices(&cfg, "in:").map(|(k, _)| k.as_str()).collect();
        assert!(mics.contains(&"in:headset") && mics.contains(&"in:desk"), "{mics:?}");
    }

    /// Both setups of a mic are on ("2 mics") and the one that isn't connected is picked on the page:
    /// that one is on once saved, and the other off. Ticked and unticked there, a mic is off under
    /// both IDs.
    #[test]
    fn what_the_page_shows_is_saved() {
        use egui_kittest::kittest::Queryable;
        let mic = |port: &str| devices::Device { key: format!("in:{port}"), name: "Chat Mic (Mixer)".into(), hw: "VID_1220&PID_8FE4".into() };
        let on = |c: &Config| used_devices(c, "in:").map(|(k, _)| k.clone()).collect::<Vec<_>>();
        for pick in [true, false] {
            let mut h = crate::testing::page(|app| {
                set_sound_preset(&mut app.cfg, 1);
                app.cfg.devices.retain(|k, _| !k.starts_with("in:"));
                for (port, on) in [("A", true), ("B", pick)] {
                    let d = mic(port);
                    app.cfg.devices.insert(d.key, config::DeviceSel { name: d.name, hw: d.hw, tracks: if on { preset_layout(1).2 } else { [false; 6] }, ..Default::default() });
                }
                app.cfg.more_open = vec![Tab::Audio.name().into()];
                app.saved = app.cfg.clone();
                app.devices = vec![mic("B")];
            }, |ui, app| app.audio_tab(ui));
            h.run_steps(3);
            if pick {
                h.get_by_role_and_label(egui::Role::ComboBox, "Microphone").click();
                h.run_steps(3);
                h.get_by_label("Chat Mic (Mixer) (not connected)").click();
                h.run_steps(3);
            } else {
                for _ in 0..2 {
                    h.get_all_by_label("Chat Mic").next().unwrap().click();
                    h.run_steps(3);
                }
            }
            let app = h.state_mut();
            assert_eq!(on(&app.cfg), ["in:A"], "on the page, pick: {pick}");
            app.replug.decide(&app.saved, &mut app.cfg, &app.devices);
            assert_eq!(on(&app.cfg), if pick { vec!["in:A"] } else { vec![] }, "saved, pick: {pick}");
        }
    }

    #[test]
    fn device_names_split_into_name_and_hardware() {
        assert_eq!(device_parts("Chat (TC-Helicon GoXLR Mini)"), ("Chat", "TC-Helicon GoXLR Mini"));
        assert_eq!(device_parts("Speakers (Steam Streaming Speakers)"), ("Speakers", "Steam Streaming Speakers"));
        assert_eq!(device_parts("Default playback device"), ("Default playback device", ""));
    }
}
