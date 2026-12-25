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
//! and its links clicked.

pub mod syntax;
mod packages;

use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use std::collections::{HashMap, VecDeque};
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::any::Any;
use std::sync::{Arc, Mutex, OnceLock};

pub type Picture = Arc<dyn Any + Send + Sync>;

pub struct Pixels {
    pub bgra: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Copy)]
pub struct Hooks {
    pub picture: fn(Pixels) -> Picture,
    pub seen: fn(&[Link]),
}

static HOOKS: OnceLock<Hooks> = OnceLock::new();

pub fn init(hooks: Hooks) {
    HOOKS.set(hooks).ok();
}

fn hooks() -> Hooks {
    *HOOKS.get_or_init(|| Hooks { picture: |pixels| Arc::new(pixels), seen: |_| {} })
}

pub const WORD: &str = "tau-word:";

/// The reply's text size, in points (shown a point to a pixel).
const SIZE: f32 = tau_protocol::size::BODY as f32;
const MONO_SIZE: f32 = tau_protocol::size::SMALL as f32;
/// How tall a strip of a page's pixels is at most: a GPU's textures are 8192 high, or 16384.
const STRIP: u32 = 4096;

/// A block typeset: the picture, its size in (logical) pixels, and where its glyphs
/// and links are.
#[derive(Clone)]
pub struct Page {
    /// Its pixels, top to bottom, in strips a texture can hold, each as tall as it says.
    pub images: Arc<Vec<(Picture, f32)>>,
    pub width: f32,
    pub height: f32,
    pub zoom_x100: u32,
    pub glyphs: Arc<Vec<Glyph>>,
    pub links: Arc<Vec<Link>>,
    /// How far down its first line's baseline is, if it marked it.
    pub baseline: Option<f32>,
}

/// Put after inline math, unseen and taking no room, to find its baseline by.
const BASELINE: &str = "tauBaselineMark";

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
    Waiting(String),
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
    /// Math in an editor: its text size, in hundredths of a point, on a page as small as it is.
    math: u32,
}

struct Job {
    key: u64,
    slot: String,
    source: String,
    look: Look,
    root: Option<std::path::PathBuf>,
}

#[derive(Default)]
struct State {
    done: HashMap<u64, Result<Page, String>>,
    /// Each reply's last picture.
    last: HashMap<String, Page>,
    asked: HashMap<u64, ()>,
    current: HashMap<String, u64>,
    parsed: HashMap<String, (String, Vec<std::ops::Range<usize>>)>,
    send: Option<Sender<Job>>,
    /// Math typeset for an editor, oldest first: only the newest MATHS are kept.
    maths: VecDeque<u64>,
    /// Every picture made, till the GPU's copy of it is let go.
    drawn: Vec<Picture>,
}

const MATHS: usize = 1024;

/// The pictures nothing holds any more but this: their copies on the GPU are to be let go
/// (`Window::drop_image`), or they'd stay there as long as tau runs.
pub fn unused() -> Vec<Picture> {
    let mut state = state();
    let (unused, kept) = std::mem::take(&mut state.drawn).into_iter().partition(|image| Arc::strong_count(image) == 1);
    state.drawn = kept;
    unused
}

static STATE: OnceLock<Mutex<State>> = OnceLock::new();
static DIRTY: AtomicBool = AtomicBool::new(false);
static WAKE: Mutex<Option<UnboundedSender<()>>> = Mutex::new(None);

thread_local! {
    static PENDING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub fn ready() -> UnboundedReceiver<()> {
    let (send, receive) = unbounded();
    *WAKE.lock().unwrap_or_else(|e| e.into_inner()) = Some(send);
    DIRTY.store(false, Ordering::Relaxed);
    receive
}

pub fn take_pending() -> bool {
    PENDING.replace(false)
}

fn state() -> std::sync::MutexGuard<'static, State> {
    STATE.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner())
}

/// Whether something's been typeset since this was last asked: the windows should redraw.
pub fn take_dirty() -> bool {
    DIRTY.swap(false, Ordering::Relaxed)
}

fn look(width: f32, scale: f32, zoom: f32, colors: &[String]) -> Look {
    let colors = colors.to_vec();
    Look {
        width: (width / zoom).max(100.).round() as u32,
        zoom_x100: (zoom * 100.).round() as u32,
        scale_x100: (scale * 100.).round() as u32,
        colors,
        bare: false,
        math: 0,
    }
}

/// Reply `slot`'s `source` (`streaming`: still coming), typeset a block at a time,
/// `width` pixels wide at `scale` pixels to a pixel and `zoom`ed, in `t`'s colors.
pub fn reply(slot: &str, source: &str, streaming: bool, width: f32, scale: f32, zoom: f32, colors: &[String]) -> Vec<Shown> {
    let look = look(width, scale, zoom, colors);
    let mut state = state();
    let blocks = match state.parsed.get(slot) {
        Some((parsed, blocks)) if parsed == source => blocks.clone(),
        _ => {
            let blocks = blocks(source);
            state.parsed.insert(slot.to_string(), (source.to_string(), blocks.clone()));
            blocks
        }
    };
    let count = blocks.len();
    let mut shown = vec![];
    let texts: Vec<&str> = blocks.into_iter().map(|block| &source[block]).collect();
    for (i, ((text, imports), start)) in texts.iter().zip(imported(&texts)).zip(numbered(&texts)).enumerate() {
        // The block being written: what's open in it, closed for now.
        let writing = streaming && i + 1 == count;
        let text = &headings(text);
        let typst = if writing { repair(text) } else { text.to_string() };
        shown.push(piece(&mut state, format!("{slot}-{i}"), format!("{imports}{start}{typst}"), text, writing, &look));
    }
    shown
}

pub fn headings(text: &str) -> String {
    let mut fenced = false;
    text.split_inclusive('\n')
        .map(|line| {
            if line.trim_start().starts_with("```") {
                fenced = !fenced;
            }
            let hashes = line.len() - line.trim_start_matches('#').len();
            let rest = &line[hashes..];
            match !fenced && (1..=6).contains(&hashes) && rest.starts_with(' ') && !rest.trim().is_empty() {
                true => format!("{}{rest}", "=".repeat(hashes)),
                false => line.to_string(),
            }
        })
        .collect()
}

