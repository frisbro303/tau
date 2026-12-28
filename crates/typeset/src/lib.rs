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

mod check;
mod packages;
mod preamble;
mod preview;
mod source;
pub mod syntax;

/// Typst, set up for one reply at a time: its fonts (the system's Helvetica Neue and
/// Menlo, and Typst's own, for math), Typst's packages, and pictures; a document checked from
/// its folder reads what's in it too.
mod world;

use std::any::Any;
use std::collections::{HashMap, VecDeque};
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, OnceLock};

use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};

pub use check::{check, complete};
#[cfg(test)]
use preamble::{preamble, tm_theme};
pub use preview::{Preview, forget, preview};
pub use source::{blocks, headings, repair};
use source::{imported, numbered};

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

/// Something's been typeset: the windows are woken to redraw, if they're not already to.
fn woken() {
    if !DIRTY.swap(true, Ordering::Relaxed)
        && let Some(wake) = WAKE.lock().unwrap_or_else(|e| e.into_inner()).as_ref()
    {
        wake.unbounded_send(()).ok();
    }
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
        let wide = look.width as f32 * look.zoom_x100 as f32 / 100.;
        let ratio = match look.bare && page.width > 0. {
            true => wide / page.width,
            false => look.zoom_x100 as f32 / page.zoom_x100 as f32,
        };
        (page.width, page.height) = (page.width * ratio, page.height * ratio);
        if (ratio - 1.).abs() > 1e-3 {
            page.images = Arc::new(page.images.iter().map(|(image, height)| (image.clone(), height * ratio)).collect());
        }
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
                let display = source
                    .strip_prefix('$')
                    .and_then(|inner| inner.strip_suffix('$'))
                    .is_some_and(|inner| inner.starts_with(char::is_whitespace) && inner.ends_with(char::is_whitespace));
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

#[cfg(test)]
mod tests;
