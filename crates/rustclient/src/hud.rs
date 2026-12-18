//! The heads-up display: flat rectangles over the view, in pixels from
//! the top left. The crosshair and the numbers are made of them.

use std::sync::OnceLock;

use ab_glyph::{Font, FontArc, PxScale, ScaleFont};
use bytemuck::{Pod, Zeroable};

use crate::glyph_atlas::{Face, GLYPHS, Uploaded, rasterize};

/// A filled rectangle in pixels, blended over the view.
/// When `uv` is set, the rect samples the HUD sprite atlas (classic
/// `sprites/hud.txt` chrome); otherwise it is a solid colour.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HudRect {
    pub min: [f32; 2],
    pub max: [f32; 2],
    pub color: [f32; 4],
    /// Atlas UV `[u0, v0, u1, v1]`, or `None` for a solid fill.
    pub uv: Option<[f32; 4]>,
    /// Sample the spectator overview texture instead of the HUD atlas.
    pub overview: bool,
    /// Sample the player avatar atlas instead of the HUD atlas.
    pub avatar: bool,
    /// Add the colour to the view, as `SPR_DrawAdditive` does.
    pub additive: bool,
    /// Sample the letters of `glyph_atlas`; `uv` is in its texels.
    pub glyph: bool,
    /// Clip to the circle inside the rectangle; with `overview`, the corner
    /// texture coordinates, clockwise from the top left, so the map turns.
    pub disc: Option<[[f32; 2]; 4]>,
    /// Corners of an overview piece that is not a rectangle, with their
    /// texture coordinates, clockwise from the top left.
    pub quad: Option<([[f32; 2]; 4], [[f32; 2]; 4])>,
}

impl HudRect {
    /// A filled circle.
    pub fn circle([x, y]: [f32; 2], radius: f32, color: [f32; 4]) -> Self {
        let mut rect = Self::solid([x - radius, y - radius], [x + radius, y + radius], color);
        rect.disc = Some([[0.0; 2]; 4]);
        rect
    }

    pub fn solid(min: [f32; 2], max: [f32; 2], color: [f32; 4]) -> Self {
        Self {
            min,
            max,
            color,
            uv: None,
            overview: false,
            avatar: false,
            additive: false,
            glyph: false,
            disc: None,
            quad: None,
        }
    }

    /// The letter of `size` texels whose top left one is `at`.
    fn glyph(min: [f32; 2], size: [u32; 2], at: [u32; 2], color: [f32; 4]) -> Self {
        let [width, height] = size.map(|axis| axis as f32);
        let [u, v] = at.map(|axis| axis as f32);
        let mut rect = Self::solid(min, [min[0] + width, min[1] + height], color);
        rect.uv = Some([u, v, u + width, v + height]);
        rect.glyph = true;
        rect
    }

    pub fn overview_image(min: [f32; 2], max: [f32; 2], uv: [f32; 4], color: [f32; 4]) -> Self {
        Self {
            min,
            max,
            color,
            uv: Some(uv),
            overview: true,
            avatar: false,
            additive: false,
            glyph: false,
            disc: None,
            quad: None,
        }
    }

    /// A piece of the overview with its corners anywhere on screen.
    pub fn overview_quad(corners: [[f32; 2]; 4], uvs: [[f32; 2]; 4]) -> Self {
        let mut rect = Self::overview_image(corners[0], corners[2], [0.0; 4], [1.0; 4]);
        rect.quad = Some((corners, uvs));
        rect
    }

    pub fn avatar_image(min: [f32; 2], max: [f32; 2], uv: [f32; 4], color: [f32; 4]) -> Self {
        Self {
            min,
            max,
            color,
            uv: Some(uv),
            overview: false,
            avatar: true,
            additive: false,
            glyph: false,
            disc: None,
            quad: None,
        }
    }
}

/// Stock HUD amber (`255 160 0`) with classic `MIN_ALPHA` (~100/255) feel.
#[cfg(test)]
const HUD_COLOR: [f32; 4] = [1.0, 160.0 / 255.0, 0.0, 100.0 / 255.0];

/// What a crosshair is made of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CrosshairShape {
    Cross,
    Circle,
    Square,
    /// The square's corners alone.
    Quad,
    Dot,
}

/// What opens a crosshair's gap.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CrosshairDynamics {
    Still,
    /// Firing, as CS 1.6.
    Fire,
    /// A short kick while firing.
    Kick,
    /// Firing and moving.
    Full,
}

/// The `crosshair_style` values, in the order the options list them.
pub const CROSSHAIR_STYLES: [(&str, CrosshairShape, CrosshairDynamics); 9] = {
    use CrosshairDynamics::{Fire, Full, Kick, Still};
    use CrosshairShape::{Circle, Cross, Dot, Quad, Square};
    [
        ("classic", Cross, Fire),
        ("static", Cross, Still),
        ("dynamic", Cross, Full),
        ("legacy", Cross, Kick),
        ("circle", Circle, Still),
        ("circle_dynamic", Circle, Full),
        ("square", Square, Still),
        ("quad", Quad, Full),
        ("dot", Dot, Still),
    ]
};

