use std::collections::HashMap;
use std::rc::Rc;

/// Animation ticks per second for Half-Life textures, and ticks each frame
/// stays on screen: ten frames a second. Following Xash3D's
/// `R_TextureAnimation`, which keeps Quake's 2-tick cycle but doubles its
/// tick rate for WAD3 textures.
const TICKS_PER_SECOND: f32 = 20.0;
const TICKS_PER_FRAME: usize = 2;
const MAX_FRAMES: usize = 10;
/// `MOD_FRAMES`: the random table repeats every this many texture tiles.
const RANDOM_TABLE_SIZE: usize = 20;

/// The frame chains of animated textures. A name is `<+ or -><frame><rest>`:
/// frames `0`..`9` make the standard chain, `a`..`j` the alternate chain a
/// brush entity switches to while its `frame` is not 0. Textures that
/// start with `-` do not run with time; each face shows one of their frames
/// picked by where it sits.
pub struct TextureAnimations {
    textures: Vec<Chains>,
    random: [[u16; RANDOM_TABLE_SIZE]; RANDOM_TABLE_SIZE],
}

#[derive(Clone, Default)]
struct Chains {
    /// The chain the texture belongs to, in frame order; empty when it does
    /// not animate.
    own: Rc<[usize]>,
    /// The other chain of its group.
    other: Rc<[usize]>,
    tiled: bool,
}

#[derive(Default)]
struct Group {
    standard: [Option<usize>; MAX_FRAMES],
    alternate: [Option<usize>; MAX_FRAMES],
}

impl TextureAnimations {
    /// Groups textures by the name after their first two characters,
    /// compared with case, as the engine does. A chain with a gap in its
    /// frames does not animate.
    pub fn new<'a>(names: impl IntoIterator<Item = &'a str>) -> Self {
        let names: Vec<&str> = names.into_iter().collect();

        let mut groups: HashMap<&str, Group> = HashMap::new();
        for (texture, name) in names.iter().enumerate() {
            let Some(frame) = Frame::of(name) else {
                continue;
            };
            let group = groups.entry(frame.rest).or_default();
            let slots = if frame.alternate {
                &mut group.alternate
            } else {
                &mut group.standard
            };
            slots[frame.index] = Some(texture);
        }

        let mut textures = vec![Chains::default(); names.len()];
        for group in groups.values() {
            let standard = chain(&group.standard);
            let alternate = chain(&group.alternate);

            for (own, other) in [(&standard, &alternate), (&alternate, &standard)] {
                for &texture in own.iter() {
                    textures[texture] = Chains {
                        own: own.clone(),
                        other: other.clone(),
                        tiled: names[texture].starts_with('-'),
                    };
                }
            }
        }

        TextureAnimations {
            textures,
            random: random_table(),
        }
    }

    /// The texture to draw in place of `texture` at `seconds` since the map
    /// started, on an entity whose `frame` is not 0 when `alternate`. Every
    /// texture of a chain shows the same frame at a given moment, whichever
    /// frame the mapper put on the face.
    pub fn frame(&self, texture: usize, seconds: f32, alternate: bool) -> usize {
        let chains = &self.textures[texture];
        let chain = if alternate && !chains.other.is_empty() {
            &chains.other
        } else {
            &chains.own
        };
        // A tiled face keeps the frame `tile` picked for it.
        if chain.is_empty() || chains.tiled {
            return texture;
        }

        let ticks = (seconds * TICKS_PER_SECOND) as usize;
        chain[ticks / TICKS_PER_FRAME % chain.len()]
    }

    /// The frame of a `-` texture a face shows, from the corner of its
    /// lightmap in texels and the texture size; other textures stay.
    pub fn tile(&self, texture: usize, texture_mins: [i32; 2], size: [u32; 2]) -> usize {
        let chains = &self.textures[texture];
        if !chains.tiled || chains.own.is_empty() {
            return texture;
        }

        let [tx, ty] = [0, 1].map(|axis| {
            let size = i64::from(size[axis].max(1));
            ((i64::from(texture_mins[axis]) + (size << 16)) / size) as usize % RANDOM_TABLE_SIZE
        });
        let ticks = usize::from(self.random[tx][ty]) % (chains.own.len() * TICKS_PER_FRAME);
        chains.own[ticks / TICKS_PER_FRAME]
    }
}

