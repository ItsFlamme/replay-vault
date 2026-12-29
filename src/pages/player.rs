//! An open clip: the player, trimming, GIFs and the parts of a clip.

use crate::*;

/// A clip being trimmed: the range picked, and the running cut once started.
pub(crate) struct TrimEdit {
    pub(crate) path: std::path::PathBuf,
    pub(crate) len: f64,
    pub(crate) start: f64,
    pub(crate) end: f64,
    /// The part of the clip the timeline shows: (from, length) in seconds. Ctrl+scroll zooms.
    pub(crate) view: (f64, f64),
    /// Volume per audio track (0 to 2). Starts as track 1 only, which is what the clip plays as.
    pub(crate) gains: Vec<f32>,
    /// "Record game and mic apart" was pressed.
    pub(crate) want_split: bool,
    /// The clip's loudness for the waveform (media::peaks), once worked out in the background.
    pub(crate) wave: Arc<std::sync::Mutex<Option<Vec<f32>>>>,
    pub(crate) job: Option<Arc<ExportJob>>,
    /// Parts kept with Add part (start, end), in time order, shaded on the timeline. With any,
    /// Save joins them into one clip.
    pub(crate) parts: Vec<(f64, f64)>,
    /// A GIF of the selection being made, then how that went (or that the cut was cancelled).
    pub(crate) gif: Option<Arc<ExportJob>>,
    pub(crate) gif_msg: Option<String>,
    /// When a cancelled cut or GIF was last picked up (see `cancel_button`).
    pub(crate) stopped: Option<std::time::Instant>,
    /// Loud moments in the wave (media::loud_moments), worked out once it's there.
    pub(crate) loud: Option<Vec<f64>>,
}

/// A clip being opened. Its file is read a little on another thread first (`player::wake`), so a
/// disk that spun down or a NAS that's slow to answer doesn't hold up the window; then the player
/// opens it (`App::finish_opening`).
pub(crate) struct Opening {
    path: std::path::PathBuf,
    /// Trim it once it's open.
    trim: bool,
    woke: std::sync::mpsc::Receiver<std::io::Result<()>>,
}

/// What the Clips page says while `path` opens.
fn opening_note(path: &std::path::Path) -> String {
    format!("Opening {}...", path.file_name().unwrap_or_default().to_string_lossy())
}

/// Cuts and GIFs still being made when their trim closed (Back, Cancel, the clip moved), and
/// whether each is a GIF, so finish_trim still says how they went and lists the new file.
static LEFT: std::sync::Mutex<Vec<(Arc<ExportJob>, bool)>> = std::sync::Mutex::new(Vec::new());

impl Drop for TrimEdit {
    fn drop(&mut self) {
        // One finished and picked up is let go; the job's thread holds the other link while it runs.
        let unfinished = |j: &Arc<ExportJob>| Arc::strong_count(j) > 1 || j.done.lock().unwrap().is_some();
        let jobs = [(self.job.take(), false), (self.gif.take(), true)];
        let left = jobs.into_iter().filter_map(|(j, gif)| j.filter(unfinished).map(|j| (j, gif)));
        LEFT.lock().unwrap().extend(left);
    }
}

/// Keeps playback inside the selection: it stops on the end edge (start_playing begins it on the
/// start edge). Checked every frame while playing, so it overshoots by a frame at most.
pub(crate) fn hold_end(ctx: &egui::Context, p: &mut player::Player, t: &TrimEdit) {
    if p.is_playing() {
        if p.position() >= t.end {
            p.pause();
            p.seek(t.end);
        } else {
            ctx.request_repaint();
        }
    }
}

/// The trim's timeline at `at` seconds, and M, which jumps to the next loud moment. Returns the
/// time to show, if it was moved along or an edge was.
pub(crate) fn timeline(ui: &mut egui::Ui, t: &mut TrimEdit, at: f64, playing: bool) -> Option<f64> {
    let len = t.len.max(0.1);
    // Borrowed, not copied: the worker writes it once and is done.
    let wave = t.wave.lock().unwrap();
    if wave.is_none() {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
    }
    if let (None, Some(w)) = (&t.loud, wave.as_deref()) {
        t.loud = Some(media::loud_moments(w));
    }
    let loud = t.loud.as_deref().unwrap_or(&[]);
    let mut scrub = range_bar(ui, len, &mut t.view, &mut t.start, &mut t.end, at, playing, wave.as_deref().unwrap_or(&[]), loud, &t.parts);
    drop(wave);
    // M jumps to the next loud moment, around to the first after the last.
    if !ui.ctx().egui_wants_keyboard_input() && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::M)) {
        let from = at + 0.1;
        let later = loud.iter().copied().filter(|&m| m > from).min_by(f64::total_cmp);
        let jump = later.or_else(|| loud.iter().copied().min_by(f64::total_cmp));
        if let Some(m) = jump.filter(|m| !(t.view.0..t.view.0 + t.view.1).contains(m)) {
            t.view.0 = (m - t.view.1 / 2.0).clamp(0.0, len - t.view.1);
        }
        scrub = jump.or(scrub);
    }
    scrub
}

/// What a trim's track sliders say on hover: `i` is the track's place, `name` its name.
pub(crate) fn track_hint(t: &TrimEdit, i: usize, name: &str) -> String {
    // Track 1 is the full mix: how to change one sound goes with its slider.
    if t.gains.len() == 1 || i > 0 {
        "How loud this sound is in the trimmed copy".to_string()
    } else {
        format!("How loud this sound is in the trimmed copy. {name} (track 1) is the full mix, so to change one sound, turn {name} down and use the others. Rename tracks on the Audio page.")
    }
}

/// Why a clip with one track has one slider: new ones are already recorded with more, or can be.
pub(crate) const ONE_TRACK_SPLIT: &str = "This clip was recorded with the game and your mic on one track, so they go up and down together. Clips saved from now on have them apart, with a slider each.";
pub(crate) const ONE_TRACK: &str = "This clip has the game and your mic on one track, so they go up and down together. A clip can't be split afterwards, but new ones can be recorded with them apart.";

/// How the trimmed copy is made: re-encoded or not, and where it may start.
pub(crate) fn how_saved(t: &TrimEdit) -> &'static str {
    if !t.parts.is_empty() {
        "Save joins the parts in order into one clip, each starting right where you set it (it's re-encoded)."
    } else if t.gains == media::track1(t.gains.len()) {
        "Copied without re-encoding, so it may start up to 2 s early (at a keyframe)."
    } else {
        "The video is copied as is and may start up to 2 s early (at a keyframe); the sound is remixed at these levels into one track."
    }
}

