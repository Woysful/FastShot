//! Colours shared by the editor and the settings window.

use std::sync::atomic::{AtomicU32, Ordering};

use eframe::egui::{self, Color32, CornerRadius, Stroke};

pub const DEFAULT_ACCENT: &str = "#ffb224";
pub const PRESETS: [(&str, &str); 8] = [
    ("Amber", DEFAULT_ACCENT),
    ("Breeze blue", "#3daee9"),
    ("Green", "#30d158"),
    ("Teal", "#1fc8c0"),
    ("Violet", "#9d7bff"),
    ("Pink", "#ff5fa2"),
    ("Red", "#ff5555"),
    ("Silver", "#c5cbd6"),
];

pub const BACKGROUND: Color32 = Color32::from_rgb(19, 20, 25);
pub const PANEL: Color32 = Color32::from_rgb(29, 31, 37);
pub const FIELD: Color32 = Color32::from_rgb(15, 16, 20);
pub const BORDER: Color32 = Color32::from_rgb(56, 59, 68);
pub const INK: Color32 = Color32::from_rgb(232, 234, 237);
pub const MUTED: Color32 = Color32::from_rgb(148, 153, 165);

static ACCENT: AtomicU32 = AtomicU32::new(0x00ff_b224);

/// Parses `#rrggbb`; anything else falls back to the default accent.
pub fn parse(hex: &str) -> Color32 {
    let digits = hex.trim().trim_start_matches('#');
    let value = (digits.len() == 6)
        .then(|| u32::from_str_radix(digits, 16).ok())
        .flatten()
        .unwrap_or(0x00ff_b224);
    Color32::from_rgb((value >> 16) as u8, (value >> 8) as u8, value as u8)
}

pub fn to_hex(color: Color32) -> String {
    format!("#{:02x}{:02x}{:02x}", color.r(), color.g(), color.b())
}

pub fn accent() -> Color32 {
    let value = ACCENT.load(Ordering::Relaxed);
    Color32::from_rgb((value >> 16) as u8, (value >> 8) as u8, value as u8)
}

fn brightness(c: Color32) -> u32 {
    (299 * c.r() as u32 + 587 * c.g() as u32 + 114 * c.b() as u32) / 1000
}

/// Readable colour for content drawn on top of the accent.
pub fn on_accent() -> Color32 {
    if brightness(accent()) > 140 {
        Color32::BLACK
    } else {
        Color32::WHITE
    }
}

/// The accent, lightened if necessary to stay readable as text on dark panels.
pub fn accent_text() -> Color32 {
    let c = accent();
    if brightness(c) >= 130 {
        c
    } else {
        let mix = |v: u8| ((v as u16 + 255) / 2) as u8;
        Color32::from_rgb(mix(c.r()), mix(c.g()), mix(c.b()))
    }
}

pub fn set_accent(color: Color32) {
    let packed = (color.r() as u32) << 16 | (color.g() as u32) << 8 | color.b() as u32;
    ACCENT.store(packed, Ordering::Relaxed);
}

/// Sets the accent and styles all widgets accordingly.
pub fn apply(ctx: &egui::Context, color: Color32) {
    set_accent(color);
    ctx.set_theme(egui::Theme::Dark);
    ctx.all_styles_mut(|style| {
        style.spacing.button_padding = egui::vec2(12.0, 6.0);
        style.spacing.interact_size.y = 30.0;
        let v = &mut style.visuals;
        v.panel_fill = BACKGROUND;
        v.window_fill = PANEL;
        v.extreme_bg_color = FIELD;
        v.override_text_color = Some(INK);
        v.selection.bg_fill = color.gamma_multiply(0.35);
        v.selection.stroke = Stroke::new(1.0, color);
        v.slider_trailing_fill = true;
        // Menus and the colour picker match the toolbar.
        v.menu_corner_radius = CornerRadius::same(12);
        v.window_corner_radius = CornerRadius::same(12);
        for w in [
            &mut v.widgets.noninteractive,
            &mut v.widgets.inactive,
            &mut v.widgets.hovered,
            &mut v.widgets.active,
            &mut v.widgets.open,
        ] {
            w.corner_radius = CornerRadius::same(8);
        }
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, BORDER);
        v.widgets.inactive.bg_stroke = Stroke::new(1.0, BORDER);
        v.widgets.hovered.bg_stroke = Stroke::new(1.0, color);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accent_round_trips_and_bad_input_falls_back() {
        assert_eq!(to_hex(parse("#3DAEE9")), "#3daee9");
        for bad in ["", "#fff", "#zzzzzz", "amber"] {
            assert_eq!(to_hex(parse(bad)), DEFAULT_ACCENT);
        }
    }
}
