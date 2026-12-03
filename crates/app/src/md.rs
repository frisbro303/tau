//! The Markdown the agent writes, rendered (after joel's): paragraphs, headings, bullet and numbered
//! lists, quotes, fenced code (highlighted), tables, rules, figures (`![caption](plot.png)`, from the
//! project), and math (Typst's, `$…$` in a line and `$$…$$` on its own), typeset; and inside them
//! **bold**, *italic*, ~~struck~~, `code` and links. Links open only if they're web pages, so nothing
//! the agent writes can start an app. All of it can be selected and copied.

use std::ops::Range;
use std::path::{Path, PathBuf};

use gpui::{
    AnyElement, FontStyle, FontWeight, HighlightStyle, InteractiveText, ObjectFit, SharedString, StrikethroughStyle, StyledImage as _, UnderlineStyle, div,
    img, prelude::*, relative,
};

use crate::theme::Theme;

use gpui::px;

/// A piece of the text, as it's laid out.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Piece {
    Para(String),
    Heading(usize, String),
    /// A list item: how far in, its mark (`•`, `3.`), and its text.
    Item(usize, String, String),
    Quote(String),
    Code(String, Vec<String>),
    Table(Vec<Vec<String>>),
    Rule,
    /// A figure: its caption and where the picture is.
    Image(String, String),
    /// Display math: `$$…$$`, or a `math` fence.
    Math(String),
}

/// The kinds of picture tau shows.
pub fn is_image(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "bmp"))
}

/// `![caption](src "title")`, alone on its line.
fn image(line: &str) -> Option<(String, String)> {
    let rest = line.strip_prefix("![")?;
    let (alt, rest) = rest.split_once("](")?;
    let src = rest.strip_suffix(')')?;
    let src = src.split_once(" \"").map_or(src, |(s, _)| s).trim().trim_start_matches('<').trim_end_matches('>');
    (!src.is_empty()).then(|| (alt.to_string(), src.to_string()))
}

/// The pictures a line of text links to (`[plot](out/fit.png)`, or `![plot](…)` within a line),
/// that are there to show: they're shown under it, as figures are.
fn linked_figures(text: &str, base: &Path) -> Vec<(String, PathBuf)> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(at) = rest.find("](") {
        let label = rest[..at].rsplit_once('[').map(|(_, l)| l.to_string()).unwrap_or_default();
        let after = &rest[at + 2..];
        let Some(end) = after.find(')') else { break };
        let src = after[..end].split_once(" \"").map_or(&after[..end], |(s, _)| s).trim().trim_start_matches('<').trim_end_matches('>');
        if let Some(path) = figure_path(src, base).filter(|p| p.is_file()) {
            out.push((label, path));
        }
        rest = &after[end..];
    }
    out
}

/// Where a figure's picture is: relative paths are from `base`, the thread's worktree.
fn figure_path(src: &str, base: &Path) -> Option<PathBuf> {
    let src = src.strip_prefix("file://").unwrap_or(src);
    if src.contains("://") {
        return None;
    }
    let path = match src.strip_prefix("~/") {
        Some(rest) => std::env::home_dir()?.join(rest),
        None => base.join(src),
    };
    is_image(&path).then_some(path)
}

fn item(line: &str) -> Option<(String, String)> {
    for b in ["- ", "* ", "+ ", "• "] {
        if let Some(rest) = line.strip_prefix(b) {
            let rest = rest.strip_prefix("[ ] ").map(|r| format!("☐ {r}")).or_else(|| rest.strip_prefix("[x] ").map(|r| format!("☑ {r}")));
            return Some(("•".into(), rest.unwrap_or_else(|| line[b.len()..].to_string())));
        }
    }
    let (n, rest) = line.split_once(['.', ')'])?;
    (!n.is_empty() && n.len() <= 3 && n.chars().all(|c| c.is_ascii_digit()) && rest.starts_with(' ')).then(|| (format!("{n}."), rest.trim_start().to_string()))
}

fn cells(line: &str) -> Vec<String> {
    line.trim().trim_matches('|').split('|').map(|c| c.trim().to_string()).collect()
}