/// What the trim's save button says.
pub(crate) fn save_text(t: &TrimEdit) -> String {
    match &t.job {
        Some(j) if !t.parts.is_empty() => format!("Saving {}%", j.pct.load(std::sync::atomic::Ordering::Relaxed)),
        Some(_) => "Saving...".into(),
        None if t.parts.is_empty() => "Save trimmed copy".into(),
        None => format!("Save {} parts as one clip", t.parts.len()),
    }
}

/// Starts saving the selection, or the parts joined, as a new clip in the background into t.job.
pub(crate) fn start_save(t: &mut TrimEdit, ctx: &egui::Context) {
    t.gif_msg = None;
    let (src, start, end) = (t.path.clone(), t.start, t.end);
    let gains = (t.gains != media::track1(t.gains.len())).then(|| t.gains.clone());
    let parts: Vec<media::Part> = t.parts.iter().map(|&(start, end)| media::Part { path: t.path.clone(), start, end, gains: t.gains.clone() }).collect();
    let what = format!("Trimmed {} to", src.display());
    let named = src.clone();
    t.job = Some(ExportJob::spawn(move || clips::copy_name(&named, "trim"), what, ctx, move |job, out| match &gains {
        _ if !parts.is_empty() => media::join(&parts, out, false, None, &|f| job.progress(f), &|| job.cancelled()),
        Some(g) => media::trim_mixed(&src, out, start, end, g, &|| job.cancelled()),
        None => media::trim(&src, out, start, end, &|| job.cancelled()),
    }));
}

/// The trim's Cancel button: its text, its hover text and whether it can be clicked. While a cut or a
/// GIF is being made it stops that, and the trim stays open; otherwise it closes the trim, but not
/// right after a job was cancelled, so a double click doesn't lose the trim and its parts.
pub(crate) fn cancel_button(ctx: &egui::Context, t: &TrimEdit) -> (&'static str, &'static str, bool) {
    let wait = t.stopped.map_or(std::time::Duration::ZERO, |at| std::time::Duration::from_millis(500).saturating_sub(at.elapsed()));
    if !wait.is_zero() {
        ctx.request_repaint_after(wait);
    }
    match (&t.job, &t.gif) {
        (Some(j), _) | (None, Some(j)) if j.cancelled() => ("Cancelling...", "It stops in a moment", false),
        (Some(_), _) => ("Cancel saving", "Stops saving. Nothing is kept of the new clip, and the original stays.", true),
        (None, Some(_)) => ("Cancel GIF", "Stops making the GIF", true),
        (None, None) => ("Cancel trim", CANCEL_HINT, wait.is_zero()),
    }
}

/// The Cancel button was clicked. True when it closes the trim.
pub(crate) fn cancel_clicked(t: &TrimEdit) -> bool {
    let job = t.job.as_ref().or(t.gif.as_ref());
    if let Some(j) = job {
        j.cancel();
    }
    job.is_none()
}

/// Trim controls under the video: the timeline (drag the start or end edge you're over, or drag
/// anywhere else to scrub), a preview of just the selection, and the cut. Returns false when cancelled.
/// `failed` is why the last try didn't work.
pub(crate) fn trim_controls(ui: &mut egui::Ui, p: &mut player::Player, t: &mut TrimEdit, split_on: bool, cfg: &Config, failed: Option<&str>) -> bool {
    hold_end(ui.ctx(), p, t);
    let (at, playing) = (p.position(), p.is_playing());
    let scrub = timeline(ui, t, at, playing);
    if let Some(at) = scrub {
        p.pause();
        p.seek(at);
    }
    let busy = t.job.is_some() || t.gif.is_some();
    ui.horizontal_wrapped(|ui| {
        if button(ui, "Play selection").on_hover_text(SELECTION_HINT).clicked() {
            p.seek(t.start);
            p.play();
        }
    });
    parts_row(ui, t, busy);
    // A volume per audio track, heard live. Only clips recorded with separate tracks have more than one.
    if !t.gains.is_empty() {
        let one = t.gains.len() == 1;
        let mut changed = false;
        for i in 0..t.gains.len() {
            ui.horizontal(|ui| {
                let name = if one {
                    "Volume".to_string()
                } else {
                    track_name(cfg, i)
                };
                ui.add_sized([130.0, 18.0], egui::Label::new(&name));
                let mut pct = t.gains[i] * 100.0;
                let about = track_hint(t, i, &name);
                if ui.add(egui::Slider::new(&mut pct, 0.0..=200.0).suffix("%").integer()).on_hover_text(about).changed() {
                    t.gains[i] = pct / 100.0;
                    changed = true;
                }
            });
        }
        if changed {
            p.set_track_gains(&t.gains);
        }
        // A clip with one track: why there's one slider, kept on screen.
        let muted = |text| RichText::new(text).small().color(pal().muted);
        if one && split_on {
            ui.label(muted(ONE_TRACK_SPLIT));
        } else if one {
            ui.label(muted(ONE_TRACK));
            if button(ui, "Record game and mic apart").on_hover_text(SPLIT_HINT).clicked() {
                t.want_split = true;
            }
        }
    }
    let how = how_saved(t);
    ui.label(
        RichText::new(format!(
            "{} to {}  ·  {} long. {how} The original is kept.",
            secs_text(t.start),
            secs_text(t.end),
            secs_text(t.end - t.start)
        ))
        .small()
        .color(pal().muted),
    );
    let keep = save_row(ui, t, busy);
    for msg in t.gif_msg.as_deref().into_iter().chain(failed) {
        ui.label(RichText::new(msg).color(accent_light()));
    }
    if busy {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
    }
    keep
}

/// Save, Save as GIF and Cancel. Returns false when the trim is to be closed.
pub(crate) fn save_row(ui: &mut egui::Ui, t: &mut TrimEdit, busy: bool) -> bool {
    let mut keep = true;
    ui.horizontal(|ui| {
        if primary(ui, !busy, RichText::new(save_text(t)).strong(), egui::Vec2::ZERO).on_hover_text(SAVE_HINT).clicked() {
            start_save(t, ui.ctx());
        }
        gif_button(ui, t, busy);
        let (text, hint, on) = cancel_button(ui.ctx(), t);
        if cap(ui, on, egui::Button::new(text)).on_hover_text(hint).clicked() {
            keep = !cancel_clicked(t);
        }
    });
    keep
}

