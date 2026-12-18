//! Typed, TOML-based localization system for RustClient.
//!
//! `locales/en.toml` is the single source of truth: `build.rs` generates the
//! `Key` enum and placeholder metadata from it, giving O(1) zero-allocation
//! lookups via `Catalog::t(Key)` and compile-time safety when adding,
//! renaming, or removing keys.

mod format;
mod parse;
mod plural;
mod profile;

use std::{
    collections::BTreeMap,
    fmt, fs,
    path::{Path, PathBuf},
};

pub use format::{TemplateError, extract_placeholders, format_template};
pub use parse::{ParseError, RawEntry, RawLocale};
pub use plural::{PluralCategory, PluralForms, PluralRule};

include!(concat!(env!("OUT_DIR"), "/generated.rs"));

/// Formats a localized key with named arguments of arbitrary `Display` types:
/// `i18n::tr!(catalog, Key::LoadingFilesProgress, count = 4, done = "4.2", total = "18.5", speed = "2.45")`.
#[macro_export]
macro_rules! tr {
    ($catalog:expr, $key:expr $(,)?) => {
        $catalog.t($key)
    };
    ($catalog:expr, $key:expr, $($name:ident = $val:expr),+ $(,)?) => {
        $catalog.fmt($key, &[ $((stringify!($name), &$val as &dyn ::std::fmt::Display)),+ ])
    };
}

