use std::ops::Range;

pub struct TextEntry {
    text: String,
    cursor: usize,
    anchor: usize,
    limit: usize,
}

impl TextEntry {
    pub fn new(limit: usize) -> Self {
        Self {
            text: String::new(),
            cursor: 0,
            anchor: 0,
            limit,
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn selection(&self) -> Range<usize> {
        self.cursor.min(self.anchor)..self.cursor.max(self.anchor)
    }

    pub fn cursor(&self) -> usize {
        self.cursor
    }

    pub fn set_cursor(&mut self, index: usize, extend: bool) {
        if self.text.is_char_boundary(index) {
            self.cursor = index;
            if !extend {
                self.anchor = index;
            }
        }
    }

    pub fn select_all(&mut self) {
        self.anchor = 0;
        self.cursor = self.text.len();
    }

    pub fn move_cursor(&mut self, movement: Move, extend: bool) {
        self.cursor = match movement {
            Move::Start => 0,
            Move::End => self.text.len(),
            Move::Left if !extend && self.cursor != self.anchor => self.selection().start,
            Move::Right if !extend && self.cursor != self.anchor => self.selection().end,
            Move::Left => self.previous(),
            Move::Right => self.next(),
        };
        if !extend {
            self.anchor = self.cursor;
        }
    }

    pub fn insert(&mut self, input: &str) {
        let selection = self.selection();
        let remaining = self.text[..selection.start].chars().count()
            + self.text[selection.end..].chars().count();
        let input: String = input
            .chars()
            .filter(|ch| !ch.is_control())
            .take(self.limit.saturating_sub(remaining))
            .collect();
        if !input.is_empty() {
            self.replace(selection, &input);
        }
    }

    pub fn delete(&mut self, backward: bool) {
        let mut selection = self.selection();
        if selection.is_empty() {
            if backward {
                selection.start = self.previous();
            } else {
                selection.end = self.next();
            }
        }
        self.replace(selection, "");
    }

    fn previous(&self) -> usize {
        self.text[..self.cursor]
            .char_indices()
            .next_back()
            .map_or(0, |(i, _)| i)
    }

    fn next(&self) -> usize {
        self.text[self.cursor..]
            .chars()
            .next()
            .map_or(self.cursor, |ch| self.cursor + ch.len_utf8())
    }

    fn replace(&mut self, range: Range<usize>, text: &str) {
        self.cursor = range.start + text.len();
        self.anchor = self.cursor;
        self.text.replace_range(range, text);
    }
}

#[derive(Clone, Copy)]
pub enum Move {
    Start,
    End,
    Left,
    Right,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unicode_cursor_and_replacement_stay_on_character_boundaries() {
        let mut field = TextEntry::new(4);
        field.insert("aé😊bc");
        assert_eq!(field.text(), "aé😊b");
        field.move_cursor(Move::Left, false);
        field.move_cursor(Move::Left, true);
        field.insert("!");
        assert_eq!(field.text(), "aé!b");
        field.move_cursor(Move::Start, false);
        field.delete(false);
        field.move_cursor(Move::End, false);
        field.delete(true);
        assert_eq!(field.text(), "é!");
        field.select_all();
        field.insert("abc");
        assert_eq!(field.text(), "abc");
    }
}
