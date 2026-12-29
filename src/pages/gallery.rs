//! The Clips page as a gallery: the newest clip leads with its whole picture, the rest follow under
//! their day, and a card's Trim and Share show on its picture while it's pointed at or tabbed to.

use crate::ui::strokes;
use crate::ui::top_bar::compact;
use crate::*;

/// At this width or less there are two columns, and the header is tighter.
const NARROW: f32 = 695.0;
/// The corners of a card's picture, and of the clip leading the page.
const R_PICTURE: u8 = 12;
const R_LEAD: u8 = 18;
/// How many pixels wide the leading picture is made: sharp at its widest (see `lead_size`).
const LEAD_PIXELS: usize = 712;
/// The dark surface under Trim and Share, in either mode: it sits on the picture.
const QUICK: Color32 = Color32::from_rgb(16, 17, 21);

/// How many cards fit side by side in `avail` with `gap` between them, and their width: two in a
/// narrow window, else three, and more only once each is at least 340 wide.
pub(crate) fn gallery_cols(avail: f32, gap: f32) -> (usize, f32) {
    let cols = grid_cols(avail, 340.0, gap).0.max(if avail <= NARROW { 2 } else { 3 });
    (cols, (avail - gap * (cols - 1) as f32) / cols as f32)
}

/// How big the picture leading a page `avail` wide is, for a clip shaped `aspect` (width over
/// height): all of it, 54% of the row and at most 475 wide, and no taller than about a 4:3 one, so
/// a tall clip leaves the days under it in sight.
pub(crate) fn lead_size(avail: f32, aspect: f32) -> egui::Vec2 {
    let w = (avail * 0.54).min(475.0);
    let h = (w / aspect).min(w * 0.66);
    egui::vec2(h * aspect, h)
}

/// The heading over a day's clips, or just the space before the cards when they have none.
pub(crate) fn day_heading(ui: &mut egui::Ui, label: &str, first: bool) {
    if !first {
        ui.add_space(if label.is_empty() { 16.0 } else { 20.0 });
    }
    if !label.is_empty() {
        ui.label(strong(label, if compact(ui.ctx()) { 17.0 } else { 18.0 }).color(pal().text));
        ui.add_space(12.0);
    }
}

/// A clip's name without ".mp4".
pub(crate) fn clip_title(name: &str) -> String {
    std::path::Path::new(name).file_stem().map_or_else(|| name.to_string(), |s| s.to_string_lossy().into_owned())
}

/// One of the buttons on a card's picture, in `rect`, called `name` to screen readers.
fn quick_button(ui: &egui::Ui, rect: egui::Rect, glyph: strokes::Glyph, text: std::sync::Arc<egui::Galley>, name: &str) -> egui::Response {
    let r = ui.interact(rect, ui.scope_id().with(("quick", name)), egui::Sense::click());
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
    let p = ui.painter();
    if r.hovered() || r.has_focus() {
        p.rect_filled(rect.shrink(2.0), 6, Color32::from_white_alpha(if r.is_pointer_button_down_on() { 60 } else { 34 }));
    }
    strokes::paint(p, egui::pos2(rect.left() + 15.5, rect.center().y), 15.0, glyph, Color32::WHITE);
    p.galley(egui::pos2(rect.left() + 27.0, rect.center().y - text.size().y / 2.0), text, Color32::WHITE);
    r.on_hover_cursor(egui::CursorIcon::PointingHand)
}

impl App {
    /// Whether the newest clip leads the page: only in the gallery, newest first. A search and the
    /// archive are for finding a clip among equals, and a montage or several picked need the plain
    /// grid.
    pub(crate) fn leads(&self, archive: bool) -> bool {
        look().pages == Pages::Gallery && self.cfg.clip_sort == 0 && !archive && self.search.trim().is_empty() && self.montage.is_none() && self.picked.len() < 2
    }

