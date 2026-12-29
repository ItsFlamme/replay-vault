//! Colors, the palette, fonts and the page backdrop: what changes for look reasons only.

use crate::*;

/// Accent colors: name, main, light (text and marks), dim (pressed fills). Each main takes white
/// text at 4.5:1 or better, and it or its rim (`accent_edge`) stands out 3:1 from the pages in both modes.
pub(crate) const ACCENTS: [(&str, Color32, Color32, Color32); 6] = [
    ("Purple", Color32::from_rgb(132, 72, 240), Color32::from_rgb(178, 136, 255), Color32::from_rgb(64, 38, 112)),
    ("Blue", Color32::from_rgb(48, 110, 226), Color32::from_rgb(124, 172, 255), Color32::from_rgb(28, 58, 112)),
    ("Green", Color32::from_rgb(28, 133, 76), Color32::from_rgb(110, 216, 150), Color32::from_rgb(20, 78, 48)),
    ("Orange", Color32::from_rgb(183, 91, 23), Color32::from_rgb(255, 170, 100), Color32::from_rgb(108, 54, 18)),
    ("Pink", Color32::from_rgb(204, 57, 136), Color32::from_rgb(255, 132, 196), Color32::from_rgb(104, 30, 72)),
    ("Red", Color32::from_rgb(214, 54, 54), Color32::from_rgb(255, 122, 122), Color32::from_rgb(102, 28, 28)),
];

/// The `accent` setting for "Custom": the color in `custom_accent`.
pub(crate) const CUSTOM_ACCENT: u8 = ACCENTS.len() as u8;

/// The accent in use (an index into ACCENTS, or CUSTOM_ACCENT), set from the settings every frame.
#[cfg(not(test))]
pub(crate) static ACCENT: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

/// The custom accent as 0xRRGGBB, set from the settings every frame.
#[cfg(not(test))]
pub(crate) static CUSTOM: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0x8448F0);

/// Light mode and the Retro theme (Dark and Minimalist when off), set from the settings every frame.
#[cfg(not(test))]
pub(crate) static LIGHT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[cfg(not(test))]
pub(crate) static RETRO: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// "Reduce effects" is off, set every frame. The look says whether it has effects at all.
#[cfg(not(test))]
pub(crate) static EFFECTS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[cfg(test)]
pub(crate) use per_thread::{ACCENT, CUSTOM, EFFECTS, LIGHT, RETRO};

/// The same settings, one set per thread: tests run side by side, each on its own thread, and one
/// drawing Retro mustn't turn another's frame Retro halfway through. The app sets and reads them
/// on its UI thread only, so there they stay plain statics.
#[cfg(test)]
mod per_thread {
    use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering};

    pub(crate) struct PerThread<T: 'static>(&'static std::thread::LocalKey<T>);

    macro_rules! load_store {
        ($atomic:ty, $value:ty) => {
            impl PerThread<$atomic> {
                pub(crate) fn load(&self, order: Ordering) -> $value {
                    self.0.with(|a| a.load(order))
                }
                pub(crate) fn store(&self, value: $value, order: Ordering) {
                    self.0.with(|a| a.store(value, order));
                }
            }
        };
    }
    load_store!(AtomicU8, u8);
    load_store!(AtomicU32, u32);
    load_store!(AtomicBool, bool);

    thread_local! {
        static ACCENT_HERE: AtomicU8 = const { AtomicU8::new(0) };
        static CUSTOM_HERE: AtomicU32 = const { AtomicU32::new(0x8448F0) };
        static LIGHT_HERE: AtomicBool = const { AtomicBool::new(false) };
        static RETRO_HERE: AtomicBool = const { AtomicBool::new(false) };
        static EFFECTS_HERE: AtomicBool = const { AtomicBool::new(false) };
    }
    pub(crate) static ACCENT: PerThread<AtomicU8> = PerThread(&ACCENT_HERE);
    pub(crate) static CUSTOM: PerThread<AtomicU32> = PerThread(&CUSTOM_HERE);
    pub(crate) static LIGHT: PerThread<AtomicBool> = PerThread(&LIGHT_HERE);
    pub(crate) static RETRO: PerThread<AtomicBool> = PerThread(&RETRO_HERE);
    pub(crate) static EFFECTS: PerThread<AtomicBool> = PerThread(&EFFECTS_HERE);
}

/// The look's scanlines, grain and glows are on: it has them, and "Reduce effects" is off.
pub(crate) fn effects() -> bool {
    look().effects && EFFECTS.load(std::sync::atomic::Ordering::Relaxed)
}

/// A typeface by role: body text, its semibold (headings, names, buttons), its bold (the app's name
/// and page titles), the VCR on-screen display, or the tape marker.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Face {
    Body,
    Strong,
    Bold,
    Osd,
    Marker,
}

impl Face {
    pub(crate) fn family(self) -> egui::FontFamily {
        match self {
            Face::Body => egui::FontFamily::Proportional,
            Face::Strong => egui::FontFamily::Name("strong".into()),
            Face::Bold => egui::FontFamily::Name("bold".into()),
            Face::Osd => egui::FontFamily::Name("osd".into()),
            Face::Marker => egui::FontFamily::Name("marker".into()),
        }
    }

    pub(crate) fn font(self, size: f32) -> egui::FontId {
        egui::FontId::new(size, self.family())
    }
}

/// Text in a face, at `scale` times the size a caller asks for (rounded), so one call reads right
/// in a face that runs small (VT323) and one that doesn't.
#[derive(Clone, Copy)]
pub(crate) struct Type {
    pub(crate) face: Face,
    pub(crate) scale: f32,
}

