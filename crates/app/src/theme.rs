//! Colours, shapes and fonts.

use egui::{
    Color32, Context, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Margin, Shadow,
    Stroke, Style, TextStyle, Theme, Ui, Vec2, Visuals,
    style::{ScrollStyle, WidgetVisuals},
};
use std::{collections::BTreeMap, sync::Arc};

pub struct Palette {
    /// Behind everything.
    pub background: Color32,
    /// Panes, dialogs and menus.
    pub surface: Color32,
    /// Buttons and fields on a surface.
    pub raised: Color32,
    pub hover: Color32,
    pub border: Color32,
    pub text: Color32,
    /// Less important text.
    pub dim: Color32,
    pub faint: Color32,
    pub accent: Color32,
    /// The accent where it is text.
    pub accent_text: Color32,
    pub on_accent: Color32,
    pub folder: Color32,
    pub danger: Color32,
    pub success: Color32,
    pub warning: Color32,
    // Parts of programs.
    pub comment: Color32,
    pub keyword: Color32,
    pub string: Color32,
    pub number: Color32,
    pub function: Color32,
    pub class: Color32,
    pub name: Color32,
}

const fn rgb(value: u32) -> Color32 {
    Color32::from_rgb((value >> 16) as u8, (value >> 8) as u8, value as u8)
}

static DARK: Palette = Palette {
    background: rgb(0x14161A),
    surface: rgb(0x1C1F25),
    raised: rgb(0x272B33),
    hover: rgb(0x2F343D),
    border: rgb(0x2F343D),
    text: rgb(0xE4E7EC),
    dim: rgb(0x9CA3AF),
    faint: rgb(0x6D7480),
    accent: rgb(0xE8683A),
    accent_text: rgb(0xFF9A73),
    on_accent: rgb(0xFFFFFF),
    folder: rgb(0x6DB3F2),
    danger: rgb(0xF0616D),
    success: rgb(0x4CC38A),
    warning: rgb(0xE5B454),
    comment: rgb(0x858E9B),
    keyword: rgb(0xCF9BEB),
    string: rgb(0x9CC97C),
    number: rgb(0xE8AC73),
    function: rgb(0x74B7F3),
    class: rgb(0x5FC9C0),
    name: rgb(0xEE9A9F),
};

static LIGHT: Palette = Palette {
    background: rgb(0xECEEF2),
    surface: rgb(0xFFFFFF),
    raised: rgb(0xF1F3F6),
    hover: rgb(0xE8EBF0),
    border: rgb(0xD9DDE4),
    text: rgb(0x1E2228),
    dim: rgb(0x59616D),
    faint: rgb(0x858D99),
    accent: rgb(0xD9531E),
    accent_text: rgb(0xB8400F),
    on_accent: rgb(0xFFFFFF),
    folder: rgb(0x2F86D6),
    danger: rgb(0xC93440),
    success: rgb(0x1F8A57),
    warning: rgb(0xA87413),
    comment: rgb(0x6A727E),
    keyword: rgb(0x8A33B0),
    string: rgb(0x3D7420),
    number: rgb(0xA0500C),
    function: rgb(0x1E63B0),
    class: rgb(0x0E6E68),
    name: rgb(0xA93347),
};

impl Palette {
    pub fn of(theme: Theme) -> &'static Self {
        match theme {
            Theme::Dark => &DARK,
            Theme::Light => &LIGHT,
        }
    }

    /// Fill of something chosen.
    pub fn accent_fill(&self) -> Color32 {
        self.accent.gamma_multiply(0.18)
    }
}

pub fn palette(ui: &Ui) -> &'static Palette {
    if ui.visuals().dark_mode {
        &DARK
    } else {
        &LIGHT
    }
}

/// How wide the handle of a scroll bar is, and how wide with the mouse on it.
pub const BAR: f32 = 6.0;
pub const BAR_HELD: f32 = 10.0;
/// The length of the handle in very long lists.
pub const BAR_SHORTEST: f32 = 32.0;
const BAR_OPACITY: f32 = 0.55;
const BAR_HELD_OPACITY: f32 = 0.8;

/// The handle of a scroll bar.
pub fn bar_color(p: &Palette, is_held: bool) -> Color32 {
    let opacity = if is_held {
        BAR_HELD_OPACITY
    } else {
        BAR_OPACITY
    };
    p.text.gamma_multiply(opacity)
}

pub const RADIUS: u8 = 6;
pub const PANE_RADIUS: u8 = 10;

