use std::ops::Range;
use std::sync::Arc;

use hayro_interpret::font::Glyph as Drawn;
use hayro_interpret::hayro_cmap::BfString;
use hayro_interpret::{
    BlendMode, ClipPath, Context, Device, GlyphDrawMode, Image, InterpreterCache, InterpreterSettings, Paint, PathDrawMode, SoftMask, TransformExt as _,
    interpret_page,
};
use std::collections::{HashMap, HashSet};

use hayro_syntax::Pdf;
use hayro_syntax::object::{Array, Dict, MaybeRef, Name, Object, ObjectIdentifier, String as PdfString};
use kurbo::{Affine, BezPath, Point, Rect, Vec2};

#[derive(Clone, Debug, PartialEq)]
pub struct Glyph {
    pub text: String,
    pub x: f32,
    pub baseline: f32,
    pub end: f32,
    pub size: f32,
    pub across: f32,
    pub dir: (f32, f32),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Page {
    pub width: f32,
    pub height: f32,
    pub glyphs: Vec<Glyph>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Box {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

#[derive(Default)]
struct Collect {
    glyphs: Vec<Glyph>,
}

impl<'a> Device<'a> for Collect {
    fn set_soft_mask(&mut self, _: Option<SoftMask<'a>>) {}
    fn set_blend_mode(&mut self, _: BlendMode) {}
    fn draw_path(&mut self, _: &BezPath, _: Affine, _: &Paint<'a>, _: &PathDrawMode) {}
    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'a>>, _: BlendMode) {}
    fn draw_glyph(&mut self, glyph: &Drawn<'a>, transform: Affine, glyph_transform: Affine, _: &Paint<'a>, _: &GlyphDrawMode) {
        let m = transform * glyph_transform;
        let origin = m * Point::ZERO;
        let size = (m * Point::new(0., 1000.) - origin).hypot();
        let advance = match glyph {
            Drawn::Outline(g) => g.advance_width().filter(|w| *w > 0.).map(f64::from).unwrap_or_else(|| kurbo::Shape::bounding_box(&g.outline()).x1.max(300.)),
            Drawn::Type3(_) => 500.,
        };
        let end = m * Point::new(advance, 0.);
        let base = m * Point::new(1000., 0.) - origin;
        let dir = if base.hypot() > 0. { base / base.hypot() } else { Vec2::new(1., 0.) };
        let text = match glyph.as_unicode() {
            Some(BfString::Char(c)) => ligature(c).map_or_else(|| c.to_string(), str::to_string),
            Some(BfString::String(s)) => s,
            None => '\u{FFFD}'.to_string(),
        };
        self.glyphs.push(Glyph {
            text,
            x: origin.x as f32,
            baseline: origin.y as f32,
            end: end.x as f32,
            size: size as f32,
            across: (end - origin).hypot() as f32,
            dir: (dir.x as f32, dir.y as f32),
        });
    }
    fn draw_image(&mut self, _: Image<'a, '_>, _: Affine) {}
    fn pop_clip_path(&mut self) {}
    fn pop_transparency_group(&mut self) {}
}

fn ligature(c: char) -> Option<&'static str> {
    Some(match c {
        '\u{FB00}' => "ff",
        '\u{FB01}' => "fi",
        '\u{FB02}' => "fl",
        '\u{FB03}' => "ffi",
        '\u{FB04}' => "ffl",
        '\u{FB05}' | '\u{FB06}' => "st",
        _ => return None,
    })
}

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub title: String,
    pub depth: usize,
    pub page: usize,
    pub at: f32,
}

pub struct Doc {
    pub pages: Vec<Page>,
    pub outline: Vec<Entry>,
}

pub fn pages(bytes: Vec<u8>) -> Result<Doc, String> {
    let pdf = Pdf::new(Arc::new(bytes)).map_err(|e| format!("not a PDF it can read ({e:?})"))?;
    let cache = InterpreterCache::new();
    let mut ids = vec![];
    let pages = pdf
        .pages()
        .iter()
        .map(|page| {
            let (width, height) = page.render_dimensions();
            let bounds = Rect::new(0., 0., width as f64, height as f64);
            let transform = page.initial_transform(true).to_kurbo();
            ids.push((page.raw().obj_id(), transform));
            let mut context = Context::new(transform, bounds, &cache, page.xref(), InterpreterSettings::default());
            let mut collect = Collect::default();
            interpret_page(page, &mut context, &mut collect);
            Page { width, height, glyphs: collect.glyphs }
        })
        .collect::<Vec<_>>();
    let outline = outline(&pdf, &ids, &pages);
    Ok(Doc { pages, outline })
}

struct Outline<'a, 'b> {
    root: Dict<'a>,
    ids: &'b [(Option<ObjectIdentifier>, Affine)],
    pages: &'b [Page],
    named: Option<HashMap<Vec<u8>, Object<'a>>>,
    seen: HashSet<ObjectIdentifier>,
    entries: Vec<Entry>,
}

const MOST: usize = 5000;

fn outline(pdf: &Pdf, ids: &[(Option<ObjectIdentifier>, Affine)], pages: &[Page]) -> Vec<Entry> {
    let xref = pdf.xref();
    let Some(root) = xref.get::<Dict>(xref.root_id()) else { return vec![] };
    let Some(first) = root.get::<Dict>("Outlines").and_then(|outlines| outlines.get::<Dict>("First")) else { return vec![] };
    let mut walk = Outline { root, ids, pages, named: None, seen: HashSet::new(), entries: vec![] };
    walk.items(first, 0);
    walk.entries
}

impl<'a> Outline<'a, '_> {
    fn items(&mut self, first: Dict<'a>, depth: usize) {
        let mut item = Some(first);
        while let Some(dict) = item.take() {
            if self.entries.len() >= MOST || depth > 32 || dict.obj_id().is_some_and(|id| !self.seen.insert(id)) {
                return;
            }
            let title = dict.get::<PdfString>("Title").map(|title| decoded(title.as_bytes())).unwrap_or_default();
            let target = dict
                .get::<Object>("Dest")
                .or_else(|| dict.get::<Dict>("A").filter(|a| a.get::<Name>("S").is_some_and(|s| s.as_str() == "GoTo")).and_then(|a| a.get::<Object>("D")))
                .and_then(|dest| self.target(dest, 0));
            let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
            if let Some((page, at)) = target.filter(|_| !title.is_empty()) {
                self.entries.push(Entry { title, depth, page, at });
            }
            if let Some(child) = dict.get::<Dict>("First") {
                self.items(child, depth + 1);
            }
            item = dict.get::<Dict>("Next");
        }
    }

    fn target(&mut self, dest: Object<'a>, hops: usize) -> Option<(usize, f32)> {
        match dest {
            Object::Array(array) => self.explicit(array),
            Object::Dict(dict) if hops < 4 => self.target(dict.get::<Object>("D")?, hops + 1),
            Object::Name(name) if hops < 4 => {
                let found = self.root.get::<Dict>("Dests").and_then(|dests| dests.get::<Object>(name.as_str().as_bytes()));
                let found = found.or_else(|| self.named().get(name.as_str().as_bytes()).cloned())?;
                self.target(found, hops + 1)
            }
            Object::String(string) if hops < 4 => {
                let found = self.named().get(string.as_bytes()).cloned()?;
                self.target(found, hops + 1)
            }
            _ => None,
        }
    }

    fn explicit(&self, array: Array<'a>) -> Option<(usize, f32)> {
        let mut items = array.raw_iter();
        let page = match items.next()? {
            MaybeRef::Ref(at) => {
                let id = ObjectIdentifier::from(at);
                self.ids.iter().position(|(page, _)| *page == Some(id))?
            }
            MaybeRef::NotRef(Object::Number(n)) => usize::try_from(n.as_i64()).ok().filter(|n| *n < self.ids.len())?,
            _ => return None,
        };
        let number = |item: Option<MaybeRef<Object<'a>>>| match item {
            Some(MaybeRef::NotRef(Object::Number(n))) => Some(n.as_f64()),
            _ => None,
        };
        let top = match items.next() {
            Some(MaybeRef::NotRef(Object::Name(kind))) => match kind.as_str() {
                "XYZ" => {
                    items.next();
                    number(items.next())
                }
                "FitH" | "FitBH" => number(items.next()),
                "FitR" => {
                    items.next();
                    items.next();
                    items.next();
                    number(items.next())
                }
                _ => None,
            },
            _ => None,
        };
        let height = self.pages[page].height.max(1.);
        let at = top.map_or(0., |top| {
            let y = (self.ids[page].1 * Point::new(0., top)).y as f32;
            ((y - 24.) / height).clamp(0., 1.)
        });
        Some((page, at))
    }

    fn named(&mut self) -> &HashMap<Vec<u8>, Object<'a>> {
        if self.named.is_none() {
            let mut named = HashMap::new();
            if let Some(tree) = self.root.get::<Dict>("Names").and_then(|names| names.get::<Dict>("Dests")) {
                leaves(tree, 0, &mut named);
            }
            self.named = Some(named);
        }
        self.named.as_ref().expect("just made")
    }
}