impl Type {
    pub(crate) fn size(self, size: f32) -> f32 {
        (size * self.scale).round()
    }

    pub(crate) fn text(self, text: impl Into<String>, size: f32) -> RichText {
        RichText::new(text).family(self.face.family()).size(self.size(size))
    }
}

/// How buttons stand: flat, or chunky remote-control keys with these corners on a dark lip they
/// sink onto while pressed (main buttons on a darker accent).
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Button {
    Flat,
    Chunky { lip: f32, radius: u8 },
}

/// How choice chips look: a quiet keycap ringed in the accent when picked, or a remote-control key
/// with these corners on a dark lip, filled with the accent when picked.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Chip {
    Ring,
    Key { lip: f32, radius: u8 },
}

/// What a keycap is filled with: a raised surface, or a VCR remote's dark button.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum KeyFill {
    Raised,
    Remote,
}

/// Keys drawn as keycaps: their fill, corners, the edge under them, whether the key button around
/// them keeps its frame (without, the caps are the button), and their type, size and capitals.
#[derive(Clone, Copy)]
pub(crate) struct Keycap {
    pub(crate) fill: KeyFill,
    pub(crate) radius: u8,
    pub(crate) depth: f32,
    pub(crate) framed: bool,
    pub(crate) face: Face,
    pub(crate) size: f32,
    pub(crate) caps: bool,
}

/// Short text on keys: chips, the Clips page's buttons, settings slots (Clear, Set, Not set). Its
/// type, size, capitals and letter spacing.
#[derive(Clone, Copy)]
pub(crate) struct KeyText {
    pub(crate) face: Face,
    pub(crate) size: f32,
    pub(crate) caps: bool,
    pub(crate) spacing: f32,
}

/// Headings on settings cards, dialog titles and the trim's parts: plain text, or a cream tape
/// label with a color stripe.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Labels {
    Plain,
    Tape,
}

/// A clip's card in the grid.
#[derive(Clone, Copy)]
pub(crate) struct ClipCard {
    /// PLAY and the length on the picture in the VCR font (no dark tag behind the length).
    pub(crate) osd: bool,
    /// The dark lip under the card, and the game's color stripe under the picture (0: none).
    pub(crate) lip: f32,
    pub(crate) stripe: f32,
    /// The title's type, size and capitals, and the details line's type and size.
    pub(crate) title: (Face, f32, bool),
    pub(crate) details: (Face, f32),
}

/// Which typefaces `Face::Body`, `Strong` and `Bold` are: the site's Atkinson Hyperlegible, or
/// Windows' own Segoe UI.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Fonts {
    Site,
    Windows,
}

/// The logo beside the app's name: the site's painted play button, or the app's own picture.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Logo {
    Play,
    Picture,
}

/// An on/off switch: its size, its knob's radius, and what the track is while off (raised with an
/// outline, or filled with the outline's color).
#[derive(Clone, Copy)]
pub(crate) struct Switch {
    pub(crate) size: egui::Vec2,
    pub(crate) knob: f32,
    pub(crate) filled: bool,
}

/// Where the page links and the recorder's controls are: a shelf of tapes down the left with the
/// status box under it, or a bar across the top with a list on the left that can be closed (see
/// `ui::top_bar`).
pub(crate) enum Shell {
    Shelf(Shelf),
    TopBar,
}

/// The shelf's type and spacing.
pub(crate) struct Shelf {
    /// The usual spacing, and a tighter one for a window too short for it (see `App::sidebar`).
    pub(crate) normal: NavSpacing,
    pub(crate) compact: NavSpacing,
    /// The status box's line ("REC, LAST 5:00", or why it isn't recording): its face and size.
    pub(crate) status: (Face, f32),
    pub(crate) status_radius: u8,
    /// The game rows under Clips: their face and size.
    pub(crate) row: (Face, f32),
    /// The small links (Help, What's new, Feedback): face, size, capitals.
    pub(crate) links: (Face, f32, bool),
}

/// The space above and under the app's name, a page link's height, the gap between links (None:
/// the usual item spacing), and the space under Clips.
#[derive(Clone, Copy)]
pub(crate) struct NavSpacing {
    pub(crate) brand: f32,
    pub(crate) height: f32,
    pub(crate) gap: Option<f32>,
    pub(crate) after_clips: f32,
}

/// How the Clips page and an open clip are laid out: framed cards with their buttons under chips to
/// filter with, and the trim tools under the video; or a gallery led by the newest clip (see
/// `pages::gallery`), and the trim tools beside the video (see `pages::viewer`). The settings go
/// along: cards, or groups of rows (see `ui::groups`).
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Pages {
    Cards,
    Gallery,
}

/// A sidebar section heading: its indent, type and size, and whether it's in capitals.
#[derive(Clone, Copy)]
pub(crate) struct SideHeading {
    pub(crate) indent: f32,
    pub(crate) face: Face,
    pub(crate) size: f32,
    pub(crate) caps: bool,
}

/// What's behind the pages: the plain fill, or the site's room of light pools and scanlines.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Background {
    Plain,
    Room,
}

