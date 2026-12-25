use std::ops::Range;
use std::rc::Rc;
use std::sync::OnceLock;

use syntect::parsing::{ParseState, Scope, ScopeStack, SyntaxDefinition, SyntaxReference, SyntaxSet, SyntaxSetBuilder};
use tau_protocol::{Color, Look, Mark, MarkStyle};
use typst::syntax::{LinkedNode, Tag, highlight};

fn syntaxes() -> &'static SyntaxSet {
    static SET: OnceLock<SyntaxSet> = OnceLock::new();
    SET.get_or_init(two_face::syntax::extra_newlines)
}

fn own_syntaxes() -> &'static SyntaxSet {
    static SET: OnceLock<SyntaxSet> = OnceLock::new();
    SET.get_or_init(|| {
        let mut builder = SyntaxSetBuilder::new();
        if let Ok(bishop) = SyntaxDefinition::load_from_str(include_str!("bishop.sublime-syntax"), true, None) {
            builder.add(bishop);
        }
        builder.build()
    })
}

fn rules() -> &'static [(Scope, MarkStyle)] {
    static RULES: OnceLock<Vec<(Scope, MarkStyle)>> = OnceLock::new();
    RULES.get_or_init(|| {
        let colored = |color| MarkStyle { color: Some(color), ..MarkStyle::default() };
        let table: &[(&str, MarkStyle)] = &[
            ("comment", MarkStyle { italic: true, ..colored(Color::Comment) }),
            ("string", colored(Color::Str)),
            ("constant.character.escape", colored(Color::Keyword)),
            ("constant.numeric", colored(Color::Number)),
            ("constant.language", colored(Color::Number)),
            ("constant.character", colored(Color::Str)),
            ("entity.name.function", colored(Color::Function)),
            ("support.function", colored(Color::Function)),
            ("variable.function", colored(Color::Function)),
            ("meta.function-call.identifier", colored(Color::Function)),
            ("entity.name.type", colored(Color::Type)),
            ("entity.name.class", colored(Color::Type)),
            ("entity.name.struct", colored(Color::Type)),
            ("entity.name.enum", colored(Color::Type)),
            ("entity.name.trait", colored(Color::Type)),
            ("entity.name.interface", colored(Color::Type)),
            ("entity.other.inherited-class", colored(Color::Type)),
            ("support.type", colored(Color::Type)),
            ("support.class", colored(Color::Type)),
            ("storage.type.primitive", colored(Color::Type)),
            ("keyword", colored(Color::Keyword)),
            ("storage", colored(Color::Keyword)),
            ("variable.language", colored(Color::Keyword)),
            ("entity.name.tag", colored(Color::Keyword)),
            ("entity.other.attribute-name", colored(Color::Function)),
            ("markup.heading", MarkStyle { bold: true, ..colored(Color::Keyword) }),
            ("markup.bold", MarkStyle { bold: true, ..MarkStyle::default() }),
            ("markup.italic", MarkStyle { italic: true, ..MarkStyle::default() }),
            ("markup.underline.link", colored(Color::Link)),
            ("markup.raw", colored(Color::Str)),
            ("markup.inserted", colored(Color::Success)),
            ("markup.deleted", colored(Color::Danger)),
            ("invalid", MarkStyle { underline: Some(Color::Danger), ..MarkStyle::default() }),
        ];
        table.iter().filter_map(|(name, style)| Some((Scope::new(name).ok()?, style.clone()))).collect()
    })
}

fn scoped(stack: &ScopeStack) -> Option<MarkStyle> {
    stack.as_slice().iter().rev().find_map(|scope| rules().iter().find(|(prefix, _)| prefix.is_prefix_of(*scope)).map(|(_, style)| style.clone()))
}

#[derive(Clone, Copy)]
enum Language {
    Plain,
    Typst,
    Code(&'static SyntaxSet, &'static SyntaxReference),
}

fn language(name: &str, text: &str) -> Language {
    let name = name.to_ascii_lowercase();
    let extension = name.rsplit('.').next().unwrap_or(&name);
    if matches!(extension, "typ" | "typst") {
        return Language::Typst;
    }
    let own = own_syntaxes();
    if let Some(syntax) = own.find_syntax_by_extension(extension) {
        return Language::Code(own, syntax);
    }
    let set = syntaxes();
    let found = set.find_syntax_by_extension(extension).or_else(|| set.find_syntax_by_token(extension)).or_else(|| set.find_syntax_by_first_line(text));
    found.filter(|syntax| syntax.name != "Plain Text").map_or(Language::Plain, |syntax| Language::Code(set, syntax))
}

