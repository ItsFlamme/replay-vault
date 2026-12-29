//! An open clip in the gallery look: the video as big as fits with its timeline under it, and while
//! trimming a panel on the right. The video is a child window drawn over everything egui paints, so
//! nothing here goes on top of it, hover texts included.

use crate::ui::strokes;
use crate::ui::top_bar::compact;
use crate::*;

/// What the page shows of the player this frame.
#[derive(Clone, Copy)]
pub(crate) struct Deck {
    pub(crate) playing: bool,
    pub(crate) at: f64,
    pub(crate) len: f64,
    pub(crate) rate: f64,
    /// The video's own size, (0, 0) if it isn't known.
    pub(crate) size: (u32, u32),
}

/// What was clicked on the page this frame.
#[derive(Default)]
pub(crate) struct Asked {
    close: bool,
    folder: bool,
    copy: bool,
    /// Dragged out, from here.
    drag: Option<egui::Pos2>,
    trim: bool,
    toggle: bool,
    /// Play just the selection.
    selection: bool,
    /// Go here: paused, unless it's the plain seek bar (`keep_playing`).
    seek: Option<f64>,
    keep_playing: bool,
    /// A track's volume changed.
    gains: bool,
    cancel: bool,
}

/// `r` with `text` on hover, on the `align` side of it and at most `width` wide.
pub(crate) fn tip(r: egui::Response, align: egui::RectAlign, width: f32, text: &str) -> egui::Response {
    let mut tip = if r.enabled() { egui::Tooltip::for_enabled(&r) } else { egui::Tooltip::for_disabled(&r) };
    tip.popup = tip.popup.align(align).align_alternatives(&[]);
    tip.width(width).show(|ui| {
        ui.set_max_width(width);
        ui.label(RichText::new(text).small());
    });
    r
}

/// The biggest rect shaped `size` (16:9 if unknown) in the middle of `stage`, on whole physical
/// pixels: for egui to paint, and for the video's window.
pub(crate) fn video_rect(stage: egui::Rect, size: (u32, u32), ppp: f32) -> (egui::Rect, [i32; 4]) {
    let aspect = if size.0 > 0 && size.1 > 0 { size.0 as f32 / size.1 as f32 } else { 16.0 / 9.0 };
    let w = stage.width().min(stage.height() * aspect).max(1.0);
    let r = egui::Rect::from_center_size(stage.center(), egui::vec2(w, w / aspect));
    let [x0, y0, x1, y1] = [r.left(), r.top(), r.right(), r.bottom()].map(|v| (v * ppp).round());
    let snapped = egui::Rect::from_min_max(egui::pos2(x0 / ppp, y0 / ppp), egui::pos2(x1 / ppp, y1 / ppp));
    (snapped, [x0, y0, x1 - x0, y1 - y0].map(|v| v as i32))
}

/// The page: `name` and `when` on top, the video's place (returned), then play, the time and the
/// timeline; `trim` adds the panel on the right. `failed`, why something done with the clip didn't
/// work, is in that panel, or without it over the video.
pub(crate) fn viewer(ui: &mut egui::Ui, name: &str, when: &str, deck: Deck, mut trim: Option<&mut TrimEdit>, cfg: &Config, failed: Option<&str>) -> (egui::Rect, Asked) {
    let mut asked = Asked::default();
    let tight = compact(ui.ctx());
    ui.spacing_mut().item_spacing.y = 0.0;
    viewer_header(ui, name, when, tight, &mut asked);
    ui.add_space(if tight { 10.0 } else { 12.0 });
    if let Some(why) = failed.filter(|_| trim.is_none()) {
        ui.label(RichText::new(why).size(13.0).color(pal().amber));
        ui.add_space(8.0);
    }
    let mut left = ui.available_rect_before_wrap();
    if let Some(t) = trim.as_deref_mut() {
        let (width, gap) = if tight { (188.0, 14.0) } else { (224.0, 20.0) };
        let panel = left.with_min_x(left.right() - width);
        left.max.x = panel.left() - gap;
        side_panel(ui, panel, t, cfg, failed, &mut asked);
    }
    const TRANSPORT: f32 = 32.0;
    const GAP: f32 = 8.0;
    let bar = if trim.is_some() { 64.0 } else { 20.0 };
    let bottom = left.with_min_y(left.bottom() - bar);
    let controls = egui::Rect::from_min_max(egui::pos2(left.left(), bottom.top() - GAP - TRANSPORT), egui::pos2(left.right(), bottom.top() - GAP));
    let stage = left.with_max_y((controls.top() - GAP).max(left.top()));
    let row = egui::Layout::left_to_right(egui::Align::Center);
    transport(&mut ui.new_child(egui::UiBuilder::new().max_rect(controls).layout(row)), deck, trim.is_some(), &mut asked);
    let mut under = ui.new_child(egui::UiBuilder::new().max_rect(bottom));
    if let Some(t) = trim {
        asked.seek = timeline(&mut under, t, deck.at, deck.playing);
    } else {
        let mut at = deck.at;
        let r = said(line_slider(&mut under, &mut at, 0.0..=deck.len.max(0.1), bottom.width()), "Position");
        if tip(r, egui::RectAlign::TOP, 300.0, "Drag to jump to any moment").changed() {
            (asked.seek, asked.keep_playing) = (Some(at), true);
        }
    }
    ui.allocate_rect(left, egui::Sense::hover());
    (stage, asked)
}

