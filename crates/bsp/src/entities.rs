/// One `{ "key" "value" ... }` block of the entity lump.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Entity {
    pub pairs: Vec<(String, String)>,
}

impl Entity {
    /// The value of the last pair with this key: the game library receives
    /// the pairs in order, so a repeated key ends up with its last value.
    pub fn get(&self, key: &str) -> Option<&str> {
        self.pairs
            .iter()
            .rfind(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }

    pub fn class_name(&self) -> Option<&str> {
        self.get("classname")
    }

    /// `origin` as three numbers, if present and well formed.
    pub fn origin(&self) -> Option<[f32; 3]> {
        let mut parts = self.get("origin")?.split_whitespace();
        let mut origin = [0.0; 3];

        for axis in &mut origin {
            *axis = parts.next()?.parse().ok()?;
        }

        Some(origin)
    }
}

/// Parses entity lump text. Every token is a quoted string; anything that
/// does not fit the `{ "key" "value" }` shape ends the parse, and the blocks
/// read so far are kept.
pub fn parse_entities(text: &str) -> Vec<Entity> {
    let mut entities = Vec::new();
    let mut rest = text;

    loop {
        rest = rest.trim_start();
        let Some(after_brace) = rest.strip_prefix('{') else {
            break;
        };
        rest = after_brace;

        let mut entity = Entity::default();
        loop {
            rest = rest.trim_start();
            if let Some(after_brace) = rest.strip_prefix('}') {
                rest = after_brace;
                entities.push(entity);
                break;
            }

            let Some((key, after_key)) = quoted(rest) else {
                return entities;
            };
            let Some((value, after_value)) = quoted(after_key.trim_start()) else {
                return entities;
            };

            entity.pairs.push((key.to_owned(), value.to_owned()));
            rest = after_value;
        }
    }

    entities
}

/// Splits `"text"rest` into `text` and `rest`.
fn quoted(input: &str) -> Option<(&str, &str)> {
    let body = input.strip_prefix('"')?;
    let end = body.find('"')?;

    Some((&body[..end], &body[end + 1..]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_blocks_and_pairs() {
        let text = "{\n\"classname\" \"worldspawn\"\n\"wad\" \"a.wad;b.wad\"\n}\n\
                    {\n\"origin\" \"-16 128 36\"\n\"classname\" \"info_player_start\"\n}\n";

        let entities = parse_entities(text);

        assert_eq!(entities.len(), 2);
        assert_eq!(entities[0].class_name(), Some("worldspawn"));
        assert_eq!(entities[0].get("wad"), Some("a.wad;b.wad"));
        assert_eq!(entities[1].origin(), Some([-16.0, 128.0, 36.0]));
    }

    #[test]
    fn keeps_blocks_before_garbage() {
        let entities = parse_entities("{ \"a\" \"b\" } { \"c\" }");

        assert_eq!(entities.len(), 1);
        assert_eq!(entities[0].get("a"), Some("b"));
    }

    #[test]
    fn repeated_key_keeps_last_value() {
        let entities = parse_entities("{ \"style\" \"32\" \"style\" \"33\" }");

        assert_eq!(entities[0].get("style"), Some("33"));
    }

    #[test]
    fn rejects_short_origin() {
        let entity = Entity {
            pairs: vec![("origin".into(), "1 2".into())],
        };

        assert_eq!(entity.origin(), None);
    }
}
