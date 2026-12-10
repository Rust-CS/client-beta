use super::*;
use i18n::Key;

pub const HUD: usize = 0;
pub const CROSSHAIR: usize = 1;
pub const TAB_BASE: usize = 3410;
pub const TAB_LAST: usize = TAB_BASE + CROSSHAIR;
pub const RGB_BASE: usize = 3413;
pub const RESET: usize = 3416;
pub const HUD_MAP: usize = 3417;
pub const HUD_POSITION: usize = 3418;
pub const POSITIONS: [Key; 3] = [
    Key::OptionsHudPositionNormal,
    Key::OptionsHudPositionBright,
    Key::OptionsHudPositionDark,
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
        "cl_dynamiccrosshair",
        Key::OptionsCrosshairDynamic,
        None,
        Toggle,
    ),
    row(
        "crosshair_shadow",
        Key::OptionsCrosshairShadow,
        None,
        Toggle,
    ),
    row(
        "crosshair_t_shape",
        Key::OptionsCrosshairTShape,
        None,
        Toggle,
    ),
    row("crosshair_dot", Key::OptionsCrosshairDot, None, Toggle),
    row("crosshair_arms", Key::OptionsCrosshairArms, None, Toggle),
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
}

pub fn draw(
    ui: &mut Widgets<'_>,
    content: Rect,
    category: usize,
    settings: &Settings,
    catalog: &i18n::Catalog,
) -> PreviewLayout {
    let sheet = rect(content.x, content.y + 10.0, content.w, content.h - 10.0);
    let labels = [Key::OptionsGameHud, Key::OptionsGameCrosshair].map(|key| catalog.t(key));
    let tab_width = (sheet.w - 1.0) / 2.0;
    let body = ui.property_sheet_tabs(sheet, TAB_BASE, &labels, category, &[tab_width; 2]);
    let width = (body.w - 48.0) / 2.0;
    let left = body.x + 16.0;
    let y = body.y + 12.0;
    let crosshair = category == CROSSHAIR;
    let [preview_width, preview_height] =
        crate::hud_preview::CROSSHAIR_SIZE.map(|value| value as f32);
    let controls_x = left + preview_width + 16.0;
    let controls_width = body.x + body.w - 16.0 - controls_x;

    match category {
        HUD => {
            let width = 140.0;
            caption(
                ui,
                rect(left, y + 116.0, width, 20.0),
                catalog.t(Key::OptionsHudTint),
                GOLD,
            );
            draw_rgb(
                ui,
                [left, y + 140.0],
                width,
                settings.rgb("hud_color"),
                catalog,
            );
        }
        CROSSHAIR => {
            const RANGES: usize = 5;
            for (index, spec) in CROSSHAIR_ROWS[..RANGES].iter().enumerate() {
                let Range(min, max, _) = spec.3 else {
                    unreachable!()
                };
                let value = settings.number(spec.0);
                let label = catalog.t(spec.1);
                let top = y + index as f32 * 22.0;
                let label_width = 143.0;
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
            caption(
                ui,
                rect(controls_x, y + 110.0, controls_width, 20.0),
                catalog.t(Key::OptionsCrosshairTint),
                GOLD,
            );
            draw_rgb(
                ui,
                [controls_x, y + 130.0],
                controls_width,
                settings.rgb("crosshair_color"),
                catalog,
            );
            let column_width = controls_width / 2.0;
            for (index, spec) in CROSSHAIR_ROWS[RANGES..].iter().enumerate() {
                let x = controls_x + (index % 2) as f32 * column_width;
                draw_check(
                    ui,
                    CONTROLS + RANGES + index,
                    rect(x, y + 195.0 + (index / 2) as f32 * 20.0, column_width, 20.0),
                    catalog.t(spec.1),
                    settings.get(spec.0) == "1",
                    true,
                );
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
    if crosshair {
        PreviewLayout {
            image: rect(
                left - 1.0,
                y - 1.0,
                preview_width + 2.0,
                preview_height + 2.0,
            ),
            map: rect(left, y + 145.0, preview_width, 23.0),
            position: rect(left, y + 189.0, preview_width, 23.0),
            status: rect(left, y + 212.0, preview_width, 18.0),
        }
    } else {
        let selector_width = 140.0;
        let available_width = body.w - selector_width - 48.0;
        let height = (body.h - 57.0).min(available_width * 2.0 / 3.0);
        PreviewLayout {
            image: rect(left + selector_width + 16.0, y, height * 1.5, height),
            map: rect(left, y + 20.0, selector_width, 24.0),
            position: rect(left, y + 70.0, selector_width, 24.0),
            status: rect(left, y + 207.0, selector_width + 120.0, 20.0),
        }
    }
}

fn draw_rgb(
    ui: &mut Widgets<'_>,
    [x, y]: [f32; 2],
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
        let top = y + index as f32 * 22.0;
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
