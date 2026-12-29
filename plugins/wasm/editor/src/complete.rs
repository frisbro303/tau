//! What could be typed at the cursor, as the language server says (`lsp.complete`): asked for
//! as a word is typed (or after `.` and `::`), once typing pauses; narrowed as more of it is,
//! shown under the word (`Look::Choices`). Its keys move through it, take one, or let it go.

use serde_json::Value;
use tau_protocol::{Choice, Look, Mark};

/// How long typing pauses before the server's asked.
pub const PAUSE: u64 = 90;
/// Most kept from what's found.
const MOST: usize = 60;
/// The keys it takes while it's shown: up, down, take, let go.
pub const KEYS: [&str; 7] = ["up", "ctrl-p", "down", "ctrl-n", "tab", "enter", "escape"];

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub label: String,
    /// What taking it puts in, from `from` (if the server says where it starts) to the cursor.
    pub insert: String,
    pub from: Option<usize>,
    pub detail: String,
    /// What's typed is matched against.
    pub filter: String,
}

/// What's shown: of the buffer `key`, for the word starting at `start`.
pub struct Completing {
    pub key: u64,
    pub start: usize,
    items: Vec<Item>,
    shown: Vec<usize>,
    pub picked: usize,
}

fn ident(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Where the word that ends at `at` starts.
pub fn word_start(text: &str, at: usize) -> usize {
    text[..at].char_indices().rev().take_while(|(_, c)| ident(*c)).last().map_or(at, |(i, _)| i)
}

/// Whether it's worth asking at `at`: in a word, or after `.` or `::`.
pub fn worth_asking(text: &str, at: usize) -> bool {
    let start = word_start(text, at);
    let before = &text[..start];
    at > start || before.ends_with('.') || before.ends_with("::")
}

/// What the server said, as items.
pub fn items(said: &Value) -> Vec<Item> {
    let item = |item: &Value| {
        let text = |key: &str| item[key].as_str().unwrap_or_default().to_string();
        Item { label: text("label"), insert: text("insert"), from: item["from"].as_u64().map(|at| at as usize), detail: text("detail"), filter: text("filter") }
    };
    said.as_array().into_iter().flatten().map(item).collect()
}

/// Which of `items` fit what's `typed`, best first: those it begins, then those with its
/// letters in order, each as the server ordered them.
pub fn fitting(items: &[Item], typed: &str) -> Vec<usize> {
    let typed = typed.to_lowercase();
    let mut begun = vec![];
    let mut rest = vec![];
    for (i, item) in items.iter().enumerate() {
        let filter = item.filter.to_lowercase();
        if filter.starts_with(&typed) {
            begun.push(i);
        } else {
            let mut letters = filter.chars();
            if typed.chars().all(|c| letters.any(|l| l == c)) {
                rest.push(i);
            }
        }
    }
    begun.extend(rest);
    begun.truncate(MOST);
    begun
}

impl Completing {
    pub fn new(key: u64, start: usize, items: Vec<Item>) -> Self {
        Self { key, start, items, shown: vec![], picked: 0 }
    }

    /// Narrowed to what's `typed`: whether any's left.
    pub fn narrow(&mut self, typed: &str) -> bool {
        self.shown = fitting(&self.items, typed);
        self.shown.retain(|&i| self.items[i].insert != typed);
        self.picked = 0;
        !self.shown.is_empty()
    }

    pub fn step(&mut self, by: isize) {
        let n = self.shown.len() as isize;
        if n > 0 {
            self.picked = (self.picked as isize + by).rem_euclid(n) as usize;
        }
    }

    pub fn chosen(&self) -> Option<&Item> {
        self.items.get(*self.shown.get(self.picked)?)
    }

    pub fn mark(&self) -> Mark {
        let choices = self.shown.iter().map(|&i| Choice { label: self.items[i].label.clone(), detail: self.items[i].detail.clone() }).collect();
        Mark { from: self.start, to: self.start, look: Look::Choices { choices, picked: self.picked } }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(label: &str) -> Item {
        Item { label: label.into(), insert: label.into(), from: None, detail: String::new(), filter: label.into() }
    }

    #[test]
    fn what_begins_with_the_typed_comes_before_what_merely_has_its_letters() {
        let items = [item("as_str"), item("Stream"), item("str_len"), item("push")];
        assert_eq!(fitting(&items, "str"), vec![1, 2, 0]);
        assert_eq!(fitting(&items, ""), vec![0, 1, 2, 3]);
    }

    #[test]
    fn the_word_starts_after_what_is_not_part_of_one() {
        assert_eq!(word_start("self.text", 9), 5);
        assert_eq!(word_start("a::", 3), 3);
        assert_eq!(word_start("héllo", 6), 0);
        assert!(worth_asking("a::", 3) && worth_asking("x.y", 3) && !worth_asking("a ", 2));
    }
}
