use std::ops::Range;

use gpui::{
    App, Bounds, Font, FontStyle, FontWeight, Hsla, Pixels, Point, SharedString, StrikethroughStyle, TextAlign, TextRun, UnderlineStyle, Window, WrappedLine,
    point, px, size,
};
use tau_protocol::{Color, Look, Mark, MarkStyle};

use super::pad;
use crate::theme::Theme;

/// Part of a line: `from..to` of the text, shown at `at..at + len` of the line as it's shown.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Piece {
    pub(super) from: usize,
    pub(super) to: usize,
    pub(super) at: usize,
    pub(super) len: usize,
    pub(super) kind: Kind,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Kind {
    Text,
    Hidden,
    Shown,
}

/// Typeset, in place of part of a line: drawn over the room kept for it at `at` of the line as
/// it's shown.
#[derive(Clone)]
pub(super) struct Picture {
    pub(super) at: usize,
    pub(super) room: Pixels,
    pub(super) page: crate::typeset::Page,
    pub(super) centred: bool,
}

impl Picture {
    /// Drawn `by` times as large: to fit a column narrower than it.
    pub(super) fn fitted(&self, by: f32) -> Picture {
        let mut page = self.page.clone();
        (page.width, page.height, page.baseline) = (page.width * by, page.height * by, page.baseline.map(|baseline| baseline * by));
        page.images = std::sync::Arc::new(page.images.iter().map(|(image, tall)| (image.clone(), tall * by)).collect());
        Picture { room: self.room * by, page, ..self.clone() }
    }
}

/// A line as it's to be shown: where it is in the text, what's shown, and how.
pub(super) struct Plan {
    pub(super) start: usize,
    pub(super) end: usize,
    pub(super) shown: SharedString,
    pub(super) runs: Vec<TextRun>,
    pub(super) size: Pixels,
    pub(super) line_height: Pixels,
    pub(super) plain: Pixels,
    pub(super) pieces: Vec<Piece>,
    pub(super) pictures: Vec<Picture>,
}

/// A line as it was laid out: its plan, its top, and its shape.
pub(super) struct Shaped {
    pub(super) start: usize,
    pub(super) end: usize,
    pub(super) top: Pixels,
    pub(super) size: Pixels,
    pub(super) line_height: Pixels,
    pub(super) line: WrappedLine,
    pub(super) pieces: Vec<Piece>,
    pub(super) pictures: Vec<Picture>,
    pub(super) hang: Pixels,
}

impl Shaped {
    pub(super) fn height(&self) -> Pixels {
        self.line_height * (self.line.wrap_boundaries().len() + 1) as f32
    }

    /// Where what's shown at `at` is drawn: rows after the first moved in by `hang`.
    pub(super) fn place(&self, at: usize) -> Option<Point<Pixels>> {
        let within = self.line.position_for_index(at, self.line_height)?;
        Some(if within.y >= self.line_height { point(within.x + self.hang, within.y) } else { within })
    }

    /// What's shown nearest `at`.
    pub(super) fn index_for(&self, at: Point<Pixels>) -> usize {
        let at = if at.y >= self.line_height { point((at.x - self.hang).max(px(0.)), at.y) } else { point(at.x.max(px(0.)), at.y) };
        self.line.closest_index_for_position(at, self.line_height).unwrap_or_else(|at| at)
    }

    /// Where the baseline is, down from the top of a row.
    pub(super) fn baseline(&self) -> Pixels {
        let layout = &self.line.unwrapped_layout;
        (self.line_height - layout.ascent - layout.descent) / 2. + layout.ascent
    }

