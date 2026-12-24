use std::mem;

use super::Key;
use crate::geometry::Point;
use crate::layout::Field;

#[derive(Clone, Debug, Default)]
pub struct TypedText {
    pub text: String,
    pub caret: usize,
}

#[derive(Clone, Debug)]
pub struct Typing {
    pub at: Point,
    pub input: TypedText,
    pub edited: Option<usize>,
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub field: Field,
    pub input: TypedText,
    pub is_whole_selected: bool,
}

impl TypedText {
    pub const fn ending(text: String) -> Self {
        let caret = text.len();
        Self { text, caret }
    }

    pub fn edit(&mut self, key: &Key) {
        match key {
            Key::Insert(text) => self.insert(text),
            Key::Backspace if self.caret > 0 => {
                self.step_left();
                self.remove_next();
            }
            Key::Delete => self.remove_next(),
            Key::Left => self.step_left(),
            Key::Right => self.caret += self.next_length(),
            Key::Home => {
                self.caret = self.text[..self.caret]
                    .rfind('\n')
                    .map_or(0, |index| index + 1);
            }
            Key::End => {
                self.caret += self.text[self.caret..]
                    .find('\n')
                    .unwrap_or(self.text.len() - self.caret);
            }
            _ => {}
        }
    }

    pub fn insert(&mut self, text: &str) {
        self.text.insert_str(self.caret, text);
        self.caret += text.len();
    }

    fn step_left(&mut self) {
        self.caret -= self.text[..self.caret]
            .chars()
            .next_back()
            .map_or(0, char::len_utf8);
    }

    fn next_length(&self) -> usize {
        self.text[self.caret..]
            .chars()
            .next()
            .map_or(0, char::len_utf8)
    }

    fn remove_next(&mut self) {
        let end = self.caret + self.next_length();
        self.text.drain(self.caret..end);
    }
}

impl Entry {
    pub const fn new(field: Field, text: String) -> Self {
        Self {
            field,
            input: TypedText::ending(text),
            is_whole_selected: true,
        }
    }

    pub fn edit(&mut self, key: &Key) {
        let field = self.field;
        if let Key::Insert(text) = key
            && !text.contains(|symbol| field.accepts(symbol))
        {
            return;
        }
        let is_replacing = matches!(key, Key::Insert(_) | Key::Backspace | Key::Delete);
        if mem::take(&mut self.is_whole_selected) && is_replacing {
            self.input = TypedText::default();
        }
        let Key::Insert(text) = key else {
            return self.input.edit(key);
        };
        let room = field.longest().saturating_sub(self.input.text.len());
        let text: String = text
            .chars()
            .filter(|symbol| field.accepts(*symbol))
            .take(room)
            .collect();
        self.input.insert(&text);
    }
}