/// The text, read into pieces.
fn parse(text: &str) -> Vec<Piece> {
    let mut out: Vec<Piece> = Vec::new();
    let mut lines = text.lines().peekable();
    // A blank line ends a paragraph, a quote or an item's run of lines.
    let mut open = false;
    while let Some(raw) = lines.next() {
        let line = raw.trim_end();
        let t = line.trim_start();
        let indent = (line.len() - t.len()) / 2;
        if t.is_empty() {
            open = false;
            continue;
        }
        // $$ … $$, on one line or several.
        if let Some((open_mark, close_mark)) = [("$$", "$$")].into_iter().find(|(o, _)| t.starts_with(o)) {
            let first = &t[open_mark.len()..];
            let mut tex = String::new();
            if let Some(end) = first.find(close_mark) {
                tex.push_str(&first[..end]);
            } else {
                tex.push_str(first);
                for l in lines.by_ref() {
                    let l = l.trim();
                    if let Some(end) = l.find(close_mark) {
                        tex.push('\n');
                        tex.push_str(&l[..end]);
                        break;
                    }
                    tex.push('\n');
                    tex.push_str(l);
                }
            }
            out.push(Piece::Math(tex.trim().to_string()));
            open = false;
            continue;
        }
        if let Some(lang) = t.strip_prefix("```").or_else(|| t.strip_prefix("~~~")) {
            let fence = &t[..3];
            let mut code = Vec::new();
            for l in lines.by_ref() {
                if l.trim_start().starts_with(fence) {
                    break;
                }
                code.push(l.to_string());
            }
            // Indented as the fence was, the code isn't.
            let cut = line.len() - t.len();
            let code: Vec<String> = code.into_iter().map(|l| if l.len() >= cut && l[..cut].trim().is_empty() { l[cut..].to_string() } else { l }).collect();
            out.push(match lang.trim() {
                "math" | "typst-math" => Piece::Math(code.join("\n")),
                lang => Piece::Code(lang.to_string(), code),
            });
            open = false;
            continue;
        }
        if t.starts_with('|') && lines.peek().is_some_and(|n| n.trim().starts_with('|') && n.contains("--")) {
            let mut rows = vec![cells(t)];
            lines.next();
            while let Some(n) = lines.peek().filter(|n| n.trim().starts_with('|')) {
                rows.push(cells(n));
                lines.next();
            }
            out.push(Piece::Table(rows));
            open = false;
            continue;
        }
        if t.len() >= 3 && (t.chars().all(|c| c == '-') || t.chars().all(|c| c == '*') || t.chars().all(|c| c == '_')) {
            out.push(Piece::Rule);
            open = false;
            continue;
        }
        if let Some((alt, src)) = image(t) {
            out.push(Piece::Image(alt, src));
            open = false;
            continue;
        }
        if t.starts_with('#') {
            let level = t.chars().take_while(|&c| c == '#').count();
            if level <= 6 && t[level..].starts_with(' ') {
                out.push(Piece::Heading(level, t[level..].trim().trim_end_matches('#').trim().to_string()));
                open = false;
                continue;
            }
        }
        if let Some(q) = t.strip_prefix('>') {
            let q = q.trim();
            match out.last_mut() {
                Some(Piece::Quote(text)) if open => {
                    text.push(' ');
                    text.push_str(q);
                }
                _ => out.push(Piece::Quote(q.to_string())),
            }
            open = true;
            continue;
        }
        if let Some((mark, text)) = item(t) {
            out.push(Piece::Item(indent, mark, text));
            open = true;
            continue;
        }
        // A line that goes on from the one before: the same paragraph, item or quote.
        match out.last_mut() {
            Some(Piece::Para(text) | Piece::Item(_, _, text) | Piece::Quote(text)) if open => {
                text.push(' ');
                text.push_str(t);
            }
            _ => out.push(Piece::Para(t.to_string())),
        }
        open = true;
    }
    out
}

/// Links tau opens: web pages, nothing else.
fn openable(url: &str) -> bool {
    let u = url.trim().to_ascii_lowercase();
    (u.starts_with("https://") || u.starts_with("http://")) && !u.chars().any(|c| c.is_control() || c.is_whitespace())
}

/// A line's text, its styles and its links.
struct Inline {
    text: String,
    styles: Vec<(Range<usize>, HighlightStyle)>,
    links: Vec<(Range<usize>, String)>,
    /// Inline math: where it is in `text` (its source, as a stand-in), and the source, to typeset.
    maths: Vec<(Range<usize>, String)>,
}

