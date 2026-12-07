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
    root: Option<&'a str>,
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
        let source = self.text[range.clone()].to_string();
        self.typeset(range, source, None);
    }

    fn picture(&mut self, range: Range<usize>) {
        let ems = self.width / self.size.max(1.) * 0.98;
        let source = format!("#set page(width: {ems:.3}em)\n#set align(center)\n{}", &self.text[range.clone()]);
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
                return;
            }
            SyntaxKind::FuncCall if pictured(node) => {
                let start = if self.text[..range.start].ends_with('#') { range.start - 1 } else { range.start };
                if !self.touches(&(start..range.end)) {
                    self.picture(start..range.end);
                }
                return;
            }
            SyntaxKind::Label => self.style(range, Style { mono: true, color: Some(Color::Dim), ..Style::default() }),
            SyntaxKind::Ref => self.style(range, Style { color: Some(Color::Accent), ..Style::default() }),
            SyntaxKind::Link => self.style(range, Style { color: Some(Color::Accent), underline: Some(Color::Accent), ..Style::default() }),
            SyntaxKind::LineComment | SyntaxKind::BlockComment => self.style(range, Style { color: Some(Color::Dim), ..Style::default() }),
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
            _ => {}
        }
        for child in node.children() {
            self.walk(&child);
        }
    }
}

fn pictured(node: &LinkedNode) -> bool {
    let callee = node.children().next();
    node.parent_kind() == Some(SyntaxKind::Markup) && callee.is_some_and(|callee| callee.kind() == SyntaxKind::Ident && matches!(callee.get().leaf_text().as_str(), "image" | "figure"))
}

/// How `text` looks, parsed as `root`, with the cursor or selection at `selected`, and the
/// problems Typst found in it underlined.
pub fn marks(text: &str, root: &SyntaxNode, selected: Range<usize>, page: &Page, problems: &[Problem], folder: Option<&str>) -> Vec<Mark> {
    let mut marking = Marking { text, selected, size: page.size, width: page.text_width, root: folder, out: vec![] };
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