/// Everything a theme changes besides its colors, in one place: widgets and pages read these and
/// never ask which theme is on. A new theme is one more of these.
pub(crate) struct Look {
    pub(crate) shell: Shell,
    pub(crate) pages: Pages,
    pub(crate) fonts: Fonts,
    pub(crate) logo: Logo,
    pub(crate) switch: Switch,
    /// The palettes for dark and light mode.
    pub(crate) dark: &'static Palette,
    pub(crate) light: &'static Palette,
    /// Page titles, and whether they're painted with the TV's colored fringes (with effects on).
    pub(crate) title: Type,
    pub(crate) title_fringe: bool,
    /// Readouts like the setup step counter (`osd`).
    pub(crate) readout: Type,
    /// Headings and names, and the size of a card's title.
    pub(crate) heading: Face,
    pub(crate) card_title: f32,
    pub(crate) side_heading: SideHeading,
    pub(crate) button: Button,
    pub(crate) chip: Chip,
    pub(crate) keycap: Keycap,
    /// Text on keys; None keeps the body text.
    pub(crate) key_text: Option<KeyText>,
    pub(crate) labels: Labels,
    /// The corners of cards (settings cards, clip cards) and dialogs, and of menus.
    pub(crate) card_radius: u8,
    pub(crate) menu_radius: u8,
    pub(crate) clip: ClipCard,
    /// Colors handed to games (see `tape_color`), for their cards, chip and sidebar row; none
    /// leaves games without one.
    pub(crate) tape_colors: &'static [Color32],
    /// The player's VCR readout: PLAY or PAUSE, fading after a moment, and a counter.
    pub(crate) player_osd: bool,
    /// The Clip saved popup reads like the VCR's display.
    pub(crate) vcr_popup: bool,
    pub(crate) background: Background,
    /// Scanlines, grain and glows (unless "Reduce effects" is on).
    pub(crate) effects: bool,
}

/// Minimalist: warm graphite in Windows' own typeface, the recorder in a bar across the top, quiet
/// rows and flat keycaps.
pub(crate) const MINIMALIST: Look = Look {
    shell: Shell::TopBar,
    pages: Pages::Gallery,
    fonts: Fonts::Windows,
    logo: Logo::Picture,
    switch: Switch { size: egui::vec2(34.0, 20.0), knob: 7.0, filled: true },
    dark: &GRAPHITE,
    light: &GRAPHITE_LIGHT,
    title: Type { face: Face::Bold, scale: 0.74 },
    title_fringe: false,
    readout: Type { face: Face::Strong, scale: 0.72 },
    heading: Face::Strong,
    card_title: 17.0,
    side_heading: SideHeading { indent: 10.0, face: Face::Strong, size: 12.0, caps: false },
    button: Button::Flat,
    chip: Chip::Ring,
    keycap: Keycap { fill: KeyFill::Raised, radius: R_KEY, depth: 2.0, framed: false, face: Face::Strong, size: 13.0, caps: false },
    key_text: None,
    labels: Labels::Plain,
    card_radius: 16,
    menu_radius: 12,
    clip: ClipCard { osd: false, lip: 0.0, stripe: 0.0, title: (Face::Strong, 14.0, false), details: (Face::Body, 12.0) },
    tape_colors: &[],
    player_osd: false,
    vcr_popup: false,
    background: Background::Plain,
    effects: false,
};

/// Retro: the site's tape shelf, VCR titles and readouts, chunky accent buttons and keys.
pub(crate) const RETRO_LOOK: Look = Look {
    shell: Shell::Shelf(Shelf {
        normal: NavSpacing { brand: 22.0, height: 40.0, gap: None, after_clips: 14.0 },
        compact: NavSpacing { brand: 12.0, height: 34.0, gap: Some(0.0), after_clips: 6.0 },
        status: (Face::Osd, 17.0),
        status_radius: 4,
        row: (Face::Osd, 17.0),
        links: (Face::Osd, 16.0, true),
    }),
    pages: Pages::Cards,
    fonts: Fonts::Site,
    logo: Logo::Play,
    switch: Switch { size: egui::vec2(40.0, 22.0), knob: 8.0, filled: false },
    dark: &DARK,
    light: &LIGHT_PALETTE,
    title: Type { face: Face::Osd, scale: 1.0 },
    title_fringe: true,
    readout: Type { face: Face::Osd, scale: 1.0 },
    heading: Face::Strong,
    card_title: 15.0,
    side_heading: SideHeading { indent: 4.0, face: Face::Osd, size: 17.0, caps: true },
    button: Button::Chunky { lip: 3.0, radius: 4 },
    chip: Chip::Key { lip: 2.0, radius: 3 },
    keycap: Keycap { fill: KeyFill::Remote, radius: 3, depth: 3.0, framed: false, face: Face::Osd, size: 17.0, caps: true },
    key_text: Some(KeyText { face: Face::Osd, size: 17.0, caps: true, spacing: 0.7 }),
    labels: Labels::Tape,
    card_radius: 4,
    menu_radius: 6,
    clip: ClipCard { osd: true, lip: 3.0, stripe: 3.0, title: (Face::Osd, 21.0, true), details: (Face::Osd, 17.0) },
    tape_colors: &TAPES,
    player_osd: true,
    vcr_popup: true,
    background: Background::Room,
    effects: true,
};

/// The site's tape colors: pink, orange, teal and violet.
pub(crate) const TAPES: [Color32; 4] = [Color32::from_rgb(217, 70, 239), Color32::from_rgb(249, 115, 22), Color32::from_rgb(45, 212, 191), Color32::from_rgb(139, 92, 246)];

/// The tape color of the game in `slot` (see `tape_slots`), if the look hands any out.
pub(crate) fn tape_color(slot: usize) -> Option<Color32> {
    let tapes = look().tape_colors;
    (!tapes.is_empty()).then(|| tapes[slot % tapes.len()])
}

/// The look of the theme in use (set from the settings every frame).
pub(crate) fn look() -> &'static Look {
    if RETRO.load(std::sync::atomic::Ordering::Relaxed) { &RETRO_LOOK } else { &MINIMALIST }
}