fn inline(src: &str, t: &Theme) -> Inline {
    let mut out = Inline { text: String::new(), styles: vec![], links: vec![], maths: vec![] };
    let code = HighlightStyle { background_color: Some(t.code_bg), color: Some(t.inline_code), ..Default::default() };
    let link = HighlightStyle {
        color: Some(t.link),
        underline: Some(UnderlineStyle { thickness: px(1.), color: Some(t.link.opacity(0.4)), wavy: false }),
        ..Default::default()
    };
    let mut i = 0;
    while i < src.len() {
        let rest = &src[i..];
        let before = src[..i].chars().next_back();
        // \* and friends: the character itself.
        if let Some(c) = rest.strip_prefix('\\').and_then(|r| r.chars().next()).filter(|c| c.is_ascii_punctuation()) {
            out.text.push(c);
            i += 1 + c.len_utf8();
            continue;
        }
        // $…$ (not a price: no space just inside, no digit just after): math.
        if let Some((open, close)) = [("$", "$")].into_iter().find(|(o, _)| rest.starts_with(o) && !rest.starts_with("$$"))
            && let Some(end) = rest[open.len()..].find(close)
            && end > 0
        {
            let tex = &rest[open.len()..open.len() + end];
            let after = rest[open.len() + end + close.len()..].chars().next();
            let price = open == "$" && (tex.starts_with(' ') || tex.ends_with(' ') || after.is_some_and(|c| c.is_ascii_digit()));
            if !price {
                let s = out.text.len();
                out.text.push_str(tex);
                out.styles.push((s..out.text.len(), HighlightStyle { font_style: Some(FontStyle::Italic), ..Default::default() }));
                out.maths.push((s..out.text.len(), tex.to_string()));
                i += open.len() + end + close.len();
                continue;
            }
        }
        if let Some(r) = rest.strip_prefix('`')
            && let Some(end) = r.find('`')
        {
            // Code, tinted, spaced a little either side so the tint isn't tight on the letters.
            let s = out.text.len();
            out.text.push('\u{2009}');
            out.text.push_str(&r[..end]);
            out.text.push('\u{2009}');
            out.styles.push((s..out.text.len(), code));
            i += end + 2;
            continue;
        }
        if rest.starts_with('[')
            && let Some(close) = rest.find("](")
            && let Some(end) = rest[close + 2..].find(')')
        {
            let (label, url) = (&rest[1..close], rest[close + 2..close + 2 + end].trim());
            if !label.is_empty() {
                let label = inline(label, t);
                let s = out.text.len();
                out.text.push_str(&label.text);
                out.styles.extend(label.styles.into_iter().map(|(r, st)| (r.start + s..r.end + s, st)));
                if openable(url) {
                    out.styles.push((s..out.text.len(), link));
                    out.links.push((s..out.text.len(), url.to_string()));
                }
                i += close + 3 + end;
                continue;
            }
        }
        if (rest.starts_with("https://") || rest.starts_with("http://")) && !before.is_some_and(|c| c.is_alphanumeric()) {
            let end = rest.find(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '`')).unwrap_or(rest.len());
            let url = rest[..end].trim_end_matches(['.', ',', ')', ';', ':', '!', '?']);
            let s = out.text.len();
            out.text.push_str(url);
            out.styles.push((s..out.text.len(), link));
            out.links.push((s..out.text.len(), url.to_string()));
            i += url.len();
            continue;
        }
        let mut styled = false;
        for (mark, style) in [
            ("**", HighlightStyle { font_weight: Some(FontWeight::SEMIBOLD), ..Default::default() }),
            ("__", HighlightStyle { font_weight: Some(FontWeight::SEMIBOLD), ..Default::default() }),
            ("~~", HighlightStyle { strikethrough: Some(StrikethroughStyle { thickness: px(1.), color: None }), ..Default::default() }),
            ("*", HighlightStyle { font_style: Some(FontStyle::Italic), ..Default::default() }),
            ("_", HighlightStyle { font_style: Some(FontStyle::Italic), ..Default::default() }),
        ] {
            // `_` only around words: snake_case stays as it is.
            if mark == "_" && before.is_some_and(|c| c.is_alphanumeric()) {
                continue;
            }
            let Some(r) = rest.strip_prefix(mark) else { continue };
            let Some(mut end) = r.find(mark).filter(|&e| e > 0 && !r.starts_with(' ')) else { continue };
            // `**a *b***`: the closing `**` is the last two of the three.
            let c = &mark[..1];
            while r[end + mark.len()..].starts_with(c) && mark.len() == 2 {
                end += 1;
            }
            if mark == "_" && r[end + 1..].chars().next().is_some_and(|c| c.is_alphanumeric()) {
                continue;
            }
            let inner = inline(&r[..end], t);
            let s = out.text.len();
            out.text.push_str(&inner.text);
            out.styles.push((s..out.text.len(), style));
            out.styles.extend(inner.styles.into_iter().map(|(r, st)| (r.start + s..r.end + s, st)));
            out.links.extend(inner.links.into_iter().map(|(r, u)| (r.start + s..r.end + s, u)));
            i += end + 2 * mark.len();
            styled = true;
            break;
        }
        if !styled {
            let c = rest.chars().next().unwrap_or(' ');
            out.text.push(c);
            i += c.len_utf8();
        }
    }
    // Overlapping styles have to be in order for the text to take them.
    out.styles.sort_by_key(|(r, _)| (r.start, r.end));
    let mut flat: Vec<(Range<usize>, HighlightStyle)> = Vec::new();
    for (r, st) in out.styles {
        match flat.last_mut() {
            Some((last, prev)) if r.start < last.end => {
                // Nested: the inner part gets both; what's left of the outer stays as it was.
                let outer = (last.clone(), *prev);
                flat.pop();
                if outer.0.start < r.start {
                    flat.push((outer.0.start..r.start, outer.1));
                }
                let both = outer.1.highlight(st);
                flat.push((r.start..r.end.min(outer.0.end), both));
                if r.end < outer.0.end {
                    flat.push((r.end..outer.0.end, outer.1));
                }
            }
            _ => flat.push((r, st)),
        }
    }
    out.styles = flat;
    out
}

