//! CLDR-inspired integer pluralization rules.

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PluralCategory {
    Zero,
    One,
    Two,
    Few,
    Many,
    Other,
}

impl PluralCategory {
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "zero" => Some(Self::Zero),
            "one" => Some(Self::One),
            "two" => Some(Self::Two),
            "few" => Some(Self::Few),
            "many" => Some(Self::Many),
            "other" => Some(Self::Other),
            _ => None,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Zero => "zero",
            Self::One => "one",
            Self::Two => "two",
            Self::Few => "few",
            Self::Many => "many",
            Self::Other => "other",
        }
    }

    const fn index(self) -> usize {
        match self {
            Self::Zero => 0,
            Self::One => 1,
            Self::Two => 2,
            Self::Few => 3,
            Self::Many => 4,
            Self::Other => 5,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum PluralRule {
    /// English, German, Spanish, Italian, Dutch, Swedish, etc.: 1 -> One, else Other.
    #[default]
    English,
    /// Russian, Ukrainian, Belarusian, Serbian, Croatian, Bosnian.
    Slavic,
    /// Polish.
    Polish,
    /// Czech, Slovak.
    Czech,
    /// French, Brazilian Portuguese: 0 or 1 -> One, else Other.
    French,
    /// Chinese, Japanese, Korean, Turkish, Vietnamese: always Other.
    Asian,
}

impl PluralRule {
    pub fn parse(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "english" | "germanic" | "one_other" => Some(Self::English),
            "slavic" | "east_slavic" | "russian" => Some(Self::Slavic),
            "polish" => Some(Self::Polish),
            "czech" | "slovak" => Some(Self::Czech),
            "french" => Some(Self::French),
            "asian" | "none" | "other_only" => Some(Self::Asian),
            _ => None,
        }
    }

    pub const fn select(self, n: u64) -> PluralCategory {
        let mod10 = n % 10;
        let mod100 = n % 100;
        match self {
            Self::English => {
                if n == 1 {
                    PluralCategory::One
                } else {
                    PluralCategory::Other
                }
            }
            Self::Slavic => {
                if mod10 == 1 && mod100 != 11 {
                    PluralCategory::One
                } else if matches!(mod10, 2..=4) && !matches!(mod100, 12..=14) {
                    PluralCategory::Few
                } else {
                    PluralCategory::Many
                }
            }
            Self::Polish => {
                if n == 1 {
                    PluralCategory::One
                } else if matches!(mod10, 2..=4) && !matches!(mod100, 12..=14) {
                    PluralCategory::Few
                } else {
                    PluralCategory::Many
                }
            }
            Self::Czech => {
                if n == 1 {
                    PluralCategory::One
                } else if matches!(n, 2..=4) {
                    PluralCategory::Few
                } else {
                    PluralCategory::Other
                }
            }
            Self::French => {
                if n <= 1 {
                    PluralCategory::One
                } else {
                    PluralCategory::Other
                }
            }
            Self::Asian => PluralCategory::Other,
        }
    }

    /// Categories that a complete translation using this rule should provide.
    pub const fn required_categories(self) -> &'static [PluralCategory] {
        use PluralCategory::*;
        match self {
            Self::English | Self::French => &[One, Other],
            Self::Slavic | Self::Polish => &[One, Few, Many, Other],
            Self::Czech => &[One, Few, Other],
            Self::Asian => &[Other],
        }
    }
}

/// Compact fixed-size storage for the 6 CLDR plural forms.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PluralForms {
    forms: [Option<String>; 6],
}

impl PluralForms {
    pub fn insert(&mut self, category: PluralCategory, text: String) {
        self.forms[category.index()] = Some(text);
    }

    pub fn get(&self, category: PluralCategory) -> Option<&str> {
        self.forms[category.index()].as_deref()
    }

    /// Returns the matching form for `rule.select(count)`, falling back to `Other`.
    pub fn resolve(&self, rule: PluralRule, count: u64) -> &str {
        self.get(rule.select(count))
            .or_else(|| self.get(PluralCategory::Other))
            .unwrap_or("")
    }

    pub fn iter(&self) -> impl Iterator<Item = (PluralCategory, &str)> {
        const ALL: [PluralCategory; 6] = [
            PluralCategory::Zero,
            PluralCategory::One,
            PluralCategory::Two,
            PluralCategory::Few,
            PluralCategory::Many,
            PluralCategory::Other,
        ];
        ALL.into_iter()
            .filter_map(|cat| self.get(cat).map(|s| (cat, s)))
    }
}
