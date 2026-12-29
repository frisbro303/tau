//! What words in code an app shows are, as the mouse rests on them (`Msg::Peek` of a link):
//! asked of the language servers (`lsp.peek`), and what's settled kept, to say again at once.

use std::collections::HashMap;

use tau_protocol::Cmd;
use tau_protocol::calls::lsp;

use crate::tasks;

/// The most kept.
const MOST: usize = 256;

#[derive(Default)]
pub struct Peeks {
    kept: HashMap<(String, String, usize), String>,
}

impl Peeks {
    /// What `word`, `column` characters into its line, in the link `url`, is, for the ask
    /// `asked`: said now if it's kept, else asked of the servers, looking near the files
    /// `near`. `peeks` finds them in the app, to keep what's said. A word in code with no file
    /// is looked for only near files: with none, it's nothing, said at once.
    pub fn peek<A: 'static>(&mut self, asked: u64, url: String, word: String, column: usize, near: Vec<String>, peeks: fn(&mut A) -> &mut Peeks) -> Vec<Cmd> {
        if url.starts_with(lsp::WORD) && near.is_empty() {
            return vec![Cmd::Peek { asked, typst: None }];
        }
        let key = (url.clone(), word.clone(), column);
        if let Some(typst) = self.kept.get(&key) {
            return vec![Cmd::Peek { asked, typst: Some(typst.clone()) }];
        }
        let said = move |app: &mut A, said: Result<Option<lsp::Hovered>, tau_protocol::Error>| {
            let said = said.ok().flatten();
            if let Some(said) = said.as_ref().filter(|said| said.settled) {
                let kept = &mut peeks(app).kept;
                if kept.len() >= MOST {
                    kept.clear();
                }
                kept.insert(key, said.typst.clone());
            }
            vec![Cmd::Peek { asked, typst: said.map(|said| said.typst) }]
        };
        tasks::spawn(tasks::call(lsp::Peek { url, word, column, near }), said).detach();
        vec![]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_word_with_no_file_and_no_files_near_is_nothing_at_once() {
        let said = Peeks::default().peek(4, format!("{}rust", lsp::WORD), "x".into(), 0, vec![], |peeks: &mut Peeks| peeks);
        assert_eq!(said, [Cmd::Peek { asked: 4, typst: None }]);
    }
}