pub fn medium(size: f32) -> FontId {
    FontId::new(size, named("medium"))
}

pub fn semibold(size: f32) -> FontId {
    FontId::new(size, named("semibold"))
}

/// Filled icons.
pub fn filled(size: f32) -> FontId {
    FontId::new(size, named("filled"))
}

pub fn install(context: &Context) {
    context.set_fonts(fonts(Chosen::default(), Vec::new()));
    for theme in [Theme::Dark, Theme::Light] {
        context.style_mut_of(theme, |style| apply(style, theme));
    }
}

fn apply(style: &mut Style, theme: Theme) {
    let p = Palette::of(theme);
    style.text_styles = BTreeMap::from([
        (TextStyle::Small, FontId::proportional(12.0)),
        (TextStyle::Body, FontId::proportional(13.5)),
        (TextStyle::Button, FontId::proportional(13.5)),
        (TextStyle::Heading, semibold(17.0)),
        (TextStyle::Monospace, FontId::monospace(13.0)),
    ]);
    style.spacing.item_spacing = Vec2::new(8.0, 8.0);
    style.spacing.button_padding = Vec2::new(12.0, 6.0);
    style.spacing.interact_size = Vec2::new(32.0, 28.0);
    style.spacing.menu_margin = Margin::same(6);
    style.spacing.icon_width = 18.0;
    style.spacing.icon_width_inner = 10.0;
    style.spacing.scroll = ScrollStyle {
        bar_width: BAR_HELD,
        floating_width: BAR,
        // Nothing is below the bar, however wide it is.
        floating_allocated_width: BAR_HELD,
        handle_min_length: BAR_SHORTEST,
        foreground_color: true,
        dormant_handle_opacity: BAR_OPACITY,
        active_handle_opacity: BAR_OPACITY,
        interact_handle_opacity: BAR_HELD_OPACITY,
        dormant_background_opacity: 0.0,
        active_background_opacity: 0.0,
        interact_background_opacity: 0.0,
        ..ScrollStyle::thin()
    };
    style.interaction.selectable_labels = false;
    style.interaction.tooltip_delay = 0.4;
    style.animation_time = 0.1;

    let base = match theme {
        Theme::Dark => Visuals::dark(),
        Theme::Light => Visuals::light(),
    };
    let widget = |fill, border, text| WidgetVisuals {
        bg_fill: fill,
        weak_bg_fill: fill,
        bg_stroke: Stroke::new(1.0_f32, border),
        corner_radius: CornerRadius::same(RADIUS),
        fg_stroke: Stroke::new(1.0_f32, text),
        expansion: 0.0,
    };
    let mut visuals = Visuals {
        panel_fill: p.background,
        window_fill: p.surface,
        window_stroke: Stroke::new(1.0_f32, p.border),
        window_corner_radius: CornerRadius::same(12),
        menu_corner_radius: CornerRadius::same(8),
        window_shadow: Shadow {
            offset: [0, 12],
            blur: 40,
            spread: 0,
            color: Color32::from_black_alpha(if theme == Theme::Dark { 130 } else { 50 }),
        },
        popup_shadow: Shadow {
            offset: [0, 4],
            blur: 16,
            spread: 0,
            color: Color32::from_black_alpha(if theme == Theme::Dark { 110 } else { 36 }),
        },
        extreme_bg_color: if theme == Theme::Dark {
            p.background
        } else {
            p.surface
        },
        faint_bg_color: p.raised,
        code_bg_color: p.raised,
        weak_text_color: Some(p.dim),
        hyperlink_color: p.accent_text,
        warn_fg_color: p.warning,
        error_fg_color: p.danger,
        slider_trailing_fill: true,
        ..base
    };
    visuals.selection.bg_fill = p.accent.gamma_multiply(0.35);
    visuals.selection.stroke = Stroke::new(1.0_f32, p.accent);
    visuals.text_cursor.stroke = Stroke::new(1.5_f32, p.accent);
    visuals.widgets.noninteractive = widget(p.surface, p.border, p.text);
    visuals.widgets.inactive = widget(p.raised, p.border, p.text);
    visuals.widgets.hovered = widget(p.hover, p.border, p.text);
    visuals.widgets.active = widget(p.border, p.accent, p.text);
    visuals.widgets.open = widget(p.hover, p.border, p.text);
    style.visuals = visuals;
}

/// Fonts that the user chose. What is not chosen is ours.
#[derive(Clone, Default)]
pub struct Chosen {
    /// For the interface, in the three weights it uses.
    pub interface: Option<[FontData; 3]>,
    /// For texts with a fixed width.
    pub fixed: Option<FontData>,
}