/// The accent's main, light and dim colors. A custom color is first made readable in the current
/// mode (see `fit_accent`), and its light and dim are mixed from that.
pub(crate) fn accent_of() -> (Color32, Color32, Color32) {
    match ACCENTS.get(ACCENT.load(std::sync::atomic::Ordering::Relaxed) as usize) {
        Some(&(_, main, light, dim)) => (main, light, dim),
        None => {
            let main = fitted_custom();
            (main, main.lerp_to_gamma(Color32::WHITE, 0.35), main.lerp_to_gamma(Color32::BLACK, 0.52))
        }
    }
}

/// The last custom accent fitted by `fit_accent`: the color, the Retro and light flags and a set
/// bit in the high half, the fitted color in the low. `accent_of` runs many times a frame and
/// fitting takes hundreds of contrast checks, so it's redone only when one of those changes.
static FITTED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn fitted_custom() -> Color32 {
    use std::sync::atomic::Ordering::Relaxed;
    let custom = CUSTOM.load(Relaxed) & 0xFF_FFFF;
    let key = custom as u64 | (RETRO.load(Relaxed) as u64) << 24 | (LIGHT.load(Relaxed) as u64) << 25 | 1 << 26;
    let cached = FITTED.load(Relaxed);
    if cached >> 32 == key {
        let [_, r, g, b] = (cached as u32).to_be_bytes();
        return Color32::from_rgb(r, g, b);
    }
    let [_, r, g, b] = custom.to_be_bytes();
    let main = fit_accent(Color32::from_rgb(r, g, b), pal());
    FITTED.store(key << 32 | u32::from_be_bytes([0, main.r(), main.g(), main.b()]) as u64, Relaxed);
    main
}

pub(crate) fn accent() -> Color32 {
    accent_of().0
}

/// The accent for text and marks: lighter on dark pages, darker on light ones, 4.5:1 or better
/// on every page surface.
pub(crate) fn accent_light() -> Color32 {
    let (main, light, _) = accent_of();
    accent_text(main, light, pal())
}

/// `accent_light` in palette `p`, from the accent's `main` and `light`.
pub(crate) fn accent_text(main: Color32, light: Color32, p: &Palette) -> Color32 {
    let (from, to) = if p.light { (main.lerp_to_gamma(Color32::BLACK, 0.3), Color32::BLACK) } else { (light, Color32::WHITE) };
    reach(from, to, &[p.sidebar, p.bg, p.card, p.raised], 4.5)
}

/// The line around things filled with the accent, and focus and picked rings: the accent itself
/// where it stands out 3:1 from the pages, otherwise its text color, which always does.
pub(crate) fn accent_edge() -> Color32 {
    let (main, light, _) = accent_of();
    edge_of(main, light, pal())
}

/// `accent_edge` in palette `p`, from the accent's `main` and `light`.
pub(crate) fn edge_of(main: Color32, light: Color32, p: &Palette) -> Color32 {
    if [p.sidebar, p.bg, p.card].iter().all(|&s| contrast(main, s) >= 3.0) { main } else { accent_text(main, light, p) }
}

/// The surface of the picked row in a list, and the text on it: a wash of the accent.
pub(crate) fn picked_row() -> (Color32, Color32) {
    let (main, light, _) = accent_of();
    picked_row_of(main, light, pal())
}

/// `picked_row` in palette `p`, from the accent's `main` and `light`.
pub(crate) fn picked_row_of(main: Color32, light: Color32, p: &Palette) -> (Color32, Color32) {
    let wash = if p.light { Color32::WHITE } else { p.card }.lerp_to_gamma(main, 0.16);
    (wash, reach(accent_text(main, light, p), if p.light { Color32::BLACK } else { Color32::WHITE }, &[wash], 4.5))
}