    pub(super) fn paint(&self, at: Point<Pixels>, background: bool, window: &mut Window, cx: &mut App) {
        let first = Bounds::new(point(px(-1e5), at.y), size(px(2e5), self.line_height));
        let rest = Bounds::new(point(px(-1e5), at.y + self.line_height), size(px(2e5), px(1e7)));
        let draw = |at: Point<Pixels>, mask: Bounds<Pixels>, window: &mut Window, cx: &mut App| {
            window.with_content_mask(Some(gpui::ContentMask { bounds: mask }), |window| {
                if background {
                    self.line.paint_background(at, self.line_height, TextAlign::Left, None, window, cx).ok();
                } else {
                    self.line.paint(at, self.line_height, TextAlign::Left, None, window, cx).ok();
                }
            });
        };
        if self.hang == px(0.) || self.line.wrap_boundaries().is_empty() {
            return draw(at, Bounds::new(point(px(-1e5), px(-1e7)), size(px(2e5), px(2e7))), window, cx);
        }
        draw(at, first, window, cx);
        draw(point(at.x + self.hang, at.y), rest, window, cx);
    }

    /// Where `at` (in the text) is shown, on this line.
    pub(super) fn shown_at(&self, at: usize) -> usize {
        shown_at(&self.pieces, at)
    }
}

pub(super) fn shown_at(pieces: &[Piece], at: usize) -> usize {
    for piece in pieces {
        match piece.kind {
            Kind::Text if piece.from <= at && at <= piece.to => return piece.at + (at - piece.from),
            Kind::Hidden | Kind::Shown if piece.from < at && at < piece.to => return piece.at,
            _ => {}
        }
    }
    pieces.last().map_or(0, |piece| piece.at + piece.len)
}

/// Where in the text what's shown at `at` is.
pub(super) fn source_at(pieces: &[Piece], at: usize) -> usize {
    for piece in pieces {
        if piece.at <= at && at <= piece.at + piece.len {
            match piece.kind {
                Kind::Text => return piece.from + (at - piece.at),
                Kind::Shown if at - piece.at <= piece.len / 2 => return piece.from,
                Kind::Shown => return piece.to,
                Kind::Hidden => {}
            }
        }
    }
    pieces.last().map_or(0, |piece| piece.to)
}

/// As last laid out: its lines, and where the text's top left was in the window.
pub(super) struct Laid {
    pub(super) lines: Vec<Shaped>,
    pub(super) origin: Point<Pixels>,
}

impl Laid {
    pub(super) fn line_of(&self, at: usize) -> Option<&Shaped> {
        let ix = self.lines.partition_point(|line| line.start <= at).saturating_sub(1);
        self.lines.get(ix)
    }

    /// Where `at` is drawn, in the text's own coordinates, and how tall its line is.
    pub(super) fn position(&self, at: usize) -> Option<(Point<Pixels>, Pixels)> {
        let line = self.line_of(at)?;
        let within = line.place(line.shown_at(at))?;
        Some((point(within.x, line.top + within.y), line.line_height))
    }

    /// Where the cursor's drawn at `at`, and how tall: as tall as the line's letters, in the
    /// middle of the line, where gpui sets them.
    pub(super) fn caret(&self, at: usize) -> Option<(Point<Pixels>, Pixels)> {
        let line = self.line_of(at)?;
        let (top, line_height) = self.position(at)?;
        let layout = &line.line.unwrapped_layout;
        let glyphs = layout.ascent + layout.descent;
        let height = if glyphs > px(0.) { glyphs } else { line.size * 1.2 }.min(line_height);
        Some((point(top.x, top.y + (line_height - height) / 2.), height))
    }

    /// The place in the text nearest `at`, in the text's own coordinates.
    pub(super) fn index_at(&self, at: Point<Pixels>) -> usize {
        let ix = self.lines.partition_point(|line| line.top <= at.y).saturating_sub(1);
        let Some(line) = self.lines.get(ix) else { return 0 };
        let y = (at.y - line.top).clamp(px(0.), line.height() - px(1.));
        let within = line.index_for(point(at.x, y));
        source_at(&line.pieces, within.min(line.line.len())).clamp(line.start, line.end)
    }

    pub(super) fn bottom(&self) -> Pixels {
        self.lines.last().map_or(px(0.), |line| line.top + line.height())
    }
}

