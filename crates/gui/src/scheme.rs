use std::collections::HashMap;

use crate::keyvalues::Value;

pub type Color = [u8; 4];

pub fn color(text: &str) -> Option<Color> {
    let mut components = text.split_ascii_whitespace();
    Some([
        components.next()?.parse().ok()?,
        components.next()?.parse().ok()?,
        components.next()?.parse().ok()?,
        components.next().map_or(Some(255), |a| a.parse().ok())?,
    ])
}

#[derive(Debug, Clone)]
pub struct Font {
    pub family: String,
    pub height: u16,
    pub weight: u16,
    pub antialias: bool,
    pub resolution: Option<(u32, u32)>,
}

#[derive(Debug)]
pub struct BorderLine {
    pub color: Color,
    pub offset: [i32; 2],
}

#[derive(Debug)]
pub enum Border {
    Alias(String),
    Lines {
        inset: [i32; 4],
        sides: [Vec<BorderLine>; 4],
    },
}

#[derive(Default)]
pub struct Scheme {
    pub colors: HashMap<String, Color>,
    pub base_settings: HashMap<String, String>,
    pub fonts: HashMap<String, Vec<Font>>,
    pub borders: HashMap<String, Border>,
    pub custom_fonts: Vec<String>,
    pub bitmap_fonts: HashMap<String, String>,
}

fn strings(section: Option<&Value>) -> HashMap<String, String> {
    section
        .into_iter()
        .flat_map(Value::entries)
        .filter_map(|(key, value)| Some((key.to_ascii_lowercase(), value.as_text()?.to_owned())))
        .collect()
}

fn settings(root: &Value, prefix: &str, output: &mut HashMap<String, String>) {
    for (key, value) in root.entries() {
        let name = format!("{prefix}{}", key.to_ascii_lowercase());
        if let Some(text) = value.as_text() {
            output.insert(name, text.to_owned());
        } else {
            settings(value, &format!("{name}."), output);
        }
    }
}

fn numbers<const N: usize>(text: &str) -> Option<[i32; N]> {
    let mut result = [0; N];
    let mut parts = text.split_ascii_whitespace();
    for number in &mut result {
        *number = parts.next()?.parse().ok()?;
    }
    Some(result)
}

impl Scheme {
    /// Imports a scheme on top of the common fallback scheme.
    pub fn import(&mut self, root: &Value) {
        let root = root.root();
        self.colors.extend(
            strings(root.get("Colors"))
                .into_iter()
                .filter_map(|(key, value)| Some((key, color(&value)?))),
        );
        if let Some(value) = root.get("BaseSettings") {
            settings(value, "", &mut self.base_settings);
        }
        self.bitmap_fonts
            .extend(strings(root.get("BitmapFontFiles")));
        for (_, value) in root
            .get("CustomFontFiles")
            .into_iter()
            .flat_map(Value::entries)
        {
            if let Some(file) = value.as_text().or_else(|| value.text("font")) {
                self.custom_fonts.push(file.replace('\\', "/"));
            }
        }
        for (name, variants) in root.get("Fonts").into_iter().flat_map(Value::entries) {
            let fonts = variants
                .entries()
                .iter()
                .filter_map(|(_, variant)| {
                    Some(Font {
                        family: variant.text("name")?.to_owned(),
                        height: variant.text("tall")?.parse().ok()?,
                        weight: variant
                            .text("weight")
                            .and_then(|v| v.parse().ok())
                            .unwrap_or(400),
                        antialias: variant.text("antialias") == Some("1"),
                        resolution: variant
                            .text("yres")
                            .and_then(numbers::<2>)
                            .and_then(|[a, b]| Some((a.try_into().ok()?, b.try_into().ok()?))),
                    })
                })
                .collect::<Vec<_>>();
            if !fonts.is_empty() {
                self.fonts.insert(name.to_ascii_lowercase(), fonts);
            }
        }
        for (name, value) in root.get("Borders").into_iter().flat_map(Value::entries) {
            let border = if let Some(alias) = value.as_text() {
                Border::Alias(alias.to_ascii_lowercase())
            } else {
                Border::Lines {
                    inset: value.text("inset").and_then(numbers).unwrap_or_default(),
                    sides: ["Left", "Top", "Right", "Bottom"].map(|side| {
                        value
                            .get(side)
                            .into_iter()
                            .flat_map(Value::entries)
                            .filter_map(|(_, line)| {
                                Some(BorderLine {
                                    color: self.resolve_color(line.text("color")?)?,
                                    offset: line
                                        .text("offset")
                                        .and_then(numbers)
                                        .unwrap_or_default(),
                                })
                            })
                            .collect()
                    }),
                }
            };
            self.borders.insert(name.to_ascii_lowercase(), border);
        }
    }

    pub fn resolve_color(&self, value: &str) -> Option<Color> {
        let mut value = value;
        for _ in 0..16 {
            if let Some(color) =
                color(value).or_else(|| self.colors.get(&value.to_ascii_lowercase()).copied())
            {
                return Some(color);
            }
            value = self.base_settings.get(&value.to_ascii_lowercase())?;
        }
        None
    }

    pub fn font_candidates(&self, name: &str, height: u32) -> impl Iterator<Item = &Font> {
        let fonts = self
            .fonts
            .get(&name.to_ascii_lowercase())
            .or_else(|| self.fonts.get("default"))
            .map_or(&[][..], Vec::as_slice);
        fonts
            .iter()
            .filter(move |font| {
                font.resolution
                    .is_some_and(|(min, max)| (min..=max).contains(&height))
            })
            .chain(fonts.iter().filter(|font| font.resolution.is_none()))
    }
}

#[derive(Clone, Default)]
pub struct Localization(HashMap<String, String>);

impl Localization {
    pub fn import(&mut self, root: &Value) {
        self.0.extend(strings(root.root().get("Tokens")));
    }

    pub fn insert(&mut self, key: &str, value: &str) {
        self.0.insert(
            key.trim_start_matches('#').to_ascii_lowercase(),
            value.to_owned(),
        );
    }

    pub fn resolve<'a>(&'a self, label: &'a str) -> &'a str {
        label
            .strip_prefix('#')
            .and_then(|key| self.0.get(&key.to_ascii_lowercase()))
            .map_or(label, String::as_str)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keyvalues::parse;

    #[test]
    fn resolves_fonts_and_scheme_aliases() {
        let mut scheme = Scheme::default();
        scheme.import(&parse(r#"Scheme {
            Colors { Ink "1 2 3 4" }
            BaseSettings { Label.FgColor Ink }
            Fonts { Default { 1 { name Tahoma tall 12 } 2 { name Verdana tall 18 yres "720 900" antialias 1 } } }
        }"#, &[]).unwrap());
        assert_eq!(scheme.resolve_color("label.fgcolor"), Some([1, 2, 3, 4]));
        assert_eq!(
            scheme
                .font_candidates("Default", 800)
                .map(|f| f.height)
                .collect::<Vec<_>>(),
            [18, 12]
        );
        assert_eq!(
            scheme
                .font_candidates("missing", 480)
                .next()
                .unwrap()
                .family,
            "Tahoma"
        );
    }
}
