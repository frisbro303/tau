//! How a Typst document looks as it's written, as in the Sezai app: markup fades away when the cursor
//! isn't at it, so the prose reads clean while staying plain text. Headings are set large, strong
//! and emphasis as they'll be, list markers as Typst draws them, math typeset (its source shown
//! while the cursor's in it), and the code that sets the document up (`#set`, `#show`, `#let`,
//! `#import`) recedes.

use std::ops::Range;

use tau_protocol::{Color, Look, Mark, Problem, Style};
use typst_syntax::{LinkedNode, SyntaxKind, SyntaxNode};

use crate::page::Page;

/// Typst's list markers, by depth.
const MARKERS: [&str; 3] = ["•", "‣", "–"];

struct Marking<'a> {
    text: &'a str,
    selected: Range<usize>,
    size: f32,
    width: f32,
    height: f32,
    font: String,
    root: Option<&'a str>,
    preamble: String,
    math_preamble: String,
    headings: Vec<usize>,
    equations: usize,
    figures: Vec<(String, usize)>,
    out: Vec<Mark>,
}

impl Marking<'_> {
    fn touches(&self, range: &Range<usize>) -> bool {
        self.selected.start <= range.end && range.start <= self.selected.end
    }

    fn line_of(&self, at: usize) -> Range<usize> {
        let start = self.text[..at].rfind('\n').map_or(0, |i| i + 1);
        let end = self.text[at..].find('\n').map_or(self.text.len(), |i| at + i);
        start..end
    }

    fn style(&mut self, range: Range<usize>, style: Style) {
        if range.start < range.end {
            self.out.push(Mark { from: range.start, to: range.end, look: Look::Style(style) });
        }
    }

    /// Math, typeset where it starts: over lines, all of it on its first, the others folded away
    /// (those it shares with other text only hidden).
    fn equation(&mut self, range: Range<usize>) {
        let written = &self.text[range.clone()];
        let source = match display(written) && !self.math_preamble.is_empty() {
            true => format!("{}\n{}\n{written}", self.math_preamble, self.counters()),
            false => written.to_string(),
        };
        self.typeset(range, source, None);
    }

    /// Where Typst's counters stand at this point of the document, for a block typeset on its own.
    fn counters(&self) -> String {
        let mut out = vec![];
        if !self.headings.is_empty() {
            let numbers: String = self.headings.iter().map(|n| format!("{n}, ")).collect();
            out.push(format!("#counter(heading).update(({numbers}))"));
        }
        if self.equations > 0 {
            out.push(format!("#counter(math.equation).update({})", self.equations));
        }
        for (kind, n) in &self.figures {
            out.push(format!("#counter(figure.where(kind: {kind})).update({n})"));
        }
        out.join("\n")
    }

    fn count(&mut self, node: &LinkedNode) {
        match node.kind() {
            SyntaxKind::Heading => {
                let level = node.children().find(|child| child.kind() == SyntaxKind::HeadingMarker).map_or(1, |marker| marker.len());
                if self.headings.len() >= level {
                    self.headings[level - 1] += 1;
                    self.headings.truncate(level);
                }
                while self.headings.len() < level {
                    self.headings.push(1);
                }
            }
            SyntaxKind::Equation if display(node.get().full_text().as_str()) => self.equations += 1,
            SyntaxKind::FuncCall => {
                if let Some(kind) = figure_kind(node) {
                    match self.figures.iter_mut().find(|(k, _)| *k == kind) {
                        Some((_, n)) => *n += 1,
                        None => self.figures.push((kind, 1)),
                    }
                }
            }
            _ => {}
        }
    }

    /// Counts what's in `node`, itself too, that steps a counter.
    fn tally(&mut self, node: &LinkedNode) {
        self.count(node);
        for child in node.children() {
            self.tally(&child);
        }
    }

    fn picture(&mut self, range: Range<usize>, centred: bool) {
        let ems = self.width / self.size.max(1.) * 0.98;
        let (size, width) = (self.size.max(1.), self.width);
        let align = if centred { "center" } else { "start" };
        let font = self.font.replace(['\\', '"'], "");
        let written = &self.text[range.clone()];
        let relative = written.match_indices("height:").any(|(at, key)| {
            let value = &written[at + key.len()..];
            value[..value.find([',', ')']).unwrap_or(value.len())].trim().ends_with('%')
        });
        let height = if relative { format!(", height: {:.3}pt", self.height) } else { String::new() };
        let source = format!(
            "#set page(width: {ems:.3}em)\n#set align(center)\n#context scale(text.size / {size:.3}pt * 98%, reflow: true, block(width: {width:.3}pt{height})[#set text(size: {size:.3}pt, font: \"{font}\")\n{}\n{}\n#set align({align})\n{}\n])",
            self.preamble,
            self.counters(),
            written
        );
        self.typeset(range, source, self.root.map(str::to_string));
    }

    fn typeset(&mut self, range: Range<usize>, source: String, root: Option<String>) {
        let written = &self.text[range.clone()];
        let first = range.start + written.find('\n').unwrap_or(written.len());
        self.out.push(Mark { from: range.start, to: first, look: Look::Typeset { source, root } });
        let mut at = first;
        while at < range.end {
            let start = at + 1;
            let end = self.text[start..range.end].find('\n').map_or(range.end, |ix| start + ix);
            self.hide(start..end);
            let line = self.line_of(start);
            if self.text[line.start..start].trim().is_empty() && self.text[end..line.end.max(end)].trim().is_empty() {
                self.out.push(Mark { from: start, to: end, look: Look::Style(Style { size: Some(1), ..Style::default() }) });
            }
            at = end;
        }
    }

    fn hide(&mut self, range: Range<usize>) {
        self.out.push(Mark { from: range.start, to: range.end, look: Look::Hide });
    }

    /// `range`, and the space after it.
    fn with_space(&self, range: Range<usize>) -> Range<usize> {
        let end = if self.text[range.end..].starts_with(' ') { range.end + 1 } else { range.end };
        range.start..end
    }

    fn sized(&self, ems: f32) -> Option<u8> {
        Some((self.size * ems).round().clamp(1., 255.) as u8)
    }

    fn walk(&mut self, node: &LinkedNode) {
        let range = node.range();
        match node.kind() {
            SyntaxKind::Heading => {
                self.count(node);
                let marker = node.children().find(|child| child.kind() == SyntaxKind::HeadingMarker);
                let level = marker.as_ref().map_or(1, |marker| marker.len());
                let ems = match level {
                    1 => 1.4,
                    2 => 1.2,
                    _ => 1.,
                };
                self.style(range.clone(), Style { bold: true, size: self.sized(ems), ..Style::default() });
                if let Some(marker) = marker
                    && !self.touches(&self.line_of(range.start))
                {
                    self.hide(self.with_space(marker.range()));
                }
            }
            SyntaxKind::Raw => {
                self.tally(node);
                let block = self.text[range.clone()].contains('\n');
                self.style(range.clone(), Style { mono: true, color: block.then_some(Color::Muted), fill: (!block).then_some(Color::Border), ..Style::default() });
                if !block && !self.touches(&range) {
                    for delimiter in node.children().filter(|child| child.kind() == SyntaxKind::RawDelim) {
                        self.hide(delimiter.range());
                    }
                }
                return;
            }
            SyntaxKind::Strong | SyntaxKind::Emph => {
                let strong = node.kind() == SyntaxKind::Strong;
                self.style(range.clone(), Style { bold: strong, italic: !strong, ..Style::default() });
                if !self.touches(&range) {
                    let delimiter = if strong { SyntaxKind::Star } else { SyntaxKind::Underscore };
                    for child in node.children().filter(|child| child.kind() == delimiter) {
                        self.hide(child.range());
                    }
                }
            }
            SyntaxKind::Equation => {
                match self.touches(&range) {
                    true => self.style(range, Style { mono: true, ..Style::default() }),
                    false => self.equation(range),
                }
                self.count(node);
                return;
            }
            SyntaxKind::FuncCall if pictured(node) => {
                let start = if self.text[..range.start].ends_with('#') { range.start - 1 } else { range.start };
                if !self.touches(&(start..range.end)) {
                    self.picture(start..range.end, matches!(callee(node).as_deref(), Some("image" | "figure")));
                }
                self.tally(node);
                return;
            }
            SyntaxKind::Space if joins_lines(node) => {
                self.out.push(Mark { from: range.start, to: range.end, look: Look::Show { text: " ".into(), style: Style::default() } });
            }
            SyntaxKind::Label => self.style(range, Style { mono: true, color: Some(Color::Dim), ..Style::default() }),
            SyntaxKind::Ref => self.style(range, Style { color: Some(Color::Accent), ..Style::default() }),
            SyntaxKind::Link => self.style(range, Style { color: Some(Color::Accent), underline: Some(Color::Accent), ..Style::default() }),
            SyntaxKind::LineComment | SyntaxKind::BlockComment => self.style(range, Style { color: Some(Color::Comment), ..Style::default() }),
            SyntaxKind::FuncCall => {
                self.count(node);
                if let Some(name) = callee_name(node) {
                    self.style(name.range(), Style { color: Some(Color::Function), ..Style::default() });
                }
            }
            SyntaxKind::ListMarker | SyntaxKind::EnumMarker => {
                let depth = std::iter::successors(node.parent(), |node| node.parent())
                    .filter(|node| matches!(node.kind(), SyntaxKind::ListItem | SyntaxKind::EnumItem))
                    .count()
                    .saturating_sub(1);
                let shown = match node.kind() {
                    SyntaxKind::ListMarker => MARKERS[depth % 3].to_string(),
                    _ if node.get().leaf_text() == "+" => {
                        let item = node.parent().cloned();
                        let before = std::iter::successors(item.and_then(|item| item.prev_sibling()), |node| node.prev_sibling())
                            .take_while(|node| node.kind() == SyntaxKind::EnumItem)
                            .count();
                        format!("{}.", before + 1)
                    }
                    _ => node.get().leaf_text().to_string(),
                };
                self.out.push(Mark {
                    from: range.start,
                    to: range.end,
                    look: Look::Show { text: shown, style: Style { color: Some(Color::Muted), ..Style::default() } },
                });
            }
            SyntaxKind::TermItem => {
                if let Some(colon) = node.children().find(|child| child.kind() == SyntaxKind::Colon) {
                    self.style(range.start..colon.offset(), Style { bold: true, ..Style::default() });
                }
            }
            SyntaxKind::Hash if self.line_of(range.start).start == range.start => {
                let next = node.next_sibling();
                let setting = next.as_ref().is_some_and(|next| {
                    matches!(
                        next.kind(),
                        SyntaxKind::SetRule | SyntaxKind::ShowRule | SyntaxKind::LetBinding | SyntaxKind::ModuleImport | SyntaxKind::ModuleInclude
                    )
                });
                if let Some(next) = next.filter(|_| setting) {
                    let lines = range.start..self.line_of(next.range().end).end;
                    self.style(lines, Style { mono: true, color: Some(Color::Dim), size: self.sized(0.72), ..Style::default() });
                }
                return;
            }
            kind if token(kind).is_some() => {
                self.style(range, Style { color: token(kind), ..Style::default() });
                return;
            }
            _ => {}
        }
        for child in node.children() {
            self.walk(&child);
        }
    }
}