/// Hover texts for the trim's buttons.
pub(crate) const SELECTION_HINT: &str = "Plays just the part you'll keep";
pub(crate) const SAVE_HINT: &str = "Saves the kept part as a new clip. The original stays.";
pub(crate) const CANCEL_HINT: &str = "Stops trimming without saving anything";
pub(crate) const GIF_HINT: &str = "A looping GIF of the selection, 480 px wide, no sound";
pub(crate) const PART_HINT: &str = "Keep the selection as a part, then pick another. The parts are saved in order as one clip.";
pub(crate) const SPLIT_HINT: &str = "New clips get your mic on its own track. Takes effect after Save.";

/// "Save as GIF" for the selection, only when it's short (media::GIF_MAX_SECS); made in the
/// background into t.gif.
pub(crate) fn gif_button(ui: &mut egui::Ui, t: &mut TrimEdit, busy: bool) {
    let short = t.end - t.start <= media::GIF_MAX_SECS;
    let gif_text = match &t.gif {
        Some(g) => format!("Making GIF {}%", g.pct.load(std::sync::atomic::Ordering::Relaxed)),
        None => "Save as GIF".into(),
    };
    let gif = cap(ui, !busy && short, egui::Button::new(gif_text))
        .on_hover_text(GIF_HINT)
        .on_disabled_hover_text(gif_off(short));
    if !short {
        ui.label(RichText::new("GIF: 15 s max").small().color(pal().muted));
    }
    if gif.clicked() {
        start_gif(t, ui.ctx());
    }
}

/// Why Save as GIF can't be clicked: the selection is too long, or (`short`) something is being saved.
pub(crate) fn gif_off(short: bool) -> &'static str {
    if short { "Wait for the save to finish." } else { "GIFs are up to 15 s. Make the selection shorter." }
}

pub(crate) fn start_gif(t: &mut TrimEdit, ctx: &egui::Context) {
    let (src, start, end) = (t.path.clone(), t.start, t.end);
    let what = format!("Made a GIF of {} at", src.display());
    let named = t.path.with_extension("gif");
    t.gif = Some(ExportJob::spawn(move || clips::copy_name(&named, "GIF"), what, ctx, move |job, out| media::save_gif(&src, out, start, end, &|f| job.progress(f), &|| job.cancelled())));
    t.gif_msg = None;
}

/// Said once a GIF or a cut was cancelled.
fn cancelled_note(gif: bool) -> &'static str {
    if gif { "GIF cancelled." } else { "Saving cancelled. The original is as it was." }
}

/// Keeps the selection as a part, in time order.
pub(crate) fn add_part(t: &mut TrimEdit) {
    if !t.parts.contains(&(t.start, t.end)) {
        t.parts.push((t.start, t.end));
        t.parts.sort_by(|a, b| a.0.total_cmp(&b.0));
    }
}

/// Parts shaded on the timeline (range_bar).
pub(crate) const PART_FILL: Color32 = Color32::from_rgba_premultiplied(40, 80, 72, 110);

pub(crate) const PART_EDGE: Color32 = Color32::from_rgb(110, 200, 178);

/// "Add part" keeps the selection as a part, to save several bits of the clip as one; then a
/// chip per part with its times and a button to take it off.
pub(crate) fn parts_row(ui: &mut egui::Ui, t: &mut TrimEdit, busy: bool) {
    ui.horizontal_wrapped(|ui| {
        let add = cap(ui, !busy, icon_button(icon::ADD, "Add part")).on_hover_text(PART_HINT);
        if add.clicked() {
            add_part(t);
        }
        let mut remove = None;
        // With tape labels, each part is a little tape label striped in the parts' green.
        let tape = look().labels == Labels::Tape;
        let (fill, radius, left) = if tape { (PAPER, 3, 14) } else { (pal().raised, R_SMALL, 8) };
        for (i, &(s, e)) in t.parts.iter().enumerate() {
            let frame = egui::Frame::new().fill(fill).corner_radius(radius).inner_margin(egui::Margin { left, right: 8, top: 2, bottom: 2 }).show(ui, |ui| {
                ui.horizontal(|ui| {
                    let text = format!("Part {}: {} to {}", i + 1, secs_text(s), secs_text(e));
                    let (text, x) = if tape { (RichText::new(text).family(Face::Marker.family()).size(14.0).color(INK), INK) } else { (RichText::new(text).small().color(PART_EDGE), pal().muted) };
                    ui.label(text);
                    if ui.add_enabled(!busy, egui::Button::new(icon(icon::CANCEL, 10.0).color(x)).frame(false)).on_hover_text("Take this part off").clicked() {
                        remove = Some(i);
                    }
                });
            });
            if tape {
                let r = frame.response.rect;
                ui.painter().rect_filled(r.with_max_x(r.left() + 6.0), egui::CornerRadius { nw: radius, sw: radius, ne: 0, se: 0 }, PART_EDGE);
            }
        }
        if let Some(i) = remove {
            t.parts.remove(i);
        }
    });
}

/// The timeline's hover text: how to trim and move along, and the loud marks when it has them.
const TRIM_HOW: &str = "Drag the purple edges to set the start and end. Ctrl+scroll zooms; then scroll, or drag the strip under it, to move along.";
const TRIM_HOW_LOUD: &str = "Drag the purple edges to set the start and end. Ctrl+scroll zooms; then scroll, or drag the strip under it, to move along. Yellow marks are loud moments: click one, or press M for the next.";

/// The same in few words, to fit between the timeline and the video over it.
const TRIM_HOW_SHORT: &str = "Drag an edge to trim, or anywhere else to look through. Ctrl+scroll zooms, then scroll moves along. M: next loud moment.";

