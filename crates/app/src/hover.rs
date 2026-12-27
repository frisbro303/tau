//! What a word in code is, shown as the mouse rests on it. Code typeset with a link to
//! `tau-code:<line>:<path>` round each line (a file's, as the chat's edits and reads show it)
//! says where it's from: the word under the mouse, its line and about
//! where in it, go to the file's language server ([`tau_services::lsp`]). Code in replies has
//! `tau-word:<lang>` round its lines instead, and no file: the word's looked for by name in the
//! projects of the files code was shown from. What's said shows in a box under the word.

use std::collections::HashMap;
use std::time::Duration;

use gpui::{AnyElement, App, Bounds, Pixels, Window, anchored, deferred, div, point, prelude::*, px};

use crate::theme::Theme;

pub const ANCHOR: &str = "tau-code:";
/// After this in a `tau-press:` link, what's shown as the mouse rests on it: Typst.
pub const PEEK: char = '\u{1f}';
pub const WORD: &str = tau_typeset::WORD;
const REST: Duration = Duration::from_millis(350);
const WIDTH: f32 = 560.;
const TALLEST: f32 = 420.;
/// The block number the box's typeset text is picked as: far from any reply's.
const BLOCK: u64 = u64::MAX / 2;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Target {
    pub path: String,
    pub line: usize,
    pub column: usize,
    pub word: String,
    /// In code with no file: its language, if it's said ("" if not).
    pub lang: Option<String>,
    /// Not code: what a link says to show, as Typst.
    pub peek: Option<String>,
}

/// Where a link round code says the code's from.
#[derive(Debug, PartialEq)]
pub enum Anchor<'a> {
    Line(usize, &'a str),
    Word(&'a str),
}

#[derive(Default)]
struct State {
    /// What the mouse is on: the block it's in, the word, and where the word is in the window.
    on: Option<(u64, Target, Bounds<Pixels>)>,
    /// What's been said, as Typst, or nothing to say.
    said: HashMap<Target, Option<String>>,
}

impl gpui::Global for State {}

impl State {
    /// The mouse is over block `id`, on `target` or on nothing: whether what it's on changed,
    /// and what's to be asked about, if it's new.
    fn over(&mut self, id: u64, target: Option<(Target, Bounds<Pixels>)>) -> (bool, Option<Target>) {
        let was = self.on.as_ref().map(|(_, target, _)| target.clone());
        match target {
            None if self.on.as_ref().is_some_and(|(block, _, _)| *block == id) => self.on = None,
            None => return (false, None),
            Some((target, word)) => self.on = Some((id, target, word)),
        }
        let now = self.on.as_ref().map(|(_, target, _)| target.clone());
        let ask = now.clone().filter(|target| was.as_ref() != Some(target) && !self.said.contains_key(target));
        (was != now, ask)
    }
}

/// A code link's line and file, or language, if it's one.
pub fn anchor(url: &str) -> Option<Anchor<'_>> {
    if let Some(lang) = url.strip_prefix(WORD) {
        return Some(Anchor::Word(lang));
    }
    let (line, path) = url.strip_prefix(ANCHOR)?.split_once(':')?;
    Some(Anchor::Line(line.parse().ok()?, path))
}

/// Files code was shown from, as a page was typeset: where names in code without one are looked for.
pub fn seen(links: &[crate::typeset::Link]) {
    let mut last = None;
    for link in links {
        if let Some(Anchor::Line(_, path)) = anchor(&link.url)
            && last != Some(path)
        {
            tau_services::lsp::seen(path);
            last = Some(path);
        }
    }
}

/// The mouse is over block `id`, on `target` (at `word`, in the window), or on nothing there.
pub fn over(id: u64, target: Option<(Target, Bounds<Pixels>)>, window: &mut Window, cx: &mut App) {
    let (changed, ask) = cx.default_global::<State>().over(id, target);
    if changed {
        window.refresh();
    }
    if let Some(target) = ask.as_ref().filter(|target| target.peek.is_some()) {
        cx.default_global::<State>().said.insert(target.clone(), target.peek.clone());
        window.refresh();
    } else if let Some(target) = ask {
        cx.spawn(async move |cx| {
            cx.background_executor().timer(REST).await;
            if !cx.update(|cx| still_on(&target, cx)) {
                return;
            }
            let (send, answer) = futures::channel::oneshot::channel();
            let asked = target.clone();
            std::thread::spawn(move || {
                let said = match &asked.lang {
                    Some(lang) => tau_services::lsp::hover_symbol(&asked.word, Some(lang.as_str())),
                    None => tau_services::lsp::hover(std::path::Path::new(&asked.path), asked.line, asked.column, &asked.word),
                };
                let _ = send.send(said);
            });
            let said = match answer.await {
                Ok(Ok(said)) => said.map(|markdown| typst(&markdown)),
                Ok(Err(_)) | Err(_) => None,
            };
            let reading = said.as_deref().is_some_and(|said| said.contains("still reading the project"));
            cx.update(|cx| {
                let s = cx.default_global::<State>();
                s.said.insert(target.clone(), said);
                if reading {
                    s.said.remove(&target);
                }
                cx.refresh_windows();
            });
        })
        .detach();
    }
}

fn still_on(target: &Target, cx: &App) -> bool {
    cx.try_global::<State>().and_then(|s| s.on.as_ref()).is_some_and(|(_, on, _)| on == target)
}

/// What link `url` says to show as the mouse rests on it.
pub fn peek(url: &str) -> Option<&str> {
    url.split_once(PEEK).map(|(_, source)| source).filter(|source| !source.is_empty())
}