/// Builds the font table. `system` are fonts of the computer for the characters
/// that the others do not have, in order of preference.
///
/// The icons come first, because many fonts have characters of their own at the
/// same code points. The first font also gives the height of the lines, so that
/// it stays the same for every font that the user chooses.
pub fn fonts(chosen: Chosen, system: Vec<(String, FontData)>) -> FontDefinitions {
    let mut fonts = FontDefinitions::default();
    let mut add = |name: &str, data| {
        fonts.font_data.insert(name.to_owned(), Arc::new(data));
        name.to_owned()
    };
    let ours = |data: &'static [u8]| FontData::from_static(data);
    let icons = add(
        "icons",
        ours(include_bytes!("../assets/fonts/Icons-Regular.ttf")),
    );
    let solid = add("icons-fill", egui_phosphor::Variant::Fill.font_data());
    let inter: [&'static [u8]; 3] = [
        include_bytes!("../assets/fonts/Inter-Regular.ttf"),
        include_bytes!("../assets/fonts/Inter-Medium.ttf"),
        include_bytes!("../assets/fonts/Inter-SemiBold.ttf"),
    ];
    let mut last: Vec<_> = system.into_iter().map(|(name, d)| add(&name, d)).collect();
    last.extend(["NotoEmoji-Regular".into(), "emoji-icon-font".into()]);

    let weights = [
        ("inter", FontFamily::Proportional),
        ("inter-medium", named("medium")),
        ("inter-semibold", named("semibold")),
    ];
    let interface = chosen
        .interface
        .map_or([const { None }; 3], |f| f.map(Some));
    for (((name, family), data), chosen) in weights.into_iter().zip(inter).zip(interface) {
        let mut names = vec![icons.clone()];
        names.extend(chosen.map(|data| add(&format!("chosen-{name}"), data)));
        names.push(add(name, ours(data)));
        names.extend(last.iter().cloned());
        fonts.families.insert(family, names);
    }
    // No icons: what is in a file is not ours.
    let mut fixed = Vec::new();
    fixed.extend(chosen.fixed.map(|data| add("chosen-fixed", data)));
    fixed.extend(["Hack".to_owned(), "inter".to_owned()]);
    fixed.extend(last);
    fonts.families.insert(FontFamily::Monospace, fixed);
    fonts.families.insert(named("filled"), vec![solid]);
    fonts
}