/// A timeline with the kept part shaded between two edges, plus the playhead. Point at the start
/// or end edge and drag to move it (it lights up while you're on it); drag anywhere else to scrub.
/// Returns the time to show: the edge being moved, or where you're scrubbing.
///
/// `view` is the part of the clip shown, (from, length) in seconds: Ctrl+scroll over the bar zooms
/// in and out around the pointer; zoomed in, scrolling (or Shift+scroll) or dragging the in-view
/// strip along the bottom moves along, and dragging past either end of the bar moves the view
/// with you. With `follow` (playing), the view keeps the playhead in sight.
/// `wave` (media::peaks, may be empty) is drawn as the clip's sound along the bar, and `loud`
/// (seconds) as yellow marks along the top; scrubbing onto one lands exactly on it. `parts`
/// (start, end) are shaded green.
#[allow(clippy::too_many_arguments)]
pub(crate) fn range_bar(ui: &mut egui::Ui, len: f64, view: &mut (f64, f64), start: &mut f64, end: &mut f64, playhead: f64, follow: bool, wave: &[f32], loud: &[f64], parts: &[(f64, f64)]) -> Option<f64> {
    #[derive(Clone, Copy, PartialEq)]
    enum Grab {
        Scrub,
        Start,
        End,
        View,
    }
    const REACH: f32 = 10.0; // how close to an edge counts as on it
    const STRIP: f32 = 10.0; // the bottom of the bar that grabs the in-view strip
    // In the gallery the bar is its own panel, as tall before the sound is there: the video above
    // takes what it leaves. Its edges are solid handles.
    let gallery = look().pages == Pages::Gallery;
    let height = if wave.is_empty() && !gallery { 36.0 } else { 64.0 };
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), height), egui::Sense::click_and_drag());
    let resp = if gallery { resp } else { resp.on_hover_text(if loud.is_empty() { TRIM_HOW } else { TRIM_HOW_LOUD }) };
    // Zoomed in down to one second across the bar.
    let fit = |v: &mut (f64, f64)| {
        v.1 = v.1.clamp(len.min(1.0), len);
        v.0 = v.0.clamp(0.0, len - v.1);
    };
    if let Some(hover) = resp.hover_pos() {
        // Zoomed in, the plain wheel moves along too, and the trim page doesn't scroll with it.
        let wheel = if view.1 < len { ui.input_mut(|i| std::mem::take(&mut i.smooth_scroll_delta.y)) } else { 0.0 };
        let (zoom, pan) = ui.input(|i| (i.zoom_delta() as f64, (i.smooth_scroll_delta.x + wheel) as f64));
        if zoom != 1.0 {
            // Keep the moment under the pointer where it is.
            let at = view.0 + ((hover.x - rect.left()) / rect.width()) as f64 * view.1;
            let span = (view.1 / zoom).clamp(len.min(1.0), len);
            view.0 = at - (at - view.0) * span / view.1;
            view.1 = span;
        }
        if pan != 0.0 {
            view.0 -= pan / rect.width() as f64 * view.1;
        }
    }
    fit(view);
    let v = *view;
    // Zoomed in, the strip along the bottom (it shows which part is in view) can be dragged.
    let on_strip = |p: egui::Pos2| v.1 < len && p.y >= rect.bottom() - STRIP;
    let x_of = |t: f64| rect.left() + ((t - v.0) / v.1) as f32 * rect.width();
    let t_of = |x: f32| (v.0 + ((x - rect.left()) / rect.width()) as f64 * v.1).clamp(0.0, len);
    // The edge under the pointer, the nearer one if both are close.
    let under = |x: f32, s: f64, e: f64| {
        let (ds, de) = ((x - x_of(s)).abs(), (x - x_of(e)).abs());
        if ds.min(de) > REACH { Grab::Scrub } else if de < ds { Grab::End } else { Grab::Start }
    };
    // Which edge is held is picked on the press, where it started, before anything moves; and
    // forgotten on release. (Picking it at drag start used the last drag's edge for the first
    // few pixels, which pulled the start edge over to the end.)
    let id = resp.id.with("grab");
    let mut grab = ui.data(|d| d.get_temp::<Grab>(id));
    if !resp.is_pointer_button_down_on() {
        grab = None;
        ui.data_mut(|d| d.remove::<Grab>(id));
    } else if grab.is_none() {
        grab = ui.input(|i| i.pointer.press_origin()).map(|p| if on_strip(p) { Grab::View } else { under(p.x, *start, *end) });
        ui.data_mut(|d| d.insert_temp(id, grab.unwrap_or(Grab::Scrub)));
    }
    let mut show = None;
    if let (Some(pos), Some(g)) = (resp.interact_pointer_pos(), grab) {
        let at = t_of(pos.x);
        show = match g {
            // The strip is the whole clip across the bar.
            Grab::View => {
                view.0 += (resp.drag_delta().x / rect.width()) as f64 * len;
                fit(view);
                None
            }
            Grab::Start => {
                *start = at.min(*end - 0.5).max(0.0);
                Some(*start)
            }
            Grab::End => {
                *end = at.max(*start + 0.5).min(len);
                Some(*end)
            }
            Grab::Scrub => Some(loud.iter().copied().find(|&m| (x_of(m) - pos.x).abs() <= 6.0).unwrap_or(at)),
        };
    }
    // Keep what's being dragged, or the playhead while playing, in view.
    if let Some(t) = show.or((follow && grab != Some(Grab::View)).then_some(playhead)) {
        if t < view.0 {
            view.0 = t;
        } else if t > view.0 + view.1 {
            view.0 = if show.is_some() { t - view.1 } else { t };
        }
        fit(view);
    }
    let v = *view;
    let x_of = |t: f64| rect.left() + ((t - v.0) / v.1) as f32 * rect.width();
    // What to light up: the edge being dragged, else the one being pointed at.
    let active = if resp.is_pointer_button_down_on() { grab } else { resp.hover_pos().map(|p| under(p.x, *start, *end)) };
    // Clipped to the bar: zoomed in, the selection and edges can be partly or wholly off it.
    let painter = ui.painter_at(rect);
    let track_h = if gallery { height / 2.0 } else if wave.is_empty() { 8.0 } else { height / 2.0 - 4.0 };
    let track = egui::Rect::from_min_max(egui::pos2(rect.left(), rect.center().y - track_h), egui::pos2(rect.right(), rect.center().y + track_h));
    painter.rect_filled(track, if gallery { R_SMALL } else { 4 }, if gallery { pal().card } else { pal().raised });
    for &(s, e) in parts {
        let r = egui::Rect::from_min_max(egui::pos2(x_of(s), track.top()), egui::pos2(x_of(e), track.bottom()));
        painter.rect_filled(r, 2.0, PART_FILL);
        painter.rect_stroke(r, 2.0, egui::Stroke::new(1.0, PART_EDGE), egui::StrokeKind::Inside);
    }
    let sel = egui::Rect::from_min_max(egui::pos2(x_of(*start), track.top()), egui::pos2(x_of(*end), track.bottom()));
    painter.rect_filled(sel, if gallery { 6.0 } else { 2.0 }, if gallery { picked_row().0 } else { accent_dim() });
    // The sound, a bar every 2 px mirrored around the middle, brighter inside the kept part.
    // Square root so quiet parts still show.
    let t_at = |x: f32| v.0 + ((x - rect.left()) / rect.width()) as f64 * v.1;
    let half = track_h - if gallery { 6.0 } else { 2.0 };
    let mut x = rect.left();
    while x < rect.right() && !wave.is_empty() {
        let (a, b) = (t_at(x), t_at(x + 2.0));
        let i0 = (a * media::PEAKS_PER_SEC as f64) as usize;
        let i1 = ((b * media::PEAKS_PER_SEC as f64).ceil() as usize).max(i0 + 1).min(wave.len());
        if let Some(steps) = wave.get(i0..i1) {
            let h = steps.iter().fold(0.0f32, |m, &s| m.max(s)).sqrt() * half;
            if h >= 0.5 {
                let kept = a >= *start && a <= *end;
                let color = if gallery { if kept { pal().text } else { pal().muted } } else if kept { Color32::from_rgba_unmultiplied(200, 170, 255, 210) } else { Color32::from_rgba_unmultiplied(150, 150, 165, 110) };
                painter.line_segment([egui::pos2(x + 1.0, rect.center().y - h), egui::pos2(x + 1.0, rect.center().y + h)], egui::Stroke::new(1.5, color));
            }
        }
        x += 2.0;
    }
    if gallery {
        painter.rect_stroke(sel, 6.0, egui::Stroke::new(2.0, accent_light()), egui::StrokeKind::Inside);
    } else {
        painter.rect_stroke(sel, 2.0, egui::Stroke::new(1.5, accent()), egui::StrokeKind::Inside);
    }
    for x in loud.iter().map(|&m| x_of(m)) {
        let top = rect.top();
        painter.line_segment([egui::pos2(x, top + 6.0), egui::pos2(x, track.bottom())], egui::Stroke::new(1.0, pal().amber.gamma_multiply(0.5)));
        painter.add(egui::Shape::convex_polygon(vec![egui::pos2(x - 5.0, top), egui::pos2(x + 5.0, top), egui::pos2(x, top + 7.0)], pal().amber, egui::Stroke::NONE));
    }
    for (edge, x) in [(Grab::Start, x_of(*start)), (Grab::End, x_of(*end))] {
        let lit = active == Some(edge);
        if gallery {
            // Mostly inside the selection, with a notch to hold it by.
            let inward = if edge == Grab::Start { 1.0 } else { -1.0 };
            let middle = egui::pos2(x + 3.0 * inward, rect.center().y);
            painter.rect_filled(egui::Rect::from_center_size(middle, egui::vec2(if lit { 13.0 } else { 10.0 }, height)), 4.0, accent_light());
            painter.rect_filled(egui::Rect::from_center_size(middle, egui::vec2(1.5, 16.0)), 0.0, pal().bg);
            continue;
        }
        let size = if lit { egui::vec2(9.0, height - 2.0) } else { egui::vec2(6.0, height - 6.0) };
        painter.rect_filled(egui::Rect::from_center_size(egui::pos2(x, rect.center().y), size), 3.0, if lit { pal().text } else { accent() });
    }
    let px = x_of(show.unwrap_or(playhead));
    painter.line_segment([egui::pos2(px, rect.top()), egui::pos2(px, rect.bottom())], egui::Stroke::new(2.0, pal().text));
    if gallery {
        painter.add(egui::Shape::convex_polygon(vec![egui::pos2(px - 5.0, rect.top()), egui::pos2(px + 5.0, rect.top()), egui::pos2(px, rect.top() + 6.0)], pal().text, egui::Stroke::NONE));
    }
    // Zoomed in: a thin strip along the bottom shows which part of the clip is in view, thicker
    // while pointed at or dragged.
    let strip_lit = active == Some(Grab::View) || (!resp.is_pointer_button_down_on() && resp.hover_pos().is_some_and(on_strip));
    if v.1 < len {
        let w = if strip_lit { 6.0 } else { 3.0 };
        let y = rect.bottom() - w / 2.0;
        let at = |t: f64| rect.left() + (t / len) as f32 * rect.width();
        painter.line_segment([egui::pos2(rect.left(), y), egui::pos2(rect.right(), y)], egui::Stroke::new(w, pal().raised));
        painter.line_segment([egui::pos2(at(v.0), y), egui::pos2(at(v.0 + v.1), y)], egui::Stroke::new(w, accent_light()));
    }
    let on_edge = matches!(active, Some(Grab::Start | Grab::End));
    let cursor = if strip_lit {
        egui::CursorIcon::Grab
    } else if on_edge {
        egui::CursorIcon::ResizeHorizontal
    } else {
        egui::CursorIcon::PointingHand
    };
    if gallery {
        tip(resp, egui::RectAlign::TOP, rect.width() - 12.0, TRIM_HOW_SHORT).on_hover_cursor(cursor);
        return show;
    }
    resp.on_hover_text("Drag an edge to set the start or end, or drag anywhere else to look through the clip. Zoomed in, scroll or drag the strip along the bottom to move along.").on_hover_cursor(cursor);
    show
}

