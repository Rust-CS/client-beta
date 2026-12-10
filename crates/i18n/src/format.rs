//! Safe `{name}` placeholder parsing and formatting (`{{` / `}}` for literal braces).

use std::{
    collections::BTreeSet,
    fmt::{self, Write as _},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TemplateError {
    UnclosedBrace,
    UnmatchedClosingBrace,
    InvalidPlaceholder(String),
}

impl fmt::Display for TemplateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnclosedBrace => f.write_str("unclosed `{` in template"),
            Self::UnmatchedClosingBrace => f.write_str("unmatched `}` in template"),
            Self::InvalidPlaceholder(name) => write!(f, "invalid placeholder `{{{name}}}`"),
        }
    }
}

pub fn is_valid_placeholder(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Validates template syntax and returns the sorted unique placeholder names.
pub fn extract_placeholders(template: &str) -> Result<Vec<String>, TemplateError> {
    let mut set = BTreeSet::new();
    let mut chars = template.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '{' => {
                if chars.peek() == Some(&'{') {
                    chars.next();
                    continue;
                }
                let mut name = String::new();
                let mut closed = false;
                for c in chars.by_ref() {
                    if c == '}' {
                        closed = true;
                        break;
                    }
                    name.push(c);
                }
                if !closed {
                    return Err(TemplateError::UnclosedBrace);
                }
                if !is_valid_placeholder(&name) {
                    return Err(TemplateError::InvalidPlaceholder(name));
                }
                set.insert(name);
            }
            '}' => {
                if chars.peek() == Some(&'}') {
                    chars.next();
                } else {
                    return Err(TemplateError::UnmatchedClosingBrace);
                }
            }
            _ => {}
        }
    }
    Ok(set.into_iter().collect())
}

/// Formats `template` substituting `{name}` from `args`.
/// Missing args are left as `{name}` instead of panicking.
pub fn format_template(template: &str, args: &[(&str, &dyn fmt::Display)]) -> String {
    let mut out = String::with_capacity(template.len() + args.len() * 8);
    let mut chars = template.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '{' => {
                if chars.peek() == Some(&'{') {
                    chars.next();
                    out.push('{');
                    continue;
                }
                let mut name = String::new();
                let mut closed = false;
                for c in chars.by_ref() {
                    if c == '}' {
                        closed = true;
                        break;
                    }
                    name.push(c);
                }
                if !closed {
                    out.push('{');
                    out.push_str(&name);
                } else if let Some((_, value)) = args.iter().find(|(k, _)| *k == name) {
                    let _ = write!(out, "{value}");
                } else {
                    out.push('{');
                    out.push_str(&name);
                    out.push('}');
                }
            }
            '}' => {
                if chars.peek() == Some(&'}') {
                    chars.next();
                    out.push('}');
                } else {
                    out.push('}');
                }
            }
            other => out.push(other),
        }
    }
    out
}