#[derive(Clone, Copy, PartialEq)]
pub struct CrosshairStyle {
    pub shape: CrosshairShape,
    /// The outline only on the right and below.
    pub half_outline: bool,
    pub scale: f32,
    pub length: f32,
    pub gap: f32,
    pub thickness: f32,
    pub color: [f32; 4],
    pub shadow: bool,
    pub outline: f32,
    pub t_shape: bool,
    pub dot: bool,
    pub arms: bool,
}

pub fn crosshair(size: [f32; 2], weapon_gap: f32, style: CrosshairStyle) -> Vec<HudRect> {
    let length = (style.length * style.scale).floor().max(1.0);
    let min_gap = (style.gap.min(0.0) * style.scale).floor();
    let gap = ((style.gap + (weapon_gap - 6.0)) * style.scale)
        .floor()
        .max(min_gap);
    let thickness = style.thickness.round().max(1.0);
    let [x, y] = size.map(|axis| (axis * 0.5).floor() - (thickness * 0.5).floor());
    // How far the shape reaches from the middle, as the cross's arms would.
    let reach = (gap + length).max(1.0);
    let mut shapes: Vec<([f32; 2], [f32; 2])> = Vec::with_capacity(8);
    match style.shape {
        CrosshairShape::Cross if style.arms => {
            shapes.push(([x - gap - length, y], [x - gap, y + thickness]));
            shapes.push((
                [x + gap + thickness, y],
                [x + gap + thickness + length, y + thickness],
            ));
            if !style.t_shape {
                shapes.push(([x, y - gap - length], [x + thickness, y - gap]));
            }
            shapes.push((
                [x, y + gap + thickness],
                [x + thickness, y + gap + thickness + length],
            ));
        }
        CrosshairShape::Circle => ring([x, y], thickness, reach, &mut shapes),
        CrosshairShape::Square | CrosshairShape::Quad => {
            let near = [x - reach, y - reach];
            let far = [x + thickness + reach, y + thickness + reach];
            // A quad keeps a piece of each side at its ends.
            let side = if style.shape == CrosshairShape::Square {
                far[0] - near[0]
            } else {
                (length * 0.6).floor().max(thickness + 1.0)
            };
            for top in [near[1], far[1] - thickness] {
                shapes.push(([near[0], top], [near[0] + side, top + thickness]));
                if style.shape == CrosshairShape::Quad {
                    shapes.push(([far[0] - side, top], [far[0], top + thickness]));
                }
            }
            for left in [near[0], far[0] - thickness] {
                let (from, to) = (near[1] + thickness, far[1] - thickness);
                if style.shape == CrosshairShape::Square {
                    shapes.push(([left, from], [left + thickness, to]));
                } else {
                    shapes.push(([left, from], [left + thickness, near[1] + side]));
                    shapes.push(([left, far[1] - side], [left + thickness, to]));
                }
            }
        }
        _ => {}
    }
    if style.dot || style.shape == CrosshairShape::Dot {
        shapes.push(([x, y], [x + thickness, y + thickness]));
    }

    let mut rects = Vec::with_capacity(shapes.len() * 6);
    let black = [0.0, 0.0, 0.0, style.color[3]];
    if style.shadow {
        rects.extend(
            shapes.iter().map(|&(min, max)| {
                HudRect::solid(min.map(|v| v + 1.0), max.map(|v| v + 1.0), black)
            }),
        );
    }
    let outline = style.outline.round();
    if outline > 0.0 {
        // Strips round each piece leave a see-through fill clear. All of
        // them go under all fills, so touching pieces stay clean.
        for &([left, top], [right, bottom]) in &shapes {
            let near = if style.half_outline { 0.0 } else { outline };
            let below = HudRect::solid(
                [left - near, bottom],
                [right + outline, bottom + outline],
                black,
            );
            let beside = HudRect::solid([right, top], [right + outline, bottom], black);
            rects.extend([below, beside]);
            if !style.half_outline {
                rects.extend([
                    HudRect::solid(
                        [left - outline, top - outline],
                        [right + outline, top],
                        black,
                    ),
                    HudRect::solid([left - outline, top], [left, bottom], black),
                ]);
            }
        }
    }
    rects.extend(
        shapes
            .into_iter()
            .map(|(min, max)| HudRect::solid(min, max, style.color)),
    );
    rects
}

/// A ring round the dot at `[x, y]`, `radius` pixels to its inner edge, as
/// the pixel rows it covers.
fn ring([x, y]: [f32; 2], width: f32, radius: f32, shapes: &mut Vec<([f32; 2], [f32; 2])>) {
    let center = [x + width * 0.5, y + width * 0.5];
    let outer = radius + width;
    let half = |of: f32, dy: f32| (of * of - dy * dy).max(0.0).sqrt().round();
    let mut row = -outer.ceil();
    while row < outer {
        let dy = row + 0.5;
        if dy.abs() < outer {
            let top = (center[1] + row).floor();
            let (far, near) = (half(outer, dy), half(radius, dy));
            let mut span = |from: f32, to: f32| {
                if to > from {
                    shapes.push((
                        [(center[0] + from).floor(), top],
                        [(center[0] + to).floor(), top + 1.0],
                    ));
                }
            };
            if dy.abs() < radius {
                span(-far, -near);
                span(near, far);
            } else {
                span(-far, far);
            }
        }
        row += 1.0;
    }
}