/// Back to the clips, the clip's name and time, then its folder and Drag out.
fn viewer_header(ui: &mut egui::Ui, name: &str, when: &str, tight: bool, asked: &mut Asked) {
    // Over the bar above, not the video below.
    let above = |r: egui::Response, text: &str| tip(r, egui::RectAlign::TOP_END, 320.0, text);
    let row = egui::vec2(ui.available_width(), if tight { 32.0 } else { 36.0 });
    ui.allocate_ui_with_layout(row, egui::Layout::left_to_right(egui::Align::Center), |ui| {
        ui.set_min_size(row);
        ui.spacing_mut().button_padding.x = 8.0;
        let back = named(ui.add(line_button(Some(strokes::BACK), "Clips")), "Back to your clips");
        asked.close = tip(back, egui::RectAlign::TOP_START, 320.0, "Back to your clips").clicked();
        ui.add_space(4.0);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let out = ui.add(line_button(Some(strokes::SHARE), if just_copied(ui.ctx()) { "Copied" } else { "Drag out" }).sense(egui::Sense::click_and_drag()));
            let out = above(out, DRAG_HINT);
            if out.drag_started() {
                asked.drag = Some(out.interact_pointer_pos().unwrap_or(out.rect.center()));
            }
            asked.copy = out.clicked();
            let folder = no_padding(ui, |ui| ui.add(line_icon(strokes::FOLDER, egui::vec2(32.0, 32.0), pal().muted)));
            asked.folder = above(named(folder, "Show in folder"), "Opens its folder with the file picked").clicked();
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                let when = RichText::new(when).size(13.0).color(pal().muted);
                let time = egui::WidgetText::from(when.clone()).into_galley(ui, Some(egui::TextWrapMode::Extend), f32::INFINITY, egui::TextStyle::Body).size().x;
                let most = (ui.available_width() - time - 12.0).max(0.0);
                ui.scope(|ui| {
                    ui.set_max_width(most);
                    let label = ui.add(egui::Label::new(strong(name, if tight { 16.0 } else { 17.0 }).color(pal().text)).truncate().show_tooltip_when_elided(false));
                    tip(label, egui::RectAlign::TOP_START, 420.0, name);
                });
                ui.label(when);
            });
        });
    });
}

/// Play or pause and the time under the video; on the right Play selection, or Trim to start one.
fn transport(ui: &mut egui::Ui, deck: Deck, trimming: bool, asked: &mut Asked) {
    let below = |r: egui::Response, align, text: &str| tip(r, align, 320.0, text);
    let (glyph, name) = if deck.playing { (strokes::PAUSE, "Pause") } else { (strokes::PLAY, "Play") };
    let play = no_padding(ui, |ui| ui.add(line_icon(glyph, egui::vec2(34.0, 32.0), pal().text)));
    asked.toggle = below(named(play, name), egui::RectAlign::BOTTOM_START, KEYS_HINT).clicked();
    ui.label(RichText::new(format!("{} / {}", secs_text(deck.at), secs_text(deck.len))).size(13.0).color(pal().text));
    if deck.rate != 1.0 {
        let rate = ui.label(RichText::new(format!("{}x · no sound", deck.rate)).size(13.0).color(pal().amber));
        below(rate, egui::RectAlign::BOTTOM_START, "Sound plays only at normal speed. K goes back to it.");
    }
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        ui.spacing_mut().button_padding.x = 8.0;
        let (glyph, text, hint) = if trimming { (strokes::PLAY, "Play selection", SELECTION_HINT) } else { (strokes::CUT, "Trim", "Cut the clip shorter, or keep a few parts") };
        let clicked = below(ui.add(line_button(Some(glyph), text)), egui::RectAlign::BOTTOM_END, hint).clicked();
        *(if trimming { &mut asked.selection } else { &mut asked.trim }) = clicked;
    });
}

