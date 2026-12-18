//! HUD letters rasterized once per font, size and character. They are kept
//! in one atlas, so that a letter draws as a single quad.

use std::cell::RefCell;
use std::collections::HashMap;

use ab_glyph::{Font, FontArc, GlyphId, PxScale, ScaleFont, point};

const WIDTH: u32 = 1024;
const FIRST_HEIGHT: u32 = 256;
/// Every adapter takes textures this tall.
const MAX_HEIGHT: u32 = 2048;
/// Fainter texels of a letter are left out.
const MIN_ALPHA: f32 = 0.08;

/// The fonts of the HUD, each with its own edge curve.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Face {
    /// `hud::text`.
    Regular,
    /// `hud::chat_text`.
    Bold,
}

impl Face {
    /// Opacity of a texel the outline covers by `coverage`.
    fn alpha(self, coverage: f32) -> f32 {
        let c = coverage.clamp(0.0, 1.0);
        let alpha = match self {
            Face::Regular => c.powf(0.7) * (0.25 + 0.75 * c),
            Face::Bold => c.powf(0.5),
        }
        .clamp(0.0, 1.0);
        if alpha < MIN_ALPHA { 0.0 } else { alpha }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Glyph {
    pub id: GlyphId,
    pub advance: f32,
    /// None for a space.
    pub image: Option<GlyphImage>,
}

#[derive(Debug, Clone, Copy)]
pub struct GlyphImage {
    /// From the pen on the baseline to the top left texel.
    pub offset: [f32; 2],
    pub size: [u32; 2],
    /// The top left texel in the atlas; None when the atlas is full.
    pub at: Option<[u32; 2]>,
}

pub struct GlyphAtlas {
    glyphs: HashMap<(Face, u32, char), Glyph>,
    texels: Vec<f32>,
    height: u32,
    /// Where the next letter goes, and the height of its row.
    pen: [u32; 2],
    row: u32,
    /// The top row of each letter in the order they came: what a renderer
    /// that has seen the first few still has to upload.
    tops: Vec<u32>,
    /// Counts the times the atlas was emptied.
    generation: u64,
    full: bool,
}

/// What of the atlas a renderer has on the GPU.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Uploaded {
    generation: u64,
    letters: usize,
    height: u32,
}

/// Whole rows of the atlas to upload.
pub struct Rows<'a> {
    pub first: u32,
    pub count: u32,
    pub texels: &'a [f32],
}

thread_local! {
    /// The HUD is laid out and drawn on one thread; the options preview has
    /// its own thread and atlas.
    pub static GLYPHS: RefCell<GlyphAtlas> = RefCell::new(GlyphAtlas::new());
}

impl GlyphAtlas {
    fn new() -> Self {
        GlyphAtlas {
            glyphs: HashMap::new(),
            texels: vec![0.0; (WIDTH * FIRST_HEIGHT) as usize],
            height: FIRST_HEIGHT,
            pen: [0, 0],
            row: 0,
            tops: Vec::new(),
            generation: 1,
            full: false,
        }
    }

    pub fn size(&self) -> [u32; 2] {
        [WIDTH, self.height]
    }

    pub fn glyph(&mut self, font: &FontArc, face: Face, px: f32, ch: char) -> Glyph {
        let key = (face, px.to_bits(), ch);
        if let Some(glyph) = self.glyphs.get(&key) {
            return *glyph;
        }
        let scaled = font.as_scaled(PxScale::from(px));
        let id = scaled.glyph_id(ch);
        let mut image = None;
        rasterize(font, face, px, id, |offset, size, texels| {
            image = Some(GlyphImage {
                offset,
                size,
                at: self.place(size, texels),
            });
        });
        let glyph = Glyph {
            id,
            advance: scaled.h_advance(id),
            image,
        };
        self.glyphs.insert(key, glyph);
        glyph
    }

    /// Copies a letter into the atlas, which grows downwards: places
    /// already given out stay as they are.
    fn place(&mut self, [width, height]: [u32; 2], texels: &[f32]) -> Option<[u32; 2]> {
        if width > WIDTH {
            return None;
        }
        let [mut x, mut y] = self.pen;
        let mut row = self.row;
        if x + width > WIDTH {
            (x, y, row) = (0, y + row, 0);
        }
        if y + height > MAX_HEIGHT {
            self.full = true;
            return None;
        }
        if y + height > self.height {
            self.height = (y + height).next_power_of_two();
            self.texels.resize((WIDTH * self.height) as usize, 0.0);
        }
        for (line, source) in texels.chunks_exact(width as usize).enumerate() {
            let start = ((y + line as u32) * WIDTH + x) as usize;
            self.texels[start..start + source.len()].copy_from_slice(source);
        }
        self.pen = [x + width, y];
        self.row = row.max(height);
        self.tops.push(y);
        Some([x, y])
    }

