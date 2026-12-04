//! The agent's replies, written in Typst, typeset by Typst in tau itself: each one a
//! document as wide as the conversation, as tall as it needs, in pi's colors, drawn as
//! a picture at the screen's resolution.
//!
//! Typesetting is in the background, on a thread of its own with the fonts loaded once;
//! of the versions of a reply waiting, only the newest is typeset, so it keeps up.
//! Until a version's ready, the last one that was is shown.
//!
//! A reply is typeset a block at a time (what's between blank lines, a code fence whole):
//! a slip in one shows that block's source and why, and the rest is typeset all the same;
//! and while it streams, the blocks before the last are done and kept, so only the one
//! being written is typeset again, with what's still open in it closed for now ([`repair`]:
//! a `$`, a code fence, a `*`, a bracket).
//!
//! Each picture comes with where its glyphs and links are, so its text can be selected
//! and its links clicked ([`crate::pick`]).

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, OnceLock};

use gpui::{Hsla, Image};

use crate::theme::Theme;

/// The reply's text size, in points (shown a point to a pixel).
const SIZE: f32 = 14.;
const MONO_SIZE: f32 = 12.;

/// A block typeset: the picture, its size in (logical) pixels, and where its glyphs
/// and links are.
#[derive(Clone)]
pub struct Page {
    pub image: Arc<Image>,
    pub width: f32,
    pub height: f32,
    pub glyphs: Arc<Vec<Glyph>>,
    pub links: Arc<Vec<Link>>,
}

/// A glyph on the page: its box (in pixels from the page's top left), the text it
/// stands for, and which line it's on (counted down the page).
#[derive(Clone, Debug)]
pub struct Glyph {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub text: String,
    pub line: u32,
}

/// A link on the page: its box, and where it goes.
#[derive(Clone, Debug)]
pub struct Link {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub url: String,
}

/// What to show of a block of a reply.
pub enum Shown {
    /// Typeset (perhaps an earlier version of it, while the newest is).
    Page(Page),
    /// Not typeset yet: its source, as it is.
    Plain(String),
    /// It didn't compile: its source, and why.
    Failed(String, String),
}

/// What's needed to typeset: what changes the picture.
#[derive(Clone, Hash, PartialEq, Eq)]
struct Look {
    /// The page's width, in points (a point is a pixel, unzoomed).
    width: u32,
    zoom_x100: u32,
    /// Pixels to a point.
    scale_x100: u32,
    colors: Vec<String>,
    /// Code alone (a tool's command or output): no box around it, no margin.
    bare: bool,
}

struct Job {
    key: u64,
    slot: String,
    source: String,
    look: Look,
}

#[derive(Default)]
struct State {
    done: HashMap<u64, Result<Page, String>>,
    /// Each reply's last picture.
    last: HashMap<String, Page>,
    asked: HashMap<u64, ()>,
    send: Option<Sender<Job>>,
}

static STATE: OnceLock<Mutex<State>> = OnceLock::new();
static DIRTY: AtomicBool = AtomicBool::new(false);

fn state() -> std::sync::MutexGuard<'static, State> {
    STATE.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner())
}

/// Whether something's been typeset since this was last asked: the windows should redraw.
pub fn take_dirty() -> bool {
    DIRTY.swap(false, Ordering::Relaxed)
}

fn hex(color: Hsla) -> String {
    let c = gpui::Rgba::from(color);
    let byte = |v: f32| (v.clamp(0., 1.) * 255.).round() as u8;
    format!("{:02x}{:02x}{:02x}", byte(c.r), byte(c.g), byte(c.b))
}

fn look(width: f32, scale: f32, zoom: f32, t: &Theme) -> Look {
    let colors =
        [t.foreground, t.muted_foreground, t.heading, t.link, t.inline_code, t.code_bg, t.border, t.accent].into_iter().chain(t.syntax).map(hex).collect();
    Look {
        width: (width / zoom).max(100.).round() as u32,
        zoom_x100: (zoom * 100.).round() as u32,
        scale_x100: (scale * 100.).round() as u32,
        colors,
        bare: false,
    }
}