/// The trim's panel in `rect`: what's selected, a volume per track, parts and the GIF, which scroll
/// when they don't fit, then why the last try `failed`, Cancel trim and the save button, which are
/// always there.
fn side_panel(ui: &mut egui::Ui, rect: egui::Rect, t: &mut TrimEdit, cfg: &Config, failed: Option<&str>, asked: &mut Asked) {
    ui.painter().rect_filled(rect, look().card_radius, pal().card);
    let inner = rect.shrink(if compact(ui.ctx()) { 12.0 } else { 14.0 });
    let width = inner.width();
    let busy = t.job.is_some() || t.gif.is_some();
    if busy {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
    }
    let mut ui = ui.new_child(egui::UiBuilder::new().id_salt("trim panel").max_rect(inner).layout(egui::Layout::top_down(egui::Align::Min)));
    ui.set_clip_rect(rect.intersect(ui.clip_rect()));
    ui.spacing_mut().button_padding.x = 8.0;
    let save = save_text(t);
    // The save button's text takes two lines when it's long.
    let tall = egui::WidgetText::from(strong(&save, 14.0)).into_galley(&ui, Some(egui::TextWrapMode::Wrap), width - 16.0, egui::TextStyle::Button).size().y + 2.0 * ui.spacing().button_padding.y;
    // Four lines at most, then "...", with all of it on hover.
    let failed = failed.map(|why| {
        let mut job = egui::text::LayoutJob::simple(why.into(), egui::FontId::proportional(12.0), pal().amber, width);
        job.wrap.max_rows = 4;
        (why, ui.painter().layout_job(job))
    });
    let foot = 8.0 + failed.as_ref().map_or(0.0, |(_, text)| text.size().y + 4.0) + 32.0 + 4.0 + tall.max(H_BIG);
    egui::ScrollArea::vertical().id_salt("trim").auto_shrink(false).max_height((inner.height() - foot).max(0.0)).min_scrolled_height(0.0).show(&mut ui, |ui| trim_tools(ui, width, t, cfg, busy, asked));
    let mut end = ui.new_child(egui::UiBuilder::new().id_salt("trim end").max_rect(inner.with_min_y(inner.bottom() - foot + 8.0)).layout(egui::Layout::top_down(egui::Align::Center)));
    end.spacing_mut().item_spacing.y = 4.0;
    if let Some((why, text)) = failed {
        let cut = text.elided;
        let r = end.label(text);
        if cut {
            tip(r, egui::RectAlign::TOP, width, why);
        }
    }
    let (text, hint, on) = cancel_button(ui.ctx(), t);
    let cancel = end.add_enabled(on, line_button(None, text).min_size(egui::vec2(width, 32.0)));
    asked.cancel = tip(cancel, egui::RectAlign::TOP, width, hint).clicked() && cancel_clicked(t);
    let r = primary(&mut end, !busy, RichText::new(save).strong(), egui::vec2(width, H_BIG));
    if tip(r, egui::RectAlign::TOP, width, SAVE_HINT).clicked() {
        start_save(t, ui.ctx());
    }
}