fn named(name: &str) -> FontFamily {
    FontFamily::Name(name.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::epaint::text::{Fonts, FontsImpl, TextOptions};

    /// How much brighter one color is than another one, as the rules for accessible pages of the
    /// web calculate it.
    fn contrast(one: Color32, other: Color32) -> f32 {
        let light = |color: Color32| {
            let [r, g, b, _] = egui::Rgba::from(color).to_array();
            0.2126 * r + 0.7152 * g + 0.0722 * b + 0.05
        };
        let (one, other) = (light(one), light(other));
        one.max(other) / one.min(other)
    }

    #[test]
    fn scroll_bars_can_be_seen() {
        for theme in [Theme::Dark, Theme::Light] {
            let mut style = Style::default();
            apply(&mut style, theme);
            let (p, scroll) = (Palette::of(theme), style.spacing.scroll);
            for below in [p.background, p.surface, p.raised] {
                let seen = |opacity| {
                    let handle = style.visuals.widgets.inactive.fg_stroke.color;
                    contrast(below.blend(handle.gamma_multiply(opacity)), below)
                };
                // In a list that the mouse is not on, that it is on, and with it on the bar
                let rest = seen(scroll.dormant_handle_opacity);
                assert!(rest >= 3.0, "{theme:?}: {rest}");
                assert_eq!(rest, seen(scroll.active_handle_opacity));
                assert!(seen(scroll.interact_handle_opacity) > rest);
                // Those of the viewer look the same.
                assert_eq!(rest, contrast(below.blend(bar_color(p, false)), below));
            }
        }
        assert!((contrast(Color32::WHITE, Color32::BLACK) - 21.0).abs() < 0.01);
    }

    const PRIVATE: std::ops::RangeInclusive<char> = '\u{E000}'..='\u{F8FF}';

    fn interface() -> [FontFamily; 3] {
        [FontFamily::Proportional, named("medium"), named("semibold")]
    }

    /// A font with a to z and with characters where the icons are.
    fn clashing() -> FontData {
        egui_phosphor::Variant::Fill.font_data()
    }

    fn chosen() -> Chosen {
        Chosen {
            interface: Some([(); 3].map(|()| clashing())),
            fixed: Some(clashing()),
        }
    }

    fn table(chosen: Chosen) -> FontsImpl {
        FontsImpl::new(TextOptions::default(), fonts(chosen, Vec::new()))
    }

    /// The font that draws a character.
    fn source(table: &mut FontsImpl, family: &FontFamily, c: char) -> String {
        let mut font = table.font(family);
        font.characters()
            .get(&c)
            .map_or("none", |all| &all[0])
            .to_owned()
    }

    #[test]
    fn icons_have_no_letters_and_are_complete() {
        let data = egui_phosphor::Variant::Regular.font_data();
        let all = ttf_parser::Face::parse(&data.font, 0).unwrap();
        let data = &fonts(Chosen::default(), Vec::new()).font_data["icons"];
        let icons = ttf_parser::Face::parse(&data.font, 0).unwrap();
        for c in '\0'..=char::MAX {
            let expected = PRIVATE.contains(&c) && all.glyph_index(c).is_some();
            // The last one is no character, and only ends the table of the font.
            let found = c != '\u{FFFF}' && icons.glyph_index(c).is_some();
            assert_eq!(found, expected, "{c:?}");
        }
    }

    #[test]
    fn a_chosen_font_replaces_letters_but_no_icons() {
        let mut table = table(chosen());
        let icon = egui_phosphor::regular::HOUSE.chars().next().unwrap();
        for (family, ours) in interface()
            .iter()
            .zip(["inter", "inter-medium", "inter-semibold"])
        {
            assert_eq!(source(&mut table, family, icon), "icons");
            assert_eq!(source(&mut table, family, 'a'), format!("chosen-{ours}"));
            assert_eq!(source(&mut table, family, 'A'), ours);
        }
        let folder = egui_phosphor::fill::FOLDER_SIMPLE.chars().next().unwrap();
        assert_eq!(source(&mut table, &named("filled"), folder), "icons-fill");
        // What is in a file is not one of our icons.
        let fixed = FontFamily::Monospace;
        assert_eq!(source(&mut table, &fixed, icon), "chosen-fixed");
        assert_eq!(source(&mut table, &fixed, 'a'), "chosen-fixed");
        assert_eq!(source(&mut table, &fixed, 'A'), "Hack");
    }

    #[test]
    fn lines_are_as_high_with_every_font() {
        for size in [9.0, 13.5, 27.0] {
            for family in interface() {
                let height = |chosen| {
                    let coords = Default::default();
                    let mut table = table(chosen);
                    let font = table.font(&family);
                    font.styled_metrics(1.0, size, &coords).row_height
                };
                let ours = height(Chosen::default());
                assert_eq!(ours, height(chosen()));
                // The height of Inter.
                assert!((ours - size * 1.21).abs() < 0.05, "{ours}");
            }
        }
    }

    #[test]
    fn a_large_screen_of_different_characters_fits() {
        // 3840 × 2160 at 200 %, with characters as wide as they are high, as in
        // Chinese. The same character in another size needs a place of its own.
        let (across, down) = (3840 / 27, 2160 / 36);
        let data = fonts(Chosen::default(), Vec::new());
        let icons = ttf_parser::Face::parse(&data.font_data["icons"].font, 0).unwrap();
        let all: Vec<_> = PRIVATE
            .filter(|&c| icons.glyph_index(c).is_some())
            .collect();
        let full = |max_texture_side| {
            let options = TextOptions {
                max_texture_side,
                ..Default::default()
            };
            let mut fonts = Fonts::new(options, data.clone());
            let mut shown = 0;
            for (step, chunk) in (0..).zip(all.chunks(across).cycle()) {
                if shown >= across * down {
                    break;
                }
                shown += chunk.len();
                let size = 13.5 - (step * across / all.len()) as f32 / 64.0;
                let row = chunk.iter().collect();
                let mut view = fonts.with_pixels_per_point(2.0);
                view.layout_no_wrap(row, FontId::proportional(size), Color32::WHITE);
            }
            fonts.font_atlas_fill_ratio()
        };
        // From 80 % on, all of them are drawn anew for every frame.
        let limit = egui_software_backend::MAX_TEXTURE_SIDE;
        assert!(full(limit) < 0.8, "{}", full(limit));
        assert!(full(2048) > 0.8);
    }
}