    /// The title says what's shown (with a cross back to every clip when it isn't all of them) and
    /// how many there are; then the search box, Sort, Montage and a menu with the rest. Under it
    /// the tags in use, or the selection bar while several clips are picked, then the last message.
    pub(crate) fn gallery_header(&mut self, ui: &mut egui::Ui, archive: bool, tags: &[String]) {
        let (narrow, tight) = (ui.available_width() <= NARROW, compact(ui.ctx()));
        let title = match &self.view {
            ClipsView::All => "Clips".to_string(),
            ClipsView::Game(Some(g)) => g.clone(),
            ClipsView::Game(None) => "Not sorted".into(),
            ClipsView::Starred => "Starred".into(),
            ClipsView::Tag(t) => format!("#{t}"),
            ClipsView::Archive => "Archive".into(),
        };
        let info = match (&self.view, &self.archive_list) {
            (ClipsView::Archive, Some((dir, None))) => dir.display().to_string(),
            (ClipsView::Archive, None) => "Looking at the archive...".into(),
            (ClipsView::Archive, Some(_)) => count(self.cards(true).found, "clip"),
            _ => {
                let found = count(self.cards(false).found, "clip");
                self.clips_free.map_or(found.clone(), |free| format!("{found} · {} free", clips::size(free)))
            }
        };
        let hint = match (&self.view, &self.archive_list) {
            (ClipsView::Archive, Some((dir, _))) => format!("In {}\n{CLIPS_HINT}", dir.display()),
            _ => CLIPS_HINT.into(),
        };
        let row = egui::vec2(ui.available_width(), if tight { 38.0 } else { 40.0 });
        ui.allocate_ui_with_layout(row, egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.set_min_size(row);
            ui.spacing_mut().item_spacing.x = if narrow { 2.0 } else { 6.0 };
            ui.spacing_mut().button_padding.x = if narrow { 5.0 } else { 10.0 };
            self.library_menu(ui, archive, tags);
            let (text, enabled) = self.montage_button();
            if ui.add_enabled(enabled, line_button(Some(strokes::MONTAGE), text)).on_hover_text(MONTAGE_HINT).clicked() {
                self.toggle_montage();
            }
            let now = (self.cfg.clip_sort as usize).min(SORTS.len() - 1);
            let (r, pick) = egui::containers::menu::MenuButton::from_button(line_button(Some(strokes::SORT), SORTS[now].0)).ui(ui, |ui| {
                menu_look(ui);
                sort_rows(ui, now)
            });
            named(r, &format!("Sort: {}", SORTS[now].0)).on_hover_text(SORT_HINT);
            if let Some(s) = pick.and_then(|p| p.inner) {
                self.keep_view(|c| c.clip_sort = s);
            }
            ui.add_space(4.0);
            let width = if narrow { 132.0 } else if tight { 145.0 } else { 205.0 };
            let margin = egui::Margin { left: 33, right: 8, top: 7, bottom: 7 };
            let r = field(ui, egui::TextEdit::singleline(&mut self.search).hint_text("Search clips").desired_width(width).margin(margin)).on_hover_text(SEARCH_HINT);
            strokes::paint(ui.painter(), egui::pos2(r.rect.left() + 18.0, r.rect.center().y), 17.0, strokes::SEARCH, pal().muted);
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| self.gallery_title(ui, &title, (&info, &hint), if narrow { 31.0 } else { 38.0 }));
        });
        if self.picked.len() >= 2 {
            self.selection_bar(ui);
        } else if !tags.is_empty() {
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                for t in tags {
                    let on = matches!(&self.view, ClipsView::Tag(v) if v == t);
                    let text = format!("#{t}");
                    let hint = if on { "Shows every clip again" } else { "Only clips with this tag" };
                    if chip_with(ui, on, &text, |ink| RichText::new(&text).color(ink)).on_hover_text(hint).clicked() {
                        self.view = if on { ClipsView::All } else { ClipsView::Tag(t.clone()) };
                    }
                }
            });
        }
        self.clips_message(ui);
        // Less the usual gap between things.
        ui.add_space(if tight { 6.0 } else { 10.0 });
    }

    /// The header's left side: `title` cut short when it's long, a cross to show every clip again,
    /// and `info` in what's left, with `hint` on hover.
    fn gallery_title(&mut self, ui: &mut egui::Ui, title: &str, (info, hint): (&str, &str), size: f32) {
        let title = look().title.text(title, size).color(pal().text);
        let info = RichText::new(info).size(13.0).color(pal().muted);
        let width = |text: &RichText| egui::WidgetText::from(text.clone()).into_galley(ui, Some(egui::TextWrapMode::Extend), f32::INFINITY, egui::TextStyle::Body).size().x.ceil();
        let clear = if self.view == ClipsView::All { 0.0 } else { 30.0 };
        let avail = ui.available_width() - clear - 14.0;
        let most = width(&title).min((avail - width(&info)).max(avail * 0.6)).max(0.0);
        ui.allocate_ui(egui::vec2(most, ui.available_height()), |ui| ui.add(egui::Label::new(title).truncate()));
        if clear > 0.0 {
            let all = no_padding(ui, |ui| ui.add(line_icon(strokes::CLOSE, egui::vec2(26.0, 26.0), pal().muted)));
            if named(all, "Show all clips").on_hover_text("Shows every clip again").clicked() {
                self.view = ClipsView::All;
            }
        }
        ui.add_space(2.0);
        ui.add(egui::Label::new(info).truncate()).on_hover_text(hint);
    }

    /// The header's last menu: the folder, picking every clip, the archive and the tags.
    fn library_menu(&mut self, ui: &mut egui::Ui, archive: bool, tags: &[String]) {
        let (folder, there) = self.view_folder();
        let (r, _) = no_padding(ui, |ui| {
            egui::containers::menu::MenuButton::from_button(line_icon(strokes::MORE, egui::vec2(32.0, 32.0), pal().text)).ui(ui, |ui| {
                menu_look(ui);
                if ui.add_enabled(there, egui::Button::new("Open folder")).on_hover_text("Opens this folder in File Explorer").clicked() {
                    clips::open(&folder, false);
                }
                if ui.add_enabled(there, egui::Button::new("Select all").shortcut_text("Ctrl+A")).on_hover_text("Picks every clip shown, to star, tag, export or recycle them at once").clicked() {
                    self.picked = self.cards(self.view == ClipsView::Archive).shown.clone();
                }
                if archive {
                    let on = self.view == ClipsView::Archive;
                    if ui.add(egui::Button::selectable(on, "Archive")).on_hover_text("Clips moved to the archive drive or NAS").clicked() {
                        self.view = if on { ClipsView::All } else { ClipsView::Archive };
                    }
                }
                if !tags.is_empty() {
                    ui.menu_button("Tags", |ui| {
                        menu_look(ui);
                        for t in tags {
                            let view = ClipsView::Tag(t.clone());
                            if ui.add(egui::Button::selectable(self.view == view, format!("#{t}"))).clicked() {
                                self.view = view;
                            }
                        }
                    });
                }
            })
        });
        named(r, "More").on_hover_text("More: open the folder, select all, the archive, tags");
    }

    /// The clip leading the page: its whole picture at its own shape, and its name, details, star
    /// and menu beside it.
    pub(crate) fn lead_card(&mut self, ui: &mut egui::Ui, item: &ClipItem, act: &mut ClipActions) -> egui::Response {
        let avail = ui.available_width();
        // Until its picture is there, the shape most clips have.
        let tex = self.wide_thumbnail(ui.ctx(), &item.path, LEAD_PIXELS);
        let aspect = tex.map(|t| t.size_vec2()).filter(|s| s.min_elem() > 0.0).map_or(16.0 / 9.0, |s| s.x / s.y);
        let picture = lead_size(avail, aspect);
        // As tall as the text beside the picture needs, which is more than an ultrawide clip has: a
        // note and tags add to it. Known from the last time it was drawn.
        let id = ui.scope_id().with(("lead text height", &item.path));
        let tall = ui.ctx().data(|d| d.get_temp::<f32>(id)).unwrap_or(130.0);
        let size = egui::vec2(avail, picture.y.max(tall + 16.0));
        self.card_body(ui, item, |app, ui, lit, act| {
            let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
            ui.painter().rect_filled(rect, R_LEAD, pal().card);
            let pic = rect.with_max_x(rect.left() + picture.x);
            let mut focus = app.card_picture(ui, item, pic, egui::CornerRadius { nw: R_LEAD, sw: R_LEAD, ne: 0, se: 0 }, lit, act);
            let gap = (avail * 0.04).clamp(24.0, 50.0);
            let room = egui::Rect::from_min_max(egui::pos2(pic.right() + gap, rect.top() + 8.0), rect.max - egui::vec2(20.0, 8.0));
            let top = (room.center().y - tall / 2.0).max(room.top());
            let mut text = ui.new_child(egui::UiBuilder::new().max_rect(room.with_min_y(top)).layout(egui::Layout::top_down(egui::Align::Min)));
            text.set_clip_rect(rect.intersect(ui.clip_rect()));
            focus |= app.lead_text(&mut text, item, (avail * 0.03).clamp(22.0, 32.0), act);
            let drawn = text.min_rect().height();
            if (drawn - tall).abs() > 0.5 {
                ui.ctx().data_mut(|d| d.insert_temp(id, drawn));
                ui.ctx().request_discard("the leading clip's text changed height");
                // In case this frame is shown after all.
                ui.ctx().request_repaint();
            }
            focus
        }, act)
    }

    /// What's beside the leading picture. Returns whether a button in it has the keyboard.
    fn lead_text(&mut self, ui: &mut egui::Ui, item: &ClipItem, size: f32, act: &mut ClipActions) -> bool {
        ui.spacing_mut().item_spacing.y = 0.0;
        ui.style_mut().interaction.selectable_labels = false;
        ui.label(strong("Newest clip", 13.0).color(pal().muted));
        ui.add_space(6.0);
        // Two lines at most, then "...".
        let mut job = egui::text::LayoutJob::simple(clip_title(&item.name), Face::Strong.font(size), pal().text, ui.available_width());
        job.wrap.max_rows = 2;
        let name = ui.painter().layout_job(job);
        ui.label(name).on_hover_text(&item.name);
        ui.add_space(4.0);
        self.card_details(ui, item, true, 14.0);
        ui.add_space(12.0);
        no_padding(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                // The star's edge, not its button's, lines up with the text.
                ui.add_space(-5.0);
                self.star_and_menu(ui, item, egui::vec2(30.0, 32.0), act)
            })
            .inner
        })
    }

    /// A clip in the grid: its picture `w` wide, then its name, details, star and menu.
    pub(crate) fn gallery_card(&mut self, ui: &mut egui::Ui, item: &ClipItem, w: f32, act: &mut ClipActions) -> egui::Response {
        self.card_body(ui, item, |app, ui, lit, act| {
            ui.vertical(|ui| {
                ui.set_width(w);
                ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
                let (rect, _) = ui.allocate_exact_size(egui::vec2(w, (w * 9.0 / 16.0).round()), egui::Sense::hover());
                let mut focus = app.card_picture(ui, item, rect, R_PICTURE.into(), lit, act);
                ui.add_space(7.0);
                ui.horizontal_top(|ui| {
                    ui.add_space(2.0);
                    const BUTTON: egui::Vec2 = egui::vec2(26.0, 32.0);
                    let text = ui.available_width() - 2.0 * BUTTON.x - 6.0;
                    ui.allocate_ui_with_layout(egui::vec2(text, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                        ui.set_width(text);
                        ui.style_mut().interaction.selectable_labels = false;
                        let (face, size, _) = look().clip.title;
                        ui.add(egui::Label::new(RichText::new(clip_title(&item.name)).family(face.family()).size(size).color(pal().text)).truncate()).on_hover_text(&item.name);
                        // The orders without day headings say the day here.
                        app.card_details(ui, item, app.cfg.clip_sort > 1, look().clip.details.1);
                    });
                    ui.add_space(6.0);
                    focus |= no_padding(ui, |ui| ui.horizontal(|ui| app.star_and_menu(ui, item, BUTTON, act)).inner);
                });
                ui.add_space(4.0);
                focus
            })
            .inner
        }, act)
    }

    /// Around either card: whether it's `lit` (pointed at, or something on it has the keyboard, as
    /// of the last frame) for `draw`, which says if it has the keyboard now, and its clicks.
    fn card_body(&mut self, ui: &mut egui::Ui, item: &ClipItem, draw: impl FnOnce(&mut Self, &mut egui::Ui, bool, &mut ClipActions) -> bool, act: &mut ClipActions) -> egui::Response {
        let id = egui::Id::NULL.with(("card lit", &item.path));
        let lit = ui.ctx().data(|d| d.get_temp::<bool>(id)).unwrap_or(false);
        // Clicks only: the picture is what Tab stops at.
        let body = egui::UiBuilder::new().id_salt(("card", &item.path)).sense(egui::Sense::CLICK);
        let shown = ui.scope_builder(body, |ui| draw(self, ui, lit, act));
        self.card_clicks(ui, &item.path, &shown.response, act);
        let now = shown.inner || ui.rect_contains_pointer(shown.response.rect);
        if now != lit {
            ui.ctx().data_mut(|d| d.insert_temp(id, now));
            ui.ctx().request_repaint();
        }
        shown.response
    }

    /// A card's picture: a click plays it, moving across it looks through it, and while the card is
    /// `lit` it's ringed and Trim and Share are on it. Returns whether any of them has the keyboard.
    fn card_picture(&mut self, ui: &mut egui::Ui, item: &ClipItem, rect: egui::Rect, rounding: egui::CornerRadius, lit: bool, act: &mut ClipActions) -> bool {
        let path = &item.path;
        let title = clip_title(&item.name);
        let thumb = ui.interact(rect, ui.scope_id().with("picture"), egui::Sense::click_and_drag());
        // In montage mode, its place in the montage (None while it's not in it).
        let montage = self.montage.as_ref().filter(|_| !item.is_picture).map(|m| m.clips.iter().position(|c| c == path));
        let does = match montage {
            Some(Some(_)) => "Take out of the montage:",
            Some(None) => "Add to the montage:",
            None if item.is_picture => "Open",
            None => "Play",
        };
        thumb.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("{does} {title}")));
        if thumb.gained_focus() {
            thumb.scroll_to_me(None);
        }
        let mut focus = thumb.has_focus();
        self.clip_picture(ui, item, rect, rounding, &thumb, ui.scope_id().with("scrubbed"), montage.is_none());
        let picked = if self.picked.is_empty() { self.selected.as_ref() == Some(path) } else { self.picked.contains(path) };
        if lit || picked || matches!(montage, Some(Some(_))) {
            ui.painter().rect_stroke(rect, rounding, egui::Stroke::new(2.0, accent_light()), egui::StrokeKind::Outside);
        }
        // On the left: Trim and Share come up on the right.
        let mut mark = rect.left_top() + egui::vec2(20.0, 20.0);
        if let Some(at) = montage {
            montage_mark(ui, mark, at);
            mark.x += 30.0;
        }
        if self.picked.len() >= 2 && self.picked.contains(path) {
            tick_mark(ui, mark);
        }
        self.picture_clicks(ui, item, thumb, montage.is_some(), act);
        if lit {
            focus |= self.quick_actions(ui, item, rect, &title, act);
        }
        focus
    }

    /// Trim (Open on a screenshot) and Share at the picture's upper right. The surface under them
    /// takes the pointer, so between them nothing plays, drags out or looks through the clip.
    fn quick_actions(&mut self, ui: &egui::Ui, item: &ClipItem, picture: egui::Rect, title: &str, act: &mut ClipActions) -> bool {
        let share = self.share_way(&item.path, item.bytes);
        let first = if item.is_picture { (strokes::CLIPS, "Open", "Opens the picture") } else { (strokes::CUT, "Trim", "Cut the clip shorter, or keep a few parts") };
        let second = match &share {
            ShareWay::Copy(link) => Some((strokes::SHARE, "Copy link", link.as_str())),
            ShareWay::Upload => Some((strokes::SHARE, "Share", SHARE_HINT)),
            // Its progress is under the name.
            ShareWay::Busy(_) | ShareWay::TooBig => None,
        };
        let buttons = [Some(first), second].map(|b| b.map(|(glyph, text, hint)| (glyph, text, hint, ui.painter().layout_no_wrap(text.into(), Face::Strong.font(12.0), Color32::WHITE))));
        let width = |galley: &egui::Galley| galley.size().x + 36.0;
        let all: f32 = buttons.iter().flatten().map(|b| width(&b.3)).sum();
        let corner = picture.right_top() + egui::vec2(-8.0, 8.0);
        let surface = egui::Rect::from_min_max(corner - egui::vec2(all, 0.0), corner + egui::vec2(0.0, 32.0));
        ui.interact(surface, ui.scope_id().with("quick surface"), egui::Sense::CLICK | egui::Sense::DRAG);
        ui.painter().rect_filled(surface, R_SMALL, QUICK);
        let (mut x, mut focus) = (surface.left(), false);
        for (i, (glyph, text, hint, galley)) in buttons.into_iter().flatten().enumerate() {
            let rect = egui::Rect::from_min_size(egui::pos2(x, surface.top()), egui::vec2(width(&galley), 32.0));
            x = rect.right();
            let r = quick_button(ui, rect, glyph, galley, &format!("{text} {title}")).on_hover_text(hint);
            focus |= r.has_focus();
            if r.clicked() {
                match &share {
                    _ if i == 0 && item.is_picture => clips::open(&item.path, false),
                    _ if i == 0 => act.trim = Some(item.path.clone()),
                    ShareWay::Copy(link) => self.copy_link(ui.ctx(), link.clone()),
                    _ => self.confirm_upload = Some(item.path.clone()),
                }
            }
        }
        focus
    }

    /// The line under a card's name (with the day if `dated`, or how its export or upload is going),
    /// then its note and tags.
    fn card_details(&mut self, ui: &mut egui::Ui, item: &ClipItem, dated: bool, size: f32) {
        let path = &item.path;
        let details = |text: String, color| egui::Label::new(RichText::new(text).family(look().clip.details.0.family()).size(size).color(color)).truncate();
        if !self.job_lines(ui, path, item.bytes, |ui, text, color| _ = ui.add(details(text.into(), color))) {
            let day = if dated { format!("{} · ", clips::day_label(item.modified)) } else { String::new() };
            ui.add(details(format!("{day}{} · {}", clips::time_label(item.modified), clips::size(item.bytes)), pal().muted));
        }
        if self.noting.as_ref().is_some_and(|(p, _)| p == path) {
            ui.add_space(4.0);
            self.note_field(ui);
        } else if let Some(note) = &item.note {
            ui.add_space(2.0);
            ui.add(egui::Label::new(RichText::new(note).small().color(pal().text)).truncate()).on_hover_text(note);
        }
        if !item.tags.is_empty() {
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| tag_pills(ui, &item.tags));
        }
    }

    /// The star and the menu, each in a box `side` big. Returns whether one has the keyboard.
    fn star_and_menu(&mut self, ui: &mut egui::Ui, item: &ClipItem, side: egui::Vec2, act: &mut ClipActions) -> bool {
        let title = clip_title(&item.name);
        let (glyph, color, does, hint) = if item.favorite {
            (strokes::STAR_FILLED, accent_light(), "Unstar", "Starred. Click to unstar.")
        } else {
            (strokes::STAR, pal().muted, "Star", "Star it: safe from auto-cleanup, and listed under Starred")
        };
        let star = named(ui.add(line_icon(glyph, side, color)), &format!("{does} {title}")).on_hover_text(hint);
        if star.clicked() {
            act.star = Some(item.path.clone());
        }
        let (more, _) = egui::containers::menu::MenuButton::from_button(line_icon(strokes::MORE, side, pal().muted)).ui(ui, |ui| {
            menu_look(ui);
            self.clip_menu(ui, item, act);
        });
        let more = named(more, &format!("More for {title}")).on_hover_text("More: rename, tags, export, delete");
        star.has_focus() || more.has_focus()
    }
}
