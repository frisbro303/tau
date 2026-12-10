use std::collections::HashMap;
use std::ffi::{CStr, CString, c_char};
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

use typst::diag::{FileError, FileResult, PackageError};
use typst::foundations::{Bytes, Datetime, Duration};
use typst::syntax::{FileId, RootedPath, Source, VirtualPath, VirtualRoot};
use typst::text::{Font, FontBook};
use typst::utils::LazyHash;
use typst::{Library, LibraryExt, World};
use typst_layout::PagedDocument;

const EVICT: usize = 20;
const BELOW: f64 = 7.;

pub struct Look {
    pub width: f64,
    pub size: f64,
    pub ink: String,
    pub muted: String,
    pub accent: String,
}

pub fn preamble(look: &Look) -> String {
    let (ink, muted, accent) = (format!("rgb(\"#{}\")", look.ink), format!("rgb(\"#{}\")", look.muted), format!("rgb(\"#{}\")", look.accent));
    let (width, size) = (look.width, look.size);
    format!(
        "#set page(width: {width}pt, height: auto, margin: (x: 0pt, top: 4pt, bottom: {BELOW}pt), fill: none)\n\
         #set text(font: (\"Libertinus Serif\", \"New Computer Modern\"), size: {size}pt, fill: {ink})\n\
         #set par(leading: 0.62em, spacing: 1.1em, justify: false)\n\
         #show heading: set text(weight: \"semibold\")\n\
         #show heading.where(level: 1): set text(size: 1.3em)\n\
         #show heading.where(level: 2): set text(size: 1.15em)\n\
         #show heading: set block(above: 1.2em, below: 0.7em)\n\
         #show link: set text(fill: {accent})\n\
         #show quote: set text(fill: {muted})\n\
         #show raw: set text(font: (\"DejaVu Sans Mono\"), size: 0.9em)\n\
         #set table(stroke: 0.5pt + {muted}, inset: 7pt)\n\
         #set list(marker: text(fill: {accent})[•])\n\
         #set enum(numbering: n => text(fill: {accent})[#n.])\n\
         #let tau-theme = (foreground: {ink}, muted: {muted}, dim: {muted}, accent: {accent}, danger: rgb(\"#c0392b\"), warning: rgb(\"#b7791f\"), \
         success: rgb(\"#2f855a\"), link: {accent}, border: {muted}, background: rgb(\"#fbfaf6\"), surface: rgb(\"#f1efe8\"), user: {accent}, \
         pending: {muted}, passed: rgb(\"#2f855a\"), failed: rgb(\"#c0392b\"))\n"
    )
}

fn id(path: &str) -> FileId {
    FileId::new(RootedPath::new(VirtualRoot::Project, VirtualPath::new(path).expect("a path")))
}

pub struct Doc {
    library: LazyHash<Library>,
    book: LazyHash<FontBook>,
    fonts: Vec<Font>,
    main: Source,
    root: Option<PathBuf>,
    packages: Option<PathBuf>,
    parsed: Mutex<HashMap<FileId, Source>>,
}

impl Default for Doc {
    fn default() -> Self {
        let fonts: Vec<Font> = typst_assets::fonts().flat_map(|data| Font::iter(Bytes::new(data.to_vec()))).collect();
        let book = FontBook::from_fonts(&fonts);
        Doc {
            library: LazyHash::new(Library::default()),
            book: LazyHash::new(book),
            fonts,
            main: Source::new(id("/main.typ"), String::new()),
            root: None,
            packages: None,
            parsed: Default::default(),
        }
    }
}

pub struct Page {
    pub png: Vec<u8>,
    pub width: f64,
    pub height: f64,
}

impl Doc {
    pub fn typeset(&mut self, source: &str, look: &Look, root: Option<PathBuf>, packages: Option<PathBuf>, scale: f64) -> Result<Page, String> {
        self.root = root;
        self.packages = packages;
        let document = self.compile(&format!("{}{source}\n", preamble(look)))?;
        let page = document.pages().first().ok_or("nothing typeset")?;
        let options = typst_render::RenderOptions { pixel_per_pt: typst::utils::Scalar::new(scale), ..Default::default() };
        let drawn = typst_render::render(page, &options);
        let png = drawn.encode_png().map_err(|e| e.to_string())?;
        let size = page.frame.size();
        Ok(Page { png, width: size.x.to_pt(), height: size.y.to_pt() })
    }