/// Starts playback. While trimming (`range` = the selection), a playhead outside the selection
/// (or sitting on its end) goes back to the start edge first, so play never runs past the cut.
pub(crate) fn start_playing(p: &mut player::Player, range: Option<(f64, f64)>) {
    if let Some((start, end)) = range {
        let at = p.position();
        if at < start || at >= end - 0.05 {
            p.seek(start);
        }
    }
    p.play();
}

/// The open clip's keys; `range` is the selection while trimming.
pub(crate) fn player_keys(ui: &egui::Ui, p: &mut player::Player, range: Option<(f64, f64)>) {
    // Space plays and pauses, unless a text box has the keyboard. Taken before any button is
    // drawn, so a focused button doesn't also get pressed by it.
    if !ui.ctx().egui_wants_keyboard_input() {
        use egui::Key;
        let [space, j, k, l, back, on] = ui.input_mut(|i| [Key::Space, Key::J, Key::K, Key::L, Key::Comma, Key::Period].map(|key| i.consume_key(egui::Modifiers::NONE, key)));
        let playing = p.is_playing();
        if space {
            if playing { p.pause() } else { start_playing(p, range) }
        }
        // K stops (back to normal speed). L plays, then 2x, 4x; J plays at half speed, then
        // slower, or steps L's speed back down. Windows' player can't play these clips backwards.
        if k {
            p.pause();
            p.set_rate(1.0);
        }
        if l || j {
            let rate = match (playing, l) {
                (false, true) => 1.0,
                (false, false) => 0.5,
                (true, true) => (p.rate() * 2.0).min(4.0),
                (true, false) => (p.rate() / 2.0).max(0.25),
            };
            p.set_rate(rate);
            if !playing {
                start_playing(p, range);
            }
        }
        // , and . step a frame back or on.
        if back || on {
            p.step(on);
        }
    }
}

