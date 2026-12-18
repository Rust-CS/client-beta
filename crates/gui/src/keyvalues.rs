use std::{
    collections::HashSet,
    fs, io,
    path::{Path, PathBuf},
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    Text(String),
    Block(Vec<(String, Value)>),
}

impl Value {
    pub fn get(&self, key: &str) -> Option<&Self> {
        self.entries()
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(key))
            .map(|(_, value)| value)
    }

    pub fn text(&self, key: &str) -> Option<&str> {
        self.get(key)?.as_text()
    }

    pub fn as_text(&self) -> Option<&str> {
        match self {
            Self::Text(text) => Some(text),
            _ => None,
        }
    }

    pub fn entries(&self) -> &[(String, Self)] {
        match self {
            Self::Block(values) => values,
            _ => &[],
        }
    }

    pub fn root(&self) -> &Self {
        self.entries().first().map_or(self, |(_, value)| value)
    }
}

pub fn decode(bytes: &[u8]) -> String {
    let utf16: Option<(usize, fn([u8; 2]) -> u16)> = match bytes.get(..2) {
        Some([0xff, 0xfe]) => Some((2, u16::from_le_bytes)),
        Some([0xfe, 0xff]) => Some((2, u16::from_be_bytes)),
        _ if bytes
            .chunks_exact(2)
            .take(32)
            .filter(|pair| pair[0].is_ascii() && pair[0] != 0 && pair[1] == 0)
            .count()
            > 8 =>
        {
            Some((0, u16::from_le_bytes))
        }
        _ => None,
    };
    if let Some((start, endian)) = utf16 {
        return String::from_utf16_lossy(
            &bytes[start..]
                .as_chunks::<2>()
                .0
                .iter()
                .map(|&bytes| endian(bytes))
                .collect::<Vec<_>>(),
        );
    }
    let bytes = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(bytes);
    match std::str::from_utf8(bytes) {
        Ok(text) => text.to_owned(),
        Err(_) => {
            const WINDOWS_1252: &str = "€\u{81}‚ƒ„…†‡ˆ‰Š‹Œ\u{8d}Ž\u{8f}\u{90}‘’“”•–—˜™š›œ\u{9d}žŸ";
            let extensions: Vec<_> = WINDOWS_1252.chars().collect();
            bytes
                .iter()
                .map(|&b| {
                    if (0x80..0xa0).contains(&b) {
                        extensions[(b - 0x80) as usize]
                    } else {
                        char::from(b)
                    }
                })
                .collect()
        }
    }
}