    pub fn compile(&mut self, main: &str) -> Result<PagedDocument, String> {
        self.main = Source::new(id("/main.typ"), main.to_string());
        let compiled = typst::compile::<PagedDocument>(&*self).output;
        typst::comemo::evict(EVICT);
        compiled.map_err(|errors| errors.iter().map(|e| e.message.to_string()).collect::<Vec<_>>().join("; "))
    }

    pub fn check(&mut self, source: &str, root: Option<PathBuf>, packages: Option<PathBuf>) -> Vec<String> {
        self.root = root;
        self.packages = packages;
        let look = Look { width: 600., size: 17., ink: "1d1d1f".into(), muted: "6e6e73".into(), accent: "2a5db0".into() };
        let before = preamble(&look);
        let skip = before.matches('\n').count();
        self.main = Source::new(id("/main.typ"), format!("{before}{source}\n"));
        let compiled = typst::compile::<PagedDocument>(&*self).output;
        let errors = match compiled {
            Ok(_) => vec![],
            Err(errors) => errors
                .iter()
                .map(|error| {
                    let mut said = String::new();
                    if error.span.id() == Some(self.main.id())
                        && let Some(range) = typst::WorldExt::range(&*self, error.span)
                    {
                        let line = self.main.text()[..range.start].matches('\n').count() + 1;
                        said.push_str(&format!("line {}: ", line.saturating_sub(skip).max(1)));
                    } else if let Some(file) = error.span.id() {
                        said.push_str(&format!("in {}: ", file.vpath().get_without_slash()));
                    }
                    said.push_str(&error.message);
                    for hint in &error.hints {
                        said.push_str(&format!(" (hint: {})", hint.v));
                    }
                    said
                })
                .collect(),
        };
        typst::comemo::evict(EVICT);
        errors
    }

    fn package(&self, root: &VirtualRoot, path: &VirtualPath) -> FileResult<Bytes> {
        let VirtualRoot::Package(spec) = root else { return Err(FileError::NotFound(path.get_without_slash().into())) };
        let dir = self
            .packages
            .as_ref()
            .map(|base| base.join(spec.namespace.as_str()).join(spec.name.as_str()).join(spec.version.to_string()))
            .filter(|dir| dir.is_dir())
            .ok_or_else(|| FileError::Package(PackageError::NotFound(spec.clone())))?;
        let file = path.realize(&dir).map_err(FileError::Realize)?;
        std::fs::read(&file).map(Bytes::new).map_err(|e| FileError::from_io(e, &file))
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
        let text = String::from_utf8(self.file(id)?.to_vec()).map_err(|_| FileError::InvalidUtf8)?;
        let source = Source::new(id, text);
        if package {
            self.parsed.lock().unwrap_or_else(|e| e.into_inner()).insert(id, source.clone());
        }
        Ok(source)
    }
    fn file(&self, id: FileId) -> FileResult<Bytes> {
        let path = id.vpath();
        if id == self.main.id() {
            return Ok(Bytes::from_string(self.main.text().to_string()));
        }
        if matches!(id.root(), VirtualRoot::Package(_)) {
            return self.package(id.root(), path);
        }
        let root = self.root.as_ref().ok_or_else(|| FileError::NotFound(path.get_without_slash().into()))?;
        let file = path.realize(root).map_err(FileError::Realize)?;
        std::fs::read(&file).map(Bytes::new).map_err(|e| FileError::from_io(e, &file))
    }
    fn font(&self, index: usize) -> Option<Font> {
        self.fonts.get(index).cloned()
    }
    fn today(&self, _: Option<Duration>) -> Option<Datetime> {
        None
    }
}

fn doc() -> &'static Mutex<Doc> {
    static DOC: OnceLock<Mutex<Doc>> = OnceLock::new();
    DOC.get_or_init(|| Mutex::new(Doc::default()))
}

#[repr(C)]
pub struct TtPage {
    pub png: *mut u8,
    pub len: usize,
    pub width: f64,
    pub height: f64,
    pub error: *mut c_char,
}

unsafe fn string(ptr: *const c_char) -> Option<String> {
    if ptr.is_null() {
        return None;
    }
    unsafe { CStr::from_ptr(ptr) }.to_str().ok().map(str::to_string).filter(|s| !s.is_empty())
}

fn failed(why: String) -> TtPage {
    let error = CString::new(why.replace('\0', " ")).unwrap_or_default().into_raw();
    TtPage { png: std::ptr::null_mut(), len: 0, width: 0., height: 0., error }
}