/// The player's keys, for hover texts.
pub(crate) const KEYS_HINT: &str = "Space plays and pauses. J slower, K stop, L faster. , and . step one frame.";
pub(crate) const DRAG_HINT: &str = "Drag this into Discord, a browser or a folder to share or copy the clip. Click to copy it, then paste.";

fn copied_id() -> egui::Id {
    egui::Id::NULL.with("player copied")
}

/// Whether the open clip was copied in the last 2 s, for Drag out to say so.
pub(crate) fn just_copied(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<std::time::Instant>(copied_id())).is_some_and(|t| t.elapsed() < std::time::Duration::from_secs(2))
}

/// Copies the open clip's file; why it couldn't, if so.
pub(crate) fn copy_open(ctx: &egui::Context, path: &std::path::Path) -> Option<String> {
    match clips::copy_file(path) {
        Ok(()) => {
            ctx.data_mut(|d| d.insert_temp(copied_id(), std::time::Instant::now()));
            ctx.request_repaint_after(std::time::Duration::from_secs(2));
            None
        }
        Err(e) => Some(format!("Couldn't copy it: {e:#}")),
    }
}

/// The VCR's on-screen display, beside the play button: PLAY or PAUSE in the display's green,
/// shown when playback starts, stops or jumps and fading out after a second, then the counter.
/// It can't go over the picture: the video is a child window that covers anything egui paints
/// there. Repaints only while the word shows or fades. Kept per clip, and only from the last
/// frame: a clip just opened (or opened again) shows the word as a start, not as a jump.
fn vcr_readout(ui: &mut egui::Ui, clip: &std::path::Path, playing: bool, at: f64, len: f64) {
    const SHOW: f32 = 1.0;
    const FADE: f32 = 0.4;
    let id = egui::Id::NULL.with(("vcr readout", clip));
    let now = ui.input(|i| i.time);
    let frame = ui.ctx().cumulative_frame_nr();
    let last = ui.data(|d| d.get_temp::<(bool, f64, f64, u64)>(id)).filter(|s| s.3 + 1 >= frame);
    let (was_playing, was_at, since, _) = last.unwrap_or((!playing, at, now, frame));
    // A jump: further than a frame or two of playing (or stepping) moves it.
    let jumped = (at - was_at).abs() > if playing { 1.0 } else { 0.1 };
    let since = if playing != was_playing || jumped { now } else { since };
    ui.data_mut(|d| d.insert_temp(id, (playing, at, since, frame)));
    let shown = (1.0 - ((now - since) as f32 - SHOW) / FADE).clamp(0.0, 1.0);
    if shown > 0.0 {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(30));
    }
    let font = Face::Osd.font(22.0);
    // Room for the longer word either way, so the counter stays put.
    let pause = "PAUSE \u{275A}\u{275A}";
    let w = ui.painter().layout_no_wrap(pause.into(), font.clone(), pal().phosphor).size().x;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(w, 22.0), egui::Sense::hover());
    if shown > 0.0 {
        ui.painter().text(rect.left_center(), egui::Align2::LEFT_CENTER, if playing { "PLAY \u{25B6}" } else { pause }, font, pal().phosphor.gamma_multiply(shown));
    }
    ui.label(RichText::new(format!("{} / {}", secs_text(at), secs_text(len))).family(Face::Osd.family()).size(22.0).color(pal().text));
}

/// Seconds as m:ss.s, for trim points.
pub(crate) fn secs_text(secs: f64) -> String {
    let s = secs.max(0.0);
    format!("{}:{:04.1}", (s / 60.0) as u32, s % 60.0)
}