/// What a line's text is shown in: the editor's own, as styled.
pub(super) struct Base {
    pub(super) font: Font,
    pub(super) mono: SharedString,
    pub(super) color: Hsla,
    pub(super) size: Pixels,
    pub(super) line_height: Pixels,
    pub(super) scale: f32,
    /// How wide a no-break space is: what room for a picture is kept with.
    pub(super) space: Pixels,
    /// Pixels to a pixel, on the screen.
    pub(super) dpi: f32,
}

impl Base {
    pub(super) fn run(&self, len: usize, style: &MarkStyle, theme: &Theme) -> TextRun {
        let tone = |color| crate::nodes::color(color, theme);
        let font = Font {
            family: if style.mono { self.mono.clone() } else { self.font.family.clone() },
            weight: if style.bold { FontWeight::BOLD } else { self.font.weight },
            style: if style.italic { FontStyle::Italic } else { self.font.style },
            ..self.font.clone()
        };
        let color = style.color.map_or(self.color, tone);
        TextRun {
            len,
            font,
            color,
            background_color: style.fill.map(|fill| tone(fill).opacity(0.3)),
            underline: style.underline.map(|under| UnderlineStyle { color: Some(tone(under)), thickness: px(1.5), wavy: style.wavy }),
            strikethrough: style.strike.then(|| StrikethroughStyle { thickness: px(1.5), color: Some(color) }),
        }
    }
}

/// `over` on top of `under`: what it says, where it says anything.
pub(super) fn layered(under: &MarkStyle, over: &MarkStyle) -> MarkStyle {
    MarkStyle {
        bold: under.bold || over.bold,
        italic: under.italic || over.italic,
        size: under.size.max(over.size),
        color: over.color.or(under.color),
        mono: under.mono || over.mono,
        underline: over.underline.or(under.underline),
        wavy: under.wavy || over.wavy,
        fill: over.fill.or(under.fill),
        strike: under.strike || over.strike,
    }
}

/// Each line of `text`, as `marks` say it's shown: a line break that a mark shows as something
/// else doesn't end its line, so the lines it joins wrap as one.
pub(super) fn plan(text: &str, marks: &[Mark], marked: Option<&Range<usize>>, base: &Base, theme: &Theme) -> Vec<Plan> {
    let ok = |at: usize| at <= text.len() && text.is_char_boundary(at);
    let mut joins: Vec<Range<usize>> = marks
        .iter()
        .filter(|mark| matches!(mark.look, Look::Show { .. }) && mark.from < mark.to && ok(mark.from) && ok(mark.to))
        .map(|mark| mark.from..mark.to)
        .collect();
    joins.sort_by_key(|range| range.start);
    let joined = |at: usize| {
        let ix = joins.partition_point(|range| range.start <= at);
        ix > 0 && at < joins[ix - 1].end
    };
    let mut starts = vec![0];
    starts.extend(text.match_indices('\n').filter(|(i, _)| !joined(*i)).map(|(i, _)| i + 1));
    let composing = marked.map(|range| Mark {
        from: range.start,
        to: range.end,
        look: Look::Style(MarkStyle { underline: Some(Color::Foreground), ..MarkStyle::default() }),
    });
    let mut on_line: Vec<Vec<&Mark>> = vec![vec![]; starts.len()];
    for mark in marks.iter().chain(composing.as_ref()).filter(|mark| mark.from <= mark.to && ok(mark.from) && ok(mark.to)) {
        let first = starts.partition_point(|&start| start <= mark.from).saturating_sub(1);
        let last = starts.partition_point(|&start| start < mark.to.max(mark.from + 1)).saturating_sub(1).max(first);
        for line in &mut on_line[first..=last] {
            line.push(mark);
        }
    }
    starts
        .iter()
        .enumerate()
        .map(|(ix, &start)| {
            let end = starts.get(ix + 1).map_or(text.len(), |next| next - 1);
            plan_line(text, start, end, &on_line[ix], base, theme)
        })
        .collect()
}

