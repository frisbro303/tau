//! Where the mouse is among a block's glyphs, and what's there: a place between them, a word,
//! a line, a word of linked code.

use gpui::Point;

use crate::typeset::{Glyph, Link};

/// `glyphs`' text: a line break between lines (but where a line was wrapped, at a space,
/// just that space), and a space where there's a gap.
pub(super) fn text_of(glyphs: &[Glyph]) -> String {
    let mut out = String::new();
    let mut before: Option<&Glyph> = None;
    for g in glyphs {
        if let Some(b) = before {
            if g.line != b.line {
                if !out.ends_with(' ') {
                    out.push('\n');
                }
            } else if g.x - (b.x + b.w) > g.h * 0.2 && !out.ends_with(' ') && !g.text.starts_with(' ') {
                out.push(' ');
            }
        }
        out.push_str(&g.text);
        before = Some(g);
    }
    out
}

/// The place between glyphs nearest `at` (in the page's pixels): on the line it's on, or the nearest.
pub(super) fn place(glyphs: &[Glyph], at: Point<f32>) -> usize {
    let Some(line) = glyphs.iter().min_by(|a, b| distance_y(a, at.y).total_cmp(&distance_y(b, at.y))).map(|g| g.line) else {
        return 0;
    };
    let on_line = glyphs.iter().enumerate().filter(|(_, g)| g.line == line);
    let mut last = 0;
    for (i, g) in on_line {
        if at.x < g.x + g.w / 2. {
            return i;
        }
        last = i + 1;
    }
    last
}

fn distance_y(g: &Glyph, y: f32) -> f32 {
    if y < g.y {
        g.y - y
    } else if y > g.y + g.h {
        y - (g.y + g.h)
    } else {
        0.
    }
}

/// The word around place `i`: glyphs that aren't spaces, or punctuation, on its line.
pub(super) fn word(glyphs: &[Glyph], i: usize) -> (usize, usize) {
    let i = i.min(glyphs.len().saturating_sub(1));
    let Some(line) = glyphs.get(i).map(|g| g.line) else { return (0, 0) };
    let is_word = |g: &Glyph| g.line == line && g.text.chars().all(crate::ui::is_word) && !g.text.is_empty();
    if !is_word(&glyphs[i]) {
        return (i, i + 1);
    }
    let start = (0..i).rev().take_while(|&j| is_word(&glyphs[j])).last().unwrap_or(i);
    let end = (i..glyphs.len()).take_while(|&j| is_word(&glyphs[j])).last().map_or(i, |j| j + 1);
    (start, end)
}

/// The line around place `i`.
pub(super) fn line(glyphs: &[Glyph], i: usize) -> (usize, usize) {
    let Some(line) = glyphs.get(i.min(glyphs.len().saturating_sub(1))).map(|g| g.line) else { return (0, 0) };
    let start = glyphs.iter().position(|g| g.line == line).unwrap_or(0);
    let end = glyphs.iter().rposition(|g| g.line == line).map_or(start, |j| j + 1);
    (start, end)
}

/// The word in code at `at` (in the page's pixels), if it's in a line linked to its file:
/// the word, its line and file, about where in the line it starts, and its box.
pub(super) fn code_word(glyphs: &[Glyph], links: &[Link], at: Point<f32>) -> Option<(crate::hover::Target, (f32, f32, f32, f32))> {
    let inside = |x: f32, y: f32, w: f32, h: f32| at.x >= x && at.x <= x + w && at.y >= y && at.y <= y + h;
    let link = links.iter().filter(|l| inside(l.x, l.y, l.w, l.h)).find(|l| crate::hover::anchor(&l.url))?;
    let i = glyphs.iter().position(|g| inside(g.x, g.y, g.w, g.h))?;
    let (from, to) = word(glyphs, i);
    let word = text_of(&glyphs[from..to]);
    if word.is_empty() || !word.chars().all(|c| c.is_alphanumeric() || c == '_') {
        return None;
    }
    let first = &glyphs[from];
    let start = links.iter().filter(|l| l.url == link.url).map(|l| l.x).fold(link.x, f32::min);
    let column = if first.w > 0. { ((first.x - start) / first.w).round().max(0.) as usize } else { 0 };
    let right = glyphs[to - 1].x + glyphs[to - 1].w;
    let target = crate::hover::Target::Asked(tau_protocol::Peek::Link { url: link.url.clone(), word, column });
    Some((target, (first.x, first.y, right - first.x, first.h)))
}

/// The link at `at` that says what to show as the mouse rests on it, and its box.
pub(super) fn peek_link(links: &[Link], at: Point<f32>) -> Option<(crate::hover::Target, (f32, f32, f32, f32))> {
    let link = links.iter().find(|l| at.x >= l.x && at.x <= l.x + l.w && at.y >= l.y && at.y <= l.y + l.h)?;
    let source = crate::hover::peek(&link.url)?;
    let target = crate::hover::Target::Shown(source.to_string());
    Some((target, (link.x, link.y, link.w, link.h)))
}
