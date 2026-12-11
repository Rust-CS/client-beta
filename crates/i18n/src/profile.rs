//! Built-in language profiles: plural rule and Valve language name per locale code.
//!
//! Translation files should not carry these values: translators (and Crowdin's
//! copy of the source `[meta]` table) would otherwise end up with the wrong
//! plural rule. A file may still set `plural_rule` / `valve_lang` explicitly to
//! override the profile.

use crate::plural::PluralRule;

pub(crate) struct Profile {
    pub plural_rule: PluralRule,
    pub valve_lang: Option<&'static str>,
}

/// `code` must already be normalized (lowercase, `-` separators).
pub(crate) fn profile(code: &str) -> Option<Profile> {
    use PluralRule::{Asian, Czech, English, French, Polish, Slavic};
    let (plural_rule, valve_lang) = match code {
        // one / other
        "en" | "de" | "nl" | "sv" | "da" | "nb" | "no" | "fi" | "it" | "es" | "pt" | "el"
        | "hu" => (English, None),
        // 0 and 1 are "one"
        "fr" | "pt-br" => (French, None),
        "ru" => (Slavic, Some("russian")),
        "uk" => (Slavic, Some("ukrainian")),
        "be" => (Slavic, None),
        "pl" => (Polish, None),
        "cs" | "sk" => (Czech, None),
        // always "other"
        "tr" | "ja" | "ko" | "zh" | "zh-cn" | "zh-tw" | "vi" | "th" => (Asian, None),
        _ => return None,
    };
    Some(Profile {
        plural_rule,
        valve_lang,
    })
}