/// Whether `node`, a space with a line break in it, only continues a paragraph: prose on both
/// sides, as Typst joins it into one line of text.
fn joins_lines(node: &LinkedNode) -> bool {
    let text = node.get().leaf_text();
    if node.parent_kind() != Some(SyntaxKind::Markup) || text.matches('\n').count() != 1 {
        return false;
    }
    let prose = |node: Option<LinkedNode>| {
        node.is_some_and(|node| match node.kind() {
            SyntaxKind::Text | SyntaxKind::Strong | SyntaxKind::Emph | SyntaxKind::Ref | SyntaxKind::Link | SyntaxKind::Escape | SyntaxKind::Shorthand | SyntaxKind::SmartQuote => true,
            SyntaxKind::Raw => !node.get().full_text().contains('\n'),
            SyntaxKind::Equation => {
                let source = node.get().full_text();
                let inner = source.trim_start_matches('$').trim_end_matches('$');
                !(inner.starts_with(char::is_whitespace) && inner.ends_with(char::is_whitespace))
            }
            _ => false,
        })
    };
    prose(node.prev_sibling_with_trivia()) && prose(node.next_sibling_with_trivia())
}

/// The name a call calls: `image` in `image(…)`, `equation` in `math.equation(…)`.
fn callee_name<'a>(node: &LinkedNode<'a>) -> Option<LinkedNode<'a>> {
    let callee = node.children().next()?;
    match callee.kind() {
        SyntaxKind::Ident => Some(callee),
        SyntaxKind::FieldAccess => callee.children().rfind(|child| child.kind() == SyntaxKind::Ident),
        _ => None,
    }
}

