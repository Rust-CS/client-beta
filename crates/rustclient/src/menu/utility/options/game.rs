use super::*;
use i18n::Key;

pub const HUD: usize = 0;
pub const CROSSHAIR: usize = 1;
pub const GRAPHICS: usize = 2;
pub const TAB_BASE: usize = 3410;
pub const TAB_LAST: usize = TAB_BASE + GRAPHICS;
pub const RGB_BASE: usize = 3413;
pub const RESET: usize = 3416;
pub const HUD_MAP: usize = 3417;
pub const HUD_POSITION: usize = 3418;
pub const HUD_PRESET: usize = 3419;
pub const SWATCH_BASE: usize = 3420;
pub const STYLE: usize = 3426;
/// The ready colours of the crosshair page.
pub const SWATCHES: [[u8; 3]; 5] = [
    [250, 50, 50],
    [50, 250, 50],
    [250, 250, 46],
    [50, 50, 250],
    [50, 250, 250],
];
/// Names of `hud::CROSSHAIR_STYLES`, in its order.
pub const STYLE_NAMES: [Key; 9] = [
    Key::OptionsCrosshairStyleClassic,
    Key::OptionsCrosshairStyleStatic,
    Key::OptionsCrosshairStyleDynamic,
    Key::OptionsCrosshairStyleLegacy,
    Key::OptionsCrosshairStyleCircle,
    Key::OptionsCrosshairStyleCircleDynamic,
    Key::OptionsCrosshairStyleSquare,
    Key::OptionsCrosshairStyleQuad,
    Key::OptionsCrosshairStyleDot,
];

pub fn style_index(settings: &Settings) -> usize {
    let style = settings.get("crosshair_style");
    crate::hud::CROSSHAIR_STYLES
        .iter()
        .position(|(name, ..)| *name == style)
        .unwrap_or(0)
}
pub const POSITIONS: [Key; 3] = [
    Key::OptionsHudPositionNormal,
    Key::OptionsHudPositionBright,
    Key::OptionsHudPositionDark,
];

pub const HUD_PRESETS: &[(Key, [u8; 3])] = &[
    (Key::OptionsHudPresetClassic, [255, 160, 0]),
    (Key::OptionsHudPresetGreen, [50, 250, 50]),
    (Key::OptionsHudPresetCyan, [80, 220, 255]),
    (Key::OptionsHudPresetWhite, [240, 240, 240]),
    (Key::OptionsHudPresetRed, [250, 60, 60]),
];

pub fn hud_preset_label<'a>(color: [u8; 3], catalog: &'a i18n::Catalog) -> &'a str {
    HUD_PRESETS
        .iter()
        .find(|&&(_, rgb)| rgb == color)
        .map_or_else(
            || catalog.t(Key::OptionsCrosshairCustomColor),
            |&(key, _)| catalog.t(key),
        )
}

pub const HUD_ROWS: &[OptionRow] = &[
    row(
        "hud_opacity",
        Key::OptionsHudOpacity,
        None,
        Range(0.0, 100.0, 1.0),
    ),
    row(
        "hud_scale",
        Key::OptionsHudScale,
        None,
        Range(75.0, 150.0, 1.0),
    ),
];

pub const GRAPHICS_ROWS: &[OptionRow] = &[
    row(
        "brightness",
        Key::OptionsRowBrightness,
        Some(Key::OptionsTipBrightness),
        Range(0.0, 2.0, 0.05),
    ),
    row(
        "gamma",
        Key::OptionsRowGamma,
        Some(Key::OptionsTipGamma),
        Range(1.0, 3.0, 0.05),
    ),
    row(
        "gl_texture_filter",
        Key::OptionsRowGlTextureFilter,
        Some(Key::OptionsTipGlTextureFilter),
        Toggle,
    ),
];

pub const CROSSHAIR_ROWS: &[OptionRow] = &[
    row(
        "crosshair_length",
        Key::OptionsCrosshairLength,
        None,
        Range(1.0, 30.0, 1.0),
    ),
    row(
        "crosshair_gap",
        Key::OptionsCrosshairGap,
        None,
        Range(-15.0, 30.0, 1.0),
    ),
    row(
        "crosshair_thickness",
        Key::OptionsCrosshairThickness,
        None,
        Range(1.0, 8.0, 1.0),
    ),
    row(
        "crosshair_opacity",
        Key::OptionsCrosshairOpacity,
        None,
        Range(0.0, 100.0, 1.0),
    ),
    row(
        "crosshair_outline",
        Key::OptionsCrosshairOutline,
        None,
        Range(0.0, 3.0, 1.0),
    ),
    row(
        "crosshair_t_shape",
        Key::OptionsCrosshairTShape,
        None,
        Toggle,
    ),
    row("crosshair_dot", Key::OptionsCrosshairDot, None, Toggle),
    row(
        "crosshair_shadow",
        Key::OptionsCrosshairShadow,
        None,
        Toggle,
    ),
    row(
        "crosshair_half_outline",
        Key::OptionsCrosshairHalfOutline,
        None,
        Toggle,
    ),
];