/// The segments of each digit, a..g clockwise from the top, then the
/// middle.
const DIGITS: [u8; 10] = [
    0b011_1111, 0b000_0110, 0b101_1011, 0b100_1111, 0b110_0110, 0b110_1101, 0b111_1101, 0b000_0111,
    0b111_1111, 0b110_1111,
];

/// `value` in seven-segment digits `height` pixels tall, its right edge
/// at `right` and its top at `top`.
pub fn number(value: u32, right: f32, top: f32, height: f32, color: [f32; 4]) -> Vec<HudRect> {
    let width = height * 0.55;
    let thick = (height * 0.12).max(2.0);
    let advance = width + thick * 1.5;
    let text = value.to_string();
    let mut rects = Vec::new();
    for (index, digit) in text.bytes().rev().enumerate() {
        let segments = DIGITS[usize::from(digit - b'0')];
        let x = right - (index as f32 + 1.0) * advance;
        let half = height * 0.5;
        let bars = [
            ([x, top], [x + width, top + thick]),
            ([x + width - thick, top], [x + width, top + half]),
            ([x + width - thick, top + half], [x + width, top + height]),
            ([x, top + height - thick], [x + width, top + height]),
            ([x, top + half], [x + thick, top + height]),
            ([x, top], [x + thick, top + half]),
            (
                [x, top + half - thick * 0.5],
                [x + width, top + half + thick * 0.5],
            ),
        ];
        for (bit, (min, max)) in bars.into_iter().enumerate() {
            if segments & (1 << bit) != 0 {
                rects.push(HudRect::solid(min, max, color));
            }
        }
    }
    rects
}

fn hud_font() -> Option<&'static FontArc> {
    static FONT: OnceLock<Option<FontArc>> = OnceLock::new();
    FONT.get_or_init(|| {
        #[cfg(windows)]
        {
            let windir = std::env::var_os("WINDIR")
                .map(std::path::PathBuf::from)
                .unwrap_or_else(|| std::path::PathBuf::from(r"C:\Windows"));
            let fonts = windir.join("Fonts");
            for file in ["tahoma.ttf", "verdana.ttf", "segoeui.ttf", "arial.ttf"] {
                if let Ok(bytes) = std::fs::read(fonts.join(file))
                    && let Ok(font) = FontArc::try_from_vec(bytes)
                {
                    return Some(font);
                }
            }
            return None;
        }
        #[cfg(not(windows))]
        {
            const CANDIDATES: &[&str] = &[
                "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
                "/usr/share/fonts/TTF/DejaVuSans.ttf",
                "/usr/share/fonts/dejavu/DejaVuSans.ttf",
            ];
            for path in CANDIDATES {
                if let Ok(bytes) = std::fs::read(path)
                    && let Ok(font) = FontArc::try_from_vec(bytes)
                {
                    return Some(font);
                }
            }
            // Fontconfig lookup used by the menu stack.
            let output = std::process::Command::new("fc-match")
                .args(["-f", "%{file}", "DejaVu Sans:weight=regular"])
                .output()
                .ok()?;
            let path = std::str::from_utf8(&output.stdout).ok()?.trim();
            (!path.is_empty())
                .then(|| std::fs::read(path).ok())
                .flatten()
                .and_then(|bytes| FontArc::try_from_vec(bytes).ok())
        }
    })
    .as_ref()
}

/// Bold sans-serif font matching NextClient / CS 1.6 `EngineFont` (Verdana Bold).
fn chat_font() -> Option<&'static FontArc> {
    static FONT: OnceLock<Option<FontArc>> = OnceLock::new();
    FONT.get_or_init(|| {
        #[cfg(windows)]
        {
            let windir = std::env::var_os("WINDIR")
                .map(std::path::PathBuf::from)
                .unwrap_or_else(|| std::path::PathBuf::from(r"C:\Windows"));
            let fonts = windir.join("Fonts");
            for file in [
                "verdanab.ttf",
                "tahomabd.ttf",
                "segoeuib.ttf",
                "arialbd.ttf",
            ] {
                if let Ok(bytes) = std::fs::read(fonts.join(file))
                    && let Ok(font) = FontArc::try_from_vec(bytes)
                {
                    return Some(font);
                }
            }
            return hud_font().cloned();
        }
        #[cfg(not(windows))]
        {
            // Only Verdana itself: fontconfig answers with any other face,
            // while the stock client falls back to DejaVu Sans Bold.
            if let Ok(output) = std::process::Command::new("fc-match")
                .args(["-f", "%{family}\n%{file}", "Verdana:weight=bold"])
                .output()
                && let Ok(answer) = std::str::from_utf8(&output.stdout)
                && let Some((family, path)) = answer.split_once('\n')
            {
                let path = path.trim();
                if family.contains("Verdana")
                    && let Ok(bytes) = std::fs::read(path)
                    && let Ok(font) = FontArc::try_from_vec(bytes)
                {
                    return Some(font);
                }
            }
            const CANDIDATES: &[&str] = &[
                "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
                "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf",
                "/usr/share/fonts/dejavu/DejaVuSans-Bold.ttf",
            ];
            for path in CANDIDATES {
                if let Ok(bytes) = std::fs::read(path)
                    && let Ok(font) = FontArc::try_from_vec(bytes)
                {
                    return Some(font);
                }
            }
            hud_font().cloned()
        }
    })
    .as_ref()
}