/// Reply `slot`'s `source` (`streaming`: still coming), typeset a block at a time,
/// `width` pixels wide at `scale` pixels to a pixel and `zoom`ed, in `t`'s colors.
pub fn reply(slot: &str, source: &str, streaming: bool, width: f32, scale: f32, zoom: f32, t: &Theme) -> Vec<Shown> {
    let look = look(width, scale, zoom, t);
    let blocks = blocks(source);
    let count = blocks.len();
    let mut state = state();
    let mut shown = vec![];
    for (i, block) in blocks.into_iter().enumerate() {
        let text = &source[block];
        // The block being written: what's open in it, closed for now.
        let writing = streaming && i + 1 == count;
        let typst = if writing { repair(text) } else { text.to_string() };
        shown.push(piece(&mut state, format!("{slot}-{i}"), typst, text, writing, &look));
    }
    shown
}

/// `text` as code, whole (a tool's command, or what it said): in `lang`'s colors, or
/// all in `color`; `width` pixels wide in `window`, at its zoom, and kept as `slot`.
pub fn code(slot: &str, text: &str, lang: Option<&str>, color: Hsla, width: f32, window: &gpui::Window, t: &Theme) -> Shown {
    let look = Look { bare: true, ..look(width, window.scale_factor(), crate::zoom::get(), t) };
    let text = text.trim_end();
    piece(&mut state(), slot.to_string(), code_source(text, lang, color), text, false, &look)
}

/// The Typst for [`code`].
fn code_source(text: &str, lang: Option<&str>, color: Hsla) -> String {
    let quoted = typst_string(text);
    match lang {
        Some(lang) => format!("#raw(block: true, lang: {}, {quoted})", typst_string(lang)),
        None => format!("#set raw(theme: none)\n#text(fill: rgb(\"#{}\"), raw(block: true, {quoted}))", hex(color)),
    }
}