#[derive(Debug, PartialEq)]
enum Token {
    Word(String),
    Condition(String),
    Open,
    Close,
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn tokenize(input: &str) -> io::Result<Vec<Token>> {
    let mut tokens = Vec::new();
    let mut chars = input.chars().peekable();
    while let Some(ch) = chars.next() {
        let token = match ch {
            ch if ch.is_whitespace() => continue,
            '/' if chars.peek() == Some(&'/') => {
                for ch in chars.by_ref() {
                    if ch == '\n' {
                        break;
                    }
                }
                continue;
            }
            '{' => Token::Open,
            '}' => Token::Close,
            '"' => {
                let mut word = String::new();
                loop {
                    match chars.next() {
                        Some('"') => break,
                        Some('\\') if chars.peek() == Some(&'"') => {
                            chars.next();
                            word.push('"');
                        }
                        Some(ch) => word.push(ch),
                        None => return Err(invalid("unterminated quoted KeyValues string")),
                    }
                }
                Token::Word(word)
            }
            '[' => {
                let mut condition = String::new();
                loop {
                    match chars.next() {
                        Some(']') => break,
                        Some(ch) => condition.push(ch),
                        None => return Err(invalid("unterminated KeyValues condition")),
                    }
                }
                Token::Condition(condition)
            }
            ch => {
                let mut word = String::from(ch);
                while let Some(&ch) = chars.peek() {
                    if ch.is_whitespace() || matches!(ch, '{' | '}' | '"' | '[') {
                        break;
                    }
                    word.push(ch);
                    chars.next();
                }
                Token::Word(word)
            }
        };
        tokens.push(token);
    }
    Ok(tokens)
}

pub fn parse(input: &str, flags: &[&str]) -> io::Result<Value> {
    fn block(
        tokens: &mut std::iter::Peekable<std::vec::IntoIter<Token>>,
        flags: &[&str],
        depth: u32,
    ) -> io::Result<Value> {
        if depth > 128 {
            return Err(invalid("KeyValues nesting exceeds 128"));
        }
        let mut values = Vec::new();
        loop {
            let key = match tokens.next() {
                Some(Token::Word(key)) => key,
                Some(Token::Close) if depth > 0 => break,
                None if depth == 0 => break,
                _ => return Err(invalid("expected KeyValues key or end of block")),
            };
            let value = match tokens.next() {
                Some(Token::Word(text)) => Value::Text(text),
                Some(Token::Open) => block(tokens, flags, depth + 1)?,
                _ => return Err(invalid("expected KeyValues value")),
            };
            let mut keep = true;
            while let Some(Token::Condition(condition)) = tokens.peek() {
                let condition = condition.trim();
                let (negated, name) = condition
                    .strip_prefix('!')
                    .map_or((false, condition), |name| (true, name));
                keep &= negated
                    != flags
                        .iter()
                        .any(|flag| flag.eq_ignore_ascii_case(name.trim().trim_start_matches('$')));
                tokens.next();
            }
            if keep {
                values.push((key, value));
            }
        }
        Ok(Value::Block(values))
    }
    block(&mut tokenize(input)?.into_iter().peekable(), flags, 0)
}

pub fn load(path: &Path, flags: &[&str]) -> io::Result<Value> {
    fn merge(value: &mut Value, defaults: Value) {
        if let (Value::Block(values), Value::Block(defaults)) = (value, defaults) {
            for (key, default) in defaults {
                if let Some((_, existing)) = values
                    .iter_mut()
                    .find(|(name, _)| name.eq_ignore_ascii_case(&key))
                {
                    merge(existing, default);
                } else {
                    values.push((key, default));
                }
            }
        }
    }
    fn read(path: &Path, flags: &[&str], active: &mut HashSet<PathBuf>) -> io::Result<Value> {
        let path = path.canonicalize()?;
        if active.len() >= 32 || !active.insert(path.clone()) {
            return Err(invalid("recursive or excessively deep KeyValues include"));
        }
        let Value::Block(entries) = parse(&decode(&fs::read(&path)?), flags)? else {
            unreachable!()
        };
        let mut own = Vec::new();
        let mut includes = Vec::new();
        let mut bases = Vec::new();
        for (key, value) in entries {
            let list = match key.to_ascii_lowercase().as_str() {
                "#base" => &mut bases,
                "#include" => &mut includes,
                _ => {
                    own.push((key, value));
                    continue;
                }
            };
            let name = value
                .as_text()
                .ok_or_else(|| invalid("expected include filename"))?
                .replace('\\', "/");
            list.push(read(&path.with_file_name(name), flags, active)?);
        }
        for include in includes {
            if let Value::Block(items) = include {
                own.extend(items);
            }
        }
        let mut value = Value::Block(own);
        for base in bases {
            merge(&mut value, base);
        }
        active.remove(&path);
        Ok(value)
    }
    read(path, flags, &mut HashSet::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordered_conditions_and_windows_paths() {
        let data = parse(
            r#"root { A "resource\file.res" // comment
            A second [$LINUX] A third [!$LINUX] nested { k "" } }"#,
            &["LINUX"],
        )
        .unwrap();
        assert_eq!(data.root().text("a"), Some(r"resource\file.res"));
        assert_eq!(data.root().entries().len(), 3);
        assert_eq!(data.root().get("nested").unwrap().text("k"), Some(""));
        assert!(parse("root {", &[]).is_err());
    }

    #[test]
    fn includes_append_and_bases_fill_missing_values() -> io::Result<()> {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "rustclient-keyvalues-{}-{unique}",
            std::process::id()
        ));
        fs::create_dir(&dir)?;
        let result = (|| {
            fs::write(dir.join("base.res"), "root { override old shared base }")?;
            fs::write(dir.join("include.res"), "other { answer 42 }")?;
            let root = dir.join("root.res");
            fs::write(
                &root,
                "#base base.res #include include.res root { override local }",
            )?;
            let value = load(&root, &[])?;
            assert_eq!(value.root().text("override"), Some("local"));
            assert_eq!(value.root().text("shared"), Some("base"));
            assert_eq!(
                value.get("other").and_then(|v| v.text("answer")),
                Some("42")
            );
            fs::write(&root, "#include root.res")?;
            assert_eq!(
                load(&root, &[]).unwrap_err().kind(),
                io::ErrorKind::InvalidData
            );
            Ok(())
        })();
        fs::remove_dir_all(dir)?;
        result
    }

    #[test]
    fn localization_encoding() {
        assert_eq!(decode(&[0xff, 0xfe, 0xa9, 0x03]), "Ω");
        assert_eq!(decode(&[0xfe, 0xff, 0x03, 0xa9]), "Ω");
        assert_eq!(decode(&[0x93, b'a', 0x94]), "“a”");
    }
}
