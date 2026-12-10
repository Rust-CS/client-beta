use crate::BONE_CHANNELS;
use crate::reader::Reader;

/// `mstudioanim_t`: per bone, six offsets to run-length encoded channels.
pub(crate) const BONE_ANIM_SIZE: usize = BONE_CHANNELS * 2;

/// One blend of a sequence: the raw stored value of every bone channel at
/// every frame, decoded from the file's runs. A channel the file stores
/// nothing for reads 0, so `value + raw * scale` gives the bone's default.
#[derive(Debug, Clone, PartialEq)]
pub struct Animation {
    frames: usize,
    /// `[bone][channel][frame]`.
    values: Vec<i16>,
}

impl Animation {
    pub fn raw(&self, bone: usize, channel: usize, frame: usize) -> i16 {
        self.values[(bone * BONE_CHANNELS + channel) * self.frames + frame.min(self.frames - 1)]
    }

    /// Decodes the track at `at`; the error names the bone whose data ran
    /// out.
    pub(crate) fn decode(
        reader: &Reader,
        at: usize,
        bones: usize,
        frames: usize,
    ) -> Result<Self, usize> {
        let frames = frames.max(1);
        let mut values = vec![0; bones * BONE_CHANNELS * frames];

        for bone in 0..bones {
            let anim = at + bone * BONE_ANIM_SIZE;
            for channel in 0..BONE_CHANNELS {
                let offset = reader.u16(anim + channel * 2).map_err(|_| bone)?;
                if offset == 0 {
                    continue;
                }

                let start = anim + usize::from(offset);
                let out = &mut values[(bone * BONE_CHANNELS + channel) * frames..][..frames];
                for (frame, value) in out.iter_mut().enumerate() {
                    *value = channel_value(reader, start, frame).ok_or(bone)?;
                }
            }
        }

        Ok(Animation { frames, values })
    }
}

/// The value the engine reads for `frame` from the runs at `at`. Each run
/// is a `valid, total` byte pair followed by `valid` values; frames past
/// `valid` repeat the last one.
fn channel_value(reader: &Reader, at: usize, frame: usize) -> Option<i16> {
    let header = |at: usize| -> Option<(usize, usize)> {
        let bytes = reader.bytes(at, 2, "animation").ok()?;
        Some((usize::from(bytes[0]), usize::from(bytes[1])))
    };

    let mut at = at;
    let mut frame = frame;
    let (mut valid, mut total) = header(at)?;
    // A run claiming more values than frames restarts the walk, as in the
    // engine.
    if total < valid {
        frame = 0;
    }
    while total <= frame {
        frame -= total;
        at += (valid + 1) * 2;
        (valid, total) = header(at)?;
        if total < valid {
            frame = 0;
        }
    }

    let index = if valid > frame { frame + 1 } else { valid };
    reader.i16(at + index * 2).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn runs(spans: &[(u8, u8, &[i16])]) -> Vec<u8> {
        let mut out = Vec::new();
        for (valid, total, values) in spans {
            out.extend([*valid, *total]);
            for value in *values {
                out.extend(value.to_le_bytes());
            }
        }
        out
    }

    #[test]
    fn runs_repeat_their_last_value() {
        let data = runs(&[(2, 4, &[10, 20]), (1, 2, &[30])]);
        let reader = Reader::new(&data);

        let decoded: Vec<_> = (0..6).map(|f| channel_value(&reader, 0, f)).collect();

        assert_eq!(decoded, [10, 20, 20, 20, 30, 30].map(Some));
    }

    #[test]
    fn running_out_of_runs_is_an_error() {
        let data = runs(&[(1, 1, &[5])]);

        assert_eq!(channel_value(&Reader::new(&data), 0, 3), None);
    }

    #[test]
    fn channels_without_data_read_zero() {
        let mut data = vec![0; BONE_ANIM_SIZE];
        data[2..4].copy_from_slice(&(BONE_ANIM_SIZE as u16).to_le_bytes());
        data.extend(runs(&[(2, 2, &[7, 8])]));

        let animation = Animation::decode(&Reader::new(&data), 0, 1, 2).unwrap();

        assert_eq!(animation.raw(0, 0, 1), 0);
        assert_eq!(animation.raw(0, 1, 0), 7);
        assert_eq!(animation.raw(0, 1, 1), 8);
        assert_eq!(animation.raw(0, 1, 5), 8);
    }
}