/// The mouse went elsewhere: what's shown goes.
pub fn clear(cx: &mut App) -> bool {
    cx.default_global::<State>().on.take().is_some()
}

/// The box, under the word the mouse rests on, if there's something to say of it.
pub fn popover(theme: &Theme, window: &Window, cx: &App) -> Option<AnyElement> {
    let (source, word) = {
        let s = cx.try_global::<State>()?;
        let (_, target, word) = s.on.as_ref()?;
        (s.said.get(target).cloned().flatten()?, *word)
    };
    let width = WIDTH.min(f32::from(window.viewport_size().width) - 40.).max(200.);
    let shown = crate::typeset::whole("hover", &source, width, window, theme);
    let body = crate::nodes::render_shown(BLOCK, shown, theme.foreground, theme, None);
    let card = div()
        .occlude()
        .mt(px(4.))
        .max_w(px(width + 24.))
        .max_h(px(TALLEST))
        .overflow_hidden()
        .p(px(12.))
        .rounded(px(6.))
        .border_1()
        .border_color(theme.border)
        .bg(theme.surface)
        .shadow_md()
        .child(body);
    let at = point(word.origin.x, word.origin.y + word.size.height);
    Some(deferred(anchored().position(at).snap_to_window_with_margin(px(8.)).child(card)).with_priority(2).into_any_element())
}

/// A hover's Markdown as Typst: code blocks as raw code, rules as lines, `code` inline, and
/// the rest as text.
pub fn typst(markdown: &str) -> String {
    let mut out = Vec::new();
    let mut lines = markdown.lines().peekable();
    let mut paragraph: Vec<String> = Vec::new();
    let flush = |paragraph: &mut Vec<String>, out: &mut Vec<String>| {
        if !paragraph.is_empty() {
            out.push(inline(&paragraph.join(" ")));
            paragraph.clear();
        }
    };
    while let Some(line) = lines.next() {
        let trimmed = line.trim();
        if let Some(lang) = trimmed.strip_prefix("```") {
            flush(&mut paragraph, &mut out);
            let mut code = Vec::new();
            for line in lines.by_ref() {
                if line.trim_start().starts_with("```") {
                    break;
                }
                code.push(line);
            }
            let lang = lang.trim();
            let lang = if lang.is_empty() { String::new() } else { format!("lang: {}, ", string(lang)) };
            out.push(format!("#raw(block: true, {lang}{})", string(code.join("\n").trim_end())));
        } else if trimmed.chars().all(|c| c == '-' || c == '_' || c == '*') && trimmed.len() >= 3 {
            flush(&mut paragraph, &mut out);
            out.push("#line(length: 100%, stroke: 0.5pt + tau-theme.border)".into());
        } else if trimmed.is_empty() {
            flush(&mut paragraph, &mut out);
        } else if let Some(heading) = trimmed.strip_prefix('#').map(|h| h.trim_start_matches('#').trim()) {
            flush(&mut paragraph, &mut out);
            out.push(format!("#strong({})", string(heading)));
        } else {
            paragraph.push(trimmed.to_string());
        }
    }
    flush(&mut paragraph, &mut out);
    format!("#set par(spacing: 0.8em)\n#set text(size: 0.93em)\n{}", out.join("\n\n"))
}

/// A line of Markdown text: its `code` raw, its links their text, the rest as it says.
fn inline(text: &str) -> String {
    let mut out = String::new();
    let mut plain = String::new();
    let mut rest = text;
    let push_plain = |plain: &mut String, out: &mut String| {
        if !plain.is_empty() {
            out.push_str(&format!("#{}", string(plain)));
            plain.clear();
        }
    };
    while let Some(c) = rest.chars().next() {
        if c == '`'
            && let Some(end) = rest[1..].find('`')
        {
            push_plain(&mut plain, &mut out);
            out.push_str(&format!("#raw({})", string(&rest[1..1 + end])));
            rest = &rest[end + 2..];
        } else if c == '['
            && let Some(close) = rest.find("](")
            && let Some(end) = rest[close..].find(')')
        {
            plain.push_str(&rest[1..close].replace('`', ""));
            rest = &rest[close + end + 1..];
        } else if c == '\\' && rest[1..].starts_with(|c: char| c.is_ascii_punctuation()) {
            plain.push(rest[1..].chars().next().unwrap_or('\\'));
            rest = &rest[2..];
        } else if c == '*' || (c == '_' && (rest[1..].starts_with('_') || plain.ends_with(' ') || plain.is_empty())) {
            rest = &rest[c.len_utf8()..];
        } else {
            plain.push(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    push_plain(&mut plain, &mut out);
    out
}

fn string(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => {}
            '\t' => out.push_str("    "),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_code_link_says_its_line_and_file() {
        assert_eq!(anchor("tau-code:12:/a/b:c.rs"), Some(Anchor::Line(12, "/a/b:c.rs")));
        assert_eq!(anchor("tau-word:rust"), Some(Anchor::Word("rust")));
        assert_eq!(anchor("https://x"), None);
    }

    #[test]
    fn a_hovers_markdown_is_typst() {
        let said = typst("```rust\ntau::lsp\n```\n\n```rust\nfn f(x: &str)\n```\n\n---\n\nWhat `x` *is*, see [`g`](https://g).\nMore.");
        assert!(said.contains(r#"#raw(block: true, lang: "rust", "fn f(x: &str)")"#), "{said}");
        assert!(said.contains("#line(length: 100%"));
        assert!(said.contains(r##"#"What "#raw("x")#" is, see g. More.""##), "{said}");
        assert_eq!(inline("a_b \\* c"), r##"#"a_b * c""##);
    }
}