impl App {
    /// An open clip, filling the Clips page: back to the grid, the video as big as fits with
    /// room for the controls, play/pause and time, then the seek bar or the trim tools.
    pub(crate) fn player_page(&mut self, ui: &mut egui::Ui) {
        if look().pages == Pages::Gallery {
            self.viewer_page(ui);
            return;
        }
        // A trim only belongs to the clip it was started on.
        if self.trim.as_ref().is_some_and(|t| self.player.as_ref().is_none_or(|(p, _)| *p != t.path)) {
            self.trim = None;
        }
        let Some((path, p)) = &mut self.player else { return };
        let path = path.clone();
        let range = self.trim.as_ref().map(|t| (t.start, t.end));
        player_keys(ui, p, range);
        let (mut close, mut begin_trim, mut drag_at, mut copy_error) = (false, false, None, None);
        let trimming = self.trim.is_some();
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        ui.horizontal(|ui| {
            if cap(ui, true, icon_button(icon::BACK, "Clips")).on_hover_text("Back to your clips").clicked() {
                close = true;
            }
            ui.add_space(6.0);
            ui.add(egui::Label::new(strong(&name, 17.0).color(pal().text)).truncate()).on_hover_text(&name);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if !trimming && cap(ui, true, icon_button(icon::CUT, "Trim")).on_hover_text("Cut the clip shorter, or keep a few parts").clicked() {
                    begin_trim = true;
                }
                if cap(ui, true, icon_button(icon::FOLDER, "Show in folder")).on_hover_text("Opens its folder with the file picked").clicked() {
                    clips::open(&path, true);
                }
                // The clip's card isn't on screen here, so this is what drags it out.
                let out = cap(ui, true, icon_button(icon::SHARE, if just_copied(ui.ctx()) { "Copied" } else { "Drag out" }).sense(egui::Sense::click_and_drag())).on_hover_text(DRAG_HINT);
                if out.drag_started() {
                    drag_at = Some(out.interact_pointer_pos().unwrap_or(out.rect.center()));
                } else if out.clicked() {
                    copy_error = Some(copy_open(ui.ctx(), &path));
                }
            });
        });
        ui.add_space(12.0);
        // The video gets what the controls under it leave.
        let reserve = if trimming { 330.0 } else { 90.0 };
        // Shaped like the clip itself (ultrawide, 4:3, tall), not always 16:9, and centered.
        let aspect = match p.video_size() {
            (vw, vh) if vw > 0 && vh > 0 => vw as f32 / vh as f32,
            _ => 16.0 / 9.0,
        };
        let w = ui.available_width();
        let h = (w / aspect).min(ui.available_height() - reserve).max(160.0);
        let (row, _) = ui.allocate_exact_size(egui::vec2(w, h), egui::Sense::hover());
        let rect = egui::Rect::from_center_size(row.center(), egui::vec2((h * aspect).min(w), h));
        ui.painter().rect_filled(rect, R_CARD, Color32::BLACK);
        let ppp = ui.ctx().pixels_per_point();
        p.set_rect((rect.left() * ppp) as i32, (rect.top() * ppp) as i32, (rect.width() * ppp) as i32, (rect.height() * ppp) as i32);
        let len = p.duration().unwrap_or(0.0);
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            let playing = p.is_playing();
            let (glyph, text) = if playing { (icon::PAUSE, "Pause") } else { (icon::PLAY, "Play") };
            if cap(ui, true, icon_button(glyph, text).min_size(egui::vec2(96.0, 32.0))).on_hover_text(KEYS_HINT).clicked() {
                if playing { p.pause() } else { start_playing(p, range) }
            }
            if look().player_osd {
                vcr_readout(ui, &path, playing, p.position(), len);
            } else {
                ui.label(RichText::new(format!("{} / {}", secs_text(p.position()), secs_text(len))).color(pal().muted));
            }
            if p.rate() != 1.0 {
                ui.label(RichText::new(format!("{}x  ·  no sound", p.rate())).color(pal().amber)).on_hover_text("Sound plays only at normal speed. K goes back to it.");
            }
        });
        if !trimming {
            let mut at = p.position();
            ui.spacing_mut().slider_width = ui.available_width() - 8.0;
            if ui.add(egui::Slider::new(&mut at, 0.0..=len.max(0.1)).show_value(false)).on_hover_text("Drag to jump to any moment").changed() {
                p.seek(at);
            }
        }
        if p.is_playing() {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(50));
        } else if p.stepping() {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(16));
        }
        if trimming {
            ui.add_space(8.0);
            egui::ScrollArea::vertical().id_salt("trim").auto_shrink(false).show(ui, |ui| self.trim_panel(ui));
        }
        if let Some(at) = drag_at {
            self.drag_open(&path, at);
        }
        if let Some(failed) = copy_error {
            self.clear_failed();
            if let Some(e) = failed {
                self.clip_failed(e);
            }
        }
        if begin_trim {
            self.begin_trim(&path);
        }
        if close {
            self.close_trim();
            self.player = None;
        }
    }

    /// Says why something done with the open clip didn't work: on its page, and back on Clips.
    pub(crate) fn clip_failed(&mut self, why: String) {
        self.clips_msg = Some(why.clone());
        self.open_failed = Some(why);
    }

    /// Something done with the open clip is tried again: what it said last time goes, here and
    /// back on Clips (another message there stays).
    pub(crate) fn clear_failed(&mut self) {
        if let Some(why) = self.open_failed.take()
            && self.clips_msg.as_ref() == Some(&why)
        {
            self.clips_msg = None;
        }
    }

    /// Drags the open clip out of the window, from `at`.
    pub(crate) fn drag_open(&mut self, path: &std::path::PathBuf, at: egui::Pos2) {
        self.clear_failed();
        if let Err(e) = crate::drag_out::start(std::slice::from_ref(path)) {
            self.clip_failed(format!("Couldn't drag it out: {e:#}"));
        }
        // Windows took the button's release; egui still thinks it's down until it's told.
        self.drag_out_ended = Some(at);
    }

    /// Opens `path` paused in the player with the whole clip selected for trimming.
    /// If it isn't open yet, it's opened first and this comes back once it is (`finish_opening`).
    pub(crate) fn begin_trim(&mut self, path: &std::path::Path) {
        if self.player.as_ref().is_none_or(|(p, _)| p != path) {
            self.open_clip(path, true);
            return;
        }
        match &mut self.player {
            Some((p, player)) if p == path => {
                player.pause();
                let len = player.duration().or_else(|| media::duration(path).ok()).unwrap_or(0.0);
                (self.clips_msg, self.open_failed) = (None, None);
                let gains = media::track1(player.audio_tracks());
                player.set_track_gains(&gains);
                let wave: Arc<std::sync::Mutex<Option<Vec<f32>>>> = Arc::default();
                // The thread only holds a weak link, so closing the trim stops it.
                let (slot, src) = (Arc::downgrade(&wave), path.to_path_buf());
                std::thread::spawn(move || {
                    let peaks = media::peaks(&src, || slot.strong_count() > 0).unwrap_or_else(|e| {
                        log::write(&format!("No waveform for {}: {e:#}", src.display()));
                        Vec::new()
                    });
                    if let Some(s) = slot.upgrade() {
                        *s.lock().unwrap() = Some(peaks);
                    }
                });
                self.trim = Some(TrimEdit { path: path.to_path_buf(), len, start: 0.0, end: len, view: (0.0, len), gains, want_split: false, wave, job: None, parts: Vec::new(), gif: None, gif_msg: None, stopped: None, loud: None });
            }
            _ => self.clips_msg = Some("Can't open that clip here for trimming.".into()),
        }
    }

    /// The trim tools for the clip in the player, under the video.
    pub(crate) fn trim_panel(&mut self, ui: &mut egui::Ui) {
        let split_on = self.cfg.track_count > 1;
        let (Some(t), Some((_, p))) = (&mut self.trim, &mut self.player) else { return };
        let mut keep = true;
        let (cfg, failed, saving) = (&self.cfg, self.open_failed.as_deref(), t.job.is_some());
        card(ui, "Trim", |ui| keep = trim_controls(ui, p, t, split_on, cfg, failed));
        let (want_split, started) = (t.want_split, t.job.is_some() && !saving);
        if started {
            self.clear_failed();
        }
        if want_split {
            self.split_from_trim();
        } else if !keep {
            self.close_trim();
        }
    }

    /// "Record game and mic apart": sets it up and shows it in the Audio tab, where Save puts it
    /// into effect.
    pub(crate) fn split_from_trim(&mut self) {
        self.split_tracks();
        self.tab = Tab::Audio;
        self.close_trim();
    }

    /// Ends the trim, with the clip playing its usual sound again (track 1) if it's still open.
    pub(crate) fn close_trim(&mut self) {
        self.open_failed = None;
        if let (Some(t), Some((path, p))) = (self.trim.take(), &mut self.player)
            && *path == t.path
        {
            p.set_track_gains(&media::track1(t.gains.len()));
        }
    }

    /// Picks up a finished cut (closes the trim) or GIF, and lists the new file. Also one whose
    /// trim was closed while it was being made.
    pub(crate) fn finish_trim(&mut self) {
        let left: Vec<_> = {
            let mut left = LEFT.lock().unwrap();
            let mut done = Vec::new();
            left.retain(|(j, gif)| match j.done.lock().unwrap().take() {
                Some(r) => {
                    done.push((r, *gif, j.cancelled()));
                    false
                }
                None => true,
            });
            done
        };
        for (result, gif, cancelled) in left {
            self.clips_msg = Some(match (result, gif) {
                (Err(_), _) if cancelled => cancelled_note(gif).into(),
                (Ok(out), true) => saved_note(&out),
                (Ok(out), false) => format!("Saved {}. The original is kept.", out.file_name().unwrap_or_default().to_string_lossy()),
                (Err(e), true) => format!("Couldn't make the GIF: {e}"),
                (Err(e), false) => format!("Trim didn't work: {e}"),
            });
            self.rescan_clips();
        }
        let Some(t) = &mut self.trim else { return };
        // A GIF leaves the trim open, to make another or save the cut too.
        if let Some((done, cancelled)) = t.gif.as_ref().and_then(|g| Some((g.done.lock().unwrap().take()?, g.cancelled()))) {
            t.gif = None;
            t.gif_msg = Some(match done {
                Err(_) if cancelled => {
                    t.stopped = Some(std::time::Instant::now());
                    cancelled_note(true).into()
                }
                Ok(out) => {
                    self.rescan_now = true;
                    saved_note(&out)
                }
                Err(e) => format!("Couldn't make the GIF: {e}"),
            });
        }
        let Some(job) = &t.job else { return };
        let (done, cancelled) = (job.done.lock().unwrap().take(), job.cancelled());
        match done {
            Some(Err(_)) if cancelled => {
                t.job = None;
                t.stopped = Some(std::time::Instant::now());
                t.gif_msg = Some(cancelled_note(false).into());
            }
            Some(Ok(out)) => {
                t.job = None;
                self.clips_msg = Some(format!("Saved {}. The original is kept.", out.file_name().unwrap_or_default().to_string_lossy()));
                self.rescan_clips();
                self.close_trim();
            }
            Some(Err(e)) => {
                t.job = None;
                self.clip_failed(format!("Trim didn't work: {e}"));
            }
            None => {}
        }
    }

    /// Opens `path` in the window's player, or in the default app if it can't be played here.
    pub(crate) fn play(&mut self, path: &std::path::Path) {
        self.open_clip(path, false);
    }

    /// Starts opening `path` (see `Opening`), trimming it once open with `trim`. A clip still
    /// opening is let go.
    fn open_clip(&mut self, path: &std::path::Path, trim: bool) {
        self.player = None; // lets go of the old file first
        self.open_failed = None;
        let (tx, woke) = std::sync::mpsc::channel();
        let src = path.to_path_buf();
        std::thread::spawn(move || _ = tx.send(player::wake(&src)));
        self.clips_msg = Some(opening_note(path));
        self.opening = Some(Opening { path: path.to_path_buf(), trim, woke });
    }

    /// `open_clip` with nothing read: the clip stays opening while the returned sender is kept, for
    /// the screens test.
    #[cfg(test)]
    pub(crate) fn opening_unanswered(&mut self, path: &std::path::Path) -> std::sync::mpsc::Sender<std::io::Result<()>> {
        let (tx, woke) = std::sync::mpsc::channel();
        self.clips_msg = Some(opening_note(path));
        self.opening = Some(Opening { path: path.to_path_buf(), trim: false, woke });
        tx
    }

    /// Once the clip being opened has answered, opens it in the player (and starts its trim if
    /// asked), or says why it can't be opened. Until then, looks again shortly.
    pub(crate) fn finish_opening(&mut self, ctx: &egui::Context) {
        let woke = match self.opening.as_ref().map(|o| o.woke.try_recv()) {
            None => return,
            Some(Err(std::sync::mpsc::TryRecvError::Empty)) => {
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
                return;
            }
            Some(Ok(r)) => r,
            Some(Err(std::sync::mpsc::TryRecvError::Disconnected)) => Err(std::io::Error::other("it stopped answering")),
        };
        let Some(Opening { path, trim, .. }) = self.opening.take() else { return };
        if self.clips_msg.as_deref() == Some(opening_note(&path).as_str()) {
            self.clips_msg = None;
        }
        if let Err(e) = woke {
            log::write(&format!("Couldn't open {}: {e}", path.display()));
            self.clips_msg = Some(format!("Couldn't open {}: {e}", path.file_name().unwrap_or_default().to_string_lossy()));
            return;
        }
        self.open_now(&path);
        if trim && self.player.as_ref().is_some_and(|(p, _)| *p == path) {
            self.begin_trim(&path);
        } else if trim {
            self.clips_msg = Some("Can't open that clip here for trimming.".into());
        }
    }

    /// Opens `path` in the player now (on the UI thread, which the player's window needs), or in
    /// the default app if it can't be played here.
    fn open_now(&mut self, path: &std::path::Path) {
        let opened = overlay::hwnd().ok_or_else(|| anyhow::anyhow!("no window")).and_then(|h| player::Player::open(h, path));
        match opened {
            Ok(mut p) => {
                p.play();
                self.player = Some((path.to_path_buf(), p));
            }
            Err(e) => {
                log::write(&format!("Couldn't play {} here ({e:#}); opened it in the default app.", path.display()));
                clips::open(path, false);
            }
        }
    }
}
