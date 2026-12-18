//! Icons of the server list, drawn from shapes at the size they appear on
//! screen, so they stay sharp at any interface scale.

use std::{cell::RefCell, collections::HashMap, sync::Arc};

use crate::tga::Tga;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Icon {
    /// White header icons.
    Lock,
    Bot,
    Globe,
    /// White "VAC" lettering, for the header and on its plate.
    Vac,
    GoldLock,
    VacPlate,
    /// Plates behind a bot count of one and of two or three digits.
    Pill,
    WidePill,
}

impl Icon {
    pub const ALL: [Self; 8] = [
        Self::Lock,
        Self::Bot,
        Self::Globe,
        Self::Vac,
        Self::GoldLock,
        Self::VacPlate,
        Self::Pill,
        Self::WidePill,
    ];

    /// Size in interface units.
    pub const fn size(self) -> [f32; 2] {
        match self {
            Self::Lock | Self::Bot | Self::Globe | Self::GoldLock => [14.0, 14.0],
            Self::Vac | Self::VacPlate => [22.0, 12.0],
            Self::Pill => [14.0, 12.0],
            Self::WidePill => [20.0, 12.0],
        }
    }
}

const WHITE: [u8; 3] = [255, 255, 255];

/// Distance to a rectangle with round corners, negative inside.
fn round_rect(p: [f32; 2], [x, y, w, h]: [f32; 4], radius: f32) -> f32 {
    let dx = (p[0] - x - w * 0.5).abs() - w * 0.5 + radius;
    let dy = (p[1] - y - h * 0.5).abs() - h * 0.5 + radius;
    dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - radius
}

fn circle(p: [f32; 2], center: [f32; 2], radius: f32) -> f32 {
    (p[0] - center[0]).hypot(p[1] - center[1]) - radius
}