/// Pixel height of `EngineFont` in `TrackerScheme.res` for the given screen height.
pub fn chat_font_height(screen_height: f32) -> f32 {
    // Measured against stock CS 1.6 on a 1011 px high window: 23 px between lines.
    (screen_height / 50.0).round().max(12.0)
}

/// Font height for server menus and `HudText`/DHUD messages, which stock CS 1.6
/// draws larger than chat: 22 px on a 1011 px high window.
pub fn message_font_height(screen_height: f32) -> f32 {
    (screen_height / 46.0).round().max(13.0)
}

/// Draws `value` with its baseline under `y`, each letter over its `shadow`
/// one pixel down and right. Returns the horizontal advance in pixels.
fn draw_letters(
    rects: &mut Vec<HudRect>,
    font: &FontArc,
    face: Face,
    value: &str,
    [x, y]: [f32; 2],
    px: f32,
    color: [f32; 4],
    shadow: Option<[f32; 4]>,
) -> f32 {
    let scaled = font.as_scaled(PxScale::from(px));
    let baseline = (y + scaled.ascent()).round();
    let start_x = x.round();
    let mut pen = start_x;
    let mut previous = None;
    GLYPHS.with_borrow_mut(|atlas| {
        for ch in value.chars() {
            let glyph = atlas.glyph(font, face, px, ch);
            if let Some(previous) = previous {
                pen += scaled.kern(previous, glyph.id);
            }
            previous = Some(glyph.id);
            if let Some(image) = glyph.image {
                let origin = [
                    (pen + image.offset[0]).round(),
                    (baseline + image.offset[1]).round(),
                ];
                match image.at {
                    Some(at) => {
                        let shadow = shadow.map(|color| (1.0, color));
                        for (shift, color) in shadow.into_iter().chain([(0.0, color)]) {
                            let min = origin.map(|axis| axis + shift);
                            rects.push(HudRect::glyph(min, image.size, at, color));
                        }
                    }
                    None => rasterize(font, face, px, glyph.id, |_, size, texels| {
                        draw_texels(rects, origin, size, texels, color, shadow);
                    }),
                }
            }
            pen += glyph.advance;
        }
    });
    pen - start_x
}

/// Draws a letter texel by texel, for one that found no room in the atlas.
fn draw_texels(
    rects: &mut Vec<HudRect>,
    origin: [f32; 2],
    [width, _]: [u32; 2],
    texels: &[f32],
    color: [f32; 4],
    shadow: Option<[f32; 4]>,
) {
    for (index, &alpha) in texels.iter().enumerate() {
        if alpha == 0.0 {
            continue;
        }
        let index = index as u32;
        let min = [
            origin[0] + (index % width) as f32,
            origin[1] + (index / width) as f32,
        ];
        let shadow = shadow.map(|color| (1.0, color));
        for (shift, mut color) in shadow.into_iter().chain([(0.0, color)]) {
            color[3] *= alpha;
            let min = min.map(|axis| axis + shift);
            rects.push(HudRect::solid(min, min.map(|axis| axis + 1.0), color));
        }
    }
}

/// Draws NextClient / CS 1.6 `EngineFont` chat text with a 1px drop shadow.
/// Returns the horizontal advance in pixels so multi-color segments can chain.
pub fn chat_text(
    rects: &mut Vec<HudRect>,
    value: &str,
    position: [f32; 2],
    px: f32,
    color: [f32; 4],
) -> f32 {
    let Some(font) = chat_font() else {
        return 0.0;
    };
    let shadow = Some([0.0, 0.0, 0.0, color[3] * 0.85]);
    draw_letters(rects, font, Face::Bold, value, position, px, color, shadow)
}

/// Draws `EngineFont` text the way stock menus and `HudMessage`s do: no
/// shadow, its colour added to what is behind it.
pub fn glow_text(
    rects: &mut Vec<HudRect>,
    value: &str,
    position: [f32; 2],
    px: f32,
    color: [f32; 4],
) -> f32 {
    let Some(font) = chat_font() else {
        return 0.0;
    };
    let start = rects.len();
    let advance = draw_letters(rects, font, Face::Bold, value, position, px, color, None);
    for rect in &mut rects[start..] {
        rect.additive = true;
    }
    advance
}

