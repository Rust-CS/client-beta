use std::{
    collections::{BTreeMap, BTreeSet},
    env,
    fmt::Write as _,
    fs,
    path::{Path, PathBuf},
};

const PLURAL_KEYS: &[&str] = &["zero", "one", "two", "few", "many", "other"];

enum EntryKind {
    Text,
    Plural,
}

struct Spec {
    id: String,
    variant: String,
    kind: EntryKind,
    placeholders: Vec<String>,
}

fn main() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let locales_dir = manifest_dir.join("locales");
    let en_path = locales_dir.join("en.toml");

    println!("cargo:rerun-if-changed={}", locales_dir.display());
    println!("cargo:rerun-if-changed={}", en_path.display());

    let en_text = fs::read_to_string(&en_path)
        .unwrap_or_else(|e| panic!("failed to read {}: {e}", en_path.display()));
    let en_table: toml::Table = en_text
        .parse()
        .unwrap_or_else(|e| panic!("failed to parse {}: {e}", en_path.display()));

    assert!(
        en_table
            .get("meta")
            .and_then(toml::Value::as_table)
            .is_some(),
        "locales/en.toml must contain a [meta] table"
    );

    let mut specs = Vec::new();
    for (section, value) in &en_table {
        if matches!(section.as_str(), "meta" | "valve_overrides") {
            continue;
        }
        let table = value.as_table().unwrap_or_else(|| {
            panic!("top-level entry `{section}` in en.toml must be a table");
        });
        collect_table(section, table, &mut specs);
    }

    specs.sort_by(|a, b| a.id.cmp(&b.id));

    let mut seen_variants = BTreeMap::new();
    for spec in &specs {
        if let Some(prev) = seen_variants.insert(spec.variant.clone(), spec.id.clone()) {
            panic!(
                "en.toml keys `{prev}` and `{}` collide on Rust variant name `{}`",
                spec.id, spec.variant
            );
        }
    }

    let builtins = discover_locales(&locales_dir);
    for (_, path) in &builtins {
        println!("cargo:rerun-if-changed={}", path.display());
    }

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let generated = emit_code(&specs, &builtins);
    fs::write(out_dir.join("generated.rs"), generated).expect("write generated.rs");
}

fn collect_table(prefix: &str, table: &toml::Table, out: &mut Vec<Spec>) {
    for (key, value) in table {
        let id = format!("{prefix}.{key}");
        match value {
            toml::Value::String(text) => {
                let placeholders = extract_placeholders(&id, text);
                out.push(Spec {
                    variant: to_variant_name(&id),
                    id,
                    kind: EntryKind::Text,
                    placeholders,
                });
            }
            toml::Value::Table(sub) => {
                if is_source_plural_table(sub) {
                    let mut set = BTreeSet::new();
                    for (form, form_val) in sub {
                        let text = form_val.as_str().unwrap_or_else(|| {
                            panic!("plural form `{id}.{form}` must be a string");
                        });
                        for p in extract_placeholders(&format!("{id}.{form}"), text) {
                            set.insert(p);
                        }
                    }
                    out.push(Spec {
                        variant: to_variant_name(&id),
                        id,
                        kind: EntryKind::Plural,
                        placeholders: set.into_iter().collect(),
                    });
                } else {
                    collect_table(&id, sub, out);
                }
            }
            other => {
                panic!(
                    "unsupported value type for `{id}` in en.toml: {}",
                    other.type_str()
                );
            }
        }
    }
}

fn is_source_plural_table(table: &toml::Table) -> bool {
    table.len() >= 2
        && table.contains_key("other")
        && table
            .iter()
            .all(|(k, v)| PLURAL_KEYS.contains(&k.as_str()) && v.is_str())
}

fn extract_placeholders(id: &str, template: &str) -> Vec<String> {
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
                assert!(closed, "unclosed `{{` in template for `{id}`");
                assert!(
                    is_valid_placeholder(&name),
                    "invalid placeholder `{{{name}}}` in template for `{id}`"
                );
                set.insert(name);
            }
            '}' => {
                assert!(
                    chars.peek() == Some(&'}'),
                    "unmatched `}}` in template for `{id}`"
                );
                chars.next();
            }
            _ => {}
        }
    }
    set.into_iter().collect()
}