/// `text` as a Typst string literal.
fn typst_string(text: &str) -> String {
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

/// Piece `name` (`typst`, from `text`; `writing`: still coming), as it's been typeset,
/// or asked to be.
fn piece(state: &mut State, name: String, typst: String, text: &str, writing: bool, look: &Look) -> Shown {
    let key = {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (&typst, look).hash(&mut h);
        h.finish()
    };
    let last = state.last.get(&name).cloned();
    match state.done.get(&key).cloned() {
        Some(Ok(page)) => {
            state.last.insert(name, page.clone());
            Shown::Page(page)
        }
        // Half-written, it may not compile yet: what was, or the text.
        Some(Err(_)) if writing => last.map_or_else(|| Shown::Plain(text.to_string()), Shown::Page),
        Some(Err(why)) => Shown::Failed(text.to_string(), why),
        None => {
            if state.asked.insert(key, ()).is_none() {
                let job = Job { key, slot: name, source: typst, look: look.clone() };
                state.send.get_or_insert_with(start).send(job).ok();
            }
            last.map_or_else(|| Shown::Plain(text.to_string()), Shown::Page)
        }
    }
}

/// Where `source`'s blocks are: what's between blank lines, but a code fence whole.
pub fn blocks(source: &str) -> Vec<std::ops::Range<usize>> {
    let mut out = vec![];
    let (mut start, mut fence, mut at) = (None::<usize>, false, 0);
    for line in source.split_inclusive('\n') {
        let blank = line.trim().is_empty();
        if line.trim_start().starts_with("```") {
            fence = !fence;
        }
        match (blank && !fence, start) {
            (true, Some(from)) => {
                out.push(from..at);
                start = None;
            }
            (false, None) => start = Some(at),
            _ => {}
        }
        at += line.len();
    }
    if let Some(from) = start {
        out.push(from..source.len());
    }
    // Without the newline that ends it.
    out.into_iter().map(|r| r.start..r.start + source[r].trim_end().len()).filter(|r| !r.is_empty()).collect()
}

/// `source` cut off mid-reply, with what's open closed, so it compiles as far as it goes:
/// raw text, math, strong and emphasis, brackets and strings, closed innermost first.
pub fn repair(source: &str) -> String {
    #[derive(Clone, Copy, PartialEq)]
    enum Open {
        Raw(usize),
        Math,
        Strong,
        Emph,
        Bracket(char),
        Str,
    }
    let mut open: Vec<Open> = vec![];
    let chars: Vec<char> = source.chars().collect();
    let in_code = |open: &[Open]| open.iter().any(|o| matches!(o, Open::Bracket('(') | Open::Bracket('{')));
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        match open.last().copied() {
            Some(Open::Raw(n)) => {
                let run = chars[i..].iter().take_while(|&&c| c == '`').count();
                if run >= n && run > 0 {
                    open.pop();
                }
                i += run.max(1);
                continue;
            }
            Some(Open::Str) => {
                match c {
                    '\\' => i += 1,
                    '"' => drop(open.pop()),
                    _ => {}
                }
                i += 1;
                continue;
            }
            _ => {}
        }
        let math = open.last() == Some(&Open::Math);
        match c {
            '\\' => i += 1,
            '/' if chars.get(i + 1) == Some(&'/') => {
                while i < chars.len() && chars[i] != '\n' {
                    i += 1;
                }
            }
            '`' if !math => {
                let run = chars[i..].iter().take_while(|&&c| c == '`').count();
                open.push(Open::Raw(run));
                i += run;
                continue;
            }
            '"' if math || in_code(&open) => open.push(Open::Str),
            '$' if math => drop(open.pop()),
            '$' => open.push(Open::Math),
            '*' | '_' if !math && !in_code(&open) => {
                let kind = if c == '*' { Open::Strong } else { Open::Emph };
                if open.last() == Some(&kind) {
                    open.pop();
                } else {
                    open.push(kind);
                }
            }
            '(' | '[' | '{' => open.push(Open::Bracket(c)),
            ')' | ']' | '}' => {
                let opener = match c {
                    ')' => '(',
                    ']' => '[',
                    _ => '{',
                };
                if open.last() == Some(&Open::Bracket(opener)) {
                    open.pop();
                }
            }
            _ => {}
        }
        i += 1;
    }
    let mut out = source.to_string();
    for o in open.iter().rev() {
        match o {
            Open::Raw(n) if *n >= 3 => out.push_str(&format!("\n{}", "`".repeat(*n))),
            Open::Raw(n) => out.push_str(&"`".repeat(*n)),
            Open::Math => out.push('$'),
            Open::Strong => out.push('*'),
            Open::Emph => out.push('_'),
            Open::Bracket('(') => out.push(')'),
            Open::Bracket('[') => out.push(']'),
            Open::Bracket(_) => out.push('}'),
            Open::Str => out.push('"'),
        }
    }
    out
}

/// The typesetter: a thread of its own, the fonts loaded once. Of the jobs waiting for
/// a reply, only the newest is done.
fn start() -> Sender<Job> {
    let (send, receive) = channel::<Job>();
    std::thread::spawn(move || {
        let mut world = world::Doc::new();
        while let Some(jobs) = next(&receive) {
            for job in jobs {
                let done = world.typeset(&job.source, &job.look);
                let mut state = state();
                state.asked.remove(&job.key);
                if state.done.len() > 500 {
                    state.done.clear();
                }
                state.done.insert(job.key, done);
                DIRTY.store(true, Ordering::Relaxed);
            }
        }
    });
    send
}

/// Everything waiting, the newest for each reply.
fn next(receive: &Receiver<Job>) -> Option<Vec<Job>> {
    let first = receive.recv().ok()?;
    let mut newest: Vec<Job> = vec![first];
    while let Ok(job) = receive.try_recv() {
        match newest.iter_mut().find(|j| j.slot == job.slot) {
            Some(older) => {
                state().asked.remove(&older.key);
                *older = job;
            }
            None => newest.push(job),
        }
    }
    Some(newest)
}