pub(super) fn plan_line(text: &str, start: usize, end: usize, marks: &[&Mark], base: &Base, theme: &Theme) -> Plan {
    let mut special: Vec<&Mark> = marks.iter().copied().filter(|mark| !matches!(mark.look, Look::Style(_)) && start <= mark.from && mark.to <= end).collect();
    special.sort_by_key(|mark| (mark.from, mark.to));
    let styles: Vec<(usize, usize, &MarkStyle)> = marks
        .iter()
        .filter_map(|mark| match &mark.look {
            Look::Style(style) => Some((mark.from.max(start), mark.to.min(end), style)),
            _ => None,
        })
        .collect();
    let mut size = styles.iter().filter_map(|(.., style)| style.size).max();
    let (mut shown, mut runs, mut pieces, mut pictures, mut at) = (String::new(), vec![], vec![], vec![], start);
    let text_piece = |from: usize, to: usize, shown: &mut String, runs: &mut Vec<TextRun>, pieces: &mut Vec<Piece>| {
        pieces.push(Piece { from, to, at: shown.len(), len: to - from, kind: Kind::Text });
        let mut cuts: Vec<usize> = styles.iter().flat_map(|(a, b, _)| [*a, *b]).filter(|cut| from < *cut && *cut < to).collect();
        cuts.extend([from, to]);
        cuts.sort_unstable();
        cuts.dedup();
        for pair in cuts.windows(2) {
            let style =
                styles.iter().filter(|(a, b, _)| *a <= pair[0] && pair[1] <= *b && a < b).fold(MarkStyle::default(), |under, (.., over)| layered(&under, over));
            runs.push(base.run(pair[1] - pair[0], &style, theme));
        }
        shown.push_str(&text[from..to]);
    };
    for mark in special {
        if mark.from < at {
            continue;
        }
        text_piece(at, mark.from, &mut shown, &mut runs, &mut pieces);
        match &mark.look {
            Look::Show { text: instead, style } => {
                let instead = instead.replace('\n', " ");
                size = size.max(style.size);
                pieces.push(Piece { from: mark.from, to: mark.to, at: shown.len(), len: instead.len(), kind: Kind::Shown });
                runs.push(base.run(instead.len(), style, theme));
                shown.push_str(&instead);
            }
            Look::Typeset { source, root } => match crate::typeset::math(source, root.as_deref(), f32::from(base.size), base.color, base.dpi, theme) {
                Some(page) if base.space > px(0.) => {
                    let room = px(page.width);
                    let spaces = (room / base.space).ceil().max(1.) as usize;
                    let kept = "\u{a0}".repeat(spaces);
                    pieces.push(Piece { from: mark.from, to: mark.to, at: shown.len(), len: kept.len(), kind: Kind::Shown });
                    let display = text[mark.from..].strip_prefix('$').is_some_and(|inner| inner.starts_with(char::is_whitespace))
                        && source.strip_suffix('$').is_some_and(|inner| inner.ends_with(char::is_whitespace));
                    let alone = text[start..mark.from].trim().is_empty() && text[mark.to..end].trim().is_empty();
                    pictures.push(Picture { at: shown.len(), room: base.space * spaces as f32, page, centred: display && alone });
                    runs.push(base.run(kept.len(), &MarkStyle::default(), theme));
                    shown.push_str(&kept);
                }
                _ => text_piece(mark.from, mark.to, &mut shown, &mut runs, &mut pieces),
            },
            Look::Hide => pieces.push(Piece { from: mark.from, to: mark.to, at: shown.len(), len: 0, kind: Kind::Hidden }),
            Look::Style(_) | Look::Note { .. } | Look::Ghost { .. } | Look::Choices { .. } => {}
        }
        at = mark.to;
    }
    text_piece(at, end, &mut shown, &mut runs, &mut pieces);
    let size = size.map_or(base.size, |size| px(f32::from(size)) * base.scale);
    let tallest = pictures.iter().map(|picture| px(picture.page.height)).fold(px(0.), Pixels::max);
    let plain = base.line_height * (size / base.size);
    let line_height = plain.max(tallest);
    Plan { start, end, shown: shown.into(), runs, line_height, plain, size, pieces, pictures }
}

