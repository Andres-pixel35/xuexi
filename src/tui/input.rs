//! A one-line text box. It takes every printable key, because `yi1`
//! contains a digit.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use unicode_width::UnicodeWidthChar;

#[derive(Debug, Default, Clone)]
pub struct TextInput {
    chars: Vec<char>,
    cursor: usize,
}

impl TextInput {
    pub fn text(&self) -> String {
        self.chars.iter().collect()
    }

    pub fn is_empty(&self) -> bool {
        self.chars.is_empty()
    }

    pub fn set(&mut self, text: &str) {
        self.chars = text.chars().collect();
        self.cursor = self.chars.len();
    }

    pub fn clear(&mut self) {
        self.chars.clear();
        self.cursor = 0;
    }

    pub fn insert(&mut self, c: char) {
        self.chars.insert(self.cursor, c);
        self.cursor += 1;
    }

    /// Inserts pasted text; line breaks and tabs become spaces.
    pub fn insert_str(&mut self, s: &str) {
        for c in s.chars() {
            let c = if c.is_whitespace() { ' ' } else { c };
            if !c.is_control() {
                self.insert(c);
            }
        }
    }

    pub fn backspace(&mut self) {
        if self.cursor > 0 {
            self.cursor -= 1;
            self.chars.remove(self.cursor);
        }
    }

    pub fn delete(&mut self) {
        if self.cursor < self.chars.len() {
            self.chars.remove(self.cursor);
        }
    }

    /// Ctrl-W: deletes the word before the cursor.
    pub fn delete_word(&mut self) {
        while self.cursor > 0 && self.chars[self.cursor - 1] == ' ' {
            self.backspace();
        }
        while self.cursor > 0 && self.chars[self.cursor - 1] != ' ' {
            self.backspace();
        }
    }

    pub fn left(&mut self) {
        self.cursor = self.cursor.saturating_sub(1);
    }

    pub fn right(&mut self) {
        self.cursor = (self.cursor + 1).min(self.chars.len());
    }

    pub fn home(&mut self) {
        self.cursor = 0;
    }

    pub fn end(&mut self) {
        self.cursor = self.chars.len();
    }

    /// Applies an editing key; false if `key` is not one.
    pub fn handle(&mut self, key: KeyEvent) -> bool {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        match key.code {
            KeyCode::Char('u') if ctrl => self.clear(),
            KeyCode::Char('w') if ctrl => self.delete_word(),
            KeyCode::Char('a') if ctrl => self.home(),
            KeyCode::Char('e') if ctrl => self.end(),
            KeyCode::Char(c) if !ctrl && !alt => self.insert(c),
            KeyCode::Backspace => self.backspace(),
            KeyCode::Delete => self.delete(),
            KeyCode::Left => self.left(),
            KeyCode::Right => self.right(),
            KeyCode::Home => self.home(),
            KeyCode::End => self.end(),
            _ => return false,
        }
        true
    }

    /// The text before and after the cursor, cut from the left so the
    /// cursor stays visible in `width` cells.
    pub fn view(&self, width: usize) -> (String, String) {
        let w = |c: &char| c.width().unwrap_or(0);
        let mut start = 0;
        let mut used: usize = self.chars[..self.cursor].iter().map(w).sum::<usize>() + 1;
        while used > width && start < self.cursor {
            used -= w(&self.chars[start]);
            start += 1;
        }
        let before: String = self.chars[start..self.cursor].iter().collect();
        let mut after = String::new();
        for c in &self.chars[self.cursor..] {
            if used + w(c) > width {
                break;
            }
            used += w(c);
            after.push(*c);
        }
        (before, after)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editing() {
        let mut t = TextInput::default();
        t.insert_str("ni hao");
        t.delete_word();
        assert_eq!(t.text(), "ni ");
        t.insert_str("好\n");
        assert_eq!(t.text(), "ni 好 ");
        t.home();
        t.delete();
        assert_eq!(t.text(), "i 好 ");
        let (b, a) = t.view(4);
        assert_eq!((b.as_str(), a.as_str()), ("", "i "));
    }
}