/// Width in pixels of `value` as `chat_text` draws it at `px`.
pub fn chat_text_width(value: &str, px: f32) -> f32 {
    let Some(font) = chat_font() else {
        return 0.0;
    };
    let scaled = font.as_scaled(PxScale::from(px));
    let mut width = 0.0;
    let mut previous = None;
    for ch in value.chars() {
        let id = scaled.glyph_id(ch);
        if let Some(prev) = previous {
            width += scaled.kern(prev, id);
        }
        previous = Some(id);
        width += scaled.h_advance(id);
    }
    width
}

/// Width in pixels of `value` as `text` draws it at `scale`.
pub fn text_width(value: &str, scale: f32) -> f32 {
    let Some(font) = hud_font() else {
        return 0.0;
    };
    let scaled = font.as_scaled(PxScale::from((scale * 11.0).round().max(10.0)));
    value
        .chars()
        .map(|ch| scaled.h_advance(scaled.glyph_id(ch)))
        .sum()
}

/// Draws crisp antialiased text (including Cyrillic) via DejaVu Sans.
/// `scale` is the HUD pixel scale (≈ height/420); glyph size tracks it.
pub fn text(
    rects: &mut Vec<HudRect>,
    value: &str,
    position: [f32; 2],
    scale: f32,
    color: [f32; 4],
) {
    let Some(font) = hud_font() else {
        return;
    };
    let px = (scale * 11.0).round().max(10.0);
    draw_letters(rects, font, Face::Regular, value, position, px, color, None);
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct HudVertex {
    position: [f32; 2],
    uv: [f32; 2],
    color: [f32; 4],
    /// 0 = solid colour, 1 = the HUD sprite atlas, 2 = the overview,
    /// 3 = avatars, 4 = letters.
    textured: f32,
    additive: f32,
    /// From the middle of a disc, one at its rim; zero outside discs.
    local: [f32; 2],
}

const SHADER: &str = "
struct Screen { size: vec4<f32> }
@group(0) @binding(0) var<uniform> screen: Screen;
@group(0) @binding(1) var atlas: texture_2d<f32>;
@group(0) @binding(2) var atlas_sampler: sampler;
@group(0) @binding(3) var overview: texture_2d<f32>;
@group(0) @binding(4) var avatars: texture_2d<f32>;
@group(0) @binding(5) var glyphs: texture_2d<f32>;

struct Out {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
    @location(2) textured: f32,
    @location(3) additive: f32,
    @location(4) local: vec2<f32>,
}

@vertex
fn vs_main(
    @location(0) position: vec2<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) color: vec4<f32>,
    @location(3) textured: f32,
    @location(4) additive: f32,
    @location(5) local: vec2<f32>,
) -> Out {
    var out: Out;
    let ndc = position / screen.size.xy * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0);
    out.position = vec4<f32>(ndc, 0.0, 1.0);
    out.uv = uv;
    out.color = color;
    out.textured = textured;
    out.additive = additive;
    out.local = local;
    return out;
}

@fragment
fn fs_main(in: Out) -> @location(0) vec4<f32> {
    var color = in.color;
    if (in.textured > 3.5) {
        color.a *= textureLoad(glyphs, vec2<i32>(in.uv), 0).r;
    } else if (in.textured > 2.5) {
        color *= textureSample(avatars, atlas_sampler, in.uv);
    } else if (in.textured > 1.5) {
        color *= textureSample(overview, atlas_sampler, in.uv);
    } else if (in.textured > 0.5) {
        color *= textureSample(atlas, atlas_sampler, in.uv);
    }
    // A soft pixel at the rim of a disc; nothing past the map's edges.
    let distance = length(in.local);
    color.a *= 1.0 - smoothstep(1.0 - fwidth(distance), 1.0, distance);
    if (in.textured > 1.5 && in.textured < 2.5 && any(in.uv != clamp(in.uv, vec2<f32>(0.0), vec2<f32>(1.0)))) {
        color.a = 0.0;
    }
    // Premultiplied: zero alpha leaves the view in place and adds to it.
    return vec4<f32>(color.rgb * color.a, color.a * (1.0 - in.additive));
}
";

pub struct HudRenderer {
    pipeline: wgpu::RenderPipeline,
    bind_layout: wgpu::BindGroupLayout,
    screen_buffer: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    atlas_texture: wgpu::Texture,
    atlas_size: [u32; 2],
    atlas_revision: u64,
    overview_texture: wgpu::Texture,
    overview_size: [u32; 2],
    overview_gen: u64,
    avatar_texture: wgpu::Texture,
    avatar_size: [u32; 2],
    avatar_gen: u64,
    glyph_texture: wgpu::Texture,
    glyphs_uploaded: Uploaded,
    atlas_sampler: wgpu::Sampler,
    vertices: wgpu::Buffer,
    /// The vertices of the last `prepare`, kept for their memory.
    scratch: Vec<HudVertex>,
}

