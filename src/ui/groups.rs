//! What the settings pages, setup and Help are built from: titled groups of rows. In the default
//! look a group is a panel of rows with thin lines between them, each setting's name on the left
//! and its control on the right. In Retro it's a card with a tape label (see `widgets::card`), its
//! rows laid out as ever. Pages say what's in a group; how it looks is decided here.

use crate::ui::{strokes, top_bar};
use crate::*;

/// The settings are in groups of rows rather than cards.
pub(crate) fn grouped() -> bool {
    look().pages == Pages::Gallery
}

/// How wide a settings page's column is.
pub(crate) const COLUMN: f32 = 740.0;

/// Between a row's name and its control.
const GAP: f32 = 12.0;

/// Room above and under what's in a group but isn't a row.
const PAD: f32 = 12.0;

fn row_height(ui: &egui::Ui) -> f32 {
    if top_bar::compact(ui.ctx()) { 42.0 } else { 44.0 }
}

/// In the default look, the text box being typed in gets an edge in the accent, and text picked in
/// it the wash of a picked row: egui draws that edge in the color of text on the accent, white,
/// which vanishes on a light panel.
pub(crate) fn field_look(ui: &mut egui::Ui) {
    if grouped() {
        let (wash, on_wash) = picked_row();
        ui.visuals_mut().selection = egui::style::Selection { bg_fill: wash, stroke: egui::Stroke::new(1.5, on_wash) };
    }
}

/// A text box outside the settings pages and dialogs, with `field_look`.
pub(crate) fn field(ui: &mut egui::Ui, edit: egui::TextEdit) -> egui::Response {
    let before = ui.visuals().selection;
    field_look(ui);
    let r = ui.add(edit);
    ui.visuals_mut().selection = before;
    r
}

/// The page's text, for everything added to `ui` after this: slightly smaller in a small window.
pub(crate) fn page_text(ui: &mut egui::Ui) {
    field_look(ui);
    if grouped() && top_bar::compact(ui.ctx()) {
        for style in [egui::TextStyle::Body, egui::TextStyle::Button] {
            ui.style_mut().text_styles.insert(style, egui::FontId::proportional(13.0));
        }
    }
}

/// A titled group of settings (or readings), or a card.
pub(crate) fn group(ui: &mut egui::Ui, title: &str, body: impl FnOnce(&mut egui::Ui)) {
    if !grouped() {
        return card(ui, title, body);
    }
    if !title.is_empty() {
        ui.label(heading(title, look().card_title).color(pal().text));
    }
    let side = if top_bar::compact(ui.ctx()) { 12 } else { 16 };
    egui::Frame::new().fill(pal().card).corner_radius(look().card_radius).inner_margin(egui::Margin::symmetric(side, 0)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 0.0;
        // Ids of its own, for what its rows remember.
        ui.push_id(title, body);
    });
    ui.add_space(6.0);
}

/// The title of a group that's called what the page's picked segment already says: cards have it,
/// groups go without.
pub(crate) fn said_above(title: &str) -> &str {
    if grouped() { "" } else { title }
}

/// Parts (see `part`) that belong together: one group with a row for each, or a card for each.
pub(crate) fn parts(ui: &mut egui::Ui, body: impl FnOnce(&mut egui::Ui)) {
    if grouped() { group(ui, "", body) } else { body(ui) }
}

/// One of `parts`: a row, or a card, called `title`.
pub(crate) fn part(ui: &mut egui::Ui, title: &str, body: impl FnOnce(&mut egui::Ui)) {
    if grouped() { row(ui, title, body) } else { card(ui, title, body) }
}

/// Nothing is in this group yet.
fn first(ui: &egui::Ui) -> bool {
    ui.min_rect().height() < 1.0
}

/// The thin line between a group's rows, above every one but the first.
fn hairline(ui: &egui::Ui) {
    if !first(ui) {
        let at = ui.available_rect_before_wrap();
        ui.painter().hline(at.x_range(), at.top(), egui::Stroke::new(1.0, pal().border));
    }
}

/// Anything in a group that isn't a row, with room around it. In a card it's added as it is.
pub(crate) fn block<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    if !grouped() {
        return add(ui);
    }
    hairline(ui);
    ui.add_space(PAD);
    let r = ui
        .scope(|ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            add(ui)
        })
        .inner;
    ui.add_space(PAD);
    r
}

/// A line of text about the row above it: a warning, a status or what it comes to.
pub(crate) fn note(ui: &mut egui::Ui, text: RichText) -> egui::Response {
    if !grouped() {
        return ui.label(text);
    }
    // Up under its row's name, as a row has room to spare there.
    ui.add_space(if first(ui) { PAD } else { -6.0 });
    let r = ui.label(text);
    ui.add_space(PAD);
    r
}