/// How code's tokens are highlighted.
fn token(kind: SyntaxKind) -> Option<Color> {
    Some(match kind {
        SyntaxKind::Hash
        | SyntaxKind::Set
        | SyntaxKind::Show
        | SyntaxKind::Let
        | SyntaxKind::Import
        | SyntaxKind::Include
        | SyntaxKind::Context
        | SyntaxKind::If
        | SyntaxKind::Else
        | SyntaxKind::For
        | SyntaxKind::In
        | SyntaxKind::While
        | SyntaxKind::Break
        | SyntaxKind::Continue
        | SyntaxKind::Return
        | SyntaxKind::As
        | SyntaxKind::Not
        | SyntaxKind::And
        | SyntaxKind::Or => Color::Keyword,
        SyntaxKind::Str => Color::Str,
        SyntaxKind::Int | SyntaxKind::Float | SyntaxKind::Numeric | SyntaxKind::Bool | SyntaxKind::None | SyntaxKind::Auto => Color::Number,
        _ => return None,
    })
}

fn callee(node: &LinkedNode) -> Option<String> {
    let callee = node.children().next().filter(|callee| callee.kind() == SyntaxKind::Ident)?;
    Some(callee.get().leaf_text().to_string())
}

fn pictured(node: &LinkedNode) -> bool {
    fn has_image(node: &LinkedNode) -> bool {
        (node.kind() == SyntaxKind::FuncCall && callee(node).as_deref() == Some("image")) || node.children().any(|child| has_image(&child))
    }
    if node.parent_kind() != Some(SyntaxKind::Markup) {
        return false;
    }
    match callee(node).as_deref() {
        Some("image" | "figure") => true,
        Some("grid" | "stack" | "columns" | "table" | "align" | "box" | "block" | "place") => has_image(node),
        _ => false,
    }
}