/// Formats a pluralized key with named arguments of arbitrary `Display` types:
/// `i18n::tr_plural!(catalog, Key::LoadingSecondsRemaining, secs, n = secs)`.
#[macro_export]
macro_rules! tr_plural {
    ($catalog:expr, $key:expr, $count:expr $(,)?) => {
        $catalog.plural_n($key, $count)
    };
    ($catalog:expr, $key:expr, $count:expr, $($name:ident = $val:expr),+ $(,)?) => {
        $catalog.plural($key, $count, &[ $((stringify!($name), &$val as &dyn ::std::fmt::Display)),+ ])
    };
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocaleMeta {
    pub code: String,
    pub name: String,
    pub english_name: String,
    pub valve_lang: String,
    pub plural_rule: PluralRule,
    pub author: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocaleInfo {
    pub meta: LocaleMeta,
    pub translated_keys: usize,
    pub total_keys: usize,
    pub is_builtin: bool,
    pub has_external_override: bool,
}

impl LocaleInfo {
    /// Percentage of keys from `en.toml` translated in this locale (`0..=100`).
    pub fn coverage_percent(&self) -> u8 {
        if self.total_keys == 0 {
            return 100;
        }
        ((self.translated_keys * 100) / self.total_keys).min(100) as u8
    }
}

#[derive(Clone, Debug)]
enum Slot {
    Text(String),
    Plural {
        rule: PluralRule,
        forms: PluralForms,
    },
}

/// Compiled O(1) lookup table for one resolved language (with English fallback
/// baked into every missing slot).
#[derive(Clone, Debug)]
pub struct Catalog {
    meta: LocaleMeta,
    slots: Vec<Slot>,
    valve_overrides: Vec<(String, String)>,
}

impl Catalog {
    pub fn meta(&self) -> &LocaleMeta {
        &self.meta
    }

    pub fn code(&self) -> &str {
        &self.meta.code
    }

    pub fn valve_lang(&self) -> &str {
        &self.meta.valve_lang
    }

    pub fn valve_overrides(&self) -> &[(String, String)] {
        &self.valve_overrides
    }

    /// Zero-allocation lookup for a plain text key.
    /// If called on a plural key, returns its `other` form.
    pub fn t(&self, key: Key) -> &str {
        match &self.slots[key.index()] {
            Slot::Text(text) => text.as_str(),
            Slot::Plural { forms, .. } => forms.get(PluralCategory::Other).unwrap_or(""),
        }
    }

    /// Formats a text key with `{name}` placeholder substitution.
    pub fn fmt(&self, key: Key, args: &[(&str, &dyn fmt::Display)]) -> String {
        format_template(self.t(key), args)
    }

    /// Resolves a plural key for `count` and formats `{name}` placeholders.
    pub fn plural(&self, key: Key, count: u64, args: &[(&str, &dyn fmt::Display)]) -> String {
        let template = match &self.slots[key.index()] {
            Slot::Plural { rule, forms } => forms.resolve(*rule, count),
            Slot::Text(text) => text.as_str(),
        };
        format_template(template, args)
    }

    /// Convenience helper for plural keys whose sole placeholder is `{n}`.
    pub fn plural_n(&self, key: Key, count: u64) -> String {
        self.plural(key, count, &[("n", &count)])
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ValidationIssue {
    ParseError(String),
    UnknownKey(String),
    KindMismatch {
        key: String,
        expected: KeyKind,
    },
    InvalidTemplate {
        key: String,
        error: TemplateError,
    },
    PlaceholderMismatch {
        key: String,
        expected: Vec<String>,
        actual: Vec<String>,
    },
    MissingPluralForm {
        key: String,
        category: PluralCategory,
    },
}

impl fmt::Display for ValidationIssue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ParseError(msg) => write!(f, "parse error: {msg}"),
            Self::UnknownKey(id) => write!(f, "unknown/orphaned key `{id}` (not in en.toml)"),
            Self::KindMismatch { key, expected } => {
                write!(f, "key `{key}` has wrong kind (expected {expected:?})")
            }
            Self::InvalidTemplate { key, error } => {
                write!(f, "invalid template for `{key}`: {error}")
            }
            Self::PlaceholderMismatch {
                key,
                expected,
                actual,
            } => write!(
                f,
                "placeholder mismatch for `{key}`: expected {expected:?}, got {actual:?}"
            ),
            Self::MissingPluralForm { key, category } => {
                write!(
                    f,
                    "plural key `{key}` is missing required form `{}`",
                    category.as_str()
                )
            }
        }
    }
}

fn schema_is_plural(id: &str) -> Option<bool> {
    Key::from_id(id).map(|k| k.kind() == KeyKind::Plural)
}

/// Validates a locale TOML file against `en.toml`'s generated schema.
/// Missing keys are intentionally allowed (they fall back to English at runtime);
/// orphaned keys, kind mismatches, invalid templates, placeholder mismatches, and
/// missing required plural categories are reported as issues.
pub fn validate_locale_str(text: &str) -> Vec<ValidationIssue> {
    let raw = match parse::parse_locale(text, schema_is_plural, None, None) {
        Ok(raw) => raw,
        Err(err) => return vec![ValidationIssue::ParseError(err.to_string())],
    };
    validate_raw_locale(&raw)
}

fn validate_raw_locale(raw: &RawLocale) -> Vec<ValidationIssue> {
    let mut issues = Vec::new();
    let required_forms = raw.meta.plural_rule.required_categories();

    for (id, entry) in &raw.entries {
        let Some(key) = Key::from_id(id) else {
            issues.push(ValidationIssue::UnknownKey(id.clone()));
            continue;
        };
        let expected_placeholders: Vec<String> =
            key.placeholders().iter().map(|&s| s.to_owned()).collect();

        match (key.kind(), entry) {
            (KeyKind::Text, RawEntry::Text(template)) => match extract_placeholders(template) {
                Ok(actual) if actual != expected_placeholders => {
                    issues.push(ValidationIssue::PlaceholderMismatch {
                        key: id.clone(),
                        expected: expected_placeholders,
                        actual,
                    });
                }
                Err(error) => issues.push(ValidationIssue::InvalidTemplate {
                    key: id.clone(),
                    error,
                }),
                Ok(_) => {}
            },
            (KeyKind::Plural, RawEntry::Plural(forms)) => {
                for &cat in required_forms {
                    if forms.get(cat).is_none() {
                        issues.push(ValidationIssue::MissingPluralForm {
                            key: id.clone(),
                            category: cat,
                        });
                    }
                }
                for (cat, template) in forms.iter() {
                    let form_id = format!("{id}.{}", cat.as_str());
                    match extract_placeholders(template) {
                        Ok(actual) if actual != expected_placeholders => {
                            issues.push(ValidationIssue::PlaceholderMismatch {
                                key: form_id,
                                expected: expected_placeholders.clone(),
                                actual,
                            });
                        }
                        Err(error) => issues.push(ValidationIssue::InvalidTemplate {
                            key: form_id,
                            error,
                        }),
                        Ok(_) => {}
                    }
                }
            }
            (expected, _) => {
                issues.push(ValidationIssue::KindMismatch {
                    key: id.clone(),
                    expected,
                });
            }
        }
    }

    issues
}

#[derive(Clone)]
struct StoredLocale {
    raw: RawLocale,
    is_builtin: bool,
    has_external_override: bool,
}

/// Manages available languages, active selection, external user overrides,
/// hot reload, and English fallback.
pub struct I18n {
    user_dir: Option<PathBuf>,
    requested: String,
    active_code: String,
    locales: BTreeMap<String, StoredLocale>,
    available: Vec<LocaleInfo>,
    english: Catalog,
    catalog: Catalog,
    warnings: Vec<String>,
    revision: u64,
}

impl I18n {
    /// Loads locales from the application's config directory (for example,
    /// `~/.config/rustclient`), scanning its `locales` subdirectory.
    pub fn load_from_config_dir(requested: &str, config_dir: Option<&Path>) -> Self {
        Self::load(requested, config_dir.map(|dir| dir.join("locales")))
    }

    /// Loads all built-in locales plus optional user overrides from `user_dir`,
    /// then selects `requested` (`"auto"` or a locale code like `"en"` / `"ru"`).
    pub fn load(requested: &str, user_dir: Option<PathBuf>) -> Self {
        let mut manager = Self {
            user_dir,
            requested: normalize_requested(requested),
            active_code: "en".into(),
            locales: BTreeMap::new(),
            available: Vec::new(),
            english: empty_english_placeholder(),
            catalog: empty_english_placeholder(),
            warnings: Vec::new(),
            revision: 0,
        };
        manager.reload();
        manager
    }

    /// Re-scans built-in locales and `user_dir/*.toml`, rebuilding the active
    /// catalog and incrementing `revision()`.
    pub fn reload(&mut self) {
        self.warnings.clear();
        self.locales.clear();

        for &(code, text) in BUILTIN_LOCALES {
            match parse::parse_locale(text, schema_is_plural, None, Some(code)) {
                Ok(raw) => {
                    assert_eq!(
                        raw.meta.code, code,
                        "built-in locale code must match filename"
                    );
                    self.locales.insert(
                        code.to_owned(),
                        StoredLocale {
                            raw,
                            is_builtin: true,
                            has_external_override: false,
                        },
                    );
                }
                Err(err) => {
                    self.warnings.push(format!(
                        "i18n: built-in locale `{code}` failed to parse: {err}"
                    ));
                }
            }
        }

        if let Some(dir) = self.user_dir.clone() {
            self.load_external_dir(&dir);
        }

        self.rebuild_available();

        let en_raw = self
            .locales
            .get("en")
            .expect("built-in `en` locale must always be present")
            .raw
            .clone();
        self.english = build_catalog(&en_raw, &en_raw);

        self.apply_selection();
        self.revision = self.revision.wrapping_add(1);
    }

    fn load_external_dir(&mut self, dir: &Path) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        let mut paths: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.is_file()
                    && p.extension()
                        .and_then(|e| e.to_str())
                        .is_some_and(|e| e.eq_ignore_ascii_case("toml"))
            })
            .collect();
        paths.sort();

        for path in paths {
            let text = match fs::read_to_string(&path) {
                Ok(t) => t,
                Err(err) => {
                    self.warnings
                        .push(format!("i18n: failed to read {}: {err}", path.display()));
                    continue;
                }
            };
            let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) else {
                self.warnings
                    .push(format!("i18n: invalid locale filename {}", path.display()));
                continue;
            };
            let code = normalize_locale_code(stem);
            let existing = self.locales.get(&code);
            let base = existing.map(|locale| &locale.raw.meta);
            let overlay =
                match parse::parse_locale(&text, schema_is_plural, base, Some(code.as_str())) {
                    Ok(r) => r,
                    Err(err) => {
                        self.warnings
                            .push(format!("i18n: {}: {err}", path.display()));
                        continue;
                    }
                };
            if overlay.meta.code != code {
                self.warnings.push(format!(
                    "i18n: {}: [meta].code `{}` does not match filename",
                    path.display(),
                    overlay.meta.code
                ));
                continue;
            }

            let is_builtin = existing.is_some_and(|locale| locale.is_builtin);
            let raw = if let Some(existing) = existing {
                let mut raw = existing.raw.clone();
                merge_raw_locale(&mut raw, overlay);
                raw
            } else {
                overlay
            };
            let issues = validate_raw_locale(&raw);
            if !issues.is_empty() {
                self.warnings.extend(
                    issues
                        .into_iter()
                        .map(|issue| format!("i18n: {}: {issue}", path.display())),
                );
                continue;
            }

            self.locales.insert(
                code,
                StoredLocale {
                    raw,
                    is_builtin,
                    has_external_override: is_builtin,
                },
            );
        }
    }

    fn rebuild_available(&mut self) {
        let mut list: Vec<LocaleInfo> = self
            .locales
            .values()
            .map(|stored| {
                let translated_keys = stored
                    .raw
                    .entries
                    .iter()
                    .filter(|(id, entry)| {
                        Key::from_id(id).is_some_and(|k| {
                            matches!(
                                (k.kind(), entry),
                                (KeyKind::Text, RawEntry::Text(_))
                                    | (KeyKind::Plural, RawEntry::Plural(_))
                            )
                        })
                    })
                    .count();
                LocaleInfo {
                    meta: stored.raw.meta.clone(),
                    translated_keys,
                    total_keys: KEY_COUNT,
                    is_builtin: stored.is_builtin,
                    has_external_override: stored.has_external_override,
                }
            })
            .collect();
        list.sort_by(|a, b| {
            let a_en = a.meta.code == "en";
            let b_en = b.meta.code == "en";
            b_en.cmp(&a_en).then_with(|| a.meta.code.cmp(&b.meta.code))
        });
        self.available = list;
    }

    fn apply_selection(&mut self) {
        let resolved = if self.requested == "auto" {
            detect_system_locale(&self.available)
        } else if self.locales.contains_key(&self.requested) {
            self.requested.clone()
        } else {
            self.warnings.push(format!(
                "i18n: unknown language `{}`, falling back to `en`",
                self.requested
            ));
            "en".into()
        };

        self.active_code = resolved;
        if self.active_code == "en" {
            self.catalog = self.english.clone();
        } else {
            let en_raw = &self.locales["en"].raw;
            let active_raw = &self.locales[&self.active_code].raw;
            self.catalog = build_catalog(en_raw, active_raw);
        }
    }

    /// Switches the active language (`"auto"` or a locale code). Returns `true`
    /// if the selection or active catalog changed.
    pub fn set_language(&mut self, requested: &str) -> bool {
        let normalized = normalize_requested(requested);
        if self.requested == normalized {
            return false;
        }
        self.requested = normalized;
        self.apply_selection();
        self.revision = self.revision.wrapping_add(1);
        true
    }

    /// The configured setting value (`"auto"` or a locale code).
    pub fn requested(&self) -> &str {
        &self.requested
    }

    /// The actually active locale code (never `"auto"`, e.g. `"en"` or `"ru"`).
    pub fn active_code(&self) -> &str {
        &self.active_code
    }

    /// Info about the currently active locale.
    pub fn active_info(&self) -> &LocaleInfo {
        self.available
            .iter()
            .find(|info| info.meta.code == self.active_code)
            .expect("active locale must be in available list")
    }

    /// What `"auto"` resolves to on this system right now.
    pub fn detected_system_info(&self) -> &LocaleInfo {
        let code = detect_system_locale(&self.available);
        self.available
            .iter()
            .find(|info| info.meta.code == code)
            .unwrap_or_else(|| &self.available[0])
    }

    pub fn available(&self) -> &[LocaleInfo] {
        &self.available
    }

    pub fn user_dir(&self) -> Option<&Path> {
        self.user_dir.as_deref()
    }

    pub fn warnings(&self) -> &[String] {
        &self.warnings
    }

    /// Monotonically incremented whenever the language switches or reloads.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn active(&self) -> &Catalog {
        &self.catalog
    }

    pub fn english(&self) -> &Catalog {
        &self.english
    }

    /// Returns the active catalog when `localized` is `true`, otherwise English
    /// (useful for optional features like Discord RPC localization).
    pub fn catalog_for(&self, localized: bool) -> &Catalog {
        if localized {
            &self.catalog
        } else {
            &self.english
        }
    }

    pub fn t(&self, key: Key) -> &str {
        self.catalog.t(key)
    }

    pub fn fmt(&self, key: Key, args: &[(&str, &dyn fmt::Display)]) -> String {
        self.catalog.fmt(key, args)
    }

    pub fn plural(&self, key: Key, count: u64, args: &[(&str, &dyn fmt::Display)]) -> String {
        self.catalog.plural(key, count, args)
    }

    pub fn plural_n(&self, key: Key, count: u64) -> String {
        self.catalog.plural_n(key, count)
    }
}