struct Line {
    text: String,
    before: (ParseState, ScopeStack),
    after: (ParseState, ScopeStack),
    spans: Vec<(Range<usize>, MarkStyle)>,
}

#[derive(Default)]
pub struct Highlighter {
    name: Option<String>,
    language: Option<Language>,
    text: String,
    lines: Vec<Line>,
    marks: Rc<Vec<Mark>>,
}

impl Highlighter {
    pub fn marks(&mut self, text: &str, name: Option<&str>) -> Rc<Vec<Mark>> {
        let renamed = self.name.as_deref() != name;
        if !renamed && self.language.is_some() && self.text == text {
            return self.marks.clone();
        }
        if renamed || self.language.is_none() {
            self.name = name.map(str::to_string);
            self.language = Some(name.map_or(Language::Plain, |name| language(name, text)));
            self.lines.clear();
        }
        let marks = match self.language {
            Some(Language::Typst) => typst_marks(text),
            Some(Language::Code(set, syntax)) => self.code_marks(text, set, syntax),
            _ => vec![],
        };
        self.text = text.to_string();
        self.marks = Rc::new(marks);
        self.marks.clone()
    }

    fn code_marks(&mut self, text: &str, set: &'static SyntaxSet, syntax: &'static SyntaxReference) -> Vec<Mark> {
        let new: Vec<&str> = text.split_inclusive('\n').collect();
        let old = std::mem::take(&mut self.lines);
        let same_start = old.iter().zip(&new).take_while(|(line, now)| line.text == **now).count();
        let same_end = old.iter().rev().zip(new.iter().rev()).take(old.len().min(new.len()) - same_start).take_while(|(line, now)| line.text == **now).count();
        let shift = new.len() as isize - old.len() as isize;
        let mut old = old.into_iter().map(Some).collect::<Vec<_>>();
        let mut lines = Vec::with_capacity(new.len());
        let mut state = (ParseState::new(syntax), ScopeStack::new());
        for (ix, now) in new.iter().enumerate() {
            let was = match ix {
                _ if ix < same_start => Some(ix),
                _ if ix >= new.len() - same_end => Some((ix as isize - shift) as usize),
                _ => None,
            };
            if let Some(line) = was.and_then(|was| old.get_mut(was)).and_then(|line| line.take_if(|line| line.before == state)) {
                state = line.after.clone();
                lines.push(line);
                continue;
            }
            let before = state.clone();
            let mut spans = vec![];
            let (parse, stack) = &mut state;
            match parse.parse_line(now, set) {
                Ok(ops) => {
                    let mut at = 0;
                    for (to, op) in ops {
                        if to > at
                            && let Some(style) = scoped(stack)
                        {
                            joined(&mut spans, at..to, style);
                        }
                        at = at.max(to);
                        if stack.apply(&op).is_err() {
                            break;
                        }
                    }
                    if let Some(style) = scoped(stack).filter(|_| at < now.len()) {
                        joined(&mut spans, at..now.len(), style);
                    }
                }
                Err(_) => *parse = ParseState::new(syntax),
            }
            lines.push(Line { text: now.to_string(), before, after: state.clone(), spans });
        }
        let mut marks = vec![];
        let mut start = 0;
        for line in &lines {
            marks.extend(line.spans.iter().map(|(range, style)| Mark { from: start + range.start, to: start + range.end, look: Look::Style(style.clone()) }));
            start += line.text.len();
        }
        self.lines = lines;
        marks
    }
}

fn joined(spans: &mut Vec<(Range<usize>, MarkStyle)>, range: Range<usize>, style: MarkStyle) {
    match spans.last_mut() {
        Some((last, was)) if last.end == range.start && *was == style => last.end = range.end,
        _ => spans.push((range, style)),
    }
}