/// Whether `source`, math, is set as a block: spaces just inside its dollars.
fn display(source: &str) -> bool {
    source.strip_prefix('$').and_then(|inner| inner.strip_suffix('$')).is_some_and(|inner| inner.starts_with(char::is_whitespace) && inner.ends_with(char::is_whitespace))
}

/// The kind of figure `node` is, as Typst code (`image`, `table`, `raw` or a string), if it's one:
/// as given, or as what it holds first.
fn figure_kind(node: &LinkedNode) -> Option<String> {
    if callee(node).as_deref() != Some("figure") {
        return None;
    }
    let args = node.children().find(|child| child.kind() == SyntaxKind::Args)?;
    let given = args.children().filter(|arg| arg.kind() == SyntaxKind::Named).find_map(|named| {
        let mut parts = named.children().filter(|part| !part.kind().is_trivia());
        let name = parts.next()?;
        (name.get().leaf_text() == "kind").then(|| parts.next_back().map(|value| value.get().full_text().to_string()))?
    });
    fn held(node: &LinkedNode) -> Option<String> {
        match node.kind() {
            SyntaxKind::Named => None,
            SyntaxKind::Raw => Some("raw".into()),
            SyntaxKind::FuncCall if matches!(callee(node).as_deref(), Some("image" | "table")) => callee(node),
            _ => node.children().find_map(|child| held(&child)),
        }
    }
    Some(given.or_else(|| held(&args)).unwrap_or_else(|| "image".into()))
}

/// The setup math needs: imports, definitions and rules for equations.
fn math_preamble(root: &SyntaxNode) -> String {
    root.children()
        .filter(|node| match node.kind() {
            SyntaxKind::LetBinding | SyntaxKind::ModuleImport => true,
            SyntaxKind::SetRule | SyntaxKind::ShowRule => node.children().filter(|part| !part.kind().is_trivia()).nth(1).is_some_and(|target| target.full_text().starts_with("math")),
            _ => false,
        })
        .map(|node| format!("#{}", node.full_text()))
        .collect::<Vec<_>>()
        .join("\n")
}

