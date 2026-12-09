//! 界面主题：暗色/浅色配色与统一的间距、圆角。

use egui::{Color32, CornerRadius, Style, Theme, Visuals};

/// 主色（用于未读点、选中态、强调按钮）。
pub const ACCENT: Color32 = Color32::from_rgb(0x3B, 0x82, 0xF6);

pub fn apply(ctx: &egui::Context, dark: bool) {
    let theme = if dark { Theme::Dark } else { Theme::Light };
    let mut visuals = if dark {
        Visuals::dark()
    } else {
        Visuals::light()
    };

    visuals.selection.bg_fill = if dark {
        Color32::from_rgb(0x1E, 0x3A, 0x5F)
    } else {
        Color32::from_rgb(0xD6, 0xE4, 0xFF)
    };
    visuals.selection.stroke = egui::Stroke::new(1.0, ACCENT);
    visuals.widgets.hovered.bg_fill = if dark {
        Color32::from_rgb(0x2C, 0x2C, 0x2C)
    } else {
        Color32::from_rgb(0xEE, 0xEE, 0xEE)
    };
    visuals.window_corner_radius = CornerRadius::same(8);
    visuals.panel_fill = if dark {
        Color32::from_rgb(0x1B, 0x1B, 0x1F)
    } else {
        Color32::from_rgb(0xFA, 0xFA, 0xFC)
    };
    visuals.extreme_bg_color = if dark {
        Color32::from_rgb(0x12, 0x12, 0x15)
    } else {
        Color32::WHITE
    };

    let mut style = Style {
        visuals,
        ..(*ctx.style_of(theme)).clone()
    };
    style.spacing.item_spacing = egui::vec2(8.0, 6.0);
    style.spacing.button_padding = egui::vec2(10.0, 5.0);
    style.spacing.interact_size.y = 24.0;
    style
        .text_styles
        .insert(egui::TextStyle::Heading, egui::FontId::proportional(20.0));
    style
        .text_styles
        .insert(egui::TextStyle::Body, egui::FontId::proportional(14.0));
    style
        .text_styles
        .insert(egui::TextStyle::Button, egui::FontId::proportional(14.0));
    style
        .text_styles
        .insert(egui::TextStyle::Small, egui::FontId::proportional(12.0));
    ctx.set_style_of(theme, style);
    ctx.set_theme(theme);
}

/// 次要文字颜色。
pub fn secondary_text(ui: &egui::Ui) -> Color32 {
    ui.visuals().weak_text_color()
}