fn leaves<'a>(node: Dict<'a>, depth: usize, named: &mut HashMap<Vec<u8>, Object<'a>>) {
    if depth > 32 || named.len() > 200_000 {
        return;
    }
    if let Some(names) = node.get::<Array>("Names") {
        let mut items = names.iter::<Object>();
        while let (Some(key), Some(value)) = (items.next(), items.next()) {
            if let Object::String(key) = key {
                named.insert(key.as_bytes().to_vec(), value);
            }
        }
    }
    if let Some(kids) = node.get::<Array>("Kids") {
        for kid in kids.iter::<Dict>() {
            leaves(kid, depth + 1, named);
        }
    }
}

fn decoded(bytes: &[u8]) -> String {
    match bytes {
        [0xfe, 0xff, rest @ ..] => {
            let units: Vec<u16> = rest.as_chunks::<2>().0.iter().map(|pair| u16::from_be_bytes(*pair)).collect();
            char::decode_utf16(units).map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER)).collect()
        }
        [0xef, 0xbb, 0xbf, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        _ => bytes.iter().map(|b| *b as char).collect(),
    }
}

impl Glyph {
    fn after(&self, last: &Glyph) -> Option<char> {
        let (dx, dy) = (self.x - last.x - last.dir.0 * last.across, self.baseline - last.baseline - last.dir.1 * last.across);
        let along = dx * last.dir.0 + dy * last.dir.1;
        let across = (dx * last.dir.1 - dy * last.dir.0).abs();
        let size = last.size.min(self.size);
        if across > last.size.max(self.size) * 0.5 {
            Some('\n')
        } else if along > size * 0.12 || along < -size {
            Some(' ')
        } else {
            None
        }
    }
}