fn normalize_locale_code(value: &str) -> String {
    value.trim().replace('_', "-").to_ascii_lowercase()
}

fn normalize_requested(value: &str) -> String {
    let v = normalize_locale_code(value);
    if v.is_empty() { "auto".into() } else { v }
}

fn empty_english_placeholder() -> Catalog {
    Catalog {
        meta: LocaleMeta {
            code: "en".into(),
            name: "English".into(),
            english_name: "English".into(),
            valve_lang: "english".into(),
            plural_rule: PluralRule::English,
            author: None,
        },
        slots: Vec::new(),
        valve_overrides: Vec::new(),
    }
}

fn merge_raw_locale(base: &mut RawLocale, overlay: RawLocale) {
    base.meta = overlay.meta;
    for (k, v) in overlay.entries {
        base.entries.insert(k, v);
    }
    for (k, v) in overlay.valve_overrides {
        if let Some(existing) = base
            .valve_overrides
            .iter_mut()
            .find(|(ek, _)| ek.eq_ignore_ascii_case(&k))
        {
            existing.1 = v;
        } else {
            base.valve_overrides.push((k, v));
        }
    }
}

fn build_catalog(en_raw: &RawLocale, active_raw: &RawLocale) -> Catalog {
    let mut slots = Vec::with_capacity(KEY_COUNT);
    for spec in &KEY_SPECS {
        let slot = match (spec.kind, active_raw.entries.get(spec.id)) {
            (KeyKind::Text, Some(RawEntry::Text(text))) => Slot::Text(text.clone()),
            (KeyKind::Plural, Some(RawEntry::Plural(forms))) => Slot::Plural {
                rule: active_raw.meta.plural_rule,
                forms: forms.clone(),
            },
            _ => match en_raw.entries.get(spec.id) {
                Some(RawEntry::Text(text)) => Slot::Text(text.clone()),
                Some(RawEntry::Plural(forms)) => Slot::Plural {
                    rule: en_raw.meta.plural_rule,
                    forms: forms.clone(),
                },
                None => Slot::Text(spec.id.to_owned()),
            },
        };
        slots.push(slot);
    }

    Catalog {
        meta: active_raw.meta.clone(),
        slots,
        valve_overrides: active_raw.valve_overrides.clone(),
    }
}