fn text(id: SharedString, src: &str, t: &Theme) -> AnyElement {
    let inl = inline(src, t);
    if !inl.maths.is_empty() {
        return with_math(id, inl, t);
    }
    let words: SharedString = inl.text.into();
    let styled = crate::select::styled(&id, words.clone(), inl.styles, t.selection);
    let layout = styled.layout().clone();
    if inl.links.is_empty() {
        return crate::select::Selectable::new(id, layout, words, crate::select::Sep::Para, styled).into_any_element();
    }
    let (ranges, urls): (Vec<_>, Vec<_>) = inl.links.into_iter().unzip();
    let linked = InteractiveText::new(id.clone(), styled).on_click(ranges, move |i, _, cx| {
        if let Some(url) = urls.get(i) {
            follow(url, cx);
        }
    });
    crate::select::Selectable::new(id, layout, words, crate::select::Sep::Para, linked).into_any_element()
}

/// A picture, as big as fits, up to `height`; a click opens it in the app that opens such things.
pub fn picture(path: PathBuf, height: f32, t: &Theme, id: SharedString) -> gpui::Stateful<gpui::Div> {
    let missing = format!("can't show {}", path.display());
    let faint = t.faint;
    div()
        .id(id)
        .w_full()
        .h(px(height))
        .rounded_lg()
        .border_1()
        .border_color(t.border)
        .bg(t.code_bg)
        .overflow_hidden()
        .p_2()
        .cursor_pointer()
        .child(img(path.clone()).size_full().object_fit(ObjectFit::Contain).with_fallback(move || {
            div().size_full().flex().items_center().justify_center().text_xs().text_color(faint).child(missing.clone()).into_any_element()
        }))
        .on_click(move |_, _, cx| cx.open_with_system(&path))
}

/// What a click on a link does: open it, if it's a web page.
fn follow(url: &str, cx: &mut gpui::App) {
    if openable(url) {
        cx.open_url(url);
    }
}

/// The parts of `inl` in `range`, as their own text: its styles and links, moved to start at 0.
fn slice(inl: &Inline, range: Range<usize>) -> Inline {
    let within = |r: &Range<usize>| {
        (r.start.max(range.start) < r.end.min(range.end)).then(|| r.start.max(range.start) - range.start..r.end.min(range.end) - range.start)
    };
    Inline {
        styles: inl.styles.iter().filter_map(|(r, s)| Some((within(r)?, *s))).collect(),
        links: inl.links.iter().filter_map(|(r, u)| Some((within(r)?, u.clone()))).collect(),
        maths: vec![],
        text: inl.text[range].to_string(),
    }
}