impl Page {
    pub fn text(&self) -> String {
        let mut out = String::new();
        for (ix, glyph) in self.glyphs.iter().enumerate() {
            if let Some(gap) = ix.checked_sub(1).and_then(|last| glyph.after(&self.glyphs[last])) {
                out.push(gap);
            }
            out.push_str(&glyph.text);
        }
        out
    }

    pub fn words(&self, glyphs: Range<usize>) -> String {
        let mut out = String::new();
        for ix in glyphs.clone() {
            let glyph = &self.glyphs[ix];
            if ix > glyphs.start && glyph.after(&self.glyphs[ix - 1]).is_some() {
                out.push(' ');
            }
            out.push_str(&glyph.text);
        }
        out
    }

    pub fn find(&self, quote: &str) -> Option<Range<usize>> {
        let mut flat: Vec<char> = vec![];
        let mut owner = vec![];
        for (ix, glyph) in self.glyphs.iter().enumerate() {
            for c in glyph.text.chars().filter(|c| !c.is_whitespace()) {
                flat.extend(c.to_lowercase());
                owner.resize(flat.len(), ix);
            }
        }
        let wanted: Vec<char> = quote.chars().filter(|c| !c.is_whitespace()).flat_map(char::to_lowercase).map(plain).collect();
        if wanted.is_empty() {
            return None;
        }
        let same = |a: char, b: char| a == b || a == '\u{FFFD}' || plain(a) == b;
        let at = (0..flat.len().saturating_sub(wanted.len() - 1)).find(|&i| wanted.iter().enumerate().all(|(k, &w)| same(flat[i + k], w)))?;
        Some(owner[at]..owner[at + wanted.len() - 1] + 1)
    }