/// WCAG relative luminance, 0 (black) to 1 (white).
pub(crate) fn luminance(c: Color32) -> f32 {
    let lin = |v: u8| {
        let v = v as f32 / 255.0;
        if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * lin(c.r()) + 0.7152 * lin(c.g()) + 0.0722 * lin(c.b())
}

/// WCAG contrast ratio between two colors, 1 to 21. Text needs 4.5, control edges 3.
pub(crate) fn contrast(a: Color32, b: Color32) -> f32 {
    let (x, y) = (luminance(a), luminance(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

/// The text color on a `fill`: white or the dark ink, whichever stands out more.
pub(crate) fn ink_on(fill: Color32) -> Color32 {
    if contrast(Color32::WHITE, fill) >= contrast(INK, fill) { Color32::WHITE } else { INK }
}

/// Text and marks on the accent.
pub(crate) fn on_accent() -> Color32 {
    ink_on(accent())
}

/// `fill` hovered (`t` about 0.12) or pressed (0.2): darker, or lighter when darker would make its
/// dark ink hard to read.
pub(crate) fn shade(fill: Color32, t: f32) -> Color32 {
    let darker = fill.lerp_to_gamma(Color32::BLACK, t);
    if contrast(ink_on(fill), darker) >= 4.5 { darker } else { fill.lerp_to_gamma(Color32::WHITE, t) }
}

/// `c` mixed toward `to` in 5% steps until it has `need` contrast with every color in `with`
/// (`to` itself if nothing short of it does).
pub(crate) fn reach(c: Color32, to: Color32, with: &[Color32], need: f32) -> Color32 {
    (0..=20).map(|i| c.lerp_to_gamma(to, i as f32 / 20.0)).find(|&x| with.iter().all(|&s| contrast(x, s) >= need)).unwrap_or(to)
}

/// An accent made readable in palette `p`: the nearest color to `c` (mixed toward black or white
/// in 2.5% steps) that stands out 3:1 from the sidebar, page and cards and takes white or the dark
/// ink at 4.5:1. Too light a color comes out darker in light mode, too dark one lighter in dark
/// mode.
pub(crate) fn fit_accent(c: Color32, p: &Palette) -> Color32 {
    let ok = |x: Color32| [p.sidebar, p.bg, p.card].iter().all(|&s| contrast(x, s) >= 3.0) && contrast(ink_on(x), x) >= 4.5;
    // Black and white end it, and one of them always passes: white on dark pages, black on light.
    (0..=40).flat_map(|i| [Color32::BLACK, Color32::WHITE].map(|to| c.lerp_to_gamma(to, i as f32 / 40.0))).find(|&x| ok(x)).unwrap_or(c)
}

/// The accent for pressed and disabled fills: darker on dark pages, paler on light ones.
pub(crate) fn accent_dim() -> Color32 {
    let dim = if pal().light { accent().lerp_to_gamma(Color32::WHITE, 0.45) } else { accent_of().2 };
    // Body text goes on it (a pressed button, a key being set): 4.5:1 even for a near-white or
    // near-black custom color.
    reach(dim, if pal().light { Color32::WHITE } else { Color32::BLACK }, &[pal().text], 4.5)
}

/// `c` see-through, for glows.
pub(crate) fn alpha(c: Color32, a: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), a)
}

/// "#RRGGBB" (the # is optional) as a color, or None if it isn't one.
pub(crate) fn parse_hex(s: &str) -> Option<Color32> {
    let h = s.trim();
    let h = h.strip_prefix('#').unwrap_or(h);
    if h.len() != 6 || !h.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let [_, r, g, b] = u32::from_str_radix(h, 16).ok()?.to_be_bytes();
    Some(Color32::from_rgb(r, g, b))
}

/// A color as "#RRGGBB".
pub(crate) fn hex(c: Color32) -> String {
    format!("#{:02X}{:02X}{:02X}", c.r(), c.g(), c.b())
}

/// The colors that change between dark and light mode.
pub(crate) struct Palette {
    pub(crate) light: bool,
    /// Darkest (sidebar) to lightest (raised controls) in dark mode; the other way round in light.
    pub(crate) sidebar: Color32,
    pub(crate) bg: Color32,
    pub(crate) card: Color32,
    pub(crate) raised: Color32,
    pub(crate) border: Color32,
    /// Grey text, and body text.
    pub(crate) muted: Color32,
    pub(crate) text: Color32,
    /// Buttons hovered, and open combo boxes.
    pub(crate) hovered: Color32,
    pub(crate) open: Color32,
    /// Text boxes.
    pub(crate) field: Color32,
    /// The thin bottom edge of a keycap or a Minimalist button.
    pub(crate) edge: Color32,
    /// Warnings, the on-screen display's green and errors, as text (4.5:1 on every surface).
    pub(crate) amber: Color32,
    pub(crate) phosphor: Color32,
    pub(crate) red: Color32,
    /// The edge of a control that's only a box when empty or off (checkboxes, text boxes, combo
    /// boxes, the off switch): 3:1 against the cards.
    pub(crate) outline: Color32,
    /// The lip under chunky keys and cards, a VCR remote's button (body text goes on it), and the
    /// status box as the VCR's display (body text and the display's green go on it).
    pub(crate) lip: Color32,
    pub(crate) key: Color32,
    pub(crate) display: Color32,
}

/// Retro's dark palette, the "tape shelf" of replayvault.app: dark plums and its lilac grey text.
pub(crate) const DARK: Palette = Palette {
    light: false,
    sidebar: Color32::from_rgb(14, 11, 19),
    bg: Color32::from_rgb(23, 18, 31),
    card: Color32::from_rgb(33, 26, 45),
    raised: Color32::from_rgb(46, 36, 60),
    border: Color32::from_rgb(53, 42, 71),
    muted: Color32::from_rgb(179, 170, 196),
    text: Color32::from_rgb(241, 237, 247),
    hovered: Color32::from_rgb(60, 47, 78),
    open: Color32::from_rgb(54, 43, 70),
    field: Color32::from_rgb(14, 11, 19),
    edge: Color32::from_rgb(18, 14, 25),
    amber: Color32::from_rgb(230, 170, 40),
    phosphor: Color32::from_rgb(95, 227, 208),
    red: Color32::from_rgb(255, 110, 100),
    outline: Color32::from_rgb(122, 108, 146),
    lip: Color32::from_rgb(8, 7, 10),
    key: Color32::from_rgb(46, 42, 54),
    display: Color32::from_rgb(10, 10, 13),
};

/// The same shelf in daylight: lilac whites, plum text.
pub(crate) const LIGHT_PALETTE: Palette = Palette {
    light: true,
    sidebar: Color32::from_rgb(236, 232, 243),
    bg: Color32::from_rgb(246, 243, 250),
    card: Color32::from_rgb(255, 255, 255),
    raised: Color32::from_rgb(241, 237, 247),
    border: Color32::from_rgb(214, 206, 226),
    muted: Color32::from_rgb(94, 84, 112),
    text: Color32::from_rgb(30, 23, 41),
    hovered: Color32::from_rgb(230, 224, 240),
    open: Color32::from_rgb(234, 229, 242),
    field: Color32::from_rgb(255, 255, 255),
    edge: Color32::from_rgb(196, 187, 212),
    amber: Color32::from_rgb(140, 85, 0),
    phosphor: Color32::from_rgb(0, 110, 96),
    red: Color32::from_rgb(185, 35, 35),
    outline: Color32::from_rgb(142, 130, 162),
    lip: Color32::from_rgb(196, 187, 212),
    key: Color32::from_rgb(232, 226, 241),
    display: Color32::from_rgb(255, 255, 255),
};

/// Minimalist's dark palette: warm graphite, so the clips carry the color and the accent marks only
/// what matters. Bars, lists and cards share one panel color on a darker page.
pub(crate) const GRAPHITE: Palette = Palette {
    light: false,
    sidebar: Color32::from_rgb(37, 37, 35),
    bg: Color32::from_rgb(25, 25, 24),
    card: Color32::from_rgb(37, 37, 35),
    raised: Color32::from_rgb(56, 55, 52),
    border: Color32::from_rgb(57, 57, 55),
    muted: Color32::from_rgb(194, 190, 184),
    text: Color32::from_rgb(246, 247, 250),
    hovered: Color32::from_rgb(70, 69, 65),
    open: Color32::from_rgb(63, 62, 59),
    field: Color32::from_rgb(25, 25, 24),
    edge: Color32::from_rgb(16, 16, 15),
    amber: Color32::from_rgb(230, 170, 40),
    phosphor: Color32::from_rgb(95, 227, 208),
    red: Color32::from_rgb(255, 120, 110),
    outline: Color32::from_rgb(133, 142, 155),
    lip: Color32::from_rgb(16, 16, 15),
    key: Color32::from_rgb(56, 55, 52),
    display: Color32::from_rgb(37, 37, 35),
};

/// Minimalist's light palette: the same in daylight, warm paper with a darker panel.
pub(crate) const GRAPHITE_LIGHT: Palette = Palette {
    light: true,
    sidebar: Color32::from_rgb(239, 237, 233),
    bg: Color32::from_rgb(250, 249, 246),
    card: Color32::from_rgb(239, 237, 233),
    raised: Color32::from_rgb(227, 224, 218),
    border: Color32::from_rgb(215, 212, 208),
    muted: Color32::from_rgb(98, 92, 84),
    text: Color32::from_rgb(22, 26, 33),
    hovered: Color32::from_rgb(214, 210, 203),
    open: Color32::from_rgb(219, 216, 209),
    field: Color32::from_rgb(250, 249, 246),
    edge: Color32::from_rgb(200, 196, 188),
    amber: Color32::from_rgb(132, 80, 0),
    phosphor: Color32::from_rgb(0, 104, 90),
    red: Color32::from_rgb(178, 32, 32),
    outline: Color32::from_rgb(104, 113, 126),
    lip: Color32::from_rgb(200, 196, 188),
    key: Color32::from_rgb(227, 224, 218),
    display: Color32::from_rgb(239, 237, 233),
};

/// The component scale: two corner radii (controls: buttons, keys, chips, fields, pills; and
/// cards: cards, tiles, tips, the player), and two button heights (everyday
/// buttons and chips; main buttons, the search box and the key buttons).
pub(crate) const R_SMALL: u8 = 8;

pub(crate) const R_CARD: u8 = 12;

/// Keycaps and tags: small enough that their corners stay tighter than the buttons'.
pub(crate) const R_KEY: u8 = 5;

pub(crate) const H: f32 = 28.0;

pub(crate) const H_BIG: f32 = 34.0;

pub(crate) fn pal() -> &'static Palette {
    if LIGHT.load(std::sync::atomic::Ordering::Relaxed) { look().light } else { look().dark }
}

/// The site's tape-label paper and its ink.
pub(crate) const PAPER: Color32 = Color32::from_rgb(239, 230, 210);

pub(crate) const INK: Color32 = Color32::from_rgb(36, 27, 48);

/// The site's 80s orange and magenta, and the CRT on-screen display's phosphor green.
pub(crate) const TRACKING: Color32 = Color32::from_rgb(255, 122, 47);

pub(crate) const MAGENTA: Color32 = Color32::from_rgb(192, 80, 200);

pub(crate) const PHOSPHOR: Color32 = Color32::from_rgb(95, 227, 208);

/// The REC dot and the fill of buttons that remove things (white text on it reads 5.3:1). Red
/// text uses `pal().red`.
pub(crate) const RED: Color32 = Color32::from_rgb(200, 50, 45);

/// The app's fonts, colors and spacing.
pub(crate) fn apply_theme(ctx: &egui::Context) {
    set_visuals(ctx);
}

/// The colours and spacing, in the current accent, mode and theme, and the theme's fonts if they
/// aren't the ones in use.
pub(crate) fn set_visuals(ctx: &egui::Context) {
    use_windows_fonts(ctx);
    let p = pal();
    let mut v = if p.light { egui::Visuals::light() } else { egui::Visuals::dark() };
    v.panel_fill = p.bg;
    v.window_fill = p.card;
    v.window_stroke = egui::Stroke::new(1.0, p.border);
    v.extreme_bg_color = p.field;
    v.faint_bg_color = p.card;
    v.selection.bg_fill = accent();
    v.selection.stroke = egui::Stroke::new(1.0, on_accent());
    v.hyperlink_color = accent_light();
    v.slider_trailing_fill = true;
    v.menu_corner_radius = egui::CornerRadius::same(look().menu_radius);
    // Buttons share the hotkey keycaps' corners (Minimalist buttons are keycaps).
    let radius = egui::CornerRadius::same(R_SMALL);
    let w = &mut v.widgets;
    w.noninteractive.bg_stroke = egui::Stroke::new(1.0, p.border);
    w.noninteractive.fg_stroke = egui::Stroke::new(1.0, p.text);
    for (state, fill) in [(&mut w.inactive, p.raised), (&mut w.hovered, p.hovered), (&mut w.active, accent_dim()), (&mut w.open, p.open)] {
        state.bg_fill = fill;
        state.weak_bg_fill = fill;
        state.corner_radius = radius;
        // An edge that stands out from the card, so empty text boxes and unticked checkboxes show.
        // Minimalist keycaps drop it (see `cap`).
        state.bg_stroke = egui::Stroke::new(1.0, p.outline);
        state.fg_stroke = egui::Stroke::new(1.0, p.text);
    }
    w.hovered.bg_stroke = egui::Stroke::new(1.0, accent_edge());
    let theme = if p.light { egui::Theme::Light } else { egui::Theme::Dark };
    ctx.set_theme(theme);
    ctx.set_visuals_of(theme, v);
    ctx.style_mut_of(theme, |s| {
        s.spacing.item_spacing = egui::vec2(8.0, 8.0);
        s.spacing.button_padding = egui::vec2(12.0, 6.0);
        s.spacing.interact_size.y = H;
        s.text_styles.insert(egui::TextStyle::Body, egui::FontId::proportional(14.0));
        s.text_styles.insert(egui::TextStyle::Button, egui::FontId::proportional(14.0));
        s.text_styles.insert(egui::TextStyle::Small, egui::FontId::proportional(12.0));
        s.text_styles.insert(egui::TextStyle::Heading, egui::FontId::new(24.0, egui::FontFamily::Name("strong".into())));
    });
}

/// VT323, bundled once for the window and the save popups.
pub(crate) static VT323: &[u8] = include_bytes!("../../assets/fonts/VT323-Regular.ttf");

/// The look's fonts (see `Fonts`), read only when they change. Those of replayvault.app are bundled
/// (see assets\fonts for their licenses): Atkinson Hyperlegible for text (its bold as the "strong"
/// and "bold" families), VT323 (a VCR on-screen display font)
/// as "osd" for page titles and the recording readout, and Permanent Marker as "marker" for the
/// tape labels. Segoe UI and Segoe UI Symbol from Windows sit behind them for characters they
/// lack, like ✔ and ⚠. With Windows' fonts Segoe UI comes first (its semibold as "strong"), and
/// Atkinson stands in for a file that isn't there.
pub(crate) fn use_windows_fonts(ctx: &egui::Context) {
    let site = look().fonts == Fonts::Site;
    let id = egui::Id::NULL.with("fonts in use");
    if ctx.data(|d| d.get_temp(id)) == Some(site) {
        return;
    }
    ctx.data_mut(|d| d.insert_temp(id, site));
    let dir = std::path::Path::new(&std::env::var("WINDIR").unwrap_or(r"C:\Windows".into())).join("Fonts");
    let load = |name: &str| std::fs::read(dir.join(name)).ok();
    let mut fonts = egui::FontDefinitions::default();
    for (name, bytes) in [
        ("atkinson", &include_bytes!("../../assets/fonts/AtkinsonHyperlegible-Regular.ttf")[..]),
        ("atkinson-bold", &include_bytes!("../../assets/fonts/AtkinsonHyperlegible-Bold.ttf")[..]),
        ("vt323", VT323),
        ("marker", &include_bytes!("../../assets/fonts/PermanentMarker-Regular.ttf")[..]),
    ] {
        fonts.font_data.insert(name.into(), Arc::new(egui::FontData::from_static(bytes)));
    }
    let more: &[(&str, &str)] = if site { &[] } else { &[("segoe-semibold", "seguisb.ttf"), ("segoe-bold", "segoeuib.ttf")] };
    for &(name, file) in [("segoe", "segoeui.ttf"), ("segoe-symbol", "seguisym.ttf")].iter().chain(more) {
        if let Some(data) = load(file) {
            fonts.font_data.insert(name.into(), Arc::new(egui::FontData::from_owned(data)));
        }
    }
    let there = |names: &[&str]| names.iter().filter(|n| fonts.font_data.contains_key(**n)).map(|n| n.to_string()).collect::<Vec<_>>();
    let body = there(if site { &["atkinson", "segoe", "segoe-symbol"] } else { &["segoe", "atkinson", "segoe-symbol"] });
    let (strong, bold) = if site { (there(&["atkinson-bold"]), there(&["atkinson-bold"])) } else { (there(&["segoe-semibold", "atkinson-bold"]), there(&["segoe-bold", "atkinson-bold"])) };
    let (osd, marker) = (there(&["vt323"]), there(&["marker"]));
    fonts.families.entry(egui::FontFamily::Proportional).or_default().splice(0..0, body);
    let rest = fonts.families[&egui::FontFamily::Proportional].clone();
    for (family, first) in [("strong", strong), ("bold", bold), ("osd", osd), ("marker", marker)] {
        let list = first.into_iter().chain(rest.iter().filter(|f| *f != "atkinson").cloned()).collect();
        fonts.families.insert(egui::FontFamily::Name(family.into()), list);
    }
    // Windows' icon font, for the sidebar and buttons.
    if let Some(icons) = load("segmdl2.ttf") {
        fonts.font_data.insert("icons".into(), Arc::new(egui::FontData::from_owned(icons)));
        fonts.families.insert(egui::FontFamily::Name("icons".into()), vec!["icons".into()]);
        ICONS.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    ctx.set_fonts(fonts);
}

/// Segoe MDL2 Assets was found and loaded.
pub(crate) static ICONS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// A soft round light: `color` in the middle, fading to nothing at `radius`.
pub(crate) fn glow(painter: &egui::Painter, center: egui::Pos2, radius: f32, color: Color32) {
    oval_glow(painter, center, egui::vec2(radius, radius), color);
}

/// `glow`, stretched to an oval `radii` wide and tall.
pub(crate) fn oval_glow(painter: &egui::Painter, center: egui::Pos2, radii: egui::Vec2, color: Color32) {
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(center, color);
    const N: u32 = 64;
    for i in 0..N {
        let a = i as f32 / N as f32 * std::f32::consts::TAU;
        mesh.colored_vertex(center + radii * egui::vec2(a.cos(), a.sin()), Color32::TRANSPARENT);
        mesh.add_triangle(0, 1 + i, 1 + (i + 1) % N);
    }
    painter.add(mesh);
}

/// The site's room behind a page, painted over `rect`'s plain fill: soft pools of purple, teal,
/// orange and magenta light, faint scanlines and grain over them, and darker corners. All still,
/// and only a few shapes. In light mode: pastel pools, much fainter lines and grain, no dark corners.
/// Retro only: Minimalist, and Retro with "Reduce effects", keep the plain fill.
pub(crate) fn room(ui: &egui::Ui, rect: egui::Rect) {
    if look().background != Background::Room || !effects() {
        return;
    }
    let light = pal().light;
    let painter = ui.ctx().layer_painter(ui.layer_id()).with_clip_rect(rect);
    // Where the site puts its light pools, as parts of the page, and how strong each is.
    let at = |x: f32, y: f32| rect.min + rect.size() * egui::vec2(x, y);
    for (x, y, rx, ry, color, a) in [
        (0.11, 0.03, 0.35, 0.29, accent(), 70),
        (0.97, 0.34, 0.29, 0.25, PHOSPHOR, 32),
        (0.21, 0.92, 0.33, 0.27, TRACKING, 26),
        (0.92, 1.02, 0.27, 0.24, MAGENTA, 38),
    ] {
        let a = if light { a * 2 / 3 } else { a };
        oval_glow(&painter, at(x, y), rect.size() * egui::vec2(rx, ry), alpha(color, a));
    }
    // Scanlines and grain, one small tile repeated, made once for each mode.
    let id = ui.scope_id().with(("room grain", light));
    let tex = ui.ctx().data_mut(|d| d.get_temp::<egui::TextureHandle>(id)).unwrap_or_else(|| {
        const S: usize = 128;
        let mut seed = 0x9E37_79B9u32;
        let pixels = (0..S * S)
            .map(|i| {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                // Light grain, up to about 9% white, under a 16% dark line every fourth row. In light
                // mode, dark grain up to 3% and 4% lines.
                let (most, line_a) = if light { (0.03, 0.04) } else { (0.09, 0.16) };
                let grain = (seed >> 24) as f32 / 255.0 * most;
                let line = if (i / S).is_multiple_of(4) { line_a } else { 0.0 };
                let a = grain + line - grain * line;
                let white = if light { 0 } else { (grain * (1.0 - line) * 255.0) as u8 };
                Color32::from_rgba_premultiplied(white, white, white, (a * 255.0) as u8)
            })
            .collect();
        let image = egui::ColorImage::new([S, S], pixels);
        let tex = ui.ctx().load_texture("room grain", image, egui::TextureOptions::LINEAR_REPEAT);
        ui.ctx().data_mut(|d| d.insert_temp(id, tex.clone()));
        tex
    });
    let mut mesh = egui::Mesh::with_texture(tex.id());
    let tile = tex.size_vec2();
    mesh.add_rect_with_uv(rect, egui::Rect::from_min_size(egui::Pos2::ZERO, rect.size() / tile), Color32::WHITE);
    painter.add(mesh);
    if light {
        return;
    }
    // Corners darken from just past the middle, like an old TV picture.
    let mut mesh = egui::Mesh::default();
    let dark = Color32::from_rgba_unmultiplied(5, 3, 8, 110);
    let half = rect.size() / 2.0 * std::f32::consts::SQRT_2;
    const N: u32 = 64;
    for i in 0..N {
        let a = i as f32 / N as f32 * std::f32::consts::TAU;
        let dir = egui::vec2(a.cos(), a.sin()) * half;
        mesh.colored_vertex(rect.center() + dir * 0.55, Color32::TRANSPARENT);
        mesh.colored_vertex(rect.center() + dir, dark);
        let (j, k) = (2 * i, 2 * ((i + 1) % N));
        mesh.add_triangle(j, j + 1, k);
        mesh.add_triangle(k, j + 1, k + 1);
    }
    painter.add(mesh);
}

/// A 2 px accent ring around the widget with keyboard focus, once Tab or an arrow key moved it
/// there (a click hides it again). Called last in the frame, so it's drawn over the widget.
pub(crate) fn focus_ring(ctx: &egui::Context) {
    use egui::Key::{ArrowDown, ArrowLeft, ArrowRight, ArrowUp, Tab};
    let id = egui::Id::NULL.with("keyboard focus");
    let (keys, click) = ctx.input(|i| (i.events.iter().any(|e| matches!(e, egui::Event::Key { key: Tab | ArrowUp | ArrowDown | ArrowLeft | ArrowRight, pressed: true, .. })), i.pointer.any_pressed()));
    let on = ctx.data_mut(|d| {
        let on = d.get_temp_mut_or(id, false);
        *on = (*on || keys) && !click;
        *on
    });
    if on
        && let Some(r) = ctx.memory(|m| m.focused()).and_then(|f| ctx.read_response(f))
    {
        let painter = ctx.layer_painter(r.layer_id).with_clip_rect(r.interact_rect.expand(3.0));
        painter.rect_stroke(r.rect.expand(1.0), R_SMALL, egui::Stroke::new(2.0, accent_edge()), egui::StrokeKind::Outside);
    }
}