fn tagged(tag: Tag) -> Option<MarkStyle> {
    let colored = |color| Some(MarkStyle { color: Some(color), ..MarkStyle::default() });
    match tag {
        Tag::Comment => Some(MarkStyle { italic: true, color: Some(Color::Comment), ..MarkStyle::default() }),
        Tag::Strong => Some(MarkStyle { bold: true, ..MarkStyle::default() }),
        Tag::Emph => Some(MarkStyle { italic: true, ..MarkStyle::default() }),
        Tag::Heading => Some(MarkStyle { bold: true, color: Some(Color::Accent), ..MarkStyle::default() }),
        Tag::Link => colored(Color::Link),
        Tag::Raw | Tag::String => colored(Color::Str),
        Tag::Label | Tag::Ref => colored(Color::Type),
        Tag::Escape | Tag::ListMarker | Tag::ListTerm | Tag::Keyword | Tag::Operator | Tag::MathOperator | Tag::MathDelimiter => colored(Color::Keyword),
        Tag::Number => colored(Color::Number),
        Tag::Function | Tag::Interpolated => colored(Color::Function),
        Tag::Error => Some(MarkStyle { underline: Some(Color::Danger), ..MarkStyle::default() }),
        _ => None,
    }
}

fn typst_marks(text: &str) -> Vec<Mark> {
    let root = typst::syntax::parse(text);
    let mut marks = vec![];
    walk(&LinkedNode::new(&root), &mut marks);
    marks
}

fn walk(node: &LinkedNode, marks: &mut Vec<Mark>) {
    if let Some(style) = highlight(node).and_then(tagged) {
        let range = node.range();
        if range.start < range.end {
            marks.push(Mark { from: range.start, to: range.end, look: Look::Style(style) });
        }
    }
    for child in node.children() {
        walk(&child, marks);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn colored(marks: &[Mark], text: &str, word: &str) -> Option<Color> {
        let at = text.find(word)?;
        marks.iter().rev().find_map(|mark| match &mark.look {
            Look::Style(style) if mark.from <= at && at + word.len() <= mark.to => style.color,
            _ => None,
        })
    }

    #[test]
    fn code_is_colored_by_its_language_and_only_what_changed_is_parsed_again() {
        let mut highlighter = Highlighter::default();
        let text = "fn main() {\n    // hi\n    let s = \"x\";\n}\n";
        let marks = highlighter.marks(text, Some("/a/main.rs"));
        assert_eq!(colored(&marks, text, "fn"), Some(Color::Keyword));
        assert_eq!(colored(&marks, text, "// hi"), Some(Color::Comment));
        assert_eq!(colored(&marks, text, "\"x\""), Some(Color::Str));
        let edited = "fn main() {\n    // hi\n    let t = \"x\";\n\n}\n";
        let again = highlighter.marks(edited, Some("/a/main.rs"));
        assert_eq!(colored(&again, edited, "\"x\""), Some(Color::Str));
        let opened = "fn main() {\n    /* open\n    let t = \"x\";\n\n}\n";
        let commented = highlighter.marks(opened, Some("/a/main.rs"));
        assert_eq!(colored(&commented, opened, "\"x\""), Some(Color::Comment));
    }

    #[test]
    fn bishop_is_colored_by_the_grammar_tau_carries() {
        let mut highlighter = Highlighter::default();
        let text = "def square (x : Nat) : Nat := x * x -- note\n";
        let marks = highlighter.marks(text, Some("/a/main.bishop"));
        assert_eq!(colored(&marks, text, "def"), Some(Color::Keyword));
        assert_eq!(colored(&marks, text, "square"), Some(Color::Function));
        assert_eq!(colored(&marks, text, "Nat"), Some(Color::Type));
        assert_eq!(colored(&marks, text, "-- note"), Some(Color::Comment));
    }

    #[test]
    fn typst_is_colored_by_its_own_parser_and_plain_text_not_at_all() {
        let mut highlighter = Highlighter::default();
        let text = "= Title\nSome *bold* and $x^2$ #let a = 1 // note\n";
        let marks = highlighter.marks(text, Some("doc.typ"));
        assert_eq!(colored(&marks, text, "Title"), Some(Color::Accent));
        assert_eq!(colored(&marks, text, "let"), Some(Color::Keyword));
        assert_eq!(colored(&marks, text, "// note"), Some(Color::Comment));
        assert!(Highlighter::default().marks("just words", Some("notes.txt")).is_empty());
    }
}