/// Detects the best matching locale code from standard POSIX / GNU gettext
/// environment variables (`LANGUAGE`, `LC_ALL`, `LC_MESSAGES`, `LANG`),
/// falling back to `"en"`.
pub fn detect_system_locale(available: &[LocaleInfo]) -> String {
    system_locale_from_env(|name| std::env::var(name).ok(), available)
}

fn system_locale_from_env(
    read: impl Fn(&str) -> Option<String>,
    available: &[LocaleInfo],
) -> String {
    let primary = ["LC_ALL", "LC_MESSAGES", "LANG"]
        .into_iter()
        .filter_map(&read)
        .find(|value| !value.trim().is_empty());

    if let Some(ref value) = primary {
        let stripped = value.trim().split(['.', '@']).next().unwrap_or("").trim();
        if stripped.eq_ignore_ascii_case("c") || stripped.eq_ignore_ascii_case("posix") {
            return "en".into();
        }
    }

    let mut candidates = Vec::new();
    if let Some(language) = read("LANGUAGE") {
        for part in language.split(':') {
            let trimmed = part.trim();
            if !trimmed.is_empty() {
                candidates.push(trimmed.to_owned());
            }
        }
    }
    if let Some(value) = primary {
        candidates.push(value);
    }

    resolve_system_locale_from(candidates.iter().map(String::as_str), available)
}