fn numbered(texts: &[&str]) -> Vec<String> {
    let item = |line: &str| -> Option<Option<usize>> {
        if line.starts_with("+ ") || line == "+" {
            return Some(None);
        }
        let digits = line.len() - line.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        (digits > 0 && line[digits..].starts_with(". ")).then(|| line[..digits].parse().ok())
    };
    let mut count = 0;
    texts
        .iter()
        .map(|text| {
            let first = text.lines().next().unwrap_or("");
            let goes_on = item(first).is_some() || first.starts_with([' ', '\t']);
            if !goes_on {
                count = 0;
            }
            let before = if count > 0 && item(first) == Some(None) { format!("#set enum(start: {})\n", count + 1) } else { String::new() };
            for line in text.lines() {
                match item(line) {
                    Some(Some(n)) => count = n,
                    Some(None) => count += 1,
                    None if !line.starts_with([' ', '\t']) && !line.trim().is_empty() => count = 0,
                    None => {}
                }
            }
            before
        })
        .collect()
}

/// What the blocks before each import, which it has too: a package's, say, for a figure.
fn imported(texts: &[&str]) -> Vec<String> {
    let mut imports = String::new();
    texts
        .iter()
        .map(|text| {
            let before = imports.clone();
            for line in text.lines().filter(|line| line.starts_with("#import ")) {
                imports.push_str(line);
                imports.push('\n');
            }
            before
        })
        .collect()
}

/// `source`, typeset whole, as one page with no margin (a tool's command, say): `width` pixels
/// wide in `window`, at its zoom, and kept as `slot`.
pub fn whole(slot: &str, source: &str, width: f32, scale: f32, zoom: f32, colors: &[String]) -> Shown {
    let look = Look { bare: true, ..look(width, scale, zoom, colors) };
    piece(&mut state(), slot.to_string(), source.to_string(), source, false, &look)
}

/// Piece `name` (`typst`, from `text`; `writing`: still coming), as it's been typeset,
/// or asked to be.
fn piece(state: &mut State, name: String, typst: String, text: &str, writing: bool, look: &Look) -> Shown {
    let key = {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (&typst, look).hash(&mut h);
        h.finish()
    };
    let last = state.last.get(&name).cloned().map(|mut page| {
        let ratio = look.zoom_x100 as f32 / page.zoom_x100 as f32;
        (page.width, page.height) = (page.width * ratio, page.height * ratio);
        page
    });
    match state.done.get(&key).cloned() {
        Some(Ok(page)) => {
            state.last.insert(name, page.clone());
            Shown::Page(page)
        }
        // Half-written, it may not compile yet: what was, or the text.
        Some(Err(_)) if writing => last.map_or_else(|| Shown::Plain(text.to_string()), Shown::Page),
        Some(Err(why)) => Shown::Failed(text.to_string(), why),
        None => {
            PENDING.set(true);
            if state.asked.insert(key, ()).is_none() {
                let job = Job { key, slot: name, source: typst, look: look.clone(), root: None };
                state.send.get_or_insert_with(start).send(job).ok();
            }
            last.map_or_else(|| if writing { Shown::Plain(text.to_string()) } else { Shown::Waiting(text.to_string()) }, Shown::Page)
        }
    }
}