impl HudRenderer {
    pub fn new(
        device: &wgpu::Device,
        color_format: wgpu::TextureFormat,
        depth_format: wgpu::TextureFormat,
        samples: u32,
    ) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("hud"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let screen_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("hud screen"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let stub = |label| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width: 1,
                    height: 1,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
        };
        let atlas_texture = stub("hud atlas");
        let overview_texture = stub("hud overview");
        let avatar_texture = stub("hud avatars");
        let glyph_texture = create_glyph_texture(device, [1, 1]);
        let atlas_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("hud atlas"),
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            ..Default::default()
        });
        let tex_entry = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let bind_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("hud"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                tex_entry(1),
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                tex_entry(3),
                tex_entry(4),
                wgpu::BindGroupLayoutEntry {
                    binding: 5,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
            ],
        });
        let bind_group = make_hud_bind_group(
            device,
            &bind_layout,
            &screen_buffer,
            &atlas_texture,
            &overview_texture,
            &avatar_texture,
            &glyph_texture,
            &atlas_sampler,
        );
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("hud"),
            bind_group_layouts: &[Some(&bind_layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("hud"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: size_of::<HudVertex>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![
                        0 => Float32x2,
                        1 => Float32x2,
                        2 => Float32x4,
                        3 => Float32,
                        4 => Float32,
                        5 => Float32x2
                    ],
                })],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: depth_format,
                depth_write_enabled: Some(false),
                depth_compare: Some(wgpu::CompareFunction::Always),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: wgpu::MultisampleState {
                count: samples,
                ..Default::default()
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: color_format,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        HudRenderer {
            pipeline,
            bind_layout,
            screen_buffer,
            bind_group,
            atlas_texture,
            atlas_size: [1, 1],
            atlas_revision: 0,
            overview_texture,
            overview_size: [1, 1],
            overview_gen: 0,
            avatar_texture,
            avatar_size: [1, 1],
            avatar_gen: 0,
            glyph_texture,
            glyphs_uploaded: Uploaded::default(),
            atlas_sampler,
            vertices: vertex_buffer(device, FIRST_VERTICES),
            scratch: Vec::new(),
        }
    }

    /// Uploads the packed `sprites/hud.txt` atlas used by textured HUD rects
    /// when `revision` changes.
    pub fn set_atlas(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        rgba: &[u8],
        size: [u32; 2],
        revision: u64,
    ) {
        if self.atlas_revision == revision {
            return;
        }
        if !upload_rgba(
            device,
            queue,
            &mut self.atlas_texture,
            &mut self.atlas_size,
            "hud atlas",
            rgba,
            size,
        ) {
            return;
        }
        self.atlas_revision = revision;
        self.rebuild_bind_group(device);
    }

    /// Uploads the spectator overview BMP layer when `revision` changes.
    pub fn set_overview(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        rgba: &[u8],
        size: [u32; 2],
        revision: u64,
    ) {
        if self.overview_gen == revision && self.overview_size == size {
            return;
        }
        if !upload_rgba(
            device,
            queue,
            &mut self.overview_texture,
            &mut self.overview_size,
            "hud overview",
            rgba,
            size,
        ) {
            return;
        }
        self.overview_gen = revision;
        self.rebuild_bind_group(device);
    }

    /// Uploads the packed player avatar atlas when `revision` changes.
    pub fn set_avatars(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        rgba: &[u8],
        size: [u32; 2],
        revision: u64,
    ) {
        if self.avatar_gen == revision && self.avatar_size == size {
            return;
        }
        if !upload_rgba(
            device,
            queue,
            &mut self.avatar_texture,
            &mut self.avatar_size,
            "hud avatars",
            rgba,
            size,
        ) {
            return;
        }
        self.avatar_gen = revision;
        self.rebuild_bind_group(device);
    }

    fn rebuild_bind_group(&mut self, device: &wgpu::Device) {
        self.bind_group = make_hud_bind_group(
            device,
            &self.bind_layout,
            &self.screen_buffer,
            &self.atlas_texture,
            &self.overview_texture,
            &self.avatar_texture,
            &self.glyph_texture,
            &self.atlas_sampler,
        );
    }

    /// Brings the letters of this frame to the GPU.
    fn upload_glyphs(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) {
        GLYPHS.with_borrow_mut(|atlas| {
            let [width, height] = atlas.size();
            if let Some(rows) = atlas.missing(&mut self.glyphs_uploaded) {
                if self.glyph_texture.height() != height {
                    self.glyph_texture = create_glyph_texture(device, [width, height]);
                    self.rebuild_bind_group(device);
                }
                queue.write_texture(
                    wgpu::TexelCopyTextureInfo {
                        texture: &self.glyph_texture,
                        mip_level: 0,
                        origin: wgpu::Origin3d {
                            x: 0,
                            y: rows.first,
                            z: 0,
                        },
                        aspect: wgpu::TextureAspect::All,
                    },
                    bytemuck::cast_slice(rows.texels),
                    wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(width * size_of::<f32>() as u32),
                        rows_per_image: None,
                    },
                    wgpu::Extent3d {
                        width,
                        height: rows.count,
                        depth_or_array_layers: 1,
                    },
                );
            }
            atlas.end_frame();
        });
    }

    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        size: [f32; 2],
        rects: &[HudRect],
    ) {
        queue.write_buffer(
            &self.screen_buffer,
            0,
            bytemuck::cast_slice(&[size[0], size[1], 0.0, 0.0]),
        );
        self.upload_glyphs(device, queue);
        self.scratch.clear();
        self.scratch.extend(rects.iter().flat_map(|rect| {
            let [x0, y0] = rect.min;
            let [x1, y1] = rect.max;
            let (uvs, textured) = match rect.uv {
                Some([u0, v0, u1, v1]) => {
                    let flag = if rect.glyph {
                        4.0
                    } else if rect.avatar {
                        3.0
                    } else if rect.overview {
                        2.0
                    } else {
                        1.0
                    };
                    (
                        [[u0, v0], [u1, v0], [u1, v1], [u0, v0], [u1, v1], [u0, v1]],
                        flag,
                    )
                }
                None => ([[0.0; 2]; 6], 0.0),
            };
            let (uvs, locals) = match rect.disc {
                Some(corners) => {
                    let uvs = if rect.overview {
                        [0, 1, 2, 0, 2, 3].map(|i: usize| corners[i])
                    } else {
                        uvs
                    };
                    let rim = [[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]];
                    (uvs, [0, 1, 2, 0, 2, 3].map(|i: usize| rim[i]))
                }
                None => (uvs, [[0.0; 2]; 6]),
            };
            let mut positions = [[x0, y0], [x1, y0], [x1, y1], [x0, y0], [x1, y1], [x0, y1]];
            let mut uvs = uvs;
            if let Some((corners, coords)) = rect.quad {
                positions = [0, 1, 2, 0, 2, 3].map(|i: usize| corners[i]);
                uvs = [0, 1, 2, 0, 2, 3].map(|i: usize| coords[i]);
            }
            positions
                .into_iter()
                .zip(uvs)
                .zip(locals)
                .map(move |((position, uv), local)| HudVertex {
                    local,
                    position,
                    uv,
                    color: rect.color,
                    textured,
                    additive: f32::from(u8::from(rect.additive)),
                })
        }));
        let bytes: &[u8] = bytemuck::cast_slice(&self.scratch);
        if bytes.is_empty() {
            return;
        }
        if bytes.len() as u64 > self.vertices.size() {
            self.vertices = vertex_buffer(device, self.scratch.len().next_power_of_two());
        }
        queue.write_buffer(&self.vertices, 0, bytes);
    }

    pub fn draw(&self, pass: &mut wgpu::RenderPass) {
        if self.scratch.is_empty() {
            return;
        }
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.bind_group, &[]);
        pass.set_vertex_buffer(0, self.vertices.slice(..));
        pass.draw(0..self.scratch.len() as u32, 0..1);
    }
}