/// A paragraph with inline math: its words flow, wrapping, with each formula typeset in line (in
/// Unicode, a stand-in, until it is). Links and styles keep working, word by word.
fn with_math(id: SharedString, inl: Inline, t: &Theme) -> AnyElement {
    // Where each piece starts: each formula's edges, and each word (a word keeps the spaces after it).
    let mut cuts: Vec<usize> = vec![0, inl.text.len()];
    for (r, _) in &inl.maths {
        cuts.extend([r.start, r.end]);
    }
    let mut after_space = false;
    for (i, c) in inl.text.char_indices() {
        if after_space && !c.is_whitespace() {
            cuts.push(i);
        }
        after_space = c.is_whitespace();
    }
    // Never inside a formula: it's one piece.
    cuts.retain(|&i| !inl.maths.iter().any(|(r, _)| r.start < i && i < r.end));
    cuts.sort_unstable();
    cuts.dedup();
    let ex = crate::math::INLINE_EX;
    let mut row = div().flex().flex_row().flex_wrap().items_center();
    for (k, w) in cuts.windows(2).enumerate() {
        let range = w[0]..w[1];
        if range.is_empty() {
            continue;
        }
        if let Some((_, tex)) = inl.maths.iter().find(|(r, _)| *r == range)
            && let crate::math::Typeset::Ready(path, width, height, depth) = crate::math::inline(tex, t.foreground)
        {
            // Words and formulas are centered in the line; the formula's moved so its baseline is
            // where the text's is (a bit under the middle of the line).
            let text_baseline = 4.9;
            let shift = text_baseline - (height * ex / 2. - depth * ex);
            row = row.child(img(path).flex_none().w(px(width * ex)).h(px(height * ex)).relative().top(px(shift)));
            continue;
        }
        let Inline { text, styles, links, .. } = slice(&inl, range);
        let piece = SharedString::from(format!("{id}-{k}"));
        let text: SharedString = text.into();
        let styled = crate::select::styled(&piece, text.clone(), styles, t.selection);
        let layout = styled.layout().clone();
        // The paragraph's first word starts it; the rest follow on.
        let sep = if k == 0 { crate::select::Sep::Para } else { crate::select::Sep::Word };
        if links.is_empty() {
            row = row.child(div().flex_none().child(crate::select::Selectable::new(piece, layout, text, sep, styled)));
        } else {
            let (ranges, urls): (Vec<_>, Vec<_>) = links.into_iter().unzip();
            let linked = InteractiveText::new(piece.clone(), styled).on_click(ranges, move |i, _, cx| {
                if let Some(url) = urls.get(i) {
                    follow(url, cx);
                }
            });
            row = row.child(div().flex_none().child(crate::select::Selectable::new(piece, layout, text, sep, linked)));
        }
    }
    row.into_any_element()
}