fn segment(p: [f32; 2], a: [f32; 2], b: [f32; 2]) -> f32 {
    let (px, py) = (p[0] - a[0], p[1] - a[1]);
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let t = ((px * dx + py * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
    (px - dx * t).hypot(py - dy * t)
}

/// Close enough to the distance to an ellipse for a thin outline.
fn ellipse(p: [f32; 2], center: [f32; 2], [a, b]: [f32; 2]) -> f32 {
    let (x, y) = (p[0] - center[0], p[1] - center[1]);
    let value = (x / a).hypot(y / b);
    let slope = (x / (a * a)).hypot(y / (b * b)) / value.max(1e-3);
    (value - 1.0) / slope.max(1e-3)
}

fn gradient(top: [u8; 3], bottom: [u8; 3], t: f32) -> [u8; 3] {
    let t = t.clamp(0.0, 1.0);
    std::array::from_fn(|i| (f32::from(top[i]) * (1.0 - t) + f32::from(bottom[i]) * t) as u8)
}

/// Color of the icon at a point given in interface units, if it covers it.
fn color(icon: Icon, p: [f32; 2]) -> Option<[u8; 3]> {
    let [x, y] = p;
    match icon {
        Icon::Lock | Icon::GoldLock => {
            let gold = icon == Icon::GoldLock;
            let keyhole = circle(p, [7.0, 9.0], 1.15) <= 0.0
                || round_rect(p, [6.45, 9.0, 1.1, 2.4], 0.0) <= 0.0;
            if round_rect(p, [2.0, 6.0, 10.0, 7.2], 1.4) <= 0.0 {
                return match (gold, keyhole) {
                    (true, true) => Some([90, 63, 12]),
                    (true, false) => {
                        Some(gradient([245, 215, 101], [199, 150, 44], (y - 6.0) / 7.2))
                    }
                    (false, true) => None,
                    (false, false) => Some(WHITE),
                };
            }
            let arch = if y <= 4.4 {
                circle(p, [7.0, 4.4], 3.0).abs()
            } else {
                segment(p, [4.0, 4.4], [4.0, 7.0]).min(segment(p, [10.0, 4.4], [10.0, 7.0]))
            };
            let shackle = if gold { [213, 217, 210] } else { WHITE };
            (arch <= 0.8).then_some(shackle)
        }
        Icon::Bot => {
            let face = circle(p, [4.9, 7.0], 1.15) <= 0.0
                || circle(p, [9.1, 7.0], 1.15) <= 0.0
                || round_rect(p, [4.5, 9.4, 5.0, 1.0], 0.5) <= 0.0;
            let head = round_rect(p, [1.9, 3.4, 10.2, 9.0], 2.2) <= 0.0 && !face;
            let rest = circle(p, [7.0, 1.4], 1.1) <= 0.0
                || round_rect(p, [6.5, 1.6, 1.0, 2.0], 0.0) <= 0.0
                || round_rect(p, [0.0, 6.0, 1.3, 3.4], 0.6) <= 0.0
                || round_rect(p, [12.7, 6.0, 1.3, 3.4], 0.6) <= 0.0;
            (head || rest).then_some(WHITE)
        }
        Icon::Globe => {
            let line = circle(p, [7.0, 7.0], 5.9)
                .abs()
                .min(ellipse(p, [7.0, 7.0], [2.6, 5.9]).abs())
                .min(segment(p, [1.1, 7.0], [12.9, 7.0]))
                .min(segment(p, [2.0, 4.2], [12.0, 4.2]))
                .min(segment(p, [2.0, 9.8], [12.0, 9.8]));
            (line <= 0.55).then_some(WHITE)
        }
        Icon::Vac => {
            let strokes: [([f32; 2], [f32; 2]); 5] = [
                ([3.4, 3.2], [5.6, 8.8]),
                ([5.6, 8.8], [7.8, 3.2]),
                ([8.8, 8.8], [11.0, 3.2]),
                ([11.0, 3.2], [13.2, 8.8]),
                ([9.7, 7.0], [12.3, 7.0]),
            ];
            let letters = strokes.iter().any(|&(a, b)| segment(p, a, b) <= 0.75);
            // The C: a circle open to the right.
            let open = (y - 6.0).abs().atan2(x - 17.4) < 0.85;
            let c = !open && circle(p, [17.4, 6.0], 2.75).abs() <= 0.75;
            (letters || c).then_some(WHITE)
        }
        Icon::VacPlate => (round_rect(p, [0.0, 0.0, 22.0, 12.0], 3.0) <= 0.0)
            .then(|| gradient([111, 174, 90], [77, 138, 61], y / 12.0)),
        Icon::Pill | Icon::WidePill => {
            let [w, h] = icon.size();
            (round_rect(p, [0.0, 0.0, w, h], 3.0) <= 0.0).then_some([93, 107, 84])
        }
    }
}

/// The icon `width` by `height` pixels, inside a clear one pixel border that
/// lets the renderer's linear sampling keep the edges.
fn draw(icon: Icon, width: u32, height: u32) -> Tga {
    const SAMPLES: u32 = 4;
    let [w, h] = icon.size();
    let mut rgba = Vec::with_capacity(((width + 2) * (height + 2) * 4) as usize);
    for py in 0..height + 2 {
        for px in 0..width + 2 {
            let (mut sum, mut hits) = ([0_u32; 3], 0);
            if (1..=width).contains(&px) && (1..=height).contains(&py) {
                for sample in 0..SAMPLES * SAMPLES {
                    let at = |pixel: u32, step: u32| {
                        (pixel - 1) as f32 + (step as f32 + 0.5) / SAMPLES as f32
                    };
                    let point = [
                        at(px, sample % SAMPLES) * w / width as f32,
                        at(py, sample / SAMPLES) * h / height as f32,
                    ];
                    if let Some(color) = color(icon, point) {
                        sum = std::array::from_fn(|i| sum[i] + u32::from(color[i]));
                        hits += 1;
                    }
                }
            }
            rgba.extend(sum.map(|value| (value / hits.max(1)) as u8));
            rgba.push((hits * 255 / (SAMPLES * SAMPLES)) as u8);
        }
    }
    Tga {
        width: width + 2,
        height: height + 2,
        rgba,
    }
}

/// `draw`, once for each icon and size.
pub fn image(icon: Icon, width: u32, height: u32) -> Arc<Tga> {
    thread_local! {
        static DRAWN: RefCell<HashMap<(Icon, u32, u32), Arc<Tga>>> = RefCell::default();
    }
    DRAWN.with_borrow_mut(|drawn| {
        drawn
            .entry((icon, width, height))
            .or_insert_with(|| Arc::new(draw(icon, width, height)))
            .clone()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icons_fill_their_size_and_keep_a_clear_border() {
        for icon in Icon::ALL {
            let [w, h] = icon.size().map(|side| (side * 1.5) as u32);
            let drawn = draw(icon, w, h);
            let alpha = |x: u32, y: u32| drawn.rgba[((y * drawn.width + x) * 4 + 3) as usize];
            assert!((0..drawn.width).all(|x| alpha(x, 0) == 0 && alpha(x, h + 1) == 0));
            assert!((0..drawn.height).all(|y| alpha(0, y) == 0 && alpha(w + 1, y) == 0));
            assert!(drawn.rgba.chunks_exact(4).any(|p| p[3] == 255), "{icon:?}");
        }
    }
}