/// What scrolls in the trim's panel.
fn trim_tools(ui: &mut egui::Ui, width: f32, t: &mut TrimEdit, cfg: &Config, busy: bool, asked: &mut Asked) {
    ui.set_width(width);
    ui.spacing_mut().item_spacing.y = 0.0;
    let muted = |text: &str| RichText::new(text).small().color(pal().muted);
    ui.label(heading("Trim", 17.0).color(pal().text));
    ui.add_space(6.0);
    ui.label(RichText::new(format!("{} to {} · {:.1} s", secs_text(t.start), secs_text(t.end), t.end - t.start)).size(13.0).color(pal().text));
    ui.add_space(14.0);
    let one = t.gains.len() == 1;
    for i in 0..t.gains.len() {
        let name = if one { "Volume".to_string() } else { track_name(cfg, i) };
        let mut pct = (t.gains[i] * 100.0).round() as f64;
        let mut changed = false;
        ui.horizontal(|ui| {
            ui.set_height(20.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                // Plain until it's pointed at, but still a box to type in or drag.
                no_padding(ui, |ui| {
                    field_look(ui);
                    let still = &mut ui.visuals_mut().widgets.inactive;
                    (still.weak_bg_fill, still.bg_stroke, still.fg_stroke.color) = (Color32::TRANSPARENT, egui::Stroke::NONE, pal().muted);
                    ui.spacing_mut().interact_size = egui::vec2(0.0, 20.0);
                    changed |= ui.add(egui::DragValue::new(&mut pct).range(0.0..=200.0).suffix("%").max_decimals(0)).changed();
                });
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| ui.add(egui::Label::new(RichText::new(&name).size(13.0)).truncate()));
            });
        });
        let r = said(line_slider(ui, &mut pct, 0.0..=200.0, width), &name);
        changed |= tip(r, egui::RectAlign::BOTTOM, width, &track_hint(t, i, &name)).changed();
        if changed {
            t.gains[i] = (pct / 100.0) as f32;
            asked.gains = true;
        }
        ui.add_space(12.0);
    }
    // A clip with one track: why there's one slider, kept on screen.
    if one && cfg.track_count > 1 {
        ui.label(muted(ONE_TRACK_SPLIT));
        ui.add_space(10.0);
    } else if one {
        ui.label(muted(ONE_TRACK));
        ui.add_space(6.0);
        let split = button(ui, RichText::new("Record game and mic apart").size(13.0));
        if tip(split, egui::RectAlign::BOTTOM, width, SPLIT_HINT).clicked() {
            t.want_split = true;
        }
        ui.add_space(10.0);
    }
    let wide = egui::vec2(width, 32.0);
    let middle = |ui: &mut egui::Ui, enabled, button: egui::Button<'static>| ui.vertical_centered(|ui| ui.add_enabled(enabled, button.min_size(wide))).inner;
    let add = middle(ui, !busy, line_button(Some(strokes::ADD), "Add part"));
    if tip(add, egui::RectAlign::BOTTOM, width, PART_HINT).clicked() {
        add_part(t);
    }
    let mut remove = None;
    for (i, &(s, e)) in t.parts.iter().enumerate() {
        ui.add_space(4.0);
        let (row, _) = ui.allocate_exact_size(egui::vec2(width, 28.0), egui::Sense::hover());
        ui.painter().rect_filled(row, R_SMALL, pal().raised);
        ui.painter().rect_filled(row.with_max_x(row.left() + 4.0), egui::CornerRadius { nw: R_SMALL, sw: R_SMALL, ne: 0, se: 0 }, PART_EDGE);
        let mut line = ui.new_child(egui::UiBuilder::new().max_rect(row.shrink2(egui::vec2(2.0, 0.0))).layout(egui::Layout::right_to_left(egui::Align::Center)));
        let off = no_padding(&mut line, |ui| ui.add_enabled(!busy, line_icon(strokes::CLOSE, egui::vec2(24.0, 24.0), pal().muted)));
        if tip(named(off, &format!("Take part {} off", i + 1)), egui::RectAlign::BOTTOM_END, width, "Take this part off").clicked() {
            remove = Some(i);
        }
        line.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
            ui.add_space(8.0);
            ui.add(egui::Label::new(RichText::new(format!("{} to {}", secs_text(s), secs_text(e))).size(13.0)).truncate());
        });
    }
    if let Some(i) = remove {
        t.parts.remove(i);
    }
    ui.add_space(4.0);
    let short = t.end - t.start <= media::GIF_MAX_SECS;
    let text = match &t.gif {
        Some(g) => format!("Making GIF {}%", g.pct.load(std::sync::atomic::Ordering::Relaxed)),
        None if short => "Save as GIF".into(),
        None => "GIF: 15 s max".into(),
    };
    let gif = middle(ui, !busy && short, line_button(None, &text));
    let hint = if gif.enabled() { GIF_HINT } else { gif_off(short) };
    if tip(gif, egui::RectAlign::BOTTOM, width, hint).clicked() {
        start_gif(t, ui.ctx());
    }
    if let Some(msg) = &t.gif_msg {
        ui.add_space(4.0);
        ui.label(RichText::new(msg).small().color(accent_light()));
    }
    ui.add_space(8.0);
    ui.label(muted(&format!("{} The original is kept.", how_saved(t))));
}

