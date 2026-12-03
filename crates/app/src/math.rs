//! Math in what the agent writes, typeset by Typst, in tau itself (after joel's). The agent writes
//! Typst math; it's typeset and drawn as a picture at twice the size it's shown, so it's sharp on a
//! Retina screen. In the background: until a formula's ready its source shows, and then every window
//! redraws. Pictures are kept in `~/.tau/math/`, so a formula is typeset once.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Mutex, OnceLock};

use gpui::Hsla;

/// A formula, as far as it's got.
pub enum Typeset {
    /// The picture, its width and height, and how far it reaches below the baseline, in ex
    /// (about half the height of a letter).
    Ready(PathBuf, f32, f32, f32),
    Pending,
    Failed(String),
}

struct State {
    pending: HashSet<String>,
    failed: HashMap<String, String>,
    send: Option<Sender<Job>>,
}

struct Job {
    key: String,
    tex: String,
    display: bool,
    color: String,
}

static STATE: OnceLock<Mutex<State>> = OnceLock::new();
/// Something finished: the windows should redraw. See [`take_dirty`].
static DIRTY: AtomicBool = AtomicBool::new(false);

fn state() -> &'static Mutex<State> {
    STATE.get_or_init(|| Mutex::new(State { pending: HashSet::new(), failed: HashMap::new(), send: None }))
}

/// Whether a formula has been typeset (or failed) since this was last asked.
pub fn take_dirty() -> bool {
    DIRTY.swap(false, Ordering::Relaxed)
}

fn cache_dir() -> PathBuf {
    std::env::home_dir().unwrap_or_else(std::env::temp_dir).join(".tau/math")
}

/// A formula's name in the cache: its TeX, whether it's inline, its color, and the typesetter.
fn key(tex: &str, display: bool, color: &str) -> String {
    let mut hash: u64 = if display { 0xcbf29ce484222325 } else { 0x84222325cbf29ce4 };
    for b in tex.trim().bytes().chain(color.bytes()).chain(*b"typst-only-1") {
        hash = (hash ^ b as u64).wrapping_mul(0x100000001b3);
    }
    format!("{hash:016x}")
}

fn hex(color: Hsla) -> String {
    let c = gpui::Rgba::from(color);
    let byte = |v: f32| (v.clamp(0., 1.) * 255.).round() as u8;
    format!("{:02x}{:02x}{:02x}", byte(c.r), byte(c.g), byte(c.b))
}

/// Pixels an ex is shown at: inline, and on a line of its own (a touch bigger).
pub const INLINE_EX: f32 = 7.;
pub const DISPLAY_EX: f32 = 7.5;
/// The text size math is set in, and an ex of it (New Computer Modern's x-height), in points.
const SIZE_PT: f64 = 10.;
const EX_PT: f64 = 4.3;

/// `tex` as display math (a line of its own), typeset, in `color`.
pub fn display(tex: &str, color: Hsla) -> Typeset {
    typeset(tex, true, color)
}

/// `tex` as inline math (in a line of text), typeset, in `color`.
pub fn inline(tex: &str, color: Hsla) -> Typeset {
    typeset(tex, false, color)
}

fn typeset(tex: &str, display: bool, color: Hsla) -> Typeset {
    let color = hex(color);
    let key = key(tex, display, &color);
    let dir = cache_dir();
    let picture = dir.join(format!("{key}.png"));
    if let Some((w, h, depth)) = std::fs::read_to_string(dir.join(format!("{key}.size"))).ok().and_then(|s| {
        let n: Vec<f32> = s.split_whitespace().filter_map(|n| n.parse().ok()).collect();
        Some((*n.first()?, *n.get(1)?, *n.get(2)?))
    }) && picture.is_file()
    {
        return Typeset::Ready(picture, w, h, depth);
    }
    let mut state = state().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(error) = state.failed.get(&key) {
        return Typeset::Failed(error.clone());
    }
    if state.pending.insert(key.clone()) {
        let send = state.send.get_or_insert_with(start);
        send.send(Job { key, tex: tex.trim().to_string(), display, color }).ok();
    }
    Typeset::Pending
}

/// The typesetter: a thread of its own, with Typst's fonts loaded once, fed formulas one by one.
fn start() -> Sender<Job> {
    let (send, receive) = channel::<Job>();
    std::thread::spawn(move || {
        let mut world = typst_world::Math::new();
        std::fs::create_dir_all(cache_dir()).ok();
        for job in receive {
            let done = world.typeset(&job.tex, job.display, &job.color);
            let mut state = state().lock().unwrap_or_else(|e| e.into_inner());
            state.pending.remove(&job.key);
            match done {
                Ok(done) => {
                    let dir = cache_dir();
                    if std::fs::write(dir.join(format!("{}.png", job.key)), &done.png).is_ok() {
                        std::fs::write(dir.join(format!("{}.size", job.key)), format!("{} {} {}", done.width, done.height, done.depth)).ok();
                    }
                }
                Err(why) => {
                    state.failed.insert(job.key, why);
                }
            }
            DIRTY.store(true, Ordering::Relaxed);
        }
    });
    send
}

