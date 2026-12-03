//! Syntax highlighting, with Sublime Text's grammars (syntect) for most languages. A grammar's
//! scopes are boiled down to a few [`Kind`]s, which the theme colors, so code looks the same in
//! every language and sits with the rest of the palette. What's been highlighted is kept, so
//! it's worked out once per piece of code, not per frame.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::{Arc, Mutex, OnceLock};

use syntect::parsing::{ParseState, ScopeStack, SyntaxReference, SyntaxSet};

/// What a stretch of code is, as far as its color goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Comment,
    String,
    Keyword,
    Constant,
    Function,
    Type,
}

/// Each line's colored stretches: byte ranges in the line, and what they are.
pub type Spans = Arc<Vec<Vec<(Range<usize>, Kind)>>>;

fn syntaxes() -> &'static SyntaxSet {
    static SET: OnceLock<SyntaxSet> = OnceLock::new();
    SET.get_or_init(SyntaxSet::load_defaults_newlines)
}

fn cache() -> &'static Mutex<HashMap<u64, Spans>> {
    static CACHE: OnceLock<Mutex<HashMap<u64, Spans>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// The grammar for a file (by its name) or a fenced block's language (`rust`, `py`, …).
fn syntax_for(name: &str) -> Option<&'static SyntaxReference> {
    let set = syntaxes();
    let file = name.rsplit('/').next().unwrap_or(name);
    let ext = file.rsplit_once('.').map_or(file, |(_, e)| e);
    set.find_syntax_by_extension(ext)
        .or_else(|| set.find_syntax_by_token(name))
        .or_else(|| set.find_syntax_by_extension(file))
        .filter(|s| s.name != "Plain Text")
}

/// The kind of a scope stack's innermost scope that has one.
fn kind_of(stack: &ScopeStack) -> Option<Kind> {
    for scope in stack.as_slice().iter().rev() {
        let name = scope.build_string();
        let is = |prefix: &str| name.starts_with(prefix);
        let kind = if is("comment") {
            Kind::Comment
        } else if is("string") || is("constant.character.escape") {
            Kind::String
        } else if is("constant.numeric") || is("constant.language") || is("constant.character") || is("constant.other") {
            Kind::Constant
        } else if is("keyword") || is("storage") {
            Kind::Keyword
        } else if is("entity.name.function") || is("support.function") || is("variable.function") || is("meta.function-call.generic") {
            Kind::Function
        } else if is("entity.name.type")
            || is("entity.name.class")
            || is("entity.name.struct")
            || is("entity.name.enum")
            || is("support.type")
            || is("support.class")
            || is("entity.other.inherited-class")
        {
            Kind::Type
        } else {
            continue;
        };
        return Some(kind);
    }
    None
}

/// `lines` of `name` (a file's path, or a language), highlighted: none if there's no grammar for it.
pub fn highlight(name: &str, lines: &[&str]) -> Option<Spans> {
    let syntax = syntax_for(name)?;
    let key = {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        syntax.name.hash(&mut h);
        lines.hash(&mut h);
        h.finish()
    };
    if let Some(spans) = cache().lock().ok()?.get(&key) {
        return Some(spans.clone());
    }
    let set = syntaxes();
    let mut state = ParseState::new(syntax);
    let mut stack = ScopeStack::new();
    let mut out = Vec::with_capacity(lines.len());
    for line in lines {
        // The grammars expect each line to end in a newline.
        let text = format!("{line}\n");
        let ops = state.parse_line(&text, set).unwrap_or_default();
        let mut spans: Vec<(Range<usize>, Kind)> = Vec::new();
        let mut at = 0;
        let push = |from: usize, to: usize, stack: &ScopeStack, spans: &mut Vec<(Range<usize>, Kind)>| {
            let to = to.min(line.len());
            if from >= to {
                return;
            }
            if let Some(kind) = kind_of(stack) {
                match spans.last_mut() {
                    Some((r, k)) if *k == kind && r.end == from => r.end = to,
                    _ => spans.push((from..to, kind)),
                }
            }
        };
        for (offset, op) in ops {
            push(at, offset, &stack, &mut spans);
            at = offset;
            stack.apply(&op).ok();
        }
        push(at, line.len(), &stack, &mut spans);
        out.push(spans);
    }
    let spans: Spans = Arc::new(out);
    if let Ok(mut cache) = cache().lock() {
        if cache.len() > 2000 {
            cache.clear();
        }
        cache.insert(key, spans.clone());
    }
    Some(spans)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_is_colored() {
        let spans = highlight("a.py", &["def fit(x):  # the model", "    return \"done\", 42"]).unwrap();
        let kinds = |line: usize| spans[line].iter().map(|(_, k)| *k).collect::<Vec<_>>();
        assert!(kinds(0).contains(&Kind::Keyword) && kinds(0).contains(&Kind::Function) && kinds(0).contains(&Kind::Comment), "{:?}", spans[0]);
        assert!(kinds(1).contains(&Kind::String) && kinds(1).contains(&Kind::Constant), "{:?}", spans[1]);
        assert!(highlight("rust", &["fn main() {}"]).is_some(), "a fenced block's language");
        let doc = highlight("b.py", &["\"\"\"A docstring", "over lines.", "\"\"\"", "import os"]).unwrap();
        assert!(doc[0].iter().chain(&doc[1]).all(|(_, k)| *k == Kind::String || *k == Kind::Comment) && !doc[1].is_empty(), "{doc:?}");
        assert!(highlight("notes.unknownext", &["x"]).is_none());
    }
}