    /// The rows `uploaded` lacks. A renderer whose texture has another
    /// height gets all of them.
    pub fn missing(&self, uploaded: &mut Uploaded) -> Option<Rows<'_>> {
        let now = Uploaded {
            generation: self.generation,
            letters: self.tops.len(),
            height: self.height,
        };
        let before = std::mem::replace(uploaded, now);
        if before == now || now.letters == 0 {
            return None;
        }
        let first = if before.generation == now.generation && before.height == now.height {
            // Rows only move down, so the first letter missing is the topmost.
            self.tops[before.letters]
        } else {
            0
        };
        let end = self.pen[1] + self.row;
        Some(Rows {
            first,
            count: end - first,
            texels: &self.texels[(first * WIDTH) as usize..(end * WIDTH) as usize],
        })
    }

    /// Empties an atlas that ran out of room. Only once the quads of the
    /// frame are on the GPU: they point into it.
    pub fn end_frame(&mut self) {
        if self.full {
            let generation = self.generation + 1;
            *self = Self::new();
            self.generation = generation;
        }
    }
}

/// Calls `found` with the offset, size and opacities of a glyph that has an
/// outline.
pub fn rasterize(
    font: &FontArc,
    face: Face,
    px: f32,
    id: GlyphId,
    found: impl FnOnce([f32; 2], [u32; 2], &[f32]),
) {
    let Some(outline) =
        font.outline_glyph(id.with_scale_and_position(PxScale::from(px), point(0.0, 0.0)))
    else {
        return;
    };
    let bounds = outline.px_bounds();
    let size = [bounds.width() as u32, bounds.height() as u32];
    if size.contains(&0) {
        return;
    }
    let mut texels = vec![0.0; (size[0] * size[1]) as usize];
    outline.draw(|x, y, coverage| {
        if let Some(texel) = texels.get_mut((y * size[0] + x) as usize) {
            *texel = face.alpha(coverage);
        }
    });
    found([bounds.min.x, bounds.min.y], size, &texels);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_keep_their_places_as_the_atlas_grows() {
        let mut atlas = GlyphAtlas::new();
        let mut uploaded = Uploaded::default();
        let first = atlas.place([600, 200], &vec![0.5; 600 * 200]);
        assert_eq!(first, Some([0, 0]));
        let rows = atlas.missing(&mut uploaded).map(|r| (r.first, r.count));
        assert_eq!(rows, Some((0, 200)));
        assert!(atlas.missing(&mut uploaded).is_none());

        assert_eq!(atlas.place([400, 30], &vec![1.0; 400 * 30]), Some([600, 0]));
        assert_eq!(atlas.place([600, 40], &vec![1.0; 600 * 40]), Some([0, 200]));
        assert_eq!(atlas.size(), [WIDTH, 256]);
        let rows = atlas.missing(&mut uploaded).map(|r| (r.first, r.count));
        assert_eq!(rows, Some((0, 240)));

        // Growth makes a new texture, so everything goes up again.
        assert_eq!(atlas.place([600, 90], &vec![1.0; 600 * 90]), Some([0, 240]));
        assert_eq!(atlas.size(), [WIDTH, 512]);
        assert_eq!(atlas.texels[0], 0.5);
        let rows = atlas.missing(&mut uploaded).map(|r| (r.first, r.count));
        assert_eq!(rows, Some((0, 330)));
    }

    #[test]
    fn a_full_atlas_is_emptied_after_the_frame() {
        let mut atlas = GlyphAtlas::new();
        let mut uploaded = Uploaded::default();
        let big = vec![1.0; (WIDTH * 1500) as usize];
        assert!(atlas.place([WIDTH, 1500], &big).is_some());
        atlas.missing(&mut uploaded);
        assert_eq!(atlas.place([WIDTH, 1500], &big), None);
        assert!(atlas.missing(&mut uploaded).is_none());
        atlas.end_frame();
        assert_eq!(atlas.place([WIDTH, 1500], &big), Some([0, 0]));
        assert!(atlas.missing(&mut uploaded).is_some());
    }
}
