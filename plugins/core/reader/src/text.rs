use std::ops::Range;
use std::sync::Arc;

use hayro_interpret::font::Glyph as Drawn;
use hayro_interpret::hayro_cmap::BfString;
use hayro_interpret::{
    BlendMode, ClipPath, Context, Device, GlyphDrawMode, Image, InterpreterCache, InterpreterSettings, Paint, PathDrawMode, SoftMask, TransformExt as _,
    interpret_page,
};
use hayro_syntax::Pdf;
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

pub fn pages(bytes: Vec<u8>) -> Result<Vec<Page>, String> {
    let pdf = Pdf::new(Arc::new(bytes)).map_err(|e| format!("not a PDF it can read ({e:?})"))?;
    let cache = InterpreterCache::new();
    Ok(pdf
        .pages()
        .iter()
        .map(|page| {
            let (width, height) = page.render_dimensions();
            let bounds = Rect::new(0., 0., width as f64, height as f64);
            let mut context = Context::new(page.initial_transform(true).to_kurbo(), bounds, &cache, page.xref(), InterpreterSettings::default());
            let mut collect = Collect::default();
            interpret_page(page, &mut context, &mut collect);
            Page { width, height, glyphs: collect.glyphs }
        })
        .collect())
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

#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub page: usize,
    pub glyphs: Range<usize>,
    pub paragraph: usize,
}

impl Page {
    fn rows(&self) -> Vec<Range<usize>> {
        let mut rows: Vec<Range<usize>> = vec![];
        let mut last: Option<&Glyph> = None;
        for (ix, glyph) in self.glyphs.iter().enumerate() {
            if glyph.text.trim().is_empty() {
                continue;
            }
            let broken = last.is_none_or(|last| {
                let size = last.size.max(glyph.size);
                let drop = (glyph.baseline - last.baseline).abs();
                drop > size * 0.9 || (glyph.x < last.x - size * 3. && drop > size * 0.3)
            });
            match rows.last_mut() {
                Some(row) if !broken => row.end = ix + 1,
                _ => rows.push(ix..ix + 1),
            }
            last = Some(glyph);
        }
        rows
    }

    fn baseline(&self, row: &Range<usize>) -> f32 {
        let mut baselines: Vec<f32> = self.glyphs[row.clone()].iter().filter(|g| !g.text.trim().is_empty()).map(|g| g.baseline).collect();
        baselines.sort_by(f32::total_cmp);
        baselines.get(baselines.len() / 2).copied().unwrap_or(0.)
    }
}

pub fn lines(pages: &[Page]) -> Vec<Line> {
    let mut out = vec![];
    let mut paragraph = 0;
    for (page_ix, page) in pages.iter().enumerate() {
        let rows = page.rows();
        let baselines: Vec<f32> = rows.iter().map(|row| page.baseline(row)).collect();
        let edges: Vec<(f32, f32, f32)> = rows
            .iter()
            .map(|row| {
                let glyphs = page.glyphs[row.clone()].iter().filter(|g| !g.text.trim().is_empty());
                let (left, right, size) = glyphs.fold((f32::MAX, f32::MIN, 0f32), |(l, r, s), g| (l.min(g.x), r.max(g.end), s.max(g.size)));
                (left, right, size)
            })
            .collect();
        let mut steps: Vec<f32> = baselines.windows(2).map(|w| w[1] - w[0]).filter(|step| *step > 0.).collect();
        steps.sort_by(f32::total_cmp);
        let usual = steps.get(steps.len() / 2).copied().unwrap_or(12.);
        let short = |ix: usize| {
            let (left, right, size) = edges[ix];
            let edge = edges.iter().filter(|(l, ..)| (l - left).abs() < 30.).map(|(_, r, _)| *r).fold(f32::MIN, f32::max);
            right < edge - size * 3.
        };
        for (ix, row) in rows.into_iter().enumerate() {
            let step = ix.checked_sub(1).map(|last| baselines[ix] - baselines[last]);
            let broken = step.is_none_or(|step| step <= 0. || step > usual * 1.2) || short(ix - 1);
            if !out.is_empty() && broken {
                paragraph += 1;
            }
            out.push(Line { page: page_ix, glyphs: row, paragraph });
        }
    }
    out
}