/// Each line, shaped and wrapped at `width`, under the one before: what wraps hangs in, under
/// where its words begin (past its indent and its list marker), and math sits on its baseline.
pub(super) fn shape(plans: &[Plan], width: Pixels, window: &Window) -> Vec<Shaped> {
    let mut top = px(0.);
    let wrapped = |plan: &Plan, width: Pixels| {
        let shaped = window.text_system().shape_text(plan.shown.clone(), plan.size, &plan.runs, Some(width.max(px(20.))), None);
        shaped.ok().and_then(|mut lines| (!lines.is_empty()).then(|| lines.remove(0))).unwrap_or_default()
    };
    plans
        .iter()
        .map(|plan| {
            let fit = plan.pictures.iter().filter(|picture| picture.room > width).map(|picture| width / picture.room).fold(1f32, f32::min);
            let pictures: Vec<Picture> = match fit < 1. {
                true => plan.pictures.iter().map(|picture| picture.fitted(fit)).collect(),
                false => plan.pictures.clone(),
            };
            let mut line = wrapped(plan, if fit < 1. { px(1e6) } else { width });
            let mut hang = px(0.);
            if !line.wrap_boundaries().is_empty() {
                hang = line.unwrapped_layout.x_for_index(words_begin(&plan.shown)).min(width / 2.);
                if hang > px(0.) {
                    line = wrapped(plan, width - hang);
                }
            }
            let (ascent, descent) = (line.unwrapped_layout.ascent, line.unwrapped_layout.descent);
            let mut line_height = match fit < 1. {
                true => pictures.iter().map(|picture| px(picture.page.height)).fold(plan.plain, Pixels::max),
                false => plan.line_height,
            };
            if pictures.iter().any(|picture| picture.page.baseline.is_some()) {
                let tallest =
                    pictures.iter().filter(|picture| picture.page.baseline.is_none()).map(|picture| px(picture.page.height)).fold(plan.plain, Pixels::max);
                let above = pictures.iter().filter_map(|picture| picture.page.baseline).map(px).fold(px(0.), Pixels::max);
                let below = pictures.iter().filter_map(|picture| Some(px(picture.page.height - picture.page.baseline?))).fold(px(0.), Pixels::max);
                line_height = tallest.max(above * 2. - ascent + descent).max(below * 2. + ascent - descent);
            }
            let laid = Shaped { start: plan.start, end: plan.end, top, size: plan.size, line_height, line, pieces: plan.pieces.clone(), pictures, hang };
            top += laid.height();
            laid
        })
        .collect()
}

/// Where a line's words begin, as shown: past its indent and a list marker.
pub(super) fn words_begin(shown: &str) -> usize {
    let indent = shown.len() - shown.trim_start().len();
    let rest = &shown[indent..];
    let numbered = rest.find(|c: char| !c.is_ascii_digit()).filter(|&at| at > 0 && rest[at..].starts_with(['.', ')'])).map(|at| at + 1);
    let marker = ["•", "‣", "–", "-", "+", "*"].iter().find(|marker| rest.starts_with(**marker)).map(|marker| marker.len()).or(numbered);
    match marker {
        Some(len) if rest[len..].starts_with(char::is_whitespace) => {
            let after = &rest[len..];
            indent + len + (after.len() - after.trim_start().len())
        }
        _ => indent,
    }
}

/// How wide the text is in `width`, and how far in from its left.
pub(super) fn column(look: Option<u16>, scale: f32, width: Pixels) -> (Pixels, Pixels) {
    let room = width - pad().x * 2.;
    let column = look.map_or(room, |wanted| (px(f32::from(wanted)) * scale).min(room));
    (column, pad().x + (room - column) / 2.)
}