/// Where `source`'s blocks are: what's between blank lines, but a code fence whole, and
/// so is anything else Typst reads as one (a `#quote[…]` of two paragraphs, say).
pub fn blocks(source: &str) -> Vec<std::ops::Range<usize>> {
    // What Typst reads as whole. Not what's broken: an unclosed `$` would take the rest with it.
    let mut end = 0;
    let whole: Vec<std::ops::Range<usize>> = typst::syntax::parse(source)
        .children()
        .filter_map(|node| {
            let from = end;
            end += node.len();
            (!node.diagnosis().errors).then_some(from..end)
        })
        // The blank lines between paragraphs are nodes themselves: those are where to cut.
        .filter(|r| !source[r.clone()].trim().is_empty())
        .collect();
    let mut out = vec![];
    let (mut start, mut fence, mut at) = (None::<usize>, false, 0);
    for line in source.split_inclusive('\n') {
        let blank = line.trim().is_empty();
        if line.trim_start().starts_with("```") {
            fence = !fence;
        }
        let inside = whole.iter().any(|r| r.start < at && at + line.len() < r.end);
        match (blank && !fence && !inside, start) {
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
        let wake = || {
            if !DIRTY.swap(true, Ordering::Relaxed)
                && let Some(wake) = WAKE.lock().unwrap_or_else(|e| e.into_inner()).as_ref()
            {
                wake.unbounded_send(()).ok();
            }
        };
        while let Some(jobs) = next(&receive) {
            let mut woken = std::time::Instant::now();
            for job in jobs.into_iter().rev() {
                let done = world.typeset_in(&job.source, &job.look, job.root.clone());
                let mut state = state();
                if let Ok(page) = &done {
                    state.drawn.extend(page.images.iter().map(|(image, _)| image.clone()));
                }
                state.asked.remove(&job.key);
                if job.slot.starts_with("math-") {
                    state.maths.push_back(job.key);
                    while state.maths.len() > MATHS {
                        let Some(oldest) = state.maths.pop_front() else { break };
                        state.done.remove(&oldest);
                        state.current.remove(&format!("math-{oldest}"));
                    }
                }
                if let Some(old) = state.current.insert(job.slot, job.key)
                    && old != job.key
                {
                    state.done.remove(&old);
                }
                state.done.insert(job.key, done);
                drop(state);
                if woken.elapsed() > std::time::Duration::from_millis(120) {
                    wake();
                    woken = std::time::Instant::now();
                }
            }
            wake();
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

/// `source` (`$x^2$`, say) as it'll look in an editor: `size` pixels in `color`, at `scale`
/// pixels to a pixel; none till it's typeset, or if it can't be.
pub fn math(source: &str, root: Option<&str>, size: f32, color: &str, scale: f32, colors: &[String]) -> Option<Page> {
    let mut look = look(100., scale, 1., colors);
    look.colors[0] = color.to_string();
    look.math = (size * 100.).round() as u32;
    let mut state = state();
    let key = {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (source, root, &look).hash(&mut h);
        h.finish()
    };
    match state.done.get(&key) {
        Some(Ok(page)) => Some(page.clone()),
        Some(Err(_)) => None,
        None => {
            if state.asked.insert(key, ()).is_none() {
                let display = source.strip_prefix('$').and_then(|inner| inner.strip_suffix('$')).is_some_and(|inner| inner.starts_with(char::is_whitespace) && inner.ends_with(char::is_whitespace));
                let source = match display || !source.starts_with('$') {
                    true => source.to_string(),
                    false => format!("{source}#box(width: 0pt, text(fill: rgb(0, 0, 0, 0))[{BASELINE}])"),
                };
                let job = Job { key, slot: format!("math-{key}"), source, look, root: root.map(Into::into) };
                state.send.get_or_insert_with(start).send(job).ok();
            }
            None
        }
    }
}

type Offered = Option<(usize, Vec<tau_protocol::Completion>)>;

enum Work {
    Check(Box<dyn FnOnce(Vec<tau_protocol::Problem>) + Send>),
    Complete(usize, Box<dyn FnOnce(Offered) + Send>),
}

struct Asked {
    key: u64,
    source: String,
    root: Option<std::path::PathBuf>,
    work: Work,
}

/// What Typst finds wrong in `source`, in the background: told to `done`, unless a newer one of
/// the same `key` is asked before it's begun.
pub fn check(key: u64, source: String, root: Option<std::path::PathBuf>, done: impl FnOnce(Vec<tau_protocol::Problem>) + Send + 'static) {
    checker(Asked { key, source, root, work: Work::Check(Box::new(done)) });
}

/// What Typst's language support offers to finish what's typed at `at` in `source`, in the
/// background: told to `done`, unless a newer one of the same `key` is asked before it's begun.
pub fn complete(key: u64, source: String, at: usize, root: Option<std::path::PathBuf>, done: impl FnOnce(Offered) + Send + 'static) {
    checker(Asked { key, source, root, work: Work::Complete(at, Box::new(done)) });
}

fn checker(asked: Asked) {
    static CHECKER: OnceLock<Mutex<Sender<Asked>>> = OnceLock::new();
    let checker = CHECKER.get_or_init(|| {
        let (send, receive) = channel::<Asked>();
        std::thread::spawn(move || {
            let mut world = world::Doc::new();
            let mut compiled: HashMap<u64, typst_layout::PagedDocument> = HashMap::new();
            let mut waiting: VecDeque<Asked> = VecDeque::new();
            let same = |a: &Asked, b: &Asked| a.key == b.key && matches!((&a.work, &b.work), (Work::Check(_), Work::Check(_)) | (Work::Complete(..), Work::Complete(..)));
            loop {
                if waiting.is_empty() {
                    let Ok(asked) = receive.recv() else { return };
                    waiting.push_back(asked);
                }
                while let Ok(newer) = receive.try_recv() {
                    match waiting.iter_mut().find(|asked| same(asked, &newer)) {
                        Some(older) => *older = newer,
                        None => waiting.push_back(newer),
                    }
                }
                let next = waiting.iter().position(|asked| matches!(asked.work, Work::Complete(..))).unwrap_or(0);
                let Some(Asked { key, source, root, work }) = waiting.remove(next) else { continue };
                match work {
                    Work::Check(done) => {
                        let (problems, document) = world.check(&source, root);
                        if let Some(document) = document {
                            compiled.insert(key, document);
                        }
                        done(problems);
                    }
                    Work::Complete(at, done) => done(world.complete(&source, at, root, compiled.get(&key))),
                }
            }
        });
        Mutex::new(send)
    });
    checker.lock().unwrap_or_else(|e| e.into_inner()).send(asked).ok();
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
         #set enum(numbering: n => text(fill: {accent})[#n.])\n\
         #let tau-theme = (foreground: {fg}, muted: {muted}, dim: {dim}, accent: {accent}, danger: {danger}, warning: {warning}, \
         success: {success}, link: {link}, border: {border}, background: {background}, surface: {surface}, user: {user}, \
         pending: {pending}, passed: {passed}, failed: {failed})\n",
        width = look.width,
        accent = c(7),
        warning = c(10),
        success = c(12),
        dim = c(14),
        danger = c(15),
        background = c(16),
        surface = c(17),
        user = c(18),
        pending = c(19),
        passed = c(20),
        failed = c(21),
        code_block = if look.math > 0 {
            format!(
                "#set page(width: auto, height: auto, margin: (x: 1pt, y: 2pt), fill: none)\n#set text(size: {}pt, top-edge: \"ascender\", bottom-edge: \"descender\")",
                look.math as f32 / 100.
            )
        } else if look.bare {
            format!("#set page(margin: (x: 0pt, top: 0pt, bottom: {BELOW}pt))")
        } else {
            format!(
                "#show raw.where(block: true): it => block(width: 100%, fill: {code_bg}, stroke: 0.5pt + {border}, inset: 10pt, radius: 6pt, it)\n\
                 #show raw: it => {{ show raw.line: line => link(\"{word}\" + if it.lang == none {{ \"\" }} else {{ it.lang }}, line); \
                 show link: set text(fill: if it.block {{ {fg} }} else {{ {code} }}); it }}",
                word = WORD,
            )
        },
    )
}

/// The code's colors, pi's, as the theme Typst highlights raw blocks with.
fn tm_theme(look: &Look) -> String {
    let fg = &look.colors[0];
    let s = &look.colors[8..14];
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
/// Menlo, and Typst's own, for math), Typst's packages, and pictures; a document checked from
/// its folder reads what's in it too.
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

    /// Typst's memos of what it's computed, kept for this many compiles unused: left alone, they're
    /// never let go, and every version of a reply as it comes in adds its own.
    const EVICT: usize = 30;

    use super::{BELOW, Glyph, Link, Look, Page, preamble, tm_theme};

    const SYSTEM_FONTS: &[&str] = &["/System/Library/Fonts/HelveticaNeue.ttc", "/System/Library/Fonts/Menlo.ttc"];

    pub struct Doc {
        library: LazyHash<Library>,
        book: LazyHash<FontBook>,
        fonts: Vec<Font>,
        main: Source,
        theme: (FileId, Bytes),
        /// The project what's checked is in, if it's in one.
        root: Option<std::path::PathBuf>,
        /// Where in `root` what's checked is.
        here: String,
        /// The packages' sources, parsed once: they don't change.
        parsed: std::sync::Mutex<std::collections::HashMap<FileId, Source>>,
    }

    fn project(folder: Option<std::path::PathBuf>) -> (Option<std::path::PathBuf>, String) {
        let Some(folder) = folder else { return (None, "/main.typ".into()) };
        let root = folder.ancestors().find(|dir| dir.join("typst.toml").is_file() || dir.join(".git").exists()).unwrap_or(&folder).to_path_buf();
        let inside = folder.strip_prefix(&root).ok().and_then(|p| p.to_str()).unwrap_or("");
        let here = if inside.is_empty() { "/main.typ".to_string() } else { format!("/{inside}/main.typ") };
        (Some(root), here)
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
                root: None,
                here: "/main.typ".into(),
                parsed: Default::default(),
            }
        }

        /// What Typst finds wrong in `source`, compiled as it is, in `root` if it's given one;
        /// and the document, if it compiled.
        pub fn check(&mut self, source: &str, root: Option<std::path::PathBuf>) -> (Vec<tau_protocol::Problem>, Option<PagedDocument>) {
            (self.root, self.here) = project(root);
            self.main = Source::new(id(&self.here), source.to_string());
            let compiled = typst::compile::<PagedDocument>(&*self);
            typst::comemo::evict(EVICT);
            let (document, errors) = match compiled.output {
                Ok(document) => (Some(document), Default::default()),
                Err(errors) => (None, errors),
            };
            let all = errors.iter().map(|e| (e, true)).chain(compiled.warnings.iter().map(|w| (w, false)));
            let main = self.main.id();
            let problems = all
                .filter_map(|(found, error)| {
                    // What's wrong in a file it imports is where that's imported.
                    let span = std::iter::once(found.span).chain(found.trace.iter().map(|point| typst::syntax::DiagSpan::from(point.span))).find(|span| span.id() == Some(main))?;
                    let range = typst::WorldExt::range(&*self, span)?;
                    Some(tau_protocol::Problem { from: range.start, to: range.end, message: found.message.to_string(), error })
                })
                .collect();
            (problems, document)
        }

        /// What Typst's language support offers to finish what's typed at `at` in `source`, in
        /// `root` if it's given one; `compiled`, the document as it last compiled, adds its labels.
        pub fn complete(&mut self, source: &str, at: usize, root: Option<std::path::PathBuf>, compiled: Option<&PagedDocument>) -> Option<(usize, Vec<tau_protocol::Completion>)> {
            (self.root, self.here) = project(root);
            self.main = Source::new(id(&self.here), source.to_string());
            let at = at.min(source.len());
            let (from, offered) = typst_ide::autocomplete(&*self, compiled, &self.main, at, false)?;
            let choices = offered
                .into_iter()
                .map(|completion| tau_protocol::Completion {
                    apply: completion.apply.as_deref().unwrap_or(&completion.label).to_string(),
                    label: completion.label.to_string(),
                    detail: completion.detail.map(|detail| detail.to_string()).unwrap_or_default(),
                    kind: serde_json::to_value(&completion.kind).ok().and_then(|kind| kind.as_str().map(str::to_string)).unwrap_or_default(),
                })
                .collect();
            Some((from, choices))
        }

        pub fn typeset_in(&mut self, source: &str, look: &Look, root: Option<std::path::PathBuf>) -> Result<Page, String> {
            (self.root, self.here) = project(root);
            let page = self.typeset(source, look);
            (self.root, self.here) = (None, "/main.typ".into());
            page
        }

        /// `source`, typeset as `look` says, or why not.
        pub fn typeset(&mut self, source: &str, look: &Look) -> Result<Page, String> {
            let document = self.laid_out(source, look)?;
            let page = document.pages().first().ok_or("nothing typeset")?;
            // Zoomed, a point is more pixels; drawn at the screen's resolution.
            let zoom = look.zoom_x100 as f32 / 100.;
            let scale = look.scale_x100 as f32 / 100. * zoom;
            let options = typst_render::RenderOptions { pixel_per_pt: typst::utils::Scalar::new(scale as f64), ..Default::default() };
            let drawn = typst_render::render(page, &options);
            let mut pixels = Vec::with_capacity(drawn.data().len());
            for pixel in drawn.pixels() {
                let color = pixel.demultiply();
                pixels.extend([color.blue(), color.green(), color.red(), color.alpha()]);
            }
            let (width, height) = (drawn.width(), drawn.height());
            let row = width as usize * 4;
            let mut images = vec![];
            for top in (0..height).step_by(super::STRIP as usize) {
                let rows = super::STRIP.min(height - top);
                let strip = pixels[top as usize * row..(top + rows) as usize * row].to_vec();
                images.push(((super::hooks().picture)(super::Pixels { bgra: strip, width, height: rows }), rows as f32 * zoom / scale));
            }
            let size = page.frame.size();
            let (mut glyphs, mut links, mut baseline) = (vec![], vec![], None);
            walk(&page.frame, Transform::identity(), &mut glyphs, &mut links, &mut baseline);
            (super::hooks().seen)(&links);
            for g in &mut glyphs {
                (g.x, g.y, g.w, g.h) = (g.x * zoom, g.y * zoom, g.w * zoom, g.h * zoom);
            }
            for l in &mut links {
                (l.x, l.y, l.w, l.h) = (l.x * zoom, l.y * zoom, l.w * zoom, l.h * zoom);
            }
            Ok(Page {
                images: std::sync::Arc::new(images),
                width: size.x.to_pt() as f32 * zoom,
                height: size.y.to_pt() as f32 * zoom,
                zoom_x100: (zoom * 100.).round() as u32,
                glyphs: std::sync::Arc::new(in_reading_order(glyphs)),
                links: std::sync::Arc::new(links),
                baseline: baseline.map(|y: f64| y as f32 * zoom),
            })
        }
    }

    impl Doc {
        /// `source` laid out: with more room above or below, if what's in it reaches past
        /// its page (tall math on the first line, say), so none of it is cut off.
        pub(super) fn laid_out(&mut self, source: &str, look: &Look) -> Result<PagedDocument, String> {
            self.theme.1 = Bytes::new(tm_theme(look).into_bytes());
            let document = self.compile(&format!("{}{source}\n", preamble(look)))?;
            let (above, below) = spill(&document);
            if above < 0.25 && below < 0.25 {
                return Ok(document);
            }
            let (top, under) = (if look.bare { 0. } else { 2. }, BELOW as f64);
            let roomier = match look.math > 0 {
                true => format!("#set page(margin: (x: 1pt, top: {}pt, bottom: {}pt))\n", 2. + above + 0.5, 2. + below + 0.5),
                false => format!("#set page(margin: (x: 0pt, top: {}pt, bottom: {}pt))\n", top + above + 0.5, under + below + 0.5),
            };
            self.compile(&format!("{}{roomier}{source}\n", preamble(look)))
        }

        pub(super) fn compile(&mut self, main: &str) -> Result<PagedDocument, String> {
            self.main = Source::new(id(&self.here), main.to_string());
            let compiled = typst::compile::<PagedDocument>(&*self).output;
            typst::comemo::evict(EVICT);
            compiled.map_err(|errors| errors.iter().map(|e| e.message.to_string()).collect::<Vec<_>>().join("; "))
        }
    }

    /// How far what's on the first page reaches past its top and its bottom, in points.
    pub(super) fn spill(document: &PagedDocument) -> (f64, f64) {
        let Some(page) = document.pages().first() else { return (0., 0.) };
        let height = page.frame.size().y.to_pt();
        let (mut top, mut bottom) = (0f64, height);
        ink(&page.frame, Transform::identity(), &mut top, &mut bottom);
        ((-top).max(0.), (bottom - height).max(0.))
    }

    /// How far the text in `frame`, placed by `ts`, reaches up and down: `top` and `bottom`
    /// taken as far as it goes past them.
    fn ink(frame: &Frame, ts: Transform, top: &mut f64, bottom: &mut f64) {
        for (at, item) in frame.items() {
            let here = ts.pre_concat(Transform::translate(at.x, at.y));
            match item {
                FrameItem::Group(group) => ink(&group.frame, here.pre_concat(group.transform), top, bottom),
                FrameItem::Text(text) => {
                    let bbox = text.bbox();
                    for corner in [bbox.min, bbox.max] {
                        let y = corner.transform(here).y.to_pt();
                        if y.is_finite() {
                            (*top, *bottom) = (top.min(y), bottom.max(y));
                        }
                    }
                }
                _ => {}
            }
        }
    }

    /// The glyphs and links in `frame`, placed by `ts`.
    fn walk(frame: &Frame, ts: Transform, glyphs: &mut Vec<Glyph>, links: &mut Vec<Link>, baseline: &mut Option<f64>) {
        for (at, item) in frame.items() {
            let here = ts.pre_concat(Transform::translate(at.x, at.y));
            match item {
                FrameItem::Group(group) => walk(&group.frame, here.pre_concat(group.transform), glyphs, links, baseline),
                FrameItem::Text(text) if text.text.as_str() == super::BASELINE => {
                    baseline.get_or_insert(Point::zero().transform(here).y.to_pt());
                }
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

    const PICTURES: &[&str] = &["png", "jpg", "jpeg", "gif", "svg", "webp"];
    const MAX_PICTURE: u64 = 20 << 20;

    fn picture(path: &str) -> Option<Vec<u8>> {
        let home = std::env::home_dir();
        let candidates = match path.strip_prefix("~/") {
            Some(rest) => vec![home?.join(rest)],
            None => std::iter::once(std::path::Path::new("/").join(path)).chain(home.map(|home| home.join(path))).collect(),
        };
        let found = candidates.into_iter().find(|file| file.is_file())?;
        let kind = found.extension()?.to_str()?.to_ascii_lowercase();
        let small = found.metadata().ok()?.len() <= MAX_PICTURE;
        (PICTURES.contains(&kind.as_str()) && small).then(|| std::fs::read(found).ok()).flatten()
    }

    impl typst_ide::IdeWorld for Doc {
        fn upcast(&self) -> &dyn World {
            self
        }

        fn files(&self) -> Vec<FileId> {
            let Some(root) = &self.root else { return vec![] };
            let mut found = vec![];
            let mut folders = vec![(root.clone(), 0)];
            while let Some((folder, depth)) = folders.pop() {
                let Ok(entries) = std::fs::read_dir(&folder) else { continue };
                for entry in entries.flatten() {
                    let path = entry.path();
                    let name = entry.file_name().to_string_lossy().to_string();
                    if name.starts_with('.') || matches!(name.as_str(), "target" | "node_modules") {
                        continue;
                    }
                    if path.is_dir() {
                        if depth < 3 {
                            folders.push((path, depth + 1));
                        }
                    } else if let Ok(relative) = path.strip_prefix(root)
                        && let Some(relative) = relative.to_str()
                        && let Ok(vpath) = VirtualPath::new(format!("/{relative}"))
                    {
                        found.push(FileId::new(RootedPath::new(VirtualRoot::Project, vpath)));
                    }
                    if found.len() >= 1000 {
                        return found;
                    }
                }
            }
            found
        }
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
            if id == self.main.id() {
                return Ok(self.main.clone());
            }
            let package = matches!(id.root(), VirtualRoot::Package(_));
            if package && let Some(parsed) = self.parsed.lock().unwrap_or_else(|e| e.into_inner()).get(&id) {
                return Ok(parsed.clone());
            }
            let not_found = || FileError::NotFound(id.vpath().get_without_slash().into());
            if !package && self.root.is_none() {
                return Err(not_found());
            }
            let text = String::from_utf8(self.file(id)?.to_vec()).map_err(|_| FileError::InvalidUtf8)?;
            let source = Source::new(id, text);
            if package {
                self.parsed.lock().unwrap_or_else(|e| e.into_inner()).insert(id, source.clone());
            }
            Ok(source)
        }
        fn file(&self, id: FileId) -> FileResult<Bytes> {
            let path = id.vpath();
            if id == self.theme.0 {
                Ok(self.theme.1.clone())
            } else if id == self.main.id() {
                Ok(Bytes::from_string(self.main.text().to_string()))
            } else if let VirtualRoot::Package(spec) = id.root() {
                crate::packages::file(spec, path)
            } else if let Some(root) = &self.root {
                let file = path.realize(root).map_err(FileError::Realize)?;
                std::fs::read(&file).map(Bytes::new).map_err(|e| FileError::from_io(e, &file))
            } else {
                picture(path.get_without_slash()).map(Bytes::new).ok_or_else(|| FileError::NotFound(path.get_without_slash().into()))
            }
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

    fn palette() -> Vec<String> {
        let ours = ["dee0e1", "9da5a9", "dee0e1", "6aadd0", "a798d7", "282c34", "768186", "a798d7"];
        let syntax = ["9da5a9", "6aadd0", "cd9a1f", "de8d59", "62b88b", "a798d7"];
        let theirs = ["7e888e", "eb7f80", "21252c", "282c34", "213b49", "34383a", "224230", "5d2629"];
        ours.into_iter().chain(syntax).chain(theirs).map(String::from).collect()
    }

    #[test]
    fn a_reply_is_typeset_in_pis_look() {
        let t = palette();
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
    fn code_lines_linked_to_their_file_keep_their_links_and_text() {
        let theme = palette();
        let mut doc = world::Doc::new();
        let look = Look { bare: true, ..look(800., 1., 1., &theme) };
        let source = "#let file = \"/p/a.rs\"\n\
            #let at(n, line) = if n == none { line } else { link(\"tau-code:\" + str(n) + \":\" + file, line) }\n\
            #show link: set text(fill: tau-theme.foreground)\n\
            #show raw.where(block: true): it => grid(columns: (auto, 1fr), column-gutter: 0.9em, \
            ..it.lines.map(line => (str(6 + line.number), at(6 + line.number, line))).flatten())\n\
            #raw(block: true, lang: \"rs\", \"fn f() {\\n    g(1)\\n}\")";
        let page = doc.typeset(source, &look).unwrap();
        let mut urls: Vec<&str> = page.links.iter().map(|l| l.url.as_str()).collect();
        urls.dedup();
        assert_eq!(urls, ["tau-code:7:/p/a.rs", "tau-code:8:/p/a.rs", "tau-code:9:/p/a.rs"]);
        let second: String = page.glyphs.iter().filter(|g| g.line == 2).map(|g| g.text.as_str()).collect();
        assert_eq!(second, "8    g(1)");
        let g = page.glyphs.iter().find(|g| g.text == "g").unwrap();
        let start = page.links.iter().filter(|l| l.url == "tau-code:8:/p/a.rs").map(|l| l.x).fold(f32::MAX, f32::min);
        assert_eq!(((g.x - start) / g.w).round(), 4.);
    }

    #[test]
    fn code_in_a_reply_is_linked_by_its_language_and_keeps_its_text() {
        let theme = palette();
        let mut doc = world::Doc::new();
        let look = look(800., 1., 1., &theme);
        let page = doc.typeset("Call `parse` here:\n\n```rust\nlet x = parse(s);\n```", &look).unwrap();
        let mut urls: Vec<&str> = page.links.iter().map(|l| l.url.as_str()).collect();
        urls.dedup();
        assert_eq!(urls, ["tau-word:", "tau-word:rust"]);
        let text: String = page.glyphs.iter().map(|g| g.text.as_str()).collect();
        assert!(text.contains("let x = parse(s);"), "{text}");
    }

    #[test]
    fn a_files_lines_read_are_linked_and_keep_their_indent() {
        let theme = palette();
        let mut doc = world::Doc::new();
        let look = Look { bare: true, ..look(800., 1., 1., &theme) };
        let source = "#let file = \"/p/a.rs\"\n\
            #let at(n, line) = if n == none { line } else { link(\"tau-code:\" + str(n) + \":\" + file, line) }\n\
            #show link: set text(fill: tau-theme.foreground)\n\
            #let first = 40\n\
            #show raw.line: line => at(first + line.number - 1, line)\n\
            #set raw(theme: none)\n\
            #text(fill: tau-theme.muted, raw(block: true, \"fn f() {\\n    g(1)\\n\\n}\"))";
        let page = doc.typeset(source, &look).unwrap();
        let mut urls: Vec<&str> = page.links.iter().map(|l| l.url.as_str()).collect();
        urls.dedup();
        assert_eq!(urls, ["tau-code:40:/p/a.rs", "tau-code:41:/p/a.rs", "tau-code:43:/p/a.rs"]);
        let second: String = page.glyphs.iter().filter(|g| g.line == 2).map(|g| g.text.as_str()).collect();
        assert_eq!(second, "    g(1)");
        let top = |c: &str| page.glyphs.iter().find(|g| g.text == c).unwrap();
        let (f, g, brace) = (top("f"), top("g"), page.glyphs.iter().rfind(|g| g.text == "}").unwrap());
        assert!(g.y >= f.y + f.h, "lines don't overlap: {} {} {}", f.y, f.h, g.y);
        assert!(brace.y - g.y > 1.8 * (g.y - f.y), "a blank line keeps its room");
    }

    #[test]
    fn names_in_a_command_are_linked_to_what_they_press() {
        let theme = palette();
        let mut doc = world::Doc::new();
        let look = Look { bare: true, ..look(800., 1., 1., &theme) };
        let source = "#show \"src/elab.rs\": it => link(\"tau-press:open:3:0\", it)\n\
            #raw(block: true, lang: \"bash\", \"cd ~/p && sed -n 1,30p src/elab.rs\")";
        let page = doc.typeset(source, &look).unwrap();
        let urls: Vec<&str> = page.links.iter().map(|l| l.url.as_str()).collect();
        assert!(!urls.is_empty() && urls.iter().all(|u| *u == "tau-press:open:3:0"), "{urls:?}");
        let x = page.links.iter().map(|l| l.x).fold(f32::MAX, f32::min);
        let text: Vec<&str> = page.glyphs.iter().map(|g| g.text.as_str()).collect();
        let at = text.windows(3).rposition(|w| w == ["s", "r", "c"]).unwrap();
        assert!((x - page.glyphs[at].x).abs() < 1., "the link starts at the name");
    }

    #[test]
    fn a_markdown_heading_is_read_as_the_heading_it_meant() {
        assert_eq!(headings("#### Tail calls (`ce3f44b`)\nText #x"), "==== Tail calls (`ce3f44b`)\nText #x");
        assert_eq!(headings("```sh\n# a comment\n```\n#let a = 1\n#\n"), "```sh\n# a comment\n```\n#let a = 1\n#\n");
        let theme = palette();
        let mut doc = world::Doc::new();
        assert!(doc.typeset(&headings("## Done\n\nAll *good*."), &look(800., 1., 1., &theme)).is_ok());
    }

    #[test]
    fn code_is_typeset_bare_and_its_text_kept() {
        let theme = palette();
        let mut doc = world::Doc::new();
        let look = Look { bare: true, ..look(800., 1., 1., &theme) };
        let command = r#"#raw(block: true, lang: "bash", "cargo test -p \"tau\" 2>&1 | grep -E 'ok|\\d+' # and \\ more\nls    x")"#;
        let page = doc.typeset(command, &look).unwrap();
        let lines: Vec<String> = (1..=2).map(|n| page.glyphs.iter().filter(|g| g.line == n).map(|g| g.text.as_str()).collect()).collect();
        assert_eq!(lines, ["cargo test -p \"tau\" 2>&1 | grep -E 'ok|\\d+' # and \\ more", "ls    x"]);
        assert!(page.height < 40., "two lines, no box around them: {}", page.height);
        let plain = r#"#set raw(theme: none)
#text(fill: tau-theme.dim, raw(block: true, "plain #text $ ["))"#;
        assert!(doc.typeset(plain, &look).is_ok(), "markup in it is only text, in the theme's colors");
    }

    /// A page ends below its last line's descenders, not at its baseline.
    #[test]
    fn a_tall_page_is_drawn_in_strips_a_texture_holds() {
        let theme = palette();
        let look = Look { bare: true, ..look(400., 2., 1., &theme) };
        let lines: Vec<String> = (0..1200).map(|n| format!("echo {n}")).collect();
        let page = world::Doc::new().typeset(&format!("#raw(block: true, \"{}\")", lines.join("\\n")), &look).unwrap();
        let tall: f32 = page.images.iter().map(|(_, height)| height).sum();
        assert!(page.images.len() > 1 && (tall - page.height).abs() < 1., "{} strips, {tall} of {}", page.images.len(), page.height);
    }

    #[test]
    fn the_bottoms_of_letters_are_on_the_page() {
        let theme = palette();
        let mut doc = world::Doc::new();
        let reply = look(600., 2., 1., &theme);
        let bare = Look { bare: true, ..reply.clone() };
        let pages = [
            ("text", doc.typeset("bundled plugins on top, _gently_", &reply)),
            ("heading", doc.typeset("= Typography", &reply)),
            ("list", doc.typeset("- jumpy", &reply)),
            ("inline code", doc.typeset("see `typeset.rs`", &reply)),
            ("tool", doc.typeset(r#"#raw(block: true, lang: "bash", "grep -rn typography")"#, &bare)),
            ("output", doc.typeset("#set raw(theme: none)\n#text(fill: tau-theme.dim, raw(block: true, \"a\\npygmy_jq\"))", &bare)),
        ];
        for (what, page) in pages {
            let page = page.unwrap();
            let lowest = page.glyphs.iter().map(|g| g.y + g.h).fold(0., f32::max);
            assert!(lowest <= page.height, "{what}: glyphs reach {lowest}, the page {}", page.height);
        }
    }

    #[test]
    fn tall_math_gets_the_room_it_needs_instead_of_being_cut_off() {
        let theme = palette();
        let mut doc = world::Doc::new();
        let reply = look(600., 2., 1., &theme);
        let tall = "$bb(E)_(p(x)) [ norm(nabla_x log p(x) - s_theta (x))_2^2 ]$";
        let first = doc.laid_out("plain words", &reply).unwrap();
        assert_eq!(world::spill(&first), (0., 0.), "plain text fits as it is");
        let naive = doc.compile(&format!("{}{tall}\n", preamble(&reply))).unwrap();
        assert!(world::spill(&naive).0 > 0.5, "as it was, the square reached above the page: {:?}", world::spill(&naive));
        let laid = doc.laid_out(tall, &reply).unwrap();
        let (above, below) = world::spill(&laid);
        assert!(above < 0.01 && below < 0.01, "{above} {below}");
        assert!(laid.pages()[0].frame.size().y > first.pages()[0].frame.size().y, "it's given more room");
    }

    #[test]
    fn typst_completes_the_documents_own_names_parameters_and_files() {
        let complete = |source: &str, root: Option<std::path::PathBuf>| world::Doc::new().complete(source, source.len(), root, None).unwrap_or((0, vec![]));
        let labels = |source: &str, root: Option<std::path::PathBuf>| complete(source, root).1.into_iter().map(|c| (c.label, c.kind)).collect::<Vec<_>>();
        let source = "#let slide(title, body) = body\n#sli";
        assert_eq!(complete(source, None).0, source.len() - 3, "it replaces what's typed of the name");
        assert!(labels(source, None).iter().any(|(label, _)| label == "slide"), "the document's own function");
        assert!(labels("#image(\"a.png\", hei", None).iter().any(|(label, kind)| label == "height" && kind == "param"), "a function's parameters");
        let folder = std::env::temp_dir().join("tau-complete-test");
        std::fs::create_dir_all(folder.join("figures")).unwrap();
        std::fs::write(folder.join("figures/wing.png"), b"").unwrap();
        let source = "#image()";
        let paths: Vec<String> = world::Doc::new().complete(source, source.len() - 1, Some(folder), None).map(|(_, offered)| offered.into_iter().map(|c| c.label).collect()).unwrap_or_default();
        assert!(paths.iter().any(|label| label.contains("figures/wing.png")), "files in its folder: {paths:?}");
    }

    #[test]
    fn blocks_are_between_blank_lines_and_fences_are_whole() {
        let source = "= Mean\n\nOne\ntwo\n\n\n```py\na = 1\n\nb = 2\n```\nafter\n\nlast";
        let texts: Vec<&str> = blocks(source).into_iter().map(|r| &source[r]).collect();
        assert_eq!(texts, ["= Mean", "One\ntwo", "```py\na = 1\n\nb = 2\n```\nafter", "last"]);
    }

    #[test]
    fn a_list_split_into_blocks_goes_on_counting() {
        let source = "+ One\n\n  more of one\n\n+ Two\n  - sub\n\n+ Three\n\nApart\n\n+ Again";
        let texts: Vec<&str> = blocks(source).into_iter().map(|r| &source[r]).collect();
        assert_eq!(numbered(&texts), ["", "#set enum(start: 2)\n", "#set enum(start: 3)\n", "", ""]);
    }

    #[test]
    fn a_block_with_a_blank_line_in_its_brackets_is_whole() {
        let source = "Before\n\n#quote(block: true)[\nOne.\n\nTwo.\n]\n\nAfter $x\n\nlast";
        let texts: Vec<&str> = blocks(source).into_iter().map(|r| &source[r]).collect();
        assert_eq!(texts, ["Before", "#quote(block: true)[\nOne.\n\nTwo.\n]", "After $x", "last"]);
        assert!(world::Doc::new().typeset(texts[1], &look(500., 1., 1., &palette())).is_ok());
    }

    #[test]
    fn what_is_open_is_closed_while_it_streams() {
        assert_eq!(repair("The *mean is $x_i"), "The *mean is $x_i$*");
        assert_eq!(repair("```rust\nfn a() {"), "```rust\nfn a() {\n```");
        assert_eq!(repair("#table(columns: 2, [a], [b"), "#table(columns: 2, [a], [b])");
        assert_eq!(repair("#link(\"https://ty"), "#link(\"https://ty\")");
        assert_eq!(repair("done: `x` and $y$ and *z*"), "done: `x` and $y$ and *z*");
        let mut doc = world::Doc::new();
        let look = look(500., 1., 1., &palette());
        for cut in ["= Mean\n\nThe *sample", "$ sum_(i=1", "```rust\nfn mean(xs: &[f64]", "#table(columns: 2, [a], [b"] {
            assert!(doc.typeset(&repair(cut), &look).is_ok(), "{cut:?} repaired: {:?}", repair(cut));
        }
    }

    #[test]
    fn what_the_prompt_advises_typesets_with_nothing_lost() {
        let mut doc = world::Doc::new();
        let look = look(500., 1., 1., &palette());
        let mut shown = |source: &str| {
            let page = doc.typeset(source, &look).unwrap_or_else(|why| panic!("{source}: {why}"));
            page.glyphs.iter().map(|g| g.text.to_string()).collect::<String>()
        };
        for (source, text) in [(r"\$5", "$5"), (r"C\#12", "C#12"), (r"a\@b.com", "a@b.com"), (r"\<name>", "<name>"), (r"\~5", "~5"), (r"\_a\* \[b\]", "_a*[b]")]
        {
            assert_eq!(shown(source).replace(' ', ""), text, "{source}");
        }
        assert_eq!(shown("`src/**/*.rs`").replace(['\u{a0}', ' '], ""), "src/**/*.rs");
        shown("#quote(block: true)[\nOne.\n\nTwo.\n]");
        shown(r#"$frac(a, b) sqrt(x) overline(x) alpha bb(E) RR sum_(i=1)^n times dot <= != -> approx infinity a b dif x "loss" x_"max"$"#);
    }

    #[test]
    fn the_theme_is_a_tm_theme() {
        let theme = tm_theme(&look(600., 2., 1., &palette()));
        assert!(theme.contains("<string>comment</string>") && theme.matches("<dict><key>scope</key>").count() == 6);
    }

    #[test]
    fn a_diff_is_typeset_with_its_marks_and_nothing_lost() {
        let t = palette();
        let look = Look { bare: true, ..look(500., 1., 1., &t) };
        let diff = r#"#let marks = ("@", " ", "-", "+", )
#let band(mark) = if mark == "+" { tau-theme.passed } else if mark == "-" { tau-theme.failed } else { none }
#let sign(mark) = text(fill: tau-theme.dim, if mark == "@" { " " } else { mark })
#show raw.where(block: true): it => grid(
columns: (1.3em, 1fr), inset: (y: 0.2em), fill: (_, y) => band(marks.at(y, default: " ")),
..it.lines.map(line => (sign(marks.at(line.number - 1, default: " ")), line)).flatten(),
)
#raw(block: true, lang: "rs", "⋯\nfn a() {}\nlet x = 1;\nlet x = \"two\";")"#;
        let page = world::Doc::new().typeset(diff, &look).unwrap();
        let text: String = page.glyphs.iter().map(|g| g.text.as_str()).collect::<String>().replace([' ', '\u{a0}'], "");
        assert_eq!(text, "⋯fna(){}-letx=1;+letx=\"two\";");
    }

    #[test]
    fn a_document_checked_in_its_folder_imports_from_it() {
        let dir = std::env::temp_dir().join(format!("tau-import-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("defs.typ"), "#let name = [Sezai]\n#let broken = (").unwrap();
        let mut doc = world::Doc::new();
        let source = "#import \"defs.typ\": name\n= #name";
        assert!(!doc.check(source, None).0.is_empty(), "no folder, nothing to import");
        let (problems, _) = doc.check(source, Some(dir.clone()));
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert_eq!((problems[0].from, problems[0].to), (1, source.find("\n").unwrap()), "what's wrong in it is where it's imported");
        std::fs::write(dir.join("defs.typ"), "#let name = [Sezai]").unwrap();
        assert!(doc.check(source, Some(dir.clone())).0.is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    #[ignore = "it downloads from Typst Universe"]
    fn a_package_is_fetched_and_typeset() {
        let look = look(500., 1., 1., &palette());
        let source = "#import \"@preview/example:0.1.0\": add\n#add(2, 3)";
        assert!(world::Doc::new().check(source, None).0.is_empty());
        assert!(world::Doc::new().typeset(source, &look).is_ok());
    }

    #[test]
    #[ignore = "it downloads from Typst Universe"]
    fn figures_from_universe_packages() {
        let look = look(500., 1., 1., &palette());
        let mut doc = world::Doc::new();
        for source in [
            "#import \"@preview/cetz:0.5.3\": canvas, draw\n#context canvas({ import draw: *; set-style(stroke: text.fill); line((0, 0), (2, 1)); circle((1, 1), radius: 0.5, fill: blue.transparentize(60%)) })",
            "#import \"@preview/fletcher:0.6.0\" as fletcher: diagram, node, edge\n#diagram(node((0, 0), $A$), edge(\"->\", $f$), node((1, 0), $B$))",
            "#import \"@preview/lilaq:0.6.0\" as lq\n#lq.diagram(lq.plot((0, 1, 2, 3), (0, 1, 4, 9)))",
        ] {
            assert!(doc.typeset(source, &look).is_ok(), "{source}: {:?}", doc.typeset(source, &look).err());
        }
    }

    #[test]
    fn what_a_block_imports_the_ones_after_it_have_too() {
        let had = imported(&["#import \"a.typ\": x\nA", "B", "#import \"b.typ\"", "C"]);
        assert_eq!(had, ["", "#import \"a.typ\": x\n", "#import \"a.typ\": x\n", "#import \"a.typ\": x\n#import \"b.typ\"\n"]);
    }

    #[test]
    fn pictures_are_shown_and_nothing_else_is_read() {
        let dir = std::env::temp_dir().join(format!("tau-picture-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (svg, secret) = (dir.join("a.svg"), dir.join("secret.txt"));
        std::fs::write(&svg, r#"<svg xmlns="http://www.w3.org/2000/svg" width="4000" height="1000"><rect width="4000" height="1000"/></svg>"#).unwrap();
        std::fs::write(&secret, "secret").unwrap();
        let look = look(500., 1., 1., &palette());
        let mut doc = world::Doc::new();
        let page = doc.typeset(&format!("#image(\"{}\")", svg.display()), &look).unwrap();
        assert!((page.width - 500.).abs() < 1. && page.height > 100. && page.height < 160., "{} x {}", page.width, page.height);
        assert!(doc.typeset(&format!("#read(\"{}\")", secret.display()), &look).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