struct Frame<'a> {
    index: usize,
    alternate: bool,
    rest: &'a str,
}

impl<'a> Frame<'a> {
    /// `+3name` is standard frame 3 of `name`, `+Cname` alternate frame 2.
    fn of(name: &'a str) -> Option<Self> {
        let rest = name.strip_prefix(['+', '-'])?;
        let marker = rest.chars().next()?;
        let (index, alternate) = match marker {
            '0'..='9' => (marker as usize - '0' as usize, false),
            'a'..='j' => (marker as usize - 'a' as usize, true),
            'A'..='J' => (marker as usize - 'A' as usize, true),
            _ => return None,
        };

        Some(Frame {
            index,
            alternate,
            rest: &rest[1..],
        })
    }
}

fn chain(frames: &[Option<usize>; MAX_FRAMES]) -> Rc<[usize]> {
    let count = frames
        .iter()
        .rposition(Option::is_some)
        .map_or(0, |last| last + 1);

    frames[..count]
        .iter()
        .copied()
        .collect::<Option<Vec<_>>>()
        .map_or_else(|| Rc::from([]), Rc::from)
}

/// The engine fills its table from its random generator at startup, so
/// the layout differs between runs; this one is fixed.
fn random_table() -> [[u16; RANDOM_TABLE_SIZE]; RANDOM_TABLE_SIZE] {
    let mut state: u32 = 0x9e37_79b9;
    std::array::from_fn(|_| {
        std::array::from_fn(|_| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            (state & 0x7fff) as u16
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_advance_ten_times_a_second() {
        let animations = TextureAnimations::new(["+1lamp", "wall", "+0lamp", "+2lamp"]);

        assert_eq!(animations.frame(1, 5.0, false), 1);
        assert_eq!(animations.frame(0, 0.0, false), 2);
        assert_eq!(animations.frame(0, 0.12, false), 0);
        assert_eq!(animations.frame(3, 0.25, false), 3);
        assert_eq!(animations.frame(2, 0.31, false), 2);
    }

    #[test]
    fn sequences_with_a_gap_or_another_case_stay_still() {
        let animations = TextureAnimations::new(["+0gap", "+2gap", "+0Lamp", "+1lamp"]);

        assert_eq!(animations.frame(0, 0.25, false), 0);
        assert_eq!(animations.frame(1, 0.05, false), 1);
        // "+0Lamp" and "+1lamp" are two one-frame sequences.
        assert_eq!(animations.frame(2, 0.15, false), 2);
        assert_eq!(animations.frame(3, 0.05, false), 3);
    }

    #[test]
    fn entities_with_a_frame_switch_to_the_alternate_chain() {
        let animations = TextureAnimations::new(["+0button", "+1button", "+Abutton", "+bbutton"]);

        assert_eq!(animations.frame(0, 0.15, false), 1);
        assert_eq!(animations.frame(0, 0.15, true), 3);
        assert_eq!(animations.frame(2, 0.0, true), 0);
        assert_eq!(animations.frame(3, 0.05, false), 2);
    }

    #[test]
    fn without_an_alternate_chain_the_frame_flag_changes_nothing() {
        let animations = TextureAnimations::new(["+0light", "wall"]);

        assert_eq!(animations.frame(0, 0.0, true), 0);
        assert_eq!(animations.frame(1, 0.0, true), 1);
    }

    #[test]
    fn tiled_textures_hold_still_and_pick_by_position() {
        let animations = TextureAnimations::new(["-0rock", "-1rock", "-2rock"]);

        assert_eq!(animations.frame(1, 0.15, false), 1);

        let picks: Vec<usize> = (0..40)
            .map(|tile| animations.tile(0, [tile * 64, 0], [64, 64]))
            .collect();
        assert!(picks.iter().all(|&texture| texture < 3));
        assert!((0..3).all(|texture| picks.contains(&texture)));
        // The same place picks the same frame, whichever frame the face had.
        assert_eq!(
            animations.tile(2, [128, 64], [64, 64]),
            animations.tile(0, [128, 64], [64, 64])
        );
    }
}