/// Typst, set up for one formula at a time.
mod typst_world {
    use typst::diag::{FileError, FileResult};
    use typst::foundations::{Bytes, Datetime, Duration};
    use typst::layout::{Abs, Frame, FrameItem};
    use typst::syntax::{FileId, RootedPath, Source, VirtualPath, VirtualRoot};
    use typst::text::{Font, FontBook};
    use typst::utils::LazyHash;
    use typst::{Library, LibraryExt, World};
    use typst_layout::PagedDocument;

    use super::{DISPLAY_EX, EX_PT, INLINE_EX, SIZE_PT};

    pub struct Typeset {
        pub png: Vec<u8>,
        /// In ex.
        pub width: f32,
        pub height: f32,
        pub depth: f32,
    }

    pub struct Math {
        library: LazyHash<Library>,
        book: LazyHash<FontBook>,
        fonts: Vec<Font>,
        main: Source,
        files: Vec<Source>,
    }

    fn source(path: &str, text: &str) -> Source {
        let path = VirtualPath::new(path).expect("a path");
        Source::new(FileId::new(RootedPath::new(VirtualRoot::Project, path)), text.to_string())
    }

    impl Math {
        pub fn new() -> Self {
            let fonts: Vec<Font> = typst_assets::fonts().flat_map(|data| Font::iter(Bytes::new(data))).collect();
            let book = FontBook::from_fonts(&fonts);
            // A project file Typst looks for, empty.
            let files = vec![source("/typst.toml", "")];
            Math { library: LazyHash::new(Library::default()), book: LazyHash::new(book), fonts, main: source("/main.typ", ""), files }
        }

        /// A formula (Typst math), typeset in `color` (`rrggbb`), or why not.
        pub fn typeset(&mut self, code: &str, display: bool, color: &str) -> Result<Typeset, String> {
            let main = format!(
                "#set page(width: auto, height: auto, margin: (x: 0.5pt, y: 1pt), fill: none)\n\
                 #set text(size: {SIZE_PT}pt, fill: rgb(\"#{color}\"))\n\
                 #box(math.equation(block: {display}, eval({code:?}, mode: \"math\")))\n"
            );
            self.main = source("/main.typ", &main);
            let document =
                typst::compile::<PagedDocument>(&*self).output.map_err(|errors| errors.iter().map(|e| e.message.to_string()).collect::<Vec<_>>().join("; "))?;
            let page = document.pages().first().ok_or("nothing typeset")?;
            let size = page.frame.size();
            let baseline = baseline(&page.frame).unwrap_or(size.y);
            // Twice the pixels it's shown at.
            let shown = if display { DISPLAY_EX } else { INLINE_EX };
            let scale = 2. * shown as f64 / EX_PT;
            let options = typst_render::RenderOptions { pixel_per_pt: typst::utils::Scalar::new(scale), ..Default::default() };
            let png = typst_render::render(page, &options).encode_png().map_err(|e| e.to_string())?;
            let ex = |a: Abs| (a.to_pt() / EX_PT) as f32;
            Ok(Typeset { png, width: ex(size.x), height: ex(size.y), depth: ex(size.y - baseline) })
        }
    }

    /// Where the formula's baseline is in the page.
    fn baseline(frame: &Frame) -> Option<Abs> {
        frame.items().find_map(|(at, item)| match item {
            FrameItem::Group(group) => Some(at.y + group.frame.baseline()),
            FrameItem::Text(_) => Some(at.y),
            _ => None,
        })
    }

    impl World for Math {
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
            self.files.iter().find(|s| s.id() == id).cloned().ok_or_else(|| FileError::NotFound(id.vpath().get_without_slash().into()))
        }
        fn file(&self, id: FileId) -> FileResult<Bytes> {
            self.source(id).map(|s| Bytes::from_string(s.text().to_string()))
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
    use super::typst_world::Math;

    #[test]
    fn typst_math_is_typeset() {
        let mut math = Math::new();
        let display = math.typeset("sum_(i=1)^n x_i = frac(a, b)", true, "ffffff").unwrap();
        assert!(display.png.starts_with(b"\x89PNG") && display.width > 5. && display.height > 2., "{} x {}", display.width, display.height);
        let inline = math.typeset("x_i^2 + alpha", false, "000000").unwrap();
        assert!(inline.width > 1. && inline.depth >= 0.);
        assert!(math.typeset("frac(a,", false, "000000").is_err(), "what Typst can't read fails");
    }
}
