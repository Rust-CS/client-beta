//! TOML locale file parser.

use std::{collections::BTreeMap, fmt};

use crate::{
    LocaleMeta,
    plural::{PluralCategory, PluralForms, PluralRule},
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
pub fn parse_locale(
    text: &str,
    schema_is_plural: impl Fn(&str) -> Option<bool>,
) -> Result<RawLocale, ParseError> {
    let table: toml::Table = text
        .parse()
        .map_err(|e| ParseError::new(format!("invalid TOML: {e}")))?;

    let meta_table = table
        .get("meta")
        .and_then(toml::Value::as_table)
        .ok_or_else(|| ParseError::new("missing [meta] table"))?;

    let req_str = |field: &str| -> Result<String, ParseError> {
        let value = meta_table
            .get(field)
            .and_then(toml::Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| ParseError::new(format!("missing or empty [meta].{field}")))?;
        Ok(value.to_owned())
    };

    let code = req_str("code")?.to_ascii_lowercase();
    let name = req_str("name")?;
    let english_name = meta_table
        .get("english_name")
        .and_then(toml::Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| name.clone());
    let valve_lang = meta_table
        .get("valve_lang")
        .and_then(toml::Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("english")
        .to_ascii_lowercase();
    let plural_rule = match meta_table.get("plural_rule").and_then(toml::Value::as_str) {
        Some(raw) => PluralRule::parse(raw)
            .ok_or_else(|| ParseError::new(format!("unknown [meta].plural_rule `{raw}`")))?,
        None => PluralRule::English,
    };
    let author = meta_table
        .get("author")
        .and_then(toml::Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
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
        let sub = value.as_table().ok_or_else(|| {
            ParseError::new(format!("top-level key `{section}` must be a table"))
        })?;
        collect_table(section, sub, &schema_is_plural, &mut entries)?;
    }

    Ok(RawLocale {
        meta: LocaleMeta {
            code,
            name,
            english_name,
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
                    Some(true) => is_plural_table_any(sub),
                    Some(false) => false,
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
                            ParseError::new(format!("plural form `{id}.{form_key}` must be a string"))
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
