//! The default look's frame around the pages: the bar across the top with the recorder's controls,
//! a line under it for what needs a look, and the sidebar, which can be closed.

use crate::ui::strokes;
use crate::*;

const BAR: f32 = 62.0;

/// How long the sidebar takes to open or close.
const SLIDE: f32 = 0.16;

/// A window this small gets tighter spacing.
pub(crate) fn compact(ctx: &egui::Context) -> bool {
    let size = ctx.content_rect().size();
    size.x <= 990.0 || size.y <= 665.0
}

/// The space left and right of a page, and above it.
pub(crate) fn page_insets(ctx: &egui::Context) -> (i8, i8) {
    match look().shell {
        Shell::Shelf(_) => (28, 22),
        Shell::TopBar if compact(ctx) => (18, 14),
        Shell::TopBar => (26, 18),
    }
}

/// Windows' "Animation effects" setting.
fn windows_animates() -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW};
    let mut on = windows::core::BOOL(1);
    let _ = unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, Some((&raw mut on).cast()), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) };
    on.as_bool()
}

/// What's in front of a sidebar row's name.
enum Mark {
    Icon(strokes::Glyph),
    Cover(egui::TextureHandle),
}

/// A label in `rect`, on its middle line, cut with "..." when it's too long. It takes no room in
/// `ui`: the rect is already the caller's.
fn label_in(ui: &mut egui::Ui, rect: egui::Rect, text: RichText) {
    let mut line = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(egui::Layout::left_to_right(egui::Align::Center)));
    line.add(egui::Label::new(text).truncate().selectable(false));
}

/// A square button in the bar with just an icon; `name` is what it's called to screen readers.
fn bar_icon(ui: &mut egui::Ui, glyph: strokes::Glyph, size: f32, color: Color32, name: &str) -> egui::Response {
    let (rect, r) = ui.allocate_exact_size(egui::vec2(32.0, 32.0), egui::Sense::click());
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
    if r.hovered() {
        ui.painter().rect_filled(rect, R_SMALL, if r.is_pointer_button_down_on() { pal().raised } else { pal().border });
    }
    strokes::paint(ui.painter(), rect.center(), size, glyph, color);
    r.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A menu in the bar, there while the sidebar is closed. Returns whether it's open.
fn bar_menu(ui: &mut egui::Ui, name: &str, content: impl FnOnce(&mut egui::Ui)) -> bool {
    let down = egui::Atom::paint(egui::vec2(14.0, 14.0), |ui, a| strokes::paint(ui.painter(), a.rect.center(), 16.0, strokes::DOWN, pal().text));
    let button = egui::Button::new((strong(name, 14.0).color(pal().text), down)).min_size(egui::vec2(0.0, 32.0)).frame_when_inactive(false);
    ui.spacing_mut().button_padding.x = 7.0;
    let (r, _) = egui::containers::menu::MenuButton::from_button(button).ui(ui, |ui| {
        menu_look(ui);
        // A long list of games scrolls inside the window.
        let height = ui.ctx().content_rect().height() - BAR - 40.0;
        egui::ScrollArea::vertical().max_height(height).show(ui, content);
    });
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("{name} menu")));
    egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&r))
}

/// A row in one of the bar's menus.
fn menu_row(ui: &mut egui::Ui, selected: bool, text: &str) -> bool {
    ui.add(egui::Button::selectable(selected, text).min_size(egui::vec2(0.0, 30.0))).clicked()
}

