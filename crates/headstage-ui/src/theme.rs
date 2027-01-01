//! Colours, fonts and text sizes.

use crate::scene::Look;
use egui::{Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Stroke, Visuals};
use std::sync::Arc;

pub(crate) const BODY: f32 = 14.0;
pub(crate) const SMALL: f32 = 12.5;
pub(crate) const HEADING: f32 = 15.0;
pub(crate) const TITLE: f32 = 17.0;

const BOLD: &str = "headstage-bold";

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Colors {
    pub bg: Color32,
    pub ink: Color32,
    pub muted: Color32,
    pub line: Color32,
    pub track: Color32,
    /// Behind the bars of the output meters.
    pub meter: Color32,
    pub stage: Color32,
    pub stage_ink: Color32,
    pub stage_muted: Color32,
    pub stage_line: Color32,
    /// Left ear and nothing else.
    pub left: Color32,
    /// Right ear and nothing else.
    pub right: Color32,
    pub knob: Color32,
    pub knob_edge: Color32,
}

const fn rgb(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

impl Colors {
    pub const fn of(look: Look) -> Self {
        match look {
            Look::Graphite => Self {
                bg: rgb(0x282a2e),
                ink: rgb(0xeceef0),
                muted: rgb(0xa9aeb5),
                line: rgb(0x4b5057),
                track: rgb(0x15171a),
                meter: rgb(0x15171a),
                stage: rgb(0x1a1c1f),
                stage_ink: rgb(0xeceef0),
                stage_muted: rgb(0xa9aeb5),
                stage_line: rgb(0x4b5057),
                left: rgb(0x62c6ec),
                right: rgb(0xf58f72),
                knob: rgb(0x3a3d42),
                knob_edge: rgb(0x1d1f22),
            },
            Look::Green => Self {
                bg: rgb(0x1d3a33),
                ink: rgb(0xeef3e6),
                muted: rgb(0xa9c2b4),
                line: rgb(0x4d7266),
                track: rgb(0x0f2620),
                meter: rgb(0x0f2620),
                stage: rgb(0x15302a),
                stage_ink: rgb(0xeef3e6),
                stage_muted: rgb(0xa9c2b4),
                stage_line: rgb(0x4d7266),
                left: rgb(0x62c6ec),
                right: rgb(0xf58f72),
                knob: rgb(0x2b5046),
                knob_edge: rgb(0x0f2620),
            },
            Look::Paper => Self {
                bg: rgb(0xd8d5cc),
                ink: rgb(0x24231f),
                muted: rgb(0x504d45),
                line: rgb(0xa19d91),
                track: rgb(0xaaa69a),
                meter: rgb(0x24231f),
                stage: rgb(0x24231f),
                stage_ink: rgb(0xefebe0),
                stage_muted: rgb(0xb3ae9f),
                stage_line: rgb(0x56534a),
                left: rgb(0x5fbadb),
                right: rgb(0xf0744f),
                knob: rgb(0x3a3934),
                knob_edge: rgb(0x24231f),
            },
        }
    }

    /// The same colours for controls that stand on the dark stage.
    pub fn on_stage(self) -> Self {
        Self {
            bg: self.stage,
            ink: self.stage_ink,
            muted: self.stage_muted,
            line: self.stage_line,
            ..self
        }
    }
}

pub(crate) fn text(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}

pub(crate) fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(BOLD.into()))
}

/// Installs the fonts. Call it once for every new egui context, before the first frame. Without
/// it the first frame that [`crate::Window::show`] draws is empty.
pub fn setup(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    for (name, data) in [
        ("Inter", &include_bytes!("../fonts/Inter-Regular.ttf")[..]),
        (BOLD, &include_bytes!("../fonts/Inter-SemiBold.ttf")[..]),
    ] {
        fonts
            .font_data
            .insert(name.into(), Arc::new(FontData::from_static(data)));
    }
    let plain = fonts.families.entry(FontFamily::Proportional).or_default();
    plain.insert(0, "Inter".into());
    let mut heavy = plain.clone();
    heavy.insert(0, BOLD.into());
    fonts.families.insert(FontFamily::Name(BOLD.into()), heavy);
    fonts
        .families
        .entry(FontFamily::Monospace)
        .or_default()
        .push("Inter".into());
    ctx.set_fonts(fonts);
}

/// Whether the fonts of `setup` can be used in this frame.
pub(crate) fn ready(ctx: &egui::Context) -> bool {
    let family = FontFamily::Name(BOLD.into());
    ctx.fonts(|f| f.families().contains(&family))
}

/// Tips, menus, text fields and scroll bars, which egui draws itself.
pub(crate) fn dress(ctx: &egui::Context, c: &Colors, look: Look) {
    let mut v = if look == Look::Paper {
        Visuals::light()
    } else {
        Visuals::dark()
    };
    v.panel_fill = c.bg;
    v.window_fill = c.bg;
    v.window_stroke = Stroke::new(1.0, c.line);
    v.menu_corner_radius = CornerRadius::same(7);
    v.window_corner_radius = CornerRadius::same(7);
    v.override_text_color = Some(c.ink);
    v.extreme_bg_color = c.bg;
    v.text_cursor.stroke = Stroke::new(1.5, c.ink);
    // Selected digits keep their colour, so the mark behind them has to stay close to the page.
    v.selection.bg_fill = c.line;
    v.selection.stroke = Stroke::new(1.0, c.ink);
    ctx.style_mut(|s| {
        s.visuals = v;
        s.interaction.selectable_labels = false;
        s.spacing.menu_margin = egui::Margin::same(6);
        s.spacing.scroll = egui::style::ScrollStyle::thin();
        s.text_styles.insert(egui::TextStyle::Body, text(BODY));
    });
}