fn preamble(root: &SyntaxNode) -> String {
    root.children()
        .filter(|node| matches!(node.kind(), SyntaxKind::SetRule | SyntaxKind::ShowRule | SyntaxKind::LetBinding | SyntaxKind::ModuleImport))
        .map(|node| node.full_text().to_string())
        .filter(|code| !code.trim_start().strip_prefix("set").is_some_and(|rest| ["page", "document"].iter().any(|target| rest.trim_start().strip_prefix(target).is_some_and(|after| after.trim_start().starts_with('(')))))
        .map(|code| format!("#{code}"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// How `text` looks, parsed as `root`, with the cursor or selection at `selected`, and the
/// problems Typst found in it underlined.
pub fn marks(text: &str, root: &SyntaxNode, selected: Range<usize>, page: &Page, problems: &[Problem], folder: Option<&str>) -> Vec<Mark> {
    let mut marking = Marking { text, selected, size: page.size, width: page.text_width, height: page.text_height, font: page.font.clone(), root: folder, preamble: preamble(root), math_preamble: math_preamble(root), headings: vec![], equations: 0, figures: vec![], out: vec![] };
    marking.walk(&LinkedNode::new(root));
    for problem in problems.iter().filter(|p| p.from <= p.to && p.to <= text.len()) {
        let (mut from, mut to) = (problem.from, problem.to);
        if from == to {
            // Nothing to underline: the character at it, or before it.
            match text[to..].chars().next().filter(|c| *c != '\n') {
                Some(c) => to += c.len_utf8(),
                None => from = text[..from].char_indices().next_back().map_or(from, |(i, _)| i),
            }
        }
        let color = if problem.error { Color::Danger } else { Color::Warning };
        marking.style(from..to, Style { underline: Some(color), wavy: true, ..Style::default() });
    }
    marking.out
}

/// The words that end up typeset: those in the text, not in code, raw text, math or labels.
pub fn words(root: &SyntaxNode) -> usize {
    match root.kind() {
        SyntaxKind::Text => root.leaf_text().split_whitespace().filter(|word| word.chars().any(char::is_alphanumeric)).count(),
        SyntaxKind::Raw | SyntaxKind::Equation | SyntaxKind::Label | SyntaxKind::Ref | SyntaxKind::LineComment | SyntaxKind::BlockComment => 0,
        _ => root.children().map(words).sum(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn looks(text: &str, at: usize) -> Vec<Mark> {
        marks(text, &typst_syntax::parse(text), at..at, &crate::page::read(text), &[], None)
    }

    #[test]
    fn a_grid_with_an_image_is_typeset_whole_with_the_documents_setup() {
        let text = "#set page(width: 20cm)\n#set text(size: 15pt)\n#let note(body) = text(fill: gray, body)\n\n#slide[T][\n  #grid(columns: 2,\n    image(\"a.png\"),\n    [- one #note[x]])\n]\n\n#grid(columns: 2, [a], [b])\n";
        let typeset: Vec<String> = looks(text, text.len())
            .into_iter()
            .filter_map(|m| match m.look {
                Look::Typeset { source, .. } => Some(source),
                _ => None,
            })
            .collect();
        assert_eq!(typeset.len(), 1, "the grid with an image, not the slide around it nor the grid without one");
        let source = &typeset[0];
        assert!(source.contains("#grid(columns: 2,\n    image(") && source.contains("#let note(body)") && source.contains("#set text(size: 15pt)"));
        assert!(!source.contains("20cm"), "the page is the picture's own");
        let titled = "#set document(title: \"T\")\n#set text(size: 15pt)\n\n#figure(image(\"a.png\"),\n  caption: [A.])\n";
        let sources: Vec<String> = looks(titled, titled.len()).into_iter().filter_map(|m| match m.look { Look::Typeset { source, .. } => Some(source), _ => None }).collect();
        assert!(sources.iter().all(|source| !source.contains("set document") && source.contains("set text")), "a document's own set rules aren't allowed in a picture");
        assert!(source.contains("#set align(start)"), "a grid's cells aren't centred");
    }

    #[test]
    fn blocks_typeset_alone_carry_on_the_documents_counters() {
        let text = "#set math.equation(numbering: \"(1)\")\n= A\n== B\n$ x $\n#figure(image(\"a.png\"))\n#figure(table[a])\n= C\n$ y $ and $z$\n#figure(image(\"b.png\"))\n";
        let sources: Vec<String> = looks(text, 0).into_iter().filter_map(|m| match m.look { Look::Typeset { source, .. } => Some(source), _ => None }).collect();
        assert!(sources[0].contains("#set math.equation") && sources[0].contains("update((1, 1, ))") && !sources[0].contains("math.equation).update"));
        assert!(!sources[1].contains("kind: image") && sources[2].contains("figure.where(kind: image)).update(1)"));
        assert!(sources[3].contains("update((2, ))") && sources[3].contains("math.equation).update(1)"));
        assert_eq!(sources[4], "$z$", "inline math is as it was");
        assert!(sources[5].contains("math.equation).update(2)") && sources[5].contains("figure.where(kind: table)).update(1)"));
    }

    fn hidden(marks: &[Mark]) -> Vec<(usize, usize)> {
        marks.iter().filter(|m| m.look == Look::Hide).map(|m| (m.from, m.to)).collect()
    }

    #[test]
    fn markup_hides_unless_the_cursor_is_at_it() {
        let text = "= Title\n\nSome *bold* and _it_.";
        assert_eq!(hidden(&looks(text, 12)), [(0, 2), (14, 15), (19, 20), (25, 26), (28, 29)]);
        assert_eq!(hidden(&looks(text, 3)), [(14, 15), (19, 20), (25, 26), (28, 29)], "the heading's line is being written");
        assert_eq!(hidden(&looks(text, 16)), [(0, 2), (25, 26), (28, 29)], "in the bold");
        let heading = &looks(text, 12)[0];
        assert_eq!(heading.look, Look::Style(Style { bold: true, size: Some(15), ..Style::default() }));
    }

    #[test]
    fn math_over_lines_is_typeset_whole_on_its_first_and_the_rest_folded_away() {
        let text = "So\n$ a &= b \\\n  &= c $\nend";
        let all = looks(text, text.len());
        assert!(all.iter().any(|m| m.from == 3 && m.to == 13 && m.look == Look::Typeset { source: "$ a &= b \\\n  &= c $".into(), root: None }));
        assert_eq!(hidden(&all), [(14, 22)]);
        assert!(all.iter().any(|m| (m.from, m.to) == (14, 22) && matches!(m.look, Look::Style(Style { size: Some(1), .. }))));
        assert!(looks(text, 5).iter().all(|m| !matches!(m.look, Look::Typeset { .. })), "written as it is where the cursor is");
    }

    #[test]
    fn code_is_highlighted_by_its_tokens() {
        let text = "#set text(size: 15pt)\nA #slide[x] with \"words\" and #rect(height: 2cm, fill: auto) // note\n";
        let all = looks(text, text.len());
        let colored = |word: &str, color: Color| {
            let at = text.find(word).unwrap();
            all.iter().any(|m| m.from == at && m.to == at + word.len() && matches!(&m.look, Look::Style(Style { color: Some(c), .. }) if *c == color))
        };
        assert!(colored("set", Color::Keyword) && colored("15pt", Color::Number), "the setup, in color");
        assert!(colored("slide", Color::Function), "a call's name");
        assert!(colored("2cm", Color::Number) && colored("auto", Color::Number) && colored("// note", Color::Comment));
        assert!(!colored("\"words\"", Color::Str), "quotes in prose are prose");
    }

    fn joined(text: &str) -> Vec<usize> {
        looks(text, 0)
            .iter()
            .filter(|m| matches!(&m.look, Look::Show { text, .. } if text == " ") && text[m.from..m.to].contains('\n'))
            .map(|m| m.from + text[m.from..m.to].find('\n').unwrap())
            .collect()
    }

    #[test]
    fn a_paragraph_over_lines_is_shown_as_one() {
        let text = "= Head\nOne *two*\n$x$ three\n\n- item\n  goes on\n- next\n$ y $\nafter // note\nend";
        let breaks: Vec<usize> = text.match_indices('\n').map(|(i, _)| i).collect();
        assert_eq!(joined(text), [breaks[1], breaks[4]], "within the paragraph and the list item, not after the heading, between items, at display math or a comment");
        assert_eq!(joined("a\nb\n\nc"), [1], "a blank line ends the paragraph");
    }

    #[test]
    fn list_markers_are_as_typst_draws_them() {
        let text = "- one\n  - two\n+ a\n+ b\n\n3. c";
        let shown: Vec<String> = looks(text, 0).into_iter().filter_map(|m| if let Look::Show { text, .. } = m.look { Some(text) } else { None }).collect();
        assert_eq!(shown, ["•", "‣", "1.", "2.", "3."]);
    }

    #[test]
    fn setting_up_recedes_and_problems_are_underlined() {
        let text = "#set page(margin: 1cm)\nHi";
        let all = marks(text, &typst_syntax::parse(text), 25..25, &crate::page::read(text), &[Problem { from: 23, to: 23, message: "x".into(), error: true }], None);
        assert!(matches!(&all[0], Mark { from: 0, to: 22, look: Look::Style(Style { mono: true, color: Some(Color::Dim), .. }) }));
        assert!(all.iter().any(|m| matches!(m, Mark { from: 23, to: 24, look: Look::Style(Style { underline: Some(Color::Danger), wavy: true, .. }) })));
        assert_eq!(words(&typst_syntax::parse("= Two words\n#set text(size: 2pt)\nand `raw` three $x$ more")), 5);
    }
}