impl App {
    /// Whether a clip is open, taking the whole Clips page.
    pub(crate) fn clip_open(&self) -> bool {
        #[cfg(test)]
        if self.stand_in.is_some() {
            return true;
        }
        self.player.is_some()
    }

    /// The open clip, and what its page shows of the player.
    fn deck(&self) -> Option<(std::path::PathBuf, Deck)> {
        #[cfg(test)]
        if self.stand_in.is_some() {
            return self.stand_in.clone();
        }
        let (path, p) = self.player.as_ref()?;
        Some((path.clone(), Deck { playing: p.is_playing(), at: p.position(), len: p.duration().unwrap_or(0.0), rate: p.rate(), size: p.video_size() }))
    }

    /// An open clip, filling the Clips page (see `viewer`), with the video put in its place and
    /// what was clicked carried out.
    pub(crate) fn viewer_page(&mut self, ui: &mut egui::Ui) {
        // A trim only belongs to the clip it was started on.
        let open = self.deck();
        if self.trim.as_ref().is_some_and(|t| open.as_ref().is_none_or(|(p, _)| *p != t.path)) {
            self.trim = None;
        }
        let range = self.trim.as_ref().map(|t| (t.start, t.end));
        if let Some((_, p)) = &mut self.player {
            player_keys(ui, p, range);
            if let Some(t) = &self.trim {
                hold_end(ui.ctx(), p, t);
            }
        }
        let Some((path, deck)) = self.deck() else { return };
        let archived = self.archive_list.iter().filter_map(|(_, l)| l.as_ref()).flatten();
        let when = self.clip_list.iter().chain(archived).find(|c| c.path == path).map(|c| clips::time_label(c.modified)).unwrap_or_default();
        let name = clip_title(&path.file_name().unwrap_or_default().to_string_lossy());
        let saving = self.trim.as_ref().is_some_and(|t| t.job.is_some());
        let (stage, asked) = viewer(ui, &name, &when, deck, self.trim.as_mut(), &self.cfg, self.open_failed.as_deref());
        if !saving && self.trim.as_ref().is_some_and(|t| t.job.is_some()) {
            self.clear_failed();
        }
        let (rect, [x, y, w, h]) = video_rect(stage, deck.size, ui.ctx().pixels_per_point());
        ui.painter().rect_filled(rect, 0.0, Color32::BLACK);
        if let Some((_, p)) = &mut self.player {
            p.set_rect(x, y, w, h);
            if asked.toggle {
                if deck.playing { p.pause() } else { start_playing(p, range) }
            }
            if asked.selection && let Some((start, _)) = range {
                p.seek(start);
                p.play();
            }
            if let Some(at) = asked.seek {
                if !asked.keep_playing {
                    p.pause();
                }
                p.seek(at);
            }
            if asked.gains && let Some(t) = &self.trim {
                p.set_track_gains(&t.gains);
            }
            if p.is_playing() {
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(50));
            } else if p.stepping() {
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(16));
            }
        }
        if asked.folder {
            clips::open(&path, true);
        }
        if let Some(at) = asked.drag {
            self.drag_open(&path, at);
        }
        if asked.copy {
            self.clear_failed();
            if let Some(e) = copy_open(ui.ctx(), &path) {
                self.clip_failed(e);
            }
        }
        if asked.trim {
            self.begin_trim(&path);
        }
        if self.trim.as_ref().is_some_and(|t| t.want_split) {
            self.split_from_trim();
        } else if asked.cancel || asked.close {
            self.close_trim();
        }
        if asked.close {
            self.player = None;
        }
    }
}