    pub fn nearest(&self, x: f32, y: f32) -> Option<usize> {
        let distance = |glyph: &Glyph| {
            let top = glyph.baseline - glyph.size * 0.75;
            let bottom = glyph.baseline + glyph.size * 0.25;
            let dx = if x < glyph.x {
                glyph.x - x
            } else if x > glyph.end {
                x - glyph.end
            } else {
                0.
            };
            let dy = if y < top {
                top - y
            } else if y > bottom {
                y - bottom
            } else {
                0.
            };
            dx + dy * 3.
        };
        self.glyphs.iter().enumerate().filter(|(_, g)| !g.text.trim().is_empty()).min_by(|a, b| distance(a.1).total_cmp(&distance(b.1))).map(|(ix, _)| ix)
    }

    pub fn boxes(&self, glyphs: Range<usize>) -> Vec<Box> {
        let mut lines: Vec<Vec<&Glyph>> = vec![];
        for glyph in &self.glyphs[glyphs.start.min(self.glyphs.len())..glyphs.end.min(self.glyphs.len())] {
            if glyph.text.trim().is_empty() {
                continue;
            }
            match lines.last_mut() {
                Some(line) if (line[0].baseline - glyph.baseline).abs() < line[0].size.max(glyph.size) * 0.6 => line.push(glyph),
                _ => lines.push(vec![glyph]),
            }
        }
        let boxes: Vec<Box> = lines
            .into_iter()
            .map(|line| {
                let mut sizes: Vec<f32> = line.iter().map(|g| g.size).collect();
                sizes.sort_by(f32::total_cmp);
                let size = sizes[sizes.len() / 2];
                let mut baselines: Vec<f32> = line.iter().map(|g| g.baseline).collect();
                baselines.sort_by(f32::total_cmp);
                let baseline = baselines[baselines.len() / 2];
                let left = line.iter().map(|g| g.x.min(g.end)).fold(f32::MAX, f32::min);
                let right = line.iter().map(|g| g.x.max(g.end)).fold(f32::MIN, f32::max);
                Box { x: left, y: baseline - size * 0.78, width: right - left, height: size }
            })
            .collect();
        let mut merged: Vec<Box> = vec![];
        for b in boxes {
            match merged.last_mut() {
                Some(last) if b.x >= last.x && b.x <= last.x + last.width + last.height && (b.y - last.y).abs() < last.height => {
                    last.width = last.width.max(b.x + b.width - last.x);
                }
                _ => merged.push(b),
            }
        }
        merged
    }
}

fn plain(c: char) -> char {
    match c {
        '\u{2018}' | '\u{2019}' | '\u{2032}' => '\'',
        '\u{201C}' | '\u{201D}' => '"',
        '\u{2212}' | '\u{2013}' | '\u{2014}' => '-',
        c => c,
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn titles_are_decoded_from_utf16_utf8_or_latin1() {
        assert_eq!(super::decoded(&[0xfe, 0xff, 0x00, 0x41, 0x00, 0xe9]), "Aé");
        assert_eq!(super::decoded(&[0xef, 0xbb, 0xbf, b'h', 0xc3, 0xa9]), "hé");
        assert_eq!(super::decoded(b"Intro"), "Intro");
    }
}