/// A row in a group: `label` on the left, wrapped when it's long, then `control` at the right edge
/// (or left of `slot`, `slot_width` wide). The row grows with either.
///
/// `control` adds one widget, or a layout with several.
///
/// How big `control` comes out is only known once it's drawn, so it's put where its size last time
/// says, and a frame where that was wrong is drawn again before it's shown.
pub(crate) fn group_row<R>(ui: &mut egui::Ui, label: egui::WidgetText, control: impl FnOnce(&mut egui::Ui) -> R, slot_width: f32, slot: impl FnOnce(&mut egui::Ui)) -> R {
    hairline(ui);
    let at = ui.available_rect_before_wrap();
    let slot_left = at.right() - slot_width;
    let right = if slot_width > 0.0 { slot_left - 4.0 } else { slot_left };
    // Not by its name: a group may have two rows with one (hardware that both plays and records).
    let id = ui.next_auto_id().with("group row");
    let last = ui.ctx().data(|d| d.get_temp::<egui::Vec2>(id));

    let one_line = label.clone().into_galley(ui, Some(egui::TextWrapMode::Extend), f32::INFINITY, egui::TextStyle::Body).size().x;
    // A long name gives way to its control down to a third of the row, then the control wraps.
    let most = (right - at.left() - GAP - one_line.min(at.width() * 0.34)).floor();
    let size = last.unwrap_or(egui::vec2(most, H));
    let name_width = if one_line > 0.0 { (right - size.x.min(most) - GAP - at.left()).max(0.0) } else { 0.0 };
    let name = label.clone().into_galley(ui, Some(egui::TextWrapMode::Wrap), name_width, egui::TextStyle::Body).size().y;
    let height = row_height(ui).max(size.y + 12.0).max(name + 20.0).round();

    if one_line > 0.0 {
        let rect = egui::Rect::from_min_size(egui::pos2(at.left(), at.top() + ((height - name) / 2.0).round()), egui::vec2(name_width, name));
        ui.new_child(egui::UiBuilder::new().max_rect(rect)).add(egui::Label::new(label).wrap());
    }
    // As wide as it may get, whatever it needed last time, so it wraps the same way every time.
    let corner = egui::pos2(right - size.x.min(most), at.top() + ((height - size.y) / 2.0).round());
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(egui::Rect::from_min_size(corner, egui::vec2(most, size.y))));
    let r = control(&mut child);
    let now = child.min_rect().size().ceil();
    if last != Some(now) {
        ui.ctx().data_mut(|d| d.insert_temp(id, now));
        ui.ctx().request_discard("a settings row's control changed size");
        // In case this frame is shown after all.
        ui.ctx().request_repaint();
    }
    if slot_width > 0.0 {
        let rect = egui::Rect::from_min_max(egui::pos2(slot_left, at.top()), egui::pos2(at.right(), at.top() + height));
        slot(&mut ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(egui::Layout::right_to_left(egui::Align::Center))));
    }
    ui.allocate_rect(egui::Rect::from_min_size(at.min, egui::vec2(at.width(), height)), egui::Sense::hover());
    r
}

/// An on/off setting: a row with a switch, all of it a click target, or a checkbox.
pub(crate) fn setting(ui: &mut egui::Ui, on: &mut bool, text: &str) -> egui::Response {
    setting_enabled(ui, true, on, text)
}

/// `setting`, greyed and not to be clicked unless `enabled`.
pub(crate) fn setting_enabled(ui: &mut egui::Ui, enabled: bool, on: &mut bool, text: &str) -> egui::Response {
    if !grouped() {
        return ui.add_enabled(enabled, egui::Checkbox::new(on, text));
    }
    hairline(ui);
    ui.add_enabled_ui(enabled, |ui| {
        let (width, switch) = (ui.available_width(), look().switch.size);
        // What's in brackets is an aside.
        let font = egui::TextStyle::Body.resolve(ui.style());
        let (name, aside) = text.find(" (").map_or((text, ""), |i| text.split_at(i));
        let mut job = egui::text::LayoutJob::default();
        job.append(name, 0.0, egui::TextFormat::simple(font.clone(), pal().text));
        job.append(aside, 0.0, egui::TextFormat::simple(font, pal().muted));
        job.wrap.max_width = width - switch.x - GAP;
        let galley = ui.painter().layout_job(job);
        let height = row_height(ui).max(galley.size().y + 20.0).round();
        let (rect, mut r) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::click());
        if r.clicked() {
            *on = !*on;
            r.mark_changed();
        }
        r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Switch, enabled, *on, text));
        ui.painter().galley(egui::pos2(rect.left(), rect.center().y - galley.size().y / 2.0), galley, pal().text);
        let track = egui::Rect::from_center_size(egui::pos2(rect.right() - switch.x / 2.0, rect.center().y), switch);
        paint_switch(ui, track, &r, *on);
        if r.hovered() && enabled {
            ui.painter().rect_stroke(track.expand(1.0), switch.y / 2.0 + 1.0, egui::Stroke::new(1.5, pal().outline), egui::StrokeKind::Outside);
        }
        r
    })
    .inner
}

