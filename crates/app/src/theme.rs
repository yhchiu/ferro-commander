//! Colours, shapes and fonts.

use egui::{
    Color32, Context, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Margin, Shadow,
    Stroke, Style, TextStyle, Theme, Ui, Vec2, Visuals, style::WidgetVisuals,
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

pub const RADIUS: u8 = 6;
pub const PANE_RADIUS: u8 = 10;

pub fn medium(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("medium".into()))
}

pub fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("semibold".into()))
}

/// Filled icons.
pub fn filled(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("filled".into()))
}

pub fn install(context: &Context) {
    context.set_fonts(fonts(Vec::new()));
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
    style.spacing.scroll = egui::style::ScrollStyle::thin();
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

/// Builds the font table. `system` are fonts of the computer for the characters
/// ours do not have, in order of preference.
pub fn fonts(system: Vec<(String, FontData)>) -> FontDefinitions {
    let mut fonts = FontDefinitions::default();
    let mut add = |name: &str, data| fonts.font_data.insert(name.to_owned(), Arc::new(data));
    let inter: [(&str, &'static [u8]); 3] = [
        ("inter", include_bytes!("../assets/fonts/Inter-Regular.ttf")),
        (
            "inter-medium",
            include_bytes!("../assets/fonts/Inter-Medium.ttf"),
        ),
        (
            "inter-semibold",
            include_bytes!("../assets/fonts/Inter-SemiBold.ttf"),
        ),
    ];
    for (name, data) in inter {
        add(name, FontData::from_static(data));
    }
    add("icons", egui_phosphor::Variant::Regular.font_data());
    add("icons-fill", egui_phosphor::Variant::Fill.font_data());
    let mut fallback = vec!["icons".to_owned()];
    for (name, data) in system {
        add(&name, data);
        fallback.push(name);
    }
    fallback.extend(["NotoEmoji-Regular".into(), "emoji-icon-font".into()]);

    let family = |first: &str| {
        let mut names = vec![first.to_owned()];
        names.extend(fallback.iter().cloned());
        names
    };
    let named = |name: &str| FontFamily::Name(name.into());
    fonts.families = BTreeMap::from([
        (FontFamily::Proportional, family("inter")),
        (named("medium"), family("inter-medium")),
        (named("semibold"), family("inter-semibold")),
        (named("filled"), family("icons-fill")),
        (FontFamily::Monospace, family("Hack")),
    ]);
    fonts
}