fn is_valid_placeholder(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn to_variant_name(id: &str) -> String {
    let mut out = String::new();
    for segment in id.split(['.', '_', '-']) {
        if segment.is_empty() {
            continue;
        }
        let mut chars = segment.chars();
        if let Some(first) = chars.next() {
            out.push(first.to_ascii_uppercase());
            for ch in chars {
                out.push(ch);
            }
        }
    }
    assert!(
        !out.is_empty() && !out.starts_with(|c: char| c.is_ascii_digit()),
        "cannot form valid Rust identifier from key `{id}`"
    );
    out
}

fn discover_locales(dir: &Path) -> Vec<(String, PathBuf)> {
    let mut found = Vec::new();
    let entries = fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("failed to read locales dir {}: {e}", dir.display()));
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) == Some("toml") && path.is_file() {
            // `pt_BR.toml` → `pt-br`, matching how the runtime normalizes codes.
            let code = path
                .file_stem()
                .and_then(|s| s.to_str())
                .expect("UTF-8 locale filename")
                .replace('_', "-")
                .to_ascii_lowercase();
            found.push((code, path));
        }
    }
    found.sort_by(|(a, _), (b, _)| {
        let a_en = a == "en";
        let b_en = b == "en";
        b_en.cmp(&a_en).then_with(|| a.cmp(b))
    });
    found
}

fn emit_code(specs: &[Spec], builtins: &[(String, PathBuf)]) -> String {
    let mut out = String::new();
    writeln!(
        out,
        "// @generated by crates/i18n/build.rs from locales/en.toml"
    )
    .unwrap();
    writeln!(
        out,
        "/// All built-in locale files discovered in `crates/i18n/locales/*.toml`."
    )
    .unwrap();
    writeln!(out, "pub const BUILTIN_LOCALES: &[(&str, &str)] = &[").unwrap();
    for (code, path) in builtins {
        let file = path.file_name().and_then(|f| f.to_str()).unwrap();
        writeln!(
            out,
            "    ({code:?}, include_str!(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/locales/{file}\"))),"
        )
        .unwrap();
    }
    writeln!(out, "];\n").unwrap();

    writeln!(out, "#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]").unwrap();
    writeln!(out, "pub enum KeyKind {{ Text, Plural }}\n").unwrap();

    writeln!(out, "#[derive(Clone, Copy, Debug)]").unwrap();
    writeln!(out, "pub struct KeySpec {{").unwrap();
    writeln!(out, "    pub key: Key,").unwrap();
    writeln!(out, "    pub id: &'static str,").unwrap();
    writeln!(out, "    pub kind: KeyKind,").unwrap();
    writeln!(out, "    pub placeholders: &'static [&'static str],").unwrap();
    writeln!(out, "}}\n").unwrap();

    writeln!(out, "#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]").unwrap();
    writeln!(out, "#[repr(u16)]").unwrap();
    writeln!(out, "pub enum Key {{").unwrap();
    for (i, spec) in specs.iter().enumerate() {
        writeln!(out, "    /// `{}`", spec.id).unwrap();
        writeln!(out, "    {} = {i},", spec.variant).unwrap();
    }
    writeln!(out, "}}\n").unwrap();

    writeln!(out, "pub const KEY_COUNT: usize = {};\n", specs.len()).unwrap();

    writeln!(out, "pub const KEY_SPECS: [KeySpec; KEY_COUNT] = [").unwrap();
    for spec in specs {
        let kind = match spec.kind {
            EntryKind::Text => "KeyKind::Text",
            EntryKind::Plural => "KeyKind::Plural",
        };
        write!(
            out,
            "    KeySpec {{ key: Key::{}, id: {:?}, kind: {kind}, placeholders: &[",
            spec.variant, spec.id
        )
        .unwrap();
        for (idx, p) in spec.placeholders.iter().enumerate() {
            if idx > 0 {
                out.push_str(", ");
            }
            write!(out, "{p:?}").unwrap();
        }
        writeln!(out, "] }},").unwrap();
    }
    writeln!(out, "];\n").unwrap();

    writeln!(
        out,
        "impl Key {{\n\
         \x20   pub const fn index(self) -> usize {{ self as usize }}\n\
         \x20   pub const fn spec(self) -> &'static KeySpec {{ &KEY_SPECS[self as usize] }}\n\
         \x20   pub const fn id(self) -> &'static str {{ KEY_SPECS[self as usize].id }}\n\
         \x20   pub const fn kind(self) -> KeyKind {{ KEY_SPECS[self as usize].kind }}\n\
         \x20   pub const fn placeholders(self) -> &'static [&'static str] {{ KEY_SPECS[self as usize].placeholders }}\n\
         \x20   pub fn from_id(id: &str) -> Option<Self> {{\n\
         \x20       KEY_SPECS.binary_search_by_key(&id, |s| s.id).ok().map(|i| KEY_SPECS[i].key)\n\
         \x20   }}\n\
         }}"
    )
    .unwrap();

    out
}