/// A checkbox where several can be ticked in one row, or with a name but no `text` in a table.
/// Ticked, it's filled with the accent in the default look.
pub(crate) fn tick(ui: &mut egui::Ui, on: &mut bool, text: &str) -> egui::Response {
    if !grouped() {
        return if text.is_empty() { ui.add(egui::Checkbox::without_text(on)) } else { ui.checkbox(on, text) };
    }
    // Not in a scope: it wouldn't go to the next line of a wrapped row.
    let before = ui.style().clone();
    let ticked = *on;
    for w in {
        let w = &mut ui.visuals_mut().widgets;
        [&mut w.inactive, &mut w.hovered, &mut w.active]
    } {
        w.corner_radius = 4.into();
        w.expansion = 0.0;
        w.bg_fill = if ticked { accent() } else { Color32::TRANSPARENT };
        w.fg_stroke = egui::Stroke::new(2.0, on_accent());
        w.bg_stroke.color = if ticked { accent_edge() } else { pal().outline };
    }
    ui.spacing_mut().icon_width = 16.0;
    ui.spacing_mut().icon_width_inner = 9.0;
    let r = if text.is_empty() { ui.add(egui::Checkbox::without_text(on)) } else { ui.checkbox(on, RichText::new(text).color(pal().text)) };
    ui.set_style(before);
    r
}

/// What a `Ui` holding one control's segments is marked with (see `choices`).
const SEGMENTS: &str = "segments";

/// The chips in `ui` are segments of one control.
pub(crate) fn in_segments(ui: &egui::Ui) -> bool {
    ui.stack().iter().any(|s| s.tags().contains(SEGMENTS))
}

/// A few short choices, one of them picked: `add` adds a `chip` for each. In groups they're the
/// segments of one control.
pub(crate) fn choices<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    if !grouped() {
        return ui.horizontal_wrapped(add).inner;
    }
    let marked = egui::UiBuilder::new().ui_stack_info(egui::UiStackInfo::default().with_tag(SEGMENTS)).layout(egui::Layout::top_down(egui::Align::Min));
    egui::Frame::new()
        .stroke(egui::Stroke::new(1.0, pal().outline))
        .corner_radius(10)
        .inner_margin(2)
        .show(ui, |ui| {
            ui.scope_builder(marked, |ui| {
                let side = if top_bar::compact(ui.ctx()) { 7.0 } else { 10.0 };
                let s = ui.spacing_mut();
                (s.item_spacing, s.button_padding, s.interact_size.y) = (egui::vec2(2.0, 2.0), egui::vec2(side, 3.0), 26.0);
                ui.horizontal_wrapped(add).inner
            })
            .inner
        })
        .inner
}

/// One of a control's segments, filled with the accent while picked.
pub(crate) fn segment(ui: &mut egui::Ui, picked: bool, text: &str) -> egui::Response {
    let words = strong(text, 13.0).color(if picked { on_accent() } else { pal().text });
    let button = egui::Button::new(words).corner_radius(7).min_size(egui::vec2(0.0, 26.0));
    let button = if picked { button.fill(accent()).stroke(egui::Stroke::new(1.0, accent_edge())) } else { button.stroke(egui::Stroke::NONE).frame_when_inactive(false) };
    let r = ui.add(button);
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, r.enabled(), picked, text));
    r
}

/// A dropdown showing `text`, at least `width` wide (in groups: as wide as its text needs, up to
/// `width`), its list filled by `content`. `name` is what it's called to screen readers.
pub(crate) fn dropdown(ui: &mut egui::Ui, id: egui::Id, name: &str, text: impl Into<String>, width: f32, content: impl FnOnce(&mut egui::Ui)) -> egui::Response {
    let (text, width) = (text.into(), width.min(ui.available_width()));
    if !grouped() {
        return said(egui::ComboBox::from_id_salt(id).selected_text(text).width(width).show_ui(ui, content).response, name);
    }
    let r = ui
        .scope(|ui| {
            ui.set_max_width(width);
            ui.spacing_mut().interact_size.y = 32.0;
            for (state, fill) in {
                let w = &mut ui.visuals_mut().widgets;
                [(&mut w.inactive, pal().card), (&mut w.hovered, pal().border), (&mut w.active, pal().raised), (&mut w.open, pal().raised)]
            } {
                (state.weak_bg_fill, state.bg_fill, state.expansion) = (fill, fill, 0.0);
                state.bg_stroke.color = pal().outline;
            }
            egui::ComboBox::from_id_salt(id)
                .selected_text(strong(&text, 13.0).color(pal().text))
                .width(width.min(204.0))
                .truncate()
                .icon(|ui, rect, _, _| strokes::paint(ui.painter(), rect.center(), 16.0, strokes::DOWN, pal().text))
                .show_ui(ui, |ui| {
                    menu_look(ui);
                    content(ui);
                })
                .response
        })
        .inner;
    r.widget_info(|| egui::WidgetInfo { label: Some(name.into()), current_text_value: Some(text.clone()), ..egui::WidgetInfo::labeled(egui::Role::ComboBox, r.enabled(), name) });
    r
}