/// A sidebar row: its mark, its name (cut with "...") and maybe a count at the right, on a wash of
/// the accent while it's the page or games shown. `quiet` rows are grey.
fn source_row(ui: &mut egui::Ui, height: f32, mark: Mark, name: &str, count: Option<usize>, selected: bool, quiet: bool) -> egui::Response {
    let (rect, r) = ui.allocate_exact_size(egui::vec2(ui.available_width(), height), egui::Sense::click());
    // Painted below, so say what it is for screen readers (and tests that find it by name).
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, selected, name));
    let (wash, on_wash) = picked_row();
    let color = if selected { on_wash } else if quiet { pal().muted } else { pal().text };
    let p = ui.painter();
    if selected || r.hovered() {
        p.rect_filled(rect, R_SMALL, if selected { wash } else { pal().border });
    }
    let (left, middle) = (rect.left() + 10.0, rect.center().y);
    let mut x = left + 29.0;
    match mark {
        Mark::Icon(glyph) => strokes::paint(p, egui::pos2(left + 9.0, middle), 18.0, glyph, color),
        Mark::Cover(tex) => {
            paint_fill(ui, &tex, egui::Rect::from_center_size(egui::pos2(left + 10.5, middle), egui::vec2(21.0, 21.0)), 5.0);
            x += 3.0;
        }
    }
    let mut right = rect.right() - 10.0;
    if let Some(n) = count {
        let n = p.layout_no_wrap(n.to_string(), egui::FontId::proportional(12.0), pal().muted);
        right -= n.size().x;
        p.galley(egui::pos2(right, middle - n.size().y / 2.0), n, pal().muted);
        right -= 8.0;
    }
    let mut job = egui::text::LayoutJob::simple_singleline(name.into(), if selected { Face::Strong } else { Face::Body }.font(if height < 34.0 { 13.0 } else { 14.0 }), color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(right - x);
    let galley = p.layout_job(job);
    // A little up, so the letters rather than the line's box sit level with the icon.
    p.galley(egui::pos2(x, middle - galley.size().y / 2.0 - 1.0), galley, color);
    r.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn glyph(tab: Tab) -> strokes::Glyph {
    match tab {
        Tab::Clips => strokes::CLIPS,
        Tab::General => strokes::GENERAL,
        Tab::Keybinds => strokes::KEYS,
        Tab::Video => strokes::VIDEO,
        Tab::Audio => strokes::AUDIO,
        Tab::Help => strokes::HELP,
        Tab::WhatsNew => strokes::NEWS,
        Tab::Feedback => strokes::FEEDBACK,
    }
}

impl App {
    /// The bar, the line under it and the sidebar, around what's left for the page. `typing`: a
    /// text box had the keyboard when the frame began.
    pub(crate) fn top_bar(&mut self, ui: &mut egui::Ui, typing: bool) {
        // Not while a key is being set: Ctrl+B may be the key picked, and the hotkey thread takes
        // it a moment before the window sees the same press.
        let capturing = self.capturing.is_some() || self.capture_ended.is_some_and(|t| t.elapsed() < std::time::Duration::from_millis(500));
        let toggle = |e: &egui::Event| matches!(e, egui::Event::Key { key: egui::Key::B, pressed: true, repeat: false, modifiers, .. } if modifiers.matches_exact(egui::Modifiers::COMMAND));
        if !typing && !capturing && !self.dialog_open() && ui.input(|i| i.events.iter().any(toggle)) {
            self.toggle_side();
        }
        let tight = compact(ui.ctx());
        let bar = egui::Frame::new().fill(pal().sidebar).inner_margin(egui::Margin::symmetric(if tight { 16 } else { 22 }, 0));
        let cut = egui::Panel::top("top bar").frame(bar).exact_size(BAR).resizable(false).show(ui, |ui| self.bar(ui, tight)).inner;
        self.notices(ui, cut);
        let time = if self.side_still { 0.0 } else { SLIDE };
        let open = ui.ctx().animate_bool_with_time_and_easing(egui::Id::NULL.with("sidebar"), !self.side_closed, time, egui::emath::easing::cubic_out);
        if open > 0.0 {
            let width: f32 = if tight { 184.0 } else { 208.0 };
            egui::Panel::left("sources").frame(egui::Frame::new().fill(pal().sidebar)).exact_size((width * open).round().max(1.0)).resizable(false).show(ui, |ui| {
                // Laid out at its full width and cut at the panel's edge, so nothing moves about
                // while it slides, and what's cut off can't be clicked.
                let shown = ui.max_rect();
                let pad = if tight { egui::vec2(10.0, 10.0) } else { egui::vec2(12.0, 14.0) };
                let list = egui::Rect::from_min_size(shown.min, egui::vec2(width, shown.height())).shrink2(pad);
                let mut side = ui.new_child(egui::UiBuilder::new().max_rect(list).layout(egui::Layout::top_down(egui::Align::Min)));
                side.set_clip_rect(shown.intersect(ui.clip_rect()));
                self.sources(&mut side, tight);
                ui.allocate_space(ui.available_size());
            });
        }
    }

    /// Opens or closes the sidebar: at once when Windows' animations are off or Reduce effects is on.
    pub(crate) fn toggle_side(&mut self) {
        self.side_closed = !self.side_closed;
        self.side_still = self.cfg.reduce_effects || !windows_animates();
    }

    /// What's in the bar. Returns the status when it didn't fit, for `notices`.
    fn bar(&mut self, ui: &mut egui::Ui, tight: bool) -> Option<String> {
        let gap = if tight { 8.0 } else { 14.0 };
        self.menu_over = false;
        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = gap;
            let name = if self.side_closed { "Open sidebar" } else { "Close sidebar" };
            if bar_icon(ui, strokes::SIDEBAR, 21.0, pal().text, name).on_hover_text(format!("{name} (Ctrl+B)")).clicked() {
                self.toggle_side();
            }
            brand(ui);
            if self.side_closed {
                ui.spacing_mut().item_spacing.x = 2.0;
                let clips = bar_menu(ui, "Clips", |ui| self.clips_menu(ui));
                let settings = bar_menu(ui, "Settings", |ui| self.settings_menu(ui));
                self.menu_over = clips || settings;
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                self.controls(ui, gap + 14.0)
            })
            .inner
        })
        .inner
    }

    /// The bar's right side, from the right: Save clip, the Instant replay switch, what it's doing,
    /// and light or dark mode, `gap` before the rest.
    fn controls(&mut self, ui: &mut egui::Ui, gap: f32) -> Option<String> {
        let (dot, text) = self.replay_words();
        let line = text.lines().next().unwrap_or_default().to_string();
        let measure = |ui: &egui::Ui, text: &str, font| ui.painter().layout_no_wrap(text.into(), font, pal().text).size().x;
        let (name_font, line_font) = (Face::Strong.font(13.0), egui::FontId::proportional(12.0));
        let light = if dot.is_some() { 13.0 } else { 0.0 };
        let wants = measure(ui, "Instant replay", name_font).max(measure(ui, &line, line_font) + light).ceil() + 1.0;
        // The key goes from the button before the status gets too short to read.
        const AFTER_LINE: f32 = 12.0;
        const AFTER_SWITCH: f32 = 22.0;
        let others = 32.0 + gap + AFTER_LINE + look().switch.size.x + AFTER_SWITCH;
        self.save_button(ui, Some(ui.available_width() - others - wants.min(150.0)));
        ui.add_space(AFTER_SWITCH);
        let mut on = self.buffer;
        let r = ui.add_enabled(self.connected, toggle(&mut on));
        r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Switch, self.connected, self.buffer, "Instant replay"));
        if r.on_hover_text("Turn instant replay on or off").changed() {
            let _ = self.cmds.send(Cmd::SetReplay(on));
        }
        ui.add_space(AFTER_LINE);
        let width = wants.min(ui.available_width() - 32.0 - gap).max(0.0);
        let (rect, r) = ui.allocate_exact_size(egui::vec2(width, 38.0), egui::Sense::hover());
        let (top, mut bottom) = rect.split_top_bottom_at_fraction(0.5);
        label_in(ui, top, RichText::new("Instant replay").family(Face::Strong.family()).size(13.0).color(pal().text));
        if let Some(color) = dot {
            ui.painter().circle_filled(egui::pos2(bottom.left() + 4.0, bottom.center().y), 3.5, color);
            bottom.min.x += light;
        }
        label_in(ui, bottom, RichText::new(&line).size(12.0).color(pal().muted));
        r.on_hover_text(self.replay_hint());
        ui.add_space(gap);
        let (name, light) = if self.cfg.light_mode { ("Use dark mode", false) } else { ("Use light mode", true) };
        if bar_icon(ui, strokes::MODE, 18.0, pal().muted, name).on_hover_text(name).clicked() {
            // Kept at once: a Save bar for a button this quick to press again is only in the way.
            self.keep_view(|c| c.light_mode = light);
        }
        (width < wants || line != text).then_some(text)
    }

    /// What instant replay is doing, in a few words, and the light in front of it when it isn't
    /// recording: amber when it's off or paused, red when the recorder isn't running.
    fn replay_words(&self) -> (Option<Color32>, String) {
        let paused = autopause::PAUSED.load(std::sync::atomic::Ordering::Relaxed);
        match (self.connected, self.buffer) {
            (true, true) => (None, format!("Keeping the last {}", mmss(self.saved.buffer_secs))),
            (true, false) if paused => (Some(pal().amber), "Paused: no game open".into()),
            (true, false) => (Some(pal().amber), self.status.clone()),
            _ => (Some(RED), self.status.clone()),
        }
    }

    /// The line under the bar, only while something needs a look: the status in full when the bar
    /// has no room for it (`cut`), a clip to save again, a black one, a key clash, a muted mic, a new
    /// version.
    fn notices(&mut self, ui: &mut egui::Ui, cut: Option<String>) {
        self.check_conflicts();
        let again = self.save_again_left().and_then(save_flow::left_words).is_some();
        let black = self.black_clip.is_some() && self.tab != Tab::Video;
        if cut.is_none() && !again && !black && self.conflicts.is_empty() && !self.mic_muted && self.new_version().is_none() {
            return;
        }
        let frame = egui::Frame::new().fill(pal().bg).inner_margin(egui::Margin::symmetric(page_insets(ui.ctx()).0, 4));
        egui::Panel::top("notices").frame(frame).resizable(false).show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(20.0, 0.0);
                self.save_again_line(ui);
                self.black_line(ui);
                self.clash_line(ui);
                self.mic_line(ui);
                self.version_line(ui);
                if let Some(text) = cut {
                    ui.label(RichText::new(text).small().color(pal().muted));
                }
            });
        });
    }

    /// Shows the clips of `view`, from the sidebar or its menu.
    fn show_clips(&mut self, view: ClipsView) {
        self.tab = Tab::Clips;
        self.player = None;
        self.view = view;
    }

    /// The games with clips, played last first, then Not sorted (only beside real games: on its own
    /// it's the same as every clip).
    fn side_views(&self) -> Vec<(ClipsView, String, usize)> {
        let games = self.clip_games.iter();
        let sorted = games.clone().any(|g| g.name.is_some());
        let named = games.clone().filter_map(|g| g.name.clone().map(|n| (ClipsView::Game(Some(n.clone())), n, g.count)));
        named.chain(games.filter(|g| g.name.is_none() && sorted).map(|g| (ClipsView::Game(None), "Not sorted".into(), g.count))).collect()
    }

    /// Whether `view` is the one on screen. A tag or the archive counts as Clips; an open clip as
    /// none, so its row takes you back.
    fn showing(&self, view: &ClipsView) -> bool {
        let other = !matches!(self.view, ClipsView::Starred | ClipsView::Game(_));
        self.tab == Tab::Clips && !self.clip_open() && (self.view == *view || (*view == ClipsView::All && other))
    }

    fn clips_menu(&mut self, ui: &mut egui::Ui) {
        let views = [(ClipsView::All, "Clips".into(), 0), (ClipsView::Starred, "Starred".into(), 0)].into_iter().chain(self.side_views());
        for (view, name, _) in views {
            if menu_row(ui, self.showing(&view), &name) {
                self.show_clips(view);
            }
        }
    }

    fn settings_menu(&mut self, ui: &mut egui::Ui) {
        for tab in Tab::SETTINGS.into_iter().chain(Tab::LINKS) {
            if tab == Tab::LINKS[0] {
                ui.separator();
            }
            if menu_row(ui, self.tab == tab, tab.name()) {
                self.tab = tab;
            }
        }
    }

    /// The sidebar: Clips and Starred, the games (only they scroll), the settings pages, and Help,
    /// What's new and Feedback at the bottom.
    fn sources(&mut self, ui: &mut egui::Ui, tight: bool) {
        ui.spacing_mut().item_spacing.y = 0.0;
        let (row, above) = if tight { (31.0, 10.0) } else { (34.0, 14.0) };
        let heading = |ui: &mut egui::Ui, text: &str| {
            let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), above + 21.0), egui::Sense::hover());
            let line = egui::Rect::from_min_max(rect.min + egui::vec2(look().side_heading.indent, above), egui::pos2(rect.right(), rect.bottom() - 5.0));
            label_in(ui, line, RichText::new(text).family(Face::Strong.family()).size(look().side_heading.size).color(pal().muted));
        };
        for (view, mark, name, hint) in [(ClipsView::All, strokes::CLIPS, "Clips", "Shows every clip"), (ClipsView::Starred, strokes::STAR, "Starred", "Only your starred clips")] {
            if source_row(ui, row, Mark::Icon(mark), name, None, self.showing(&view), false).on_hover_text(hint).clicked() {
                self.show_clips(view);
            }
        }
        let games = self.side_views();
        // The support rows, with the line over them.
        let support = Tab::LINKS.len() as f32 * row + 9.0;
        let settings = above + 21.0 + Tab::SETTINGS.len() as f32 * row;
        let room = ui.available_height() - support - settings - above - 21.0;
        if !games.is_empty() && room >= row {
            heading(ui, "Games");
            egui::ScrollArea::vertical().id_salt("side games").auto_shrink([false, true]).max_height(room).min_scrolled_height(row).show(ui, |ui| {
                for (view, name, n) in games {
                    // Its cover is read only once its row is in sight.
                    let seen = ui.is_rect_visible(egui::Rect::from_min_size(ui.cursor().min, egui::vec2(ui.available_width(), row)));
                    let cover = if let (true, ClipsView::Game(Some(game))) = (seen, &view) { self.cover(ui.ctx(), game).map(|c| c.small.clone()) } else { None };
                    let r = source_row(ui, row, cover.map_or(Mark::Icon(strokes::CLIPS), Mark::Cover), &name, Some(n), self.showing(&view), false);
                    let hint = if view == ClipsView::Game(None) { "Shows the clips that aren't in a game's folder".into() } else { format!("{name}: shows this game's clips") };
                    if r.on_hover_text(hint).clicked() {
                        self.show_clips(view);
                    }
                }
            });
        }
        heading(ui, "Settings");
        for tab in Tab::SETTINGS {
            self.page_row(ui, row, tab, false);
        }
        ui.add_space((ui.available_height() - support).max(0.0));
        let (line, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 9.0), egui::Sense::hover());
        ui.painter().hline(line.x_range(), line.top() + 0.5, egui::Stroke::new(1.0, pal().border));
        for tab in Tab::LINKS {
            self.page_row(ui, row, tab, true);
        }
    }

    fn page_row(&mut self, ui: &mut egui::Ui, height: f32, tab: Tab, quiet: bool) {
        let (name, _, _, hint) = tab.info();
        if source_row(ui, height, Mark::Icon(glyph(tab)), name, None, self.tab == tab, quiet).on_hover_text(hint).clicked() {
            self.tab = tab;
        }
    }
}
