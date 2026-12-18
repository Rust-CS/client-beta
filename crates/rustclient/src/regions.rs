//! Which country a server is in, from a database built into the client: no
//! address is sent anywhere. See `assets/geo/README.md` for the sources.

use std::{
    io::Read,
    net::{IpAddr, SocketAddr},
    sync::{Arc, Once, OnceLock},
    thread,
};

use crate::tga::Tga;

const COUNTRIES: &[u8] = include_bytes!("../assets/geo/countries.bin.bz2");
const FLAGS: &[u8] = include_bytes!("../assets/geo/flags.bin.bz2");
const FLAG_WIDTH: usize = 32;
const FLAG_HEIGHT: usize = 24;

/// Position of a country in the database, which lists them by code.
pub type Country = u8;

pub struct Regions {
    #[cfg(test)]
    codes: Vec<[u8; 2]>,
    flags: Vec<Arc<Tga>>,
    /// First /24 of each range, and its country + 1 (0: unknown).
    starts: Vec<u32>,
    countries: Vec<u8>,
    /// The range holding the first /24 of every /16, which leaves a lookup only
    /// a few ranges to search.
    index: Vec<u32>,
}

static REGIONS: OnceLock<Option<Regions>> = OnceLock::new();

/// Unpacks the database on a worker thread, once.
pub fn load() {
    static START: Once = Once::new();
    START.call_once(|| {
        thread::spawn(|| REGIONS.get_or_init(Regions::unpack));
    });
}

/// The database, or `None` until it is unpacked.
pub fn get() -> Option<&'static Regions> {
    REGIONS.get()?.as_ref()
}

fn unpack(packed: &[u8]) -> Option<Vec<u8>> {
    let mut data = Vec::new();
    bzip2::read::BzDecoder::new(packed)
        .read_to_end(&mut data)
        .ok()?;
    Some(data)
}

/// A flag with round corners, muted colors, light from above and a thin dark
/// rim, which keeps white flags apart from the list.
fn soften(rgb: &[u8]) -> Vec<u8> {
    const RADIUS: f32 = 6.0;
    let half = [FLAG_WIDTH as f32 * 0.5, FLAG_HEIGHT as f32 * 0.5];
    let mut rgba = Vec::with_capacity(FLAG_WIDTH * FLAG_HEIGHT * 4);
    for (index, pixel) in rgb.chunks_exact(3).enumerate() {
        let x = (index % FLAG_WIDTH) as f32 + 0.5;
        let y = (index / FLAG_WIDTH) as f32 + 0.5;
        // Distance to the rounded outline, negative inside.
        let dx = (x - half[0]).abs() - half[0] + RADIUS;
        let dy = (y - half[1]).abs() - half[1] + RADIUS;
        let edge = dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - RADIUS;

        let color = [pixel[0], pixel[1], pixel[2]].map(f32::from);
        let gray = color[0] * 0.3 + color[1] * 0.59 + color[2] * 0.11;
        // From a highlight at the top to a shadow at the bottom.
        let light = 0.16 - 0.34 * y / FLAG_HEIGHT as f32;
        let rim = 1.0 - 0.3 * (edge + 2.0).clamp(0.0, 1.0);
        for value in color {
            let value = value + (gray - value) * 0.12;
            let target = if light > 0.0 { 255.0 } else { 0.0 };
            let value = value + (target - value) * light.abs();
            rgba.push((value * rim).round() as u8);
        }
        rgba.push(((0.5 - edge).clamp(0.0, 1.0) * 255.0).round() as u8);
    }
    rgba
}

impl Regions {
    fn unpack() -> Option<Self> {
        let data = unpack(COUNTRIES)?;
        let (count, data) = data.split_first_chunk::<2>()?;
        let (_codes, mut data) =
            data.split_at_checked(usize::from(u16::from_le_bytes(*count)) * 2)?;

        let (mut starts, mut countries) = (Vec::new(), Vec::new());
        let mut start = 0;
        while !data.is_empty() {
            let mut length = 0;
            let mut shift = 0;
            loop {
                let (&byte, rest) = data.split_first()?;
                data = rest;
                length |= u32::from(byte & 127).checked_shl(shift)?;
                shift += 7;
                if byte < 128 {
                    break;
                }
            }
            let (&country, rest) = data.split_first()?;
            data = rest;
            starts.push(start);
            countries.push(country);
            start += length;
        }
        let index = (0..1 << 16)
            .map(|high: u32| {
                starts
                    .partition_point(|&s| s <= high << 8)
                    .saturating_sub(1) as u32
            })
            .collect();

        let flags = unpack(FLAGS)?
            .chunks_exact(FLAG_WIDTH * FLAG_HEIGHT * 3)
            .map(|rgb| {
                Arc::new(Tga {
                    width: FLAG_WIDTH as u32,
                    height: FLAG_HEIGHT as u32,
                    rgba: soften(rgb),
                })
            })
            .collect();
        Some(Self {
            #[cfg(test)]
            codes: _codes.chunks_exact(2).map(|c| [c[0], c[1]]).collect(),
            flags,
            starts,
            countries,
            index,
        })
    }

    /// `None` for LAN, IPv6 and unlisted addresses.
    pub fn country(&self, address: &SocketAddr) -> Option<Country> {
        let IpAddr::V4(ip) = address.ip().to_canonical() else {
            return None;
        };
        let block = u32::from(ip) >> 8;
        let high = (block >> 8) as usize;
        let first = *self.index.get(high)? as usize;
        let last = self
            .index
            .get(high + 1)
            .map_or(self.starts.len(), |&next| next as usize + 1);
        let within = self.starts.get(first..last)?;
        let range = first
            + within
                .partition_point(|&start| start <= block)
                .checked_sub(1)?;
        self.countries.get(range)?.checked_sub(1)
    }

    /// ISO 3166 code, such as `RU`.
    #[cfg(test)]
    fn code(&self, country: Country) -> Option<&str> {
        std::str::from_utf8(self.codes.get(usize::from(country))?).ok()
    }

    pub fn flag(&self, country: Country) -> Option<&Arc<Tga>> {
        self.flags.get(usize::from(country))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_have_countries_and_flags() {
        let regions = Regions::unpack().unwrap();
        let code = |ip: &str| {
            let address = format!("{ip}:27015").parse().unwrap();
            regions.country(&address).and_then(|c| regions.code(c))
        };
        assert_eq!(code("77.88.8.8"), Some("RU"));
        assert_eq!(code("132.64.1.1"), Some("IL"));
        assert_eq!(code("139.99.237.23"), Some("AU"));
        assert_eq!(code("[::ffff:77.88.8.8]"), Some("RU"));
        for ip in ["127.0.0.1", "192.168.1.5", "10.0.0.1", "0.0.0.0", "[::1]"] {
            assert_eq!(code(ip), None, "{ip}");
        }
        assert_eq!(code("255.255.255.255"), None);
        assert_eq!(regions.flags.len(), regions.codes.len());
        // Round corners, opaque middle.
        let flag = &regions.flags[0].rgba;
        assert_eq!(flag[3], 0);
        assert_eq!(
            flag[(FLAG_HEIGHT / 2 * FLAG_WIDTH + FLAG_WIDTH / 2) * 4 + 3],
            255
        );
    }
}