/// Room for a few hundred rectangles; more make the buffer grow.
const FIRST_VERTICES: usize = 4096;

fn vertex_buffer(device: &wgpu::Device, vertices: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("hud"),
        size: (vertices * size_of::<HudVertex>()) as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

/// Full floats keep the opacity of a letter's edge exact.
fn create_glyph_texture(device: &wgpu::Device, [width, height]: [u32; 2]) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("hud letters"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::R32Float,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
        texture_binding_view_dimension: None,
    })
}

fn make_hud_bind_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    screen: &wgpu::Buffer,
    atlas: &wgpu::Texture,
    overview: &wgpu::Texture,
    avatars: &wgpu::Texture,
    glyphs: &wgpu::Texture,
    sampler: &wgpu::Sampler,
) -> wgpu::BindGroup {
    let atlas_view = atlas.create_view(&Default::default());
    let overview_view = overview.create_view(&Default::default());
    let avatars_view = avatars.create_view(&Default::default());
    let glyphs_view = glyphs.create_view(&Default::default());
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("hud"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: screen.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(&atlas_view),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: wgpu::BindingResource::TextureView(&overview_view),
            },
            wgpu::BindGroupEntry {
                binding: 4,
                resource: wgpu::BindingResource::TextureView(&avatars_view),
            },
            wgpu::BindGroupEntry {
                binding: 5,
                resource: wgpu::BindingResource::TextureView(&glyphs_view),
            },
        ],
    })
}

