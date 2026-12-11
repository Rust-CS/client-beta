//! TOML locale file parser.

use std::{collections::BTreeMap, fmt};

use crate::{
    LocaleMeta, normalize_locale_code,
    plural::{PluralCategory, PluralForms, PluralRule},
    profile::profile,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RawEntry {
    Text(String),
    Plural(PluralForms),
}

#[derive(Clone, Debug)]
pub struct RawLocale {
    pub meta: LocaleMeta,
    pub valve_overrides: Vec<(String, String)>,
    pub entries: BTreeMap<String, RawEntry>,
}

#[derive(Clone, Debug)]
pub struct ParseError {
    pub message: String,
}

impl ParseError {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ParseError {}

/// Parses a locale TOML string. `schema_is_plural` reports whether a dotted key id
/// is known to be plural in `en.toml`, allowing single-form `{ other = "..." }`
/// tables in Asian locales without ambiguity.
///
/// `file_code` is the locale code taken from the file name (`pt_BR.toml` → `pt-br`).
/// It is used when `[meta].code` is absent, so translation files need no code.
pub fn parse_locale(
    text: &str,
    schema_is_plural: impl Fn(&str) -> Option<bool>,
    base: Option<&LocaleMeta>,
    file_code: Option<&str>,
) -> Result<RawLocale, ParseError> {
    let table: toml::Table = text
        .parse()
        .map_err(|e| ParseError::new(format!("invalid TOML: {e}")))?;

    let meta_table = table
        .get("meta")
        .map(|value| {
            value
                .as_table()
                .ok_or_else(|| ParseError::new("[meta] must be a table"))
        })
        .transpose()?;

    let field = |name: &str| -> Result<Option<&str>, ParseError> {
        meta_table
            .and_then(|meta| meta.get(name))
            .map(|value| {
                value
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| {
                        ParseError::new(format!("[meta].{name} must be a nonempty string"))
                    })
            })
            .transpose()
    };

    let code = field("code")?
        .or(file_code)
        .or_else(|| base.map(|meta| meta.code.as_str()))
        .ok_or_else(|| ParseError::new("missing [meta].code"))?;
    let code = normalize_locale_code(code);
    let profile = profile(&code);
    if code == "auto"
        || !code
            .split('-')
            .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_alphanumeric()))
    {
        return Err(ParseError::new(format!("invalid [meta].code `{code}`")));
    }
    let name = field("name")?
        .or_else(|| base.map(|meta| meta.name.as_str()))
        .ok_or_else(|| ParseError::new("missing [meta].name"))?;
    let english_name = field("english_name")?
        .or_else(|| base.map(|meta| meta.english_name.as_str()))
        .unwrap_or(name);
    let valve_lang = field("valve_lang")?
        .or_else(|| profile.as_ref().and_then(|p| p.valve_lang))
        .or_else(|| base.map(|meta| meta.valve_lang.as_str()))
        .unwrap_or("english")
        .to_ascii_lowercase();
    if !valve_lang
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
    {
        return Err(ParseError::new(format!(
            "invalid [meta].valve_lang `{valve_lang}`"
        )));
    }
    let plural_rule = match field("plural_rule")? {
        Some(raw) => PluralRule::parse(raw)
            .ok_or_else(|| ParseError::new(format!("unknown [meta].plural_rule `{raw}`")))?,
        None => profile.as_ref().map_or_else(
            || base.map_or(PluralRule::English, |meta| meta.plural_rule),
            |p| p.plural_rule,
        ),
    };
    let author = field("author")?
        .or_else(|| base.and_then(|meta| meta.author.as_deref()))
        .map(str::to_owned);

    let mut valve_overrides = Vec::new();
    if let Some(overrides) = table.get("valve_overrides") {
        let tbl = overrides
            .as_table()
            .ok_or_else(|| ParseError::new("[valve_overrides] must be a table"))?;
        for (k, v) in tbl {
            let text = v.as_str().ok_or_else(|| {
                ParseError::new(format!("[valve_overrides].{k} must be a string"))
            })?;
            valve_overrides.push((k.clone(), text.to_owned()));
        }
    }

    let mut entries = BTreeMap::new();
    for (section, value) in &table {
        if matches!(section.as_str(), "meta" | "valve_overrides") {
            continue;
        }
        let sub = value
            .as_table()
            .ok_or_else(|| ParseError::new(format!("top-level key `{section}` must be a table")))?;
        collect_table(section, sub, &schema_is_plural, &mut entries)?;
    }

    Ok(RawLocale {
        meta: LocaleMeta {
            code,
            name: name.to_owned(),
            english_name: english_name.to_owned(),
            valve_lang,
            plural_rule,
            author,
        },
        valve_overrides,
        entries,
    })
}

fn collect_table(
    prefix: &str,
    table: &toml::Table,
    schema_is_plural: &impl Fn(&str) -> Option<bool>,
    out: &mut BTreeMap<String, RawEntry>,
) -> Result<(), ParseError> {
    for (key, value) in table {
        let id = format!("{prefix}.{key}");
        match value {
            toml::Value::String(text) => {
                out.insert(id, RawEntry::Text(text.clone()));
            }
            toml::Value::Table(sub) => {
                let is_plural = match schema_is_plural(&id) {
                    Some(true) => true,
                    Some(false) => is_plural_table_any(sub),
                    None => is_plural_table_strict(sub),
                };
                if is_plural {
                    let mut forms = PluralForms::default();
                    for (form_key, form_val) in sub {
                        let cat = PluralCategory::parse(form_key).ok_or_else(|| {
                            ParseError::new(format!(
                                "invalid plural category `{form_key}` in `{id}`"
                            ))
                        })?;
                        let text = form_val.as_str().ok_or_else(|| {
                            ParseError::new(format!(
                                "plural form `{id}.{form_key}` must be a string"
                            ))
                        })?;
                        forms.insert(cat, text.to_owned());
                    }
                    if forms.get(PluralCategory::Other).is_none() {
                        return Err(ParseError::new(format!(
                            "plural entry `{id}` is missing required `other` form"
                        )));
                    }
                    out.insert(id, RawEntry::Plural(forms));
                } else {
                    collect_table(&id, sub, schema_is_plural, out)?;
                }
            }
            other => {
                return Err(ParseError::new(format!(
                    "unsupported value type `{}` for `{id}`",
                    other.type_str()
                )));
            }
        }
    }
    Ok(())
}

fn is_plural_table_any(table: &toml::Table) -> bool {
    !table.is_empty()
        && table
            .iter()
            .all(|(k, v)| PluralCategory::parse(k).is_some() && v.is_str())
}

fn is_plural_table_strict(table: &toml::Table) -> bool {
    table.len() >= 2 && table.contains_key("other") && is_plural_table_any(table)
}