/// Below a page's last baseline, in points: room for descenders, which Typst's height
/// leaves out (it ends at the baseline). Enough for a first-level heading's.
const BELOW: f32 = 7.;

/// What the reply's Typst is set in: pi's look.
fn preamble(look: &Look) -> String {
    let c = |i: usize| format!("rgb(\"#{}\")", look.colors[i]);
    let (fg, muted, heading, link, code, code_bg, border) = (c(0), c(1), c(2), c(3), c(4), c(5), c(6));
    format!(
        "#set page(width: {width}pt, height: auto, margin: (x: 0pt, top: 2pt, bottom: {BELOW}pt), fill: none)\n\
         #set text(font: (\"Helvetica Neue\", \"Libertinus Serif\"), size: {SIZE}pt, fill: {fg})\n\
         #set par(leading: 0.62em, spacing: 1.1em, justify: false)\n\
         #show heading: set text(fill: {heading}, weight: \"semibold\")\n\
         #show heading.where(level: 1): set text(size: 1.3em)\n\
         #show heading.where(level: 2): set text(size: 1.15em)\n\
         #show heading: set block(above: 1.2em, below: 0.7em)\n\
         #show link: set text(fill: {link})\n\
         #show quote: set text(fill: {muted})\n\
         #set raw(theme: \"/pi.tmTheme\")\n\
         #show raw: set text(font: (\"Menlo\", \"DejaVu Sans Mono\"), size: {MONO_SIZE}pt)\n\
         #show raw.where(block: false): it => box(fill: {code_bg}, inset: (x: 3pt), outset: (y: 3pt), radius: 3pt, text(fill: {code}, it))\n\
         {code_block}\n\
         #set table(stroke: 0.5pt + {border}, inset: 7pt)\n\
         #set list(marker: text(fill: {accent})[•])\n\
         #set enum(numbering: n => text(fill: {accent})[#n.])\n",
        width = look.width,
        accent = c(7),
        code_block = if look.bare {
            format!("#set page(margin: (x: 0pt, top: 0pt, bottom: {BELOW}pt))")
        } else {
            format!("#show raw.where(block: true): it => block(width: 100%, fill: {code_bg}, stroke: 0.5pt + {border}, inset: 10pt, radius: 6pt, it)")
        },
    )
}

/// The code's colors, pi's, as the theme Typst highlights raw blocks with.
fn tm_theme(look: &Look) -> String {
    let fg = &look.colors[0];
    let s = &look.colors[8..];
    let rule = |scope: &str, color: &str| {
        format!("<dict><key>scope</key><string>{scope}</string><key>settings</key><dict><key>foreground</key><string>#{color}</string></dict></dict>")
    };
    let rules = [
        rule("comment", &s[0]),
        rule("keyword, storage, keyword.operator.word", &s[1]),
        rule("entity.name.function, support.function, variable.function, meta.function-call.generic", &s[2]),
        rule("string, constant.character.escape", &s[3]),
        rule("constant.numeric, constant.language, constant.character, constant.other", &s[4]),
        rule("entity.name.type, entity.name.class, entity.name.struct, entity.name.enum, support.type, support.class, storage.type", &s[5]),
    ]
    .join("");
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\"><dict><key>name</key><string>pi</string><key>settings</key><array>\
         <dict><key>settings</key><dict><key>foreground</key><string>#{fg}</string></dict></dict>{rules}</array></dict></plist>"
    )
}

/// Typst, set up for one reply at a time: its fonts (the system's Helvetica Neue and
/// Menlo, and Typst's own, for math), and nothing else to read.
mod world {
    use typst::diag::{FileError, FileResult};
    use typst::foundations::{Bytes, Datetime, Duration};
    use typst::layout::{Abs, Frame, FrameItem, Point, Transform};
    use typst::model::Destination;
    use typst::syntax::{FileId, RootedPath, Source, VirtualPath, VirtualRoot};
    use typst::text::{Font, FontBook};
    use typst::utils::LazyHash;
    use typst::{Library, LibraryExt, World};
    use typst_layout::PagedDocument;