/// `src` as Markdown. `id` keeps its links apart from another text's; figures' paths are from `base`.
pub fn render(src: &str, t: &Theme, id: &str, base: &Path) -> AnyElement {
    let pieces = parse(src);
    // Pictures already shown as figures aren't shown again for a link to them.
    let mut shown: Vec<PathBuf> = pieces.iter().filter_map(|p| if let Piece::Image(_, src) = p { figure_path(src, base) } else { None }).collect();
    // Line height relative to the text, so smaller text (a comment) is set tighter.
    let mut col = div().flex().flex_col().gap(px(8.)).line_height(relative(1.62));
    for (k, piece) in pieces.into_iter().enumerate() {
        let lid = SharedString::from(format!("{id}-{k}"));
        // A picture linked from the text: shown under it.
        let linked: Vec<(String, PathBuf)> = match &piece {
            Piece::Para(p) | Piece::Item(_, _, p) | Piece::Quote(p) => linked_figures(p, base).into_iter().filter(|(_, path)| !shown.contains(path)).collect(),
            _ => vec![],
        };
        shown.extend(linked.iter().map(|(_, p)| p.clone()));
        let figures: Vec<AnyElement> = linked
            .into_iter()
            .enumerate()
            .map(|(f, (label, path))| {
                let caption = if label.is_empty() || label.contains('/') || label.contains('.') { String::new() } else { label };
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(picture(path, 360., t, SharedString::from(format!("{id}-{k}-linked-{f}"))))
                    .when(!caption.is_empty(), |d| d.child(div().text_xs().text_color(t.muted_foreground).text_center().child(caption)))
                    .into_any_element()
            })
            .collect();
        col = col.child(match piece {
            Piece::Para(p) => text(lid, &p, t),
            Piece::Heading(level, h) => div()
                .pt(px(if k == 0 { 0. } else { 6. }))
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(match level {
                    1 => 18.,
                    2 => 16.,
                    3 => 14.5,
                    _ => 13.5,
                }))
                .text_color(if level >= 4 { t.muted_foreground } else { t.heading })
                .child(text(lid, &h, t))
                .into_any_element(),
            Piece::Item(indent, mark, body) => div()
                .flex()
                .flex_row()
                .gap_2()
                .pl(px(4. + 16. * indent as f32))
                .mt(px(-4.))
                .child(div().flex_none().min_w(px(12.)).text_color(t.accent).child(mark))
                .child(div().flex_1().min_w_0().child(text(lid, &body, t)))
                .into_any_element(),
            Piece::Quote(q) => div().pl_3().border_l_2().border_color(t.border).text_color(t.muted_foreground).child(text(lid, &q, t)).into_any_element(),
            Piece::Rule => div().my_1().h(px(1.)).bg(t.border).into_any_element(),
            Piece::Math(tex) => match crate::math::display(&tex, t.foreground) {
                crate::math::Typeset::Ready(path, w, h, _) => {
                    let ex = crate::math::DISPLAY_EX;
                    div()
                        .id(lid)
                        .w_full()
                        .overflow_x_scroll()
                        .py_1()
                        .flex()
                        .justify_center()
                        .child(img(path).flex_none().w(px(w * ex)).h(px(h * ex)))
                        .into_any_element()
                }
                crate::math::Typeset::Pending => div()
                    .w_full()
                    .py_1()
                    .text_center()
                    .font_family(t.mono_font.clone())
                    .text_size(t.mono_size)
                    .text_color(t.faint)
                    .child(tex)
                    .into_any_element(),
                crate::math::Typeset::Failed(why) => div()
                    .w_full()
                    .py_1()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_1()
                    .child(div().font_family(t.mono_font.clone()).text_size(t.mono_size).text_color(t.muted_foreground).child(tex))
                    .child(div().text_xs().text_color(t.danger).child(why))
                    .into_any_element(),
            },
            Piece::Image(alt, src) => match figure_path(&src, base) {
                Some(path) => div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(picture(path, 360., t, lid))
                    .when(!alt.is_empty(), |d| d.child(div().text_xs().text_color(t.muted_foreground).text_center().child(alt)))
                    .into_any_element(),
                // Not a picture tau can show (or one on the web): its link instead.
                None => text(lid, &format!("[{}]({src})", if alt.is_empty() { src.as_str() } else { alt.as_str() }), t),
            },
            Piece::Code(lang, lines) => {
                let lines: Vec<String> = lines.iter().map(|l| if l.is_empty() { " ".to_string() } else { l.replace('\t', "    ") }).collect();
                let spans = (!lang.is_empty()).then(|| crate::syntax::highlight(&lang, &lines.iter().map(String::as_str).collect::<Vec<_>>())).flatten();
                div()
                    .rounded_lg()
                    .border_1()
                    .border_color(t.border)
                    .bg(t.code_bg)
                    .overflow_hidden()
                    .when(!lang.is_empty(), |d| d.child(div().px_3().pt_2().text_xs().text_color(t.faint).child(lang)))
                    .child(
                        div().id(lid).px_3().py_2().overflow_x_scroll().font_family(t.mono_font.clone()).text_size(t.mono_size).line_height(px(19.)).children(
                            lines.into_iter().enumerate().map(|(i, l)| {
                                let colors: Vec<(Range<usize>, HighlightStyle)> = spans
                                    .as_ref()
                                    .and_then(|s| s.get(i))
                                    .map(|line| {
                                        line.iter()
                                            .filter(|(r, _)| r.end <= l.len())
                                            .map(|(r, k)| (r.clone(), HighlightStyle { color: Some(t.code(*k)), ..Default::default() }))
                                            .collect()
                                    })
                                    .unwrap_or_default();
                                let line = SharedString::from(format!("{id}-{k}-{i}"));
                                let l: SharedString = l.into();
                                let styled = crate::select::styled(&line, l.clone(), colors, t.selection);
                                let layout = styled.layout().clone();
                                let sep = if i == 0 { crate::select::Sep::Para } else { crate::select::Sep::Line };
                                div().whitespace_nowrap().child(crate::select::Selectable::new(line, layout, l, sep, styled))
                            }),
                        ),
                    )
                    .into_any_element()
            }
            Piece::Table(rows) => {
                let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
                div()
                    .rounded_lg()
                    .border_1()
                    .border_color(t.border)
                    .overflow_hidden()
                    .text_size(px(13.))
                    .children(rows.into_iter().enumerate().map(|(r, row)| {
                        div()
                            .flex()
                            .flex_row()
                            .when(r > 0, |d| d.border_t_1().border_color(t.border))
                            .when(r == 0, |d| d.bg(t.surface).font_weight(FontWeight::SEMIBOLD))
                            .children((0..columns).map(|c| {
                                let cell = row.get(c).cloned().unwrap_or_default();
                                div().flex_1().min_w_0().px_3().py(px(5.)).child(text(SharedString::from(format!("{id}-{k}-{r}-{c}")), &cell, t))
                            }))
                    }))
                    .into_any_element()
            }
        });
        col = col.children(figures);
    }
    col.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::Piece::*;
    use super::*;

    #[test]
    fn pieces() {
        let src = "# Done\n\nI changed the store\nso it writes atomically.\n\n- one\n  - nested\n2. two\n\n```rust\nfn a() {}\n```\n> a quote\n> goes on\n\n| a | b |\n|---|---|\n| 1 | 2 |\n---";
        assert_eq!(
            parse(src),
            vec![
                Heading(1, "Done".into()),
                Para("I changed the store so it writes atomically.".into()),
                Item(0, "•".into(), "one".into()),
                Item(1, "•".into(), "nested".into()),
                Item(0, "2.".into(), "two".into()),
                Code("rust".into(), vec!["fn a() {}".into()]),
                Quote("a quote goes on".into()),
                Table(vec![vec!["a".into(), "b".into()], vec!["1".into(), "2".into()]]),
                Rule,
            ]
        );
        assert_eq!(parse("$$\n\\sum_i x_i\n$$\nThen $$a=b$$"), vec![Math("\\sum_i x_i".into()), Para("Then $$a=b$$".into())]);
        assert_eq!(parse("```math\nx^2\n```"), vec![Math("x^2".into())]);
        assert_eq!(parse("![The fit](out/fit.png \"t\")"), vec![Image("The fit".into(), "out/fit.png".into())]);
        assert_eq!(figure_path("out/fit.png", Path::new("/w")), Some(PathBuf::from("/w/out/fit.png")));
        assert_eq!(figure_path("https://x.dev/a.png", Path::new("/w")), None);
        assert_eq!(figure_path("notes.txt", Path::new("/w")), None);
        let w = std::env::temp_dir().join(format!("joel-md-{}", std::process::id()));
        std::fs::create_dir_all(w.join("figs")).unwrap();
        std::fs::write(w.join("figs/fit.png"), b"png").unwrap();
        let found = linked_figures("Outputs, all in [figs/](figs/): [fit.png](figs/fit.png)/.pdf and [gone](figs/gone.png), [csv](figs/a.csv)", &w);
        assert_eq!(found, vec![("fit.png".to_string(), w.join("figs/fit.png"))], "only pictures that are there");
    }

    #[test]
    fn inline_marks() {
        let t = crate::theme::dark();
        let i = inline("a **bold** and `snake_case` in my_var, see [docs](https://x.dev) and https://y.dev.", &t);
        assert_eq!(i.text, "a bold and \u{2009}snake_case\u{2009} in my_var, see docs and https://y.dev.");
        assert_eq!(i.links.iter().map(|(_, u)| u.as_str()).collect::<Vec<_>>(), vec!["https://x.dev", "https://y.dev"]);
        assert!(inline("[x](file:///etc/passwd)", &t).links.is_empty(), "only web pages open");
        assert_eq!(inline("**bold *both***", &t).text, "bold both");
        let m = inline("costs $5 and $10, while $x_i^2$ is math", &t);
        assert_eq!(m.text, "costs $5 and $10, while x_i^2 is math");
        assert_eq!(m.maths.iter().map(|(_, tex)| tex.as_str()).collect::<Vec<_>>(), ["x_i^2"]);
    }
}