/// Pure helper for matching POSIX locale tags (e.g. `"ru_RU.UTF-8"`, `"pt-BR"`,
/// `"uk_UA@euro"`) against `available`, falling back to `"en"`.
pub fn resolve_system_locale_from<'a>(
    candidates: impl IntoIterator<Item = &'a str>,
    available: &[LocaleInfo],
) -> String {
    let find = |code: &str| {
        available
            .iter()
            .find(|info| info.meta.code.eq_ignore_ascii_case(code))
            .map(|info| info.meta.code.clone())
    };

    for raw in candidates {
        let stripped = raw.trim().split(['.', '@']).next().unwrap_or("").trim();
        if stripped.is_empty() {
            continue;
        }
        if stripped.eq_ignore_ascii_case("c") || stripped.eq_ignore_ascii_case("posix") {
            return "en".into();
        }
        let normalized = normalize_locale_code(stripped);
        if let Some(code) = find(&normalized) {
            return code;
        }
        if let Some((primary, _)) = normalized.split_once('-')
            && let Some(code) = find(primary)
        {
            return code;
        }
    }
    "en".into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_without_meta_take_code_and_profile_from_their_name() {
        let text = "[meta]\nname = \"Test\"\n[common]\nok = \"OK\"\n";
        let ru = parse::parse_locale(text, schema_is_plural, None, Some("ru")).unwrap();
        assert_eq!(ru.meta.code, "ru");
        assert_eq!(ru.meta.plural_rule, PluralRule::Slavic);
        assert_eq!(ru.meta.valve_lang, "russian");

        // `pt_BR.toml` as Crowdin names it.
        let pt = parse::parse_locale(text, schema_is_plural, None, Some("pt_BR")).unwrap();
        assert_eq!(pt.meta.code, "pt-br");
        assert_eq!(pt.meta.plural_rule, PluralRule::French);

        let pl = parse::parse_locale(text, schema_is_plural, None, Some("pl")).unwrap();
        assert_eq!(pl.meta.plural_rule, PluralRule::Polish);

        // Unknown languages fall back to English plurals and English tokens.
        let xx = parse::parse_locale(text, schema_is_plural, None, Some("xx")).unwrap();
        assert_eq!(xx.meta.plural_rule, PluralRule::English);
        assert_eq!(xx.meta.valve_lang, "english");

        // An explicit `[meta]` value still overrides the profile.
        let explicit = parse::parse_locale(
            "[meta]\nname = \"Test\"\nplural_rule = \"english\"\n[common]\nok = \"OK\"\n",
            schema_is_plural,
            None,
            Some("ru"),
        )
        .unwrap();
        assert_eq!(explicit.meta.plural_rule, PluralRule::English);
    }

    #[test]
    fn all_builtin_locales_are_valid() {
        assert!(!BUILTIN_LOCALES.is_empty());
        for &(code, text) in BUILTIN_LOCALES {
            let raw = parse::parse_locale(text, schema_is_plural, None, Some(code)).unwrap();
            assert_eq!(raw.meta.code, code);
            let issues = validate_raw_locale(&raw);
            assert!(
                issues.is_empty(),
                "built-in locale `{code}` has validation issues:\n{}",
                issues
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join("\n")
            );
        }
    }

    #[test]
    fn key_round_trips_by_id() {
        for spec in &KEY_SPECS {
            assert_eq!(Key::from_id(spec.id), Some(spec.key));
            assert_eq!(spec.key.id(), spec.id);
        }
        assert_eq!(Key::from_id("nonexistent.key"), None);
    }

    #[test]
    fn formatting_and_braces_escaping() {
        assert_eq!(
            format_template("Hello, {name}! {{literal}}", &[("name", &"CS 1.6")]),
            "Hello, CS 1.6! {literal}"
        );
        assert_eq!(
            format_template("Missing {arg} stays", &[]),
            "Missing {arg} stays"
        );
        let i18n = I18n::load("en", None);
        let text = tr!(
            i18n,
            Key::LoadingFilesProgress,
            count = 4,
            done = "4.2",
            total = "18.5",
            speed = "2.45"
        );
        assert_eq!(text, "Files: 4  4.2/18.5 MB, 2.45 MB/s");
    }

    #[test]
    fn slavic_and_english_pluralization() {
        let mut i18n = I18n::load("en", None);
        assert_eq!(
            i18n.plural_n(Key::LoadingSecondsRemaining, 0),
            "0 seconds remaining"
        );
        assert_eq!(
            i18n.plural_n(Key::LoadingSecondsRemaining, 1),
            "1 second remaining"
        );
        assert_eq!(
            i18n.plural_n(Key::LoadingSecondsRemaining, 2),
            "2 seconds remaining"
        );
        assert_eq!(
            i18n.plural_n(Key::LoadingSecondsRemaining, 21),
            "21 seconds remaining"
        );

        assert!(i18n.set_language("ru"));
        assert_eq!(
            i18n.plural_n(Key::LoadingSecondsRemaining, 1),
            "Осталась 1 секунда"
        );
        assert_eq!(
            i18n.plural_n(Key::LoadingSecondsRemaining, 2),
            "Осталось 2 секунды"
        );
        assert_eq!(
            i18n.plural_n(Key::LoadingSecondsRemaining, 5),
            "Осталось 5 секунд"
        );
        assert_eq!(
            i18n.plural_n(Key::LoadingSecondsRemaining, 11),
            "Осталось 11 секунд"
        );
        assert_eq!(
            i18n.plural_n(Key::LoadingSecondsRemaining, 12),
            "Осталось 12 секунд"
        );
        assert_eq!(
            i18n.plural_n(Key::LoadingSecondsRemaining, 21),
            "Осталась 21 секунда"
        );
        assert_eq!(
            i18n.plural_n(Key::LoadingSecondsRemaining, 23),
            "Осталось 23 секунды"
        );
        assert_eq!(
            i18n.plural_n(Key::LoadingSecondsRemaining, 25),
            "Осталось 25 секунд"
        );
    }

    #[test]
    fn validation_catches_orphans_and_bad_placeholders() {
        let bad = r#"
[meta]
code = "xx"
name = "Test"
plural_rule = "english"

[common]
ok = "OK"
deleted_key = "Should fail"

[language]
auto = "Auto ({wrong_placeholder})"

[loading]
seconds_remaining = "Not a plural table"
"#;
        let issues = validate_locale_str(bad);
        assert!(
            issues
                .iter()
                .any(|i| matches!(i, ValidationIssue::UnknownKey(k) if k == "common.deleted_key"))
        );
        assert!(issues.iter().any(|i| matches!(i, ValidationIssue::PlaceholderMismatch { key, .. } if key == "language.auto")));
        assert!(issues.iter().any(|i| matches!(i, ValidationIssue::KindMismatch { key, expected: KeyKind::Plural } if key == "loading.seconds_remaining")));
    }

    #[test]
    fn external_locales_overlay_and_fallback_to_english_plural_rule() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("rustclient-i18n-{}-{unique}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();

        // Partial new language (Slavic rule, missing `loading.seconds_remaining` -> must fall back to English rule!)
        fs::write(
            dir.join("uk.toml"),
            r#"
[meta]
code = "uk"
name = "Українська"
english_name = "Ukrainian"
valve_lang = "ukrainian"
plural_rule = "slavic"

[common]
ok = "Гаразд"
"#,
        )
        .unwrap();

        // Overlay on top of built-in `ru`
        fs::write(
            dir.join("ru.toml"),
            r#"
[common]
ok = "Окей!"
"#,
        )
        .unwrap();

        let mut i18n = I18n::load("uk", Some(dir.clone()));
        assert_eq!(i18n.active_code(), "uk");
        assert_eq!(i18n.t(Key::CommonOk), "Гаразд");
        // Missing key falls back to English
        assert_eq!(i18n.t(Key::CommonCancel), "Cancel");
        // Missing plural key falls back to English AND uses English plural rule (21 -> "21 seconds remaining", NOT "21 second remaining")
        assert_eq!(
            i18n.plural_n(Key::LoadingSecondsRemaining, 21),
            "21 seconds remaining"
        );
        assert!(i18n.active_info().coverage_percent() < 100);

        // Built-in `ru` with external overlay
        i18n.set_language("ru");
        assert_eq!(i18n.t(Key::CommonOk), "Окей!");
        assert_eq!(i18n.t(Key::CommonCancel), "Отмена");
        assert!(i18n.active_info().has_external_override);
        assert_eq!(i18n.catalog_for(false).t(Key::CommonOk), "OK");
        assert_eq!(i18n.catalog_for(true).t(Key::CommonOk), "Окей!");

        assert_eq!(i18n.active().valve_lang(), "russian");
        assert_eq!(
            i18n.plural_n(Key::LoadingSecondsRemaining, 21),
            "Осталась 21 секунда"
        );

        let revision = i18n.revision();
        fs::write(dir.join("ru.toml"), "[common]\nok = \"{unexpected}\"").unwrap();
        i18n.reload();
        assert_eq!(i18n.active_code(), "ru");
        assert_eq!(i18n.t(Key::CommonOk), "ОК");
        assert_eq!(i18n.revision(), revision + 1);
        assert!(!i18n.active_info().has_external_override);
        assert!(
            i18n.warnings()
                .iter()
                .any(|warning| warning.contains("placeholder mismatch"))
        );

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn validates_each_plural_form_and_accepts_other_only() {
        let head = "[meta]\ncode = \"ja\"\nname = \"日本語\"\nplural_rule = \"other\"\n[loading]\n";
        let valid = format!("{head}seconds_remaining = {{ other = \"残り{{n}}秒\" }}");
        assert!(validate_locale_str(&valid).is_empty());

        let invalid = format!(
            "{head}seconds_remaining = {{ one = \"1 second\", other = \"{{n}} seconds\" }}"
        );
        assert!(validate_locale_str(&invalid).iter().any(|issue| {
            matches!(issue, ValidationIssue::PlaceholderMismatch { key, .. } if key == "loading.seconds_remaining.one")
        }));
    }

    #[test]
    fn system_locale_environment_precedence() {
        let i18n = I18n::load("en", None);
        let resolve = |values: &[(&str, &str)]| {
            system_locale_from_env(
                |name| {
                    values
                        .iter()
                        .find(|(key, _)| *key == name)
                        .map(|(_, value)| (*value).into())
                },
                i18n.available(),
            )
        };
        assert_eq!(
            resolve(&[("LANG", "en_US.UTF-8"), ("LC_MESSAGES", "ru_RU.UTF-8")]),
            "ru"
        );
        assert_eq!(
            resolve(&[("LC_ALL", "de_DE.UTF-8"), ("LC_MESSAGES", "ru_RU.UTF-8")]),
            "en"
        );
        assert_eq!(
            resolve(&[("LC_ALL", ""), ("LC_MESSAGES", "C.UTF-8"), ("LANG", "ru")]),
            "en"
        );
        assert_eq!(resolve(&[("LC_ALL", ""), ("LANG", "ru")]), "ru");
        assert_eq!(
            resolve(&[("LANG", "en_US.UTF-8"), ("LANGUAGE", "de:ru:en")]),
            "ru"
        );
        assert_eq!(resolve(&[("LC_ALL", "C"), ("LANGUAGE", "ru:en")]), "en");
    }

    #[test]
    fn system_locale_matching() {
        let i18n = I18n::load("en", None);
        let avail = i18n.available();
        assert_eq!(resolve_system_locale_from(["ru_RU.UTF-8"], avail), "ru");
        assert_eq!(resolve_system_locale_from(["ru-RU"], avail), "ru");
        assert_eq!(
            resolve_system_locale_from(["de_DE.UTF-8", "ru_RU.UTF-8"], avail),
            "ru"
        );
        assert_eq!(resolve_system_locale_from(["fr_FR.UTF-8"], avail), "en");
        assert_eq!(
            resolve_system_locale_from(["C.UTF-8", "ru_RU.UTF-8"], avail),
            "en"
        );
        assert_eq!(resolve_system_locale_from(["POSIX"], avail), "en");
    }
}