fn upload_rgba(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    texture: &mut wgpu::Texture,
    stored: &mut [u32; 2],
    label: &str,
    rgba: &[u8],
    size: [u32; 2],
) -> bool {
    if size[0] == 0 || size[1] == 0 || rgba.len() < (size[0] * size[1] * 4) as usize {
        return false;
    }
    if *stored != size {
        *texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width: size[0],
                height: size[1],
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        *stored = size;
    }
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        rgba,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(size[0] * 4),
            rows_per_image: Some(size[1]),
        },
        wgpu::Extent3d {
            width: size[0],
            height: size[1],
            depth_or_array_layers: 1,
        },
    );
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_style_stays_round_the_middle() {
        let mut settings = crate::settings::Settings::default();
        for (name, shape, _) in CROSSHAIR_STYLES {
            settings.set("crosshair_style", name).unwrap();
            let rects = crosshair([200.0, 200.0], 6.0, settings.crosshair_style(1024.0));
            assert!(!rects.is_empty(), "{name}");
            for rect in &rects {
                assert!(
                    rect.min[0] < rect.max[0] && rect.min[1] < rect.max[1],
                    "{name}"
                );
                assert!(rect.min.iter().all(|&at| at > 60.0), "{name}");
                assert!(rect.max.iter().all(|&at| at < 140.0), "{name}");
            }
            // Only the dot has anything in the very middle.
            let middle = rects.iter().any(|rect| {
                rect.min.iter().all(|&at| at <= 100.0) && rect.max.iter().all(|&at| at >= 100.0)
            });
            assert_eq!(middle, shape == CrosshairShape::Dot, "{name}");
        }
    }

    #[test]
    fn detailed_crosshair_draws_t_shape_with_dot_and_shadow() {
        let mut style = crate::settings::Settings::default().crosshair_style(1024.0);
        style.thickness = 3.0;
        style.length = 12.0;
        style.t_shape = true;
        style.dot = true;
        style.shadow = true;
        let rects = crosshair([100.0, 100.0], 6.0, style);
        assert_eq!(rects.len(), 8);
        assert!(rects[..4].iter().all(|rect| rect.color[..3] == [0.0; 3]));
        assert!(rects[4..].iter().all(|rect| rect.min[1] >= 49.0));
        assert_eq!(rects[4].max[0] - rects[4].min[0], 12.0);
        assert_eq!(rects[7].min, [49.0, 49.0]);
        assert_eq!(rects[7].max, [52.0, 52.0]);

        style.arms = false;
        style.shadow = false;
        assert_eq!(
            crosshair([100.0, 100.0], 6.0, style).as_slice(),
            &rects[7..]
        );
    }

    #[test]
    fn crosshair_outline_keeps_the_fill_clear_and_negative_gap_moves_arms_inward() {
        let mut style = crate::settings::Settings::default().crosshair_style(1024.0);
        style.outline = 2.0;
        style.gap = -2.0;
        let rects = crosshair([100.0, 100.0], 6.0, style);
        assert_eq!(rects.len(), 20);
        assert_eq!(rects[16].max[0], 52.0);
        assert_eq!(rects[16].color, style.color);
        for strip in &rects[..4] {
            let arm = rects[16];
            assert!(
                strip.max[0] <= arm.min[0]
                    || strip.min[0] >= arm.max[0]
                    || strip.max[1] <= arm.min[1]
                    || strip.min[1] >= arm.max[1]
            );
        }
    }

    #[test]
    fn a_letter_is_one_quad_over_its_shadow() {
        if chat_font().is_none() {
            return;
        }
        let draw = || {
            let mut rects = Vec::new();
            let advance = chat_text(&mut rects, "Ку ку", [10.0, 20.0], 22.0, [1.0; 4]);
            (rects, advance)
        };
        let (rects, advance) = draw();
        assert_eq!(rects.len(), 8);
        assert!((advance - chat_text_width("Ку ку", 22.0)).abs() < 0.01);
        for pair in rects.as_chunks::<2>().0 {
            let [shadow, letter] = pair;
            assert!(shadow.glyph && letter.glyph);
            assert_eq!(shadow.uv, letter.uv);
            assert_eq!(shadow.min, letter.min.map(|axis| axis + 1.0));
            assert_eq!(shadow.color, [0.0, 0.0, 0.0, 0.85]);
        }
        // The same letters again come from the same places.
        assert_eq!(draw().0, rects);
    }

    #[test]
    fn a_letter_without_room_is_drawn_by_texels() {
        let mut rects = Vec::new();
        let shadow = Some([0.0, 0.0, 0.0, 0.5]);
        let texels = [0.0, 1.0, 0.5, 0.0];
        draw_texels(&mut rects, [5.0, 5.0], [2, 2], &texels, [1.0; 4], shadow);
        assert_eq!(
            rects,
            [
                HudRect::solid([7.0, 6.0], [8.0, 7.0], [0.0, 0.0, 0.0, 0.5]),
                HudRect::solid([6.0, 5.0], [7.0, 6.0], [1.0; 4]),
                HudRect::solid([6.0, 7.0], [7.0, 8.0], [0.0, 0.0, 0.0, 0.25]),
                HudRect::solid([5.0, 6.0], [6.0, 7.0], [1.0, 1.0, 1.0, 0.5]),
            ]
        );
    }

    #[test]
    fn numbers_light_their_segments() {
        // 8 lights all seven, 1 two.
        assert_eq!(number(8, 100.0, 0.0, 20.0, HUD_COLOR).len(), 7);
        assert_eq!(number(1, 100.0, 0.0, 20.0, HUD_COLOR).len(), 2);
        assert_eq!(number(18, 100.0, 0.0, 20.0, HUD_COLOR).len(), 9);
    }
}