pub fn color_key(category: usize) -> Option<&'static str> {
    match category {
        HUD => Some("hud_color"),
        CROSSHAIR => Some("crosshair_color"),
        _ => None,
    }
}

pub struct PreviewLayout {
    pub image: Rect,
    pub map: Rect,
    pub position: Rect,
    pub status: Rect,
    pub preset: Option<Rect>,
    /// The crosshair page's list of styles.
    pub style: Option<Rect>,
}

pub fn draw(
    ui: &mut Widgets<'_>,
    content: Rect,
    category: usize,
    settings: &Settings,
    catalog: &i18n::Catalog,
) -> PreviewLayout {
    let sheet = rect(content.x, content.y + 10.0, content.w, content.h - 10.0);
    let labels = [
        Key::OptionsGameHud,
        Key::OptionsGameCrosshair,
        Key::OptionsGameGraphics,
    ]
    .map(|key| catalog.t(key));
    let tab_width = (sheet.w - 1.0) / 3.0;
    let body = ui.property_sheet_tabs(sheet, TAB_BASE, &labels, category, &[tab_width; 3]);
    let width = (body.w - 48.0) / 2.0;
    let left = body.x + 16.0;
    let y = body.y + 12.0;
    let crosshair = category == CROSSHAIR;
    let [preview_width, preview_height] = {
        // One shared 3:2 map view for both tabs: as large as the tab allows while keeping room for the labels below it.
        let width = ((body.w - 48.0) * 0.6)
            .min((body.h - 170.0) * 1.5)
            .max(195.0);
        [width, width * 2.0 / 3.0]
    };
    let controls_x = left + preview_width + 16.0;
    let controls_width = body.x + body.w - 16.0 - controls_x;

    match category {
        HUD => {
            for (index, spec) in HUD_ROWS.iter().enumerate() {
                let Range(min, max, _) = spec.3 else {
                    unreachable!()
                };
                let value = settings.number(spec.0);
                let label = catalog.t(spec.1);
                let top = y + index as f32 * 24.0;
                let label_width = 110.0;
                caption(ui, rect(controls_x, top, label_width, 20.0), label, GRAY);
                ui.slider(
                    CONTROLS + index,
                    rect(
                        controls_x + label_width,
                        top,
                        controls_width - label_width - 38.0,
                        20.0,
                    ),
                    (value - min) / (max - min),
                    label,
                );
                let display = format!("{value:.0}%");
                caption(
                    ui,
                    rect(controls_x + controls_width - 34.0, top, 34.0, 20.0),
                    &display,
                    GRAY,
                );
            }
            let tint_y = y + HUD_ROWS.len() as f32 * 24.0 + 12.0;
            caption(
                ui,
                rect(controls_x, tint_y, controls_width - 44.0, 20.0),
                catalog.t(Key::OptionsHudTint),
                GOLD,
            );
            let swatch = rect(controls_x + controls_width - 38.0, tint_y + 2.0, 38.0, 16.0);
            ui.inset(swatch);
            let inner = rect(
                swatch.x + 1.0,
                swatch.y + 1.0,
                swatch.w - 2.0,
                swatch.h - 2.0,
            );
            ui.fill(inner, [20, 20, 20, 255]);
            let [r, g, b] = settings.rgb("hud_color");
            let a = (settings.number("hud_opacity") / 100.0 * 255.0)
                .round()
                .clamp(0.0, 255.0) as u8;
            ui.fill(inner, [r, g, b, a]);
            draw_rgb(
                ui,
                [controls_x, tint_y + 52.0],
                22.0,
                controls_width,
                settings.rgb("hud_color"),
                catalog,
            );
        }
        CROSSHAIR => {
            const RANGES: usize = 5;
            let label_width = 143.0;
            caption(
                ui,
                rect(controls_x, y, label_width, 20.0),
                catalog.t(Key::OptionsCrosshairStyle),
                GOLD,
            );
            for (index, spec) in CROSSHAIR_ROWS[..RANGES].iter().enumerate() {
                let Range(min, max, _) = spec.3 else {
                    unreachable!()
                };
                let value = settings.number(spec.0);
                let label = catalog.t(spec.1);
                let top = y + 26.0 + index as f32 * 20.0;
                caption(ui, rect(controls_x, top, label_width, 20.0), label, GRAY);
                ui.slider(
                    CONTROLS + index,
                    rect(
                        controls_x + label_width,
                        top,
                        controls_width - label_width - 36.0,
                        20.0,
                    ),
                    (value - min) / (max - min),
                    label,
                );
                let display = if spec.0 == "crosshair_opacity" {
                    format!("{value:.0}%")
                } else {
                    format!("{value:.0}")
                };
                caption(
                    ui,
                    rect(controls_x + controls_width - 32.0, top, 32.0, 20.0),
                    &display,
                    GRAY,
                );
            }
            let color = settings.rgb("crosshair_color");
            let swatches_y = y + 128.0;
            for (index, [r, g, b]) in SWATCHES.into_iter().enumerate() {
                let at = rect(controls_x + index as f32 * 30.0, swatches_y, 26.0, 18.0);
                ui.button(SWATCH_BASE + index, at, "", color == [r, g, b], "");
                ui.fill(
                    rect(at.x + 4.0, at.y + 4.0, at.w - 8.0, at.h - 8.0),
                    [r, g, b, 255],
                );
            }
            let [r, g, b] = color;
            caption(
                ui,
                rect(controls_x + controls_width - 70.0, swatches_y, 70.0, 18.0),
                &format!("#{r:02X}{g:02X}{b:02X}"),
                GRAY,
            );
            draw_rgb(
                ui,
                [controls_x, y + 148.0],
                20.0,
                controls_width,
                color,
                catalog,
            );
            let column_width = controls_width / 2.0;
            for (index, spec) in CROSSHAIR_ROWS[RANGES..].iter().enumerate() {
                let x = controls_x + (index % 2) as f32 * column_width;
                draw_check(
                    ui,
                    CONTROLS + RANGES + index,
                    rect(x, y + 210.0 + (index / 2) as f32 * 20.0, column_width, 20.0),
                    catalog.t(spec.1),
                    settings.get(spec.0) == "1",
                    true,
                );
            }
        }
        GRAPHICS => {
            for (index, spec) in GRAPHICS_ROWS.iter().enumerate() {
                let top = y + index as f32 * 24.0;
                let label = catalog.t(spec.1);
                match spec.3 {
                    Range(min, max, _) => {
                        let value = settings.number(spec.0);
                        let label_width = 110.0;
                        caption(ui, rect(controls_x, top, label_width, 20.0), label, GRAY);
                        ui.slider(
                            CONTROLS + index,
                            rect(
                                controls_x + label_width,
                                top,
                                controls_width - label_width - 52.0,
                                20.0,
                            ),
                            (value - min) / (max - min),
                            label,
                        );
                        caption(
                            ui,
                            rect(controls_x + controls_width - 46.0, top, 46.0, 20.0),
                            &format!("{value:.2}"),
                            GRAY,
                        );
                    }
                    _ => {
                        // gl_texture_filter is stored inverted: the "Low video quality" box is checked at "0".
                        let checked = if spec.0 == "gl_texture_filter" {
                            settings.get(spec.0) == "0"
                        } else {
                            settings.get(spec.0) == "1"
                        };
                        draw_check(
                            ui,
                            CONTROLS + index,
                            rect(controls_x, top, controls_width, 20.0),
                            label,
                            checked,
                            true,
                        );
                    }
                }
            }
        }
        _ => {}
    }

    let label = catalog.t(Key::OptionsGameReset);
    let reset_width = if crosshair { preview_width } else { width };
    let button_width = (button_width(label) + 16.0).min(reset_width);
    ui.button(
        RESET,
        rect(
            if crosshair {
                left
            } else {
                body.x + body.w - 16.0 - button_width
            },
            body.y + body.h - 35.0,
            button_width,
            24.0,
        ),
        label,
        false,
        "",
    );
    let tint_y = y + HUD_ROWS.len() as f32 * 24.0 + 12.0;
    PreviewLayout {
        image: rect(
            left - 1.0,
            y - 1.0,
            preview_width + 2.0,
            preview_height + 2.0,
        ),
        map: rect(left, y + preview_height + 24.0, preview_width, 23.0),
        position: rect(left, y + preview_height + 68.0, preview_width, 23.0),
        status: rect(left, y + preview_height + 92.0, preview_width, 18.0),
        preset: (category == HUD).then(|| rect(controls_x, tint_y + 24.0, controls_width, 23.0)),
        style: crosshair.then(|| rect(controls_x + 80.0, y - 1.0, controls_width - 80.0, 23.0)),
    }
}

fn draw_rgb(
    ui: &mut Widgets<'_>,
    [x, y]: [f32; 2],
    spacing: f32,
    width: f32,
    color: [u8; 3],
    catalog: &i18n::Catalog,
) {
    for (index, (key, value)) in [
        Key::OptionsRgbRed,
        Key::OptionsRgbGreen,
        Key::OptionsRgbBlue,
    ]
    .into_iter()
    .zip(color)
    .enumerate()
    {
        let top = y + index as f32 * spacing;
        let label = catalog.t(key);
        caption(ui, rect(x, top, 18.0, 20.0), label, GRAY);
        ui.slider(
            RGB_BASE + index,
            rect(x + 20.0, top, width - 60.0, 20.0),
            f32::from(value) / 255.0,
            label,
        );
        caption(
            ui,
            rect(x + width - 34.0, top, 34.0, 20.0),
            &value.to_string(),
            GRAY,
        );
    }
}
