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

use super::preamble::{BELOW, preamble, tm_theme};
use super::{Glyph, Link, Look, Page};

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

/// The fonts, read and parsed once for every document there is: their data is shared, so a
/// document's copy of them is only handles.
fn loaded() -> &'static (Vec<Font>, LazyHash<FontBook>) {
    static FONTS: std::sync::OnceLock<(Vec<Font>, LazyHash<FontBook>)> = std::sync::OnceLock::new();
    FONTS.get_or_init(|| {
        let system = SYSTEM_FONTS.iter().filter_map(|path| std::fs::read(path).ok());
        let fonts: Vec<Font> = typst_assets::fonts().map(|data| data.to_vec()).chain(system).flat_map(|data| Font::iter(Bytes::new(data))).collect();
        let book = LazyHash::new(FontBook::from_fonts(&fonts));
        (fonts, book)
    })
}

fn id(path: &str) -> FileId {
    FileId::new(RootedPath::new(VirtualRoot::Project, VirtualPath::new(path).expect("a path")))
}

impl Doc {
    pub fn new() -> Self {
        let (fonts, book) = loaded();
        Doc {
            library: LazyHash::new(Library::default()),
            book: book.clone(),
            fonts: fonts.clone(),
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
                let span = std::iter::once(found.span)
                    .chain(found.trace.iter().map(|point| typst::syntax::DiagSpan::from(point.span)))
                    .find(|span| span.id() == Some(main))?;
                let range = typst::WorldExt::range(&*self, span)?;
                Some(tau_protocol::Problem { from: range.start, to: range.end, message: found.message.to_string(), error })
            })
            .collect();
        (problems, document)
    }

    /// What Typst's language support offers to finish what's typed at `at` in `source`, in
    /// `root` if it's given one; `compiled`, the document as it last compiled, adds its labels.
    pub fn complete(
        &mut self,
        source: &str,
        at: usize,
        root: Option<std::path::PathBuf>,
        compiled: Option<&PagedDocument>,
    ) -> Option<(usize, Vec<tau_protocol::Completion>)> {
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
        Ok(drawn(page, zoom, look.scale_x100 as f32 / 100. * zoom))
    }

    /// `source` compiled as it is, a document of its own, in `root`'s project if it's given one.
    pub fn document(&mut self, source: &str, root: Option<std::path::PathBuf>) -> Result<PagedDocument, String> {
        (self.root, self.here) = project(root);
        let document = self.compile(source);
        (self.root, self.here) = (None, "/main.typ".into());
        document
    }
}

/// `page`, drawn `zoom` pixels to a point at `scale` of the screen's pixels to a pixel.
pub(super) fn drawn(page: &typst_layout::Page, zoom: f32, scale: f32) -> Page {
    {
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
        Page {
            images: std::sync::Arc::new(images),
            width: size.x.to_pt() as f32 * zoom,
            height: size.y.to_pt() as f32 * zoom,
            zoom_x100: (zoom * 100.).round() as u32,
            glyphs: std::sync::Arc::new(in_reading_order(glyphs)),
            links: std::sync::Arc::new(links),
            baseline: baseline.map(|y: f64| y as f32 * zoom),
        }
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

const PICTURES: &[&str] = &["png", "jpg", "jpeg", "gif", "svg", "webp", "pdf"];
const MAX_PICTURE: u64 = 20 << 20;
const MAX_PDF: u64 = 500 << 20;

fn picture(path: &str) -> Option<Vec<u8>> {
    let home = std::env::home_dir();
    let candidates = match path.strip_prefix("~/") {
        Some(rest) => vec![home?.join(rest)],
        None => std::iter::once(std::path::Path::new("/").join(path)).chain(home.map(|home| home.join(path))).collect(),
    };
    let found = candidates.into_iter().find(|file| file.is_file())?;
    let kind = found.extension()?.to_str()?.to_ascii_lowercase();
    let most = if kind == "pdf" { MAX_PDF } else { MAX_PICTURE };
    let small = found.metadata().ok()?.len() <= most;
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
