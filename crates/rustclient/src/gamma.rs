//! The engine's gamma tables, as Xash3D's `BuildGammaTable` builds them,
//! at the stock cvar values.

/// `gamma`, `texgamma`, `lightgamma` and `brightness` at their defaults.
#[cfg(test)]
const GAMMA: f32 = 2.5;
const TEXTURE_GAMMA: f32 = 2.0;
const LIGHT_GAMMA: f32 = 2.5;
#[cfg(test)]
const BRIGHTNESS: f32 = 0.0;

pub const LIGHT_TABLE_SIZE: usize = 1024;

pub struct GammaTables {
    /// Applied to the palette of Half-Life textures as they load.
    pub texture: [u8; 256],
    /// Maps 10-bit summed light to 10-bit lightmap brightness.
    pub light: [u16; LIGHT_TABLE_SIZE],
    /// `pow(2, 1 / lightgamma) * 256`, the scale summed light is multiplied
    /// by, with 14 fraction bits dropped, before the light table.
    pub light_scale: u32,
}

impl GammaTables {
    #[cfg(test)]
    pub fn stock() -> Self {
        Self::adjusted(GAMMA, BRIGHTNESS)
    }

    pub fn adjusted(gamma: f32, brightness: f32) -> Self {
        Self::build(gamma, brightness, TEXTURE_GAMMA, LIGHT_GAMMA)
    }

    /// The float and double steps mirror the original, so the tables match
    /// it entry for entry.
    fn build(gamma: f32, brightness: f32, texture_gamma: f32, light_gamma: f32) -> Self {
        let g1 = if gamma != 0.0 { 1.0 / gamma } else { 0.4 };
        let g2 = g1 * texture_gamma;
        let g3 = if brightness <= 0.0 {
            0.125
        } else if brightness <= 1.0 {
            0.125 - brightness * brightness * 0.075
        } else {
            0.05
        };

        let texture = std::array::from_fn(|i| {
            let d = (i as f64 / 255.0).powf(f64::from(g2)) as f32;
            ((d * 255.0) as i32).clamp(0, 255) as u8
        });

        let light = std::array::from_fn(|i| {
            let mut f = (i as f64 / 1023.0).powf(f64::from(light_gamma)) as f32;
            if brightness > 1.0 {
                f *= brightness;
            }
            f = if f <= g3 {
                (f / g3) * 0.125
            } else {
                ((f - g3) / (1.0 - g3)) * 0.875 + 0.125
            };

            let d = f64::from(f).powf(f64::from(g1));
            ((d * 1023.0) as i32).clamp(0, 1023) as u16
        });

        let light_scale = (2f32.powf(1.0 / light_gamma) * 256.0 + 0.5) as u32;

        GammaTables {
            texture,
            light,
            light_scale,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tables_keep_their_ends() {
        let tables = GammaTables::stock();

        assert_eq!(tables.texture[0], 0);
        assert_eq!(tables.texture[255], 255);
        assert_eq!(tables.light[0], 0);
        assert_eq!(tables.light[1023], 1023);
    }

    #[test]
    fn texture_gamma_brightens_midtones() {
        let tables = GammaTables::stock();

        // 255 * (128 / 255) ^ 0.8, truncated.
        assert_eq!(tables.texture[128], 146);
        assert!(tables.texture.windows(2).all(|pair| pair[0] <= pair[1]));
    }

    #[test]
    fn light_scale_is_338_at_stock_lightgamma() {
        assert_eq!(GammaTables::stock().light_scale, 338);
    }

    #[test]
    fn light_table_rises() {
        let tables = GammaTables::stock();

        assert!(tables.light.windows(2).all(|pair| pair[0] <= pair[1]));
    }
}