    use super::{Glyph, Link, Look, Page, preamble, tm_theme};

    const SYSTEM_FONTS: &[&str] = &["/System/Library/Fonts/HelveticaNeue.ttc", "/System/Library/Fonts/Menlo.ttc"];

    pub struct Doc {
        library: LazyHash<Library>,
        book: LazyHash<FontBook>,
        fonts: Vec<Font>,
        main: Source,
        theme: (FileId, Bytes),
    }

    fn id(path: &str) -> FileId {
        FileId::new(RootedPath::new(VirtualRoot::Project, VirtualPath::new(path).expect("a path")))
    }

    impl Doc {
        pub fn new() -> Self {
            let system = SYSTEM_FONTS.iter().filter_map(|path| std::fs::read(path).ok());
            let fonts: Vec<Font> = typst_assets::fonts().map(|data| data.to_vec()).chain(system).flat_map(|data| Font::iter(Bytes::new(data))).collect();
            let book = FontBook::from_fonts(&fonts);
            Doc {
                library: LazyHash::new(Library::default()),
                book: LazyHash::new(book),
                fonts,
                main: Source::new(id("/main.typ"), String::new()),
                theme: (id("/pi.tmTheme"), Bytes::new(Vec::new())),
            }
        }

        /// `source`, typeset as `look` says, or why not.
        pub fn typeset(&mut self, source: &str, look: &Look) -> Result<Page, String> {
            self.main = Source::new(id("/main.typ"), format!("{}{source}\n", preamble(look)));
            self.theme.1 = Bytes::new(tm_theme(look).into_bytes());
            let compiled = typst::compile::<PagedDocument>(&*self).output;
            let document = compiled.map_err(|errors| errors.iter().map(|e| e.message.to_string()).collect::<Vec<_>>().join("; "))?;
            let page = document.pages().first().ok_or("nothing typeset")?;
            // Zoomed, a point is more pixels; drawn at the screen's resolution.
            let zoom = look.zoom_x100 as f32 / 100.;
            let scale = look.scale_x100 as f32 / 100. * zoom;
            let options = typst_render::RenderOptions { pixel_per_pt: typst::utils::Scalar::new(scale as f64), ..Default::default() };
            let png = typst_render::render(page, &options).encode_png().map_err(|e| e.to_string())?;
            let size = page.frame.size();
            let (mut glyphs, mut links) = (vec![], vec![]);
            walk(&page.frame, Transform::identity(), &mut glyphs, &mut links);
            for g in &mut glyphs {
                (g.x, g.y, g.w, g.h) = (g.x * zoom, g.y * zoom, g.w * zoom, g.h * zoom);
            }
            for l in &mut links {
                (l.x, l.y, l.w, l.h) = (l.x * zoom, l.y * zoom, l.w * zoom, l.h * zoom);
            }
            Ok(Page {
                image: std::sync::Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Png, png)),
                width: size.x.to_pt() as f32 * zoom,
                height: size.y.to_pt() as f32 * zoom,
                glyphs: std::sync::Arc::new(in_reading_order(glyphs)),
                links: std::sync::Arc::new(links),
            })
        }
    }

    /// The glyphs and links in `frame`, placed by `ts`.
    fn walk(frame: &Frame, ts: Transform, glyphs: &mut Vec<Glyph>, links: &mut Vec<Link>) {
        for (at, item) in frame.items() {
            let here = ts.pre_concat(Transform::translate(at.x, at.y));
            match item {
                FrameItem::Group(group) => walk(&group.frame, here.pre_concat(group.transform), glyphs, links),
                FrameItem::Text(text) => {
                    let size = text.size.to_pt();
                    let mut x = 0.;
                    let mut last = None;
                    for glyph in &text.glyphs {
                        let advance = glyph.x_advance.at(text.size).to_pt();
                        let corner = |dx: f64, dy: f64| Point::new(Abs::pt(x + dx), Abs::pt(dy)).transform(here);
                        let (top_left, bottom_right) = (corner(0., -size * 0.8), corner(advance, size * 0.25));
                        // Glyphs of one cluster stand for its text once.
                        let range = glyph.range();
                        let shown = if last == Some(range.clone()) { String::new() } else { text.text.get(range.clone()).unwrap_or_default().to_string() };
                        last = Some(range);
                        glyphs.push(Glyph {
                            x: top_left.x.to_pt() as f32,
                            y: top_left.y.to_pt() as f32,
                            w: (bottom_right.x - top_left.x).to_pt() as f32,
                            h: (bottom_right.y - top_left.y).to_pt() as f32,
                            text: shown,
                            line: 0,
                        });
                        x += advance;
                    }
                }
                FrameItem::Link(Destination::Url(url), size) => {
                    let corner = Point::zero().transform(here);
                    links.push(Link {
                        x: corner.x.to_pt() as f32,
                        y: corner.y.to_pt() as f32,
                        w: size.x.to_pt() as f32,
                        h: size.y.to_pt() as f32,
                        url: url.as_str().to_string(),
                    });
                }
                _ => {}
            }
        }
    }

    /// Glyphs as they're read: line by line, from the left. A glyph's on the line of the
    /// one before if their middles are close; math's raised and lowered bits stay on theirs.
    fn in_reading_order(mut glyphs: Vec<Glyph>) -> Vec<Glyph> {
        glyphs.retain(|g| g.w > 0. || !g.text.is_empty());
        glyphs.sort_by(|a, b| (a.y + a.h / 2.).total_cmp(&(b.y + b.h / 2.)));
        let mut line = 0;
        let mut middle = f32::NEG_INFINITY;
        let mut height: f32 = 0.;
        for g in &mut glyphs {
            let m = g.y + g.h / 2.;
            if m - middle > height.max(g.h) * 0.5 {
                line += 1;
                middle = m;
                height = g.h;
            }
            g.line = line;
        }
        glyphs.sort_by(|a, b| (a.line, a.x).partial_cmp(&(b.line, b.x)).unwrap_or(std::cmp::Ordering::Equal));
        glyphs
    }

    impl World for Doc {
        fn library(&self) -> &LazyHash<Library> {
            &self.library
        }
        fn book(&self) -> &LazyHash<FontBook> {
            &self.book
        }
        fn main(&self) -> FileId {
            self.main.id()
        }
        fn source(&self, id: FileId) -> FileResult<Source> {
            if id == self.main.id() { Ok(self.main.clone()) } else { Err(FileError::NotFound(id.vpath().get_without_slash().into())) }
        }
        fn file(&self, id: FileId) -> FileResult<Bytes> {
            if id == self.theme.0 { Ok(self.theme.1.clone()) } else { self.source(id).map(|s| Bytes::from_string(s.text().to_string())) }
        }
        fn font(&self, index: usize) -> Option<Font> {
            self.fonts.get(index).cloned()
        }
        fn today(&self, _: Option<Duration>) -> Option<Datetime> {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reply_is_typeset_in_pis_look() {
        let t = crate::theme::dark();
        let look = look(600., 2., 1., &t);
        let mut doc = world::Doc::new();
        let source = "= Mean\n\nThe *sample mean* is $overline(x) = 1/n sum_(i=1)^n x_i$, with `xs`:\n\n```rust\nfn mean(xs: &[f64]) -> f64 { xs.iter().sum::<f64>() / xs.len() as f64 }\n```\n\n- one\n- two\n\n#table(columns: 2, [a], [b])\n";
        let page = doc.typeset(source, &look).unwrap();
        assert!((page.width - 600.).abs() < 1. && page.height > 100., "{} x {}", page.width, page.height);
        assert!(doc.typeset("an unclosed $x", &look).is_err());
        let text: String = page.glyphs.iter().filter(|g| g.line == page.glyphs[0].line).map(|g| g.text.as_str()).collect();
        assert_eq!(text, "Mean", "the heading's glyphs, in order");
        let linked = doc.typeset("see #link(\"https://typst.app\")[Typst]", &look).unwrap();
        assert_eq!(linked.links.iter().map(|l| l.url.as_str()).collect::<Vec<_>>(), ["https://typst.app"]);
    }

    #[test]
    fn code_is_typeset_bare_and_its_text_kept() {
        let theme = crate::theme::dark();
        let mut doc = world::Doc::new();
        let look = Look { bare: true, ..look(800., 1., 1., &theme) };
        let command = "cargo test -p \"tau\" 2>&1 | grep -E 'ok|\\d+' # and \\ more\nls\tx";
        let page = doc.typeset(&code_source(command, Some("bash"), theme.accent), &look).unwrap();
        let lines: Vec<String> = (1..=2).map(|n| page.glyphs.iter().filter(|g| g.line == n).map(|g| g.text.as_str()).collect()).collect();
        assert_eq!(lines, ["cargo test -p \"tau\" 2>&1 | grep -E 'ok|\\d+' # and \\ more", "ls    x"]);
        assert!(page.height < 40., "two lines, no box around them: {}", page.height);
        assert!(doc.typeset(&code_source("plain #text $ [", None, theme.dim), &look).is_ok(), "markup in it is only text");
    }

    /// A page ends below its last line's descenders, not at its baseline.
    #[test]
    fn the_bottoms_of_letters_are_on_the_page() {
        let theme = crate::theme::dark();
        let mut doc = world::Doc::new();
        let reply = look(600., 2., 1., &theme);
        let bare = Look { bare: true, ..reply.clone() };
        let pages = [
            ("text", doc.typeset("bundled plugins on top, _gently_", &reply)),
            ("heading", doc.typeset("= Typography", &reply)),
            ("list", doc.typeset("- jumpy", &reply)),
            ("inline code", doc.typeset("see `typeset.rs`", &reply)),
            ("tool", doc.typeset(&code_source("grep -rn typography", Some("bash"), theme.accent), &bare)),
            ("output", doc.typeset(&code_source("a\npygmy_jq", None, theme.dim), &bare)),
        ];
        for (what, page) in pages {
            let page = page.unwrap();
            let lowest = page.glyphs.iter().map(|g| g.y + g.h).fold(0., f32::max);
            assert!(lowest <= page.height, "{what}: glyphs reach {lowest}, the page {}", page.height);
        }
    }

    #[test]
    fn blocks_are_between_blank_lines_and_fences_are_whole() {
        let source = "= Mean\n\nOne\ntwo\n\n\n```py\na = 1\n\nb = 2\n```\nafter\n\nlast";
        let texts: Vec<&str> = blocks(source).into_iter().map(|r| &source[r]).collect();
        assert_eq!(texts, ["= Mean", "One\ntwo", "```py\na = 1\n\nb = 2\n```\nafter", "last"]);
    }

    #[test]
    fn what_is_open_is_closed_while_it_streams() {
        assert_eq!(repair("The *mean is $x_i"), "The *mean is $x_i$*");
        assert_eq!(repair("```rust\nfn a() {"), "```rust\nfn a() {\n```");
        assert_eq!(repair("#table(columns: 2, [a], [b"), "#table(columns: 2, [a], [b])");
        assert_eq!(repair("#link(\"https://ty"), "#link(\"https://ty\")");
        assert_eq!(repair("done: `x` and $y$ and *z*"), "done: `x` and $y$ and *z*");
        let mut doc = world::Doc::new();
        let look = look(500., 1., 1., &crate::theme::dark());
        for cut in ["= Mean\n\nThe *sample", "$ sum_(i=1", "```rust\nfn mean(xs: &[f64]", "#table(columns: 2, [a], [b"] {
            assert!(doc.typeset(&repair(cut), &look).is_ok(), "{cut:?} repaired: {:?}", repair(cut));
        }
    }

    #[test]
    fn the_theme_is_a_tm_theme() {
        let theme = tm_theme(&look(600., 2., 1., &crate::theme::dark()));
        assert!(theme.contains("<string>comment</string>") && theme.matches("<dict><key>scope</key>").count() == 6);
    }
}