/// # Safety
/// Every pointer is null or a NUL-terminated UTF-8 string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tt_typeset(
    source: *const c_char,
    root: *const c_char,
    packages: *const c_char,
    width: f64,
    size: f64,
    scale: f64,
    ink: *const c_char,
    muted: *const c_char,
    accent: *const c_char,
) -> TtPage {
    let source = unsafe { string(source) }.unwrap_or_default();
    let root = unsafe { string(root) }.map(PathBuf::from);
    let packages = unsafe { string(packages) }.map(PathBuf::from);
    let look = Look {
        width,
        size,
        ink: unsafe { string(ink) }.unwrap_or_else(|| "1d1d1f".into()),
        muted: unsafe { string(muted) }.unwrap_or_else(|| "6e6e73".into()),
        accent: unsafe { string(accent) }.unwrap_or_else(|| "2a5db0".into()),
    };
    let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| doc().lock().unwrap_or_else(|e| e.into_inner()).typeset(&source, &look, root, packages, scale)));
    match done {
        Ok(Ok(page)) => {
            let mut png = page.png.into_boxed_slice();
            let (ptr, len) = (png.as_mut_ptr(), png.len());
            std::mem::forget(png);
            TtPage { png: ptr, len, width: page.width, height: page.height, error: std::ptr::null_mut() }
        }
        Ok(Err(why)) => failed(why),
        Err(_) => failed("Typst panicked".into()),
    }
}

/// # Safety
/// Every pointer is null or a NUL-terminated UTF-8 string. What's returned is null when it
/// typesets, else freed with `tt_free_string`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tt_check(source: *const c_char, root: *const c_char, packages: *const c_char) -> *mut c_char {
    let source = unsafe { string(source) }.unwrap_or_default();
    let root = unsafe { string(root) }.map(PathBuf::from);
    let packages = unsafe { string(packages) }.map(PathBuf::from);
    let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| doc().lock().unwrap_or_else(|e| e.into_inner()).check(&source, root, packages)));
    let errors = done.unwrap_or_else(|_| vec!["Typst panicked".into()]);
    if errors.is_empty() {
        return std::ptr::null_mut();
    }
    CString::new(errors.join("\n").replace('\0', " ")).unwrap_or_default().into_raw()
}

/// # Safety
/// `text` came from `tt_check` and is freed once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tt_free_string(text: *mut c_char) {
    if !text.is_null() {
        drop(unsafe { CString::from_raw(text) });
    }
}

/// # Safety
/// `page` came from `tt_typeset` and is freed once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tt_free(page: TtPage) {
    if !page.png.is_null() {
        drop(unsafe { Box::from_raw(std::ptr::slice_from_raw_parts_mut(page.png, page.len)) });
    }
    if !page.error.is_null() {
        drop(unsafe { CString::from_raw(page.error) });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn look() -> Look {
        Look { width: 400., size: 12., ink: "000000".into(), muted: "666666".into(), accent: "2a5db0".into() }
    }

    #[test]
    fn math_typesets_to_a_png() {
        let page = Doc::default().typeset("= Title\n\nThe mean $overline(x) = 1/n sum_(i=1)^n x_i$.", &look(), None, None, 2.).unwrap();
        assert!(page.png.starts_with(b"\x89PNG") && page.height > 10.);
    }

    #[test]
    fn a_check_says_the_line() {
        let errors = Doc::default().check("fine\n\n#foo(1)", None, None);
        assert_eq!(errors.len(), 1);
        assert!(errors[0].starts_with("line 3: "), "{errors:?}");
        assert!(Doc::default().check("$x^2$", None, None).is_empty());
    }

    #[test]
    fn errors_are_said() {
        assert!(Doc::default().typeset("#foo(", &look(), None, None, 2.).is_err());
    }

    #[test]
    #[ignore]
    fn the_users_slides_typeset() {
        let home = std::env::var("HOME").unwrap();
        let tutor = PathBuf::from(&home).join(".tau/tutor");
        let packages = PathBuf::from(&home).join("Library/Caches/typst/packages");
        let mut doc = Doc::default();
        let mut bad = vec![];
        for course in std::fs::read_dir(&tutor).unwrap().flatten() {
            for file in std::fs::read_dir(course.path()).unwrap().flatten() {
                let path = file.path();
                if path.extension().is_some_and(|e| e == "typ") {
                    let source = std::fs::read_to_string(&path).unwrap();
                    if let Err(why) = doc.typeset(&source, &look(), Some(course.path()), Some(packages.clone()), 1.) {
                        bad.push(format!("{}: {why}", path.display()));
                    }
                }
            }
        }
        assert!(bad.is_empty(), "{}", bad.join("\n"));
    }
}
