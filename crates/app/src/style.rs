use gpui::{
    AbsoluteLength, BoxShadow, CursorStyle, DefiniteLength, FontStyle, FontWeight, Hsla, Styled, TextAlign as GpuiAlign, TextOverflow, WhiteSpace,
    linear_color_stop, linear_gradient, point, px, relative,
};
use tau_protocol::{Align, Background, Cursor, Direction, Display, Font, Justify, Length, Overflow, Paint, Position, REFERENCE, Sides, Style, TextAlign};

use crate::theme::Theme;

pub fn reference() -> f32 {
    REFERENCE * crate::zoom::get()
}

pub fn pixels(length: Length, of: f32) -> Option<f32> {
    match length {
        Length::Rem(rem) => Some(rem * reference()),
        Length::Px(px) => Some(px * crate::zoom::get()),
        Length::Percent(percent) => Some(of * percent / 100.),
        Length::Auto => None,
    }
}

fn length(length: Length) -> gpui::Length {
    match length {
        Length::Percent(percent) => relative(percent / 100.).into(),
        Length::Auto => gpui::Length::Auto,
        set => px(pixels(set, 0.).unwrap_or_default()).into(),
    }
}

fn definite(length: Length) -> DefiniteLength {
    match length {
        Length::Percent(percent) => relative(percent / 100.),
        set => px(pixels(set, 0.).unwrap_or_default()).into(),
    }
}

fn absolute(length: Length) -> AbsoluteLength {
    px(pixels(length, 0.).unwrap_or_default()).into()
}

pub fn paint(paint: Paint, theme: &Theme) -> Hsla {
    match paint {
        Paint::Theme(color) => crate::nodes::color(color, theme),
        Paint::Rgba(rgba) => gpui::rgba(rgba).into(),
    }
}

fn sides<T>(sides: &Sides, to: impl Fn(Length) -> T) -> [Option<T>; 4] {
    [sides.top.map(&to), sides.right.map(&to), sides.bottom.map(&to), sides.left.map(&to)]
}

pub fn styled<E: Styled>(mut e: E, s: &Style, theme: &Theme) -> E {
    if let Some(display) = s.display {
        e = match display {
            Display::Flex => e.flex(),
            Display::Grid { columns } => e.grid().grid_cols(columns),
            Display::None => e.hidden(),
        };
    }
    if let Some(direction) = s.direction {
        e = match direction {
            Direction::Column => e.flex_col(),
            Direction::Row => e.flex_row(),
            Direction::ColumnReverse => e.flex_col_reverse(),
            Direction::RowReverse => e.flex_row_reverse(),
        };
    }
    if let Some(wrap) = s.wrap {
        e = if wrap { e.flex_wrap() } else { e.flex_nowrap() };
    }
    if let Some(align) = s.align {
        e = match align {
            Align::Start => e.items_start(),
            Align::Center => e.items_center(),
            Align::End => e.items_end(),
            Align::Stretch => e.items_stretch(),
            Align::Baseline => e.items_baseline(),
        };
    }
    if let Some(align) = s.align_self {
        e = match align {
            Align::Start => e.self_start(),
            Align::Center => e.self_center(),
            Align::End => e.self_end(),
            Align::Stretch => e.self_stretch(),
            Align::Baseline => e.self_baseline(),
        };
    }
    if let Some(justify) = s.justify {
        e = match justify {
            Justify::Start => e.justify_start(),
            Justify::Center => e.justify_center(),
            Justify::End => e.justify_end(),
            Justify::Between => e.justify_between(),
            Justify::Around => e.justify_around(),
            Justify::Evenly => e.justify_evenly(),
        };
    }
    if let Some(gap) = s.gap {
        e = e.gap(definite(gap));
    }
    if let Some(position) = s.position {
        e = match position {
            Position::Relative => e.relative(),
            Position::Absolute => e.absolute(),
        };
    }
    if let Some(overflow) = s.overflow_x {
        e = match overflow {
            Overflow::Visible => e,
            Overflow::Hidden | Overflow::Scroll => e.overflow_x_hidden(),
        };
    }
    if let Some(overflow) = s.overflow_y {
        e = match overflow {
            Overflow::Visible => e,
            Overflow::Hidden | Overflow::Scroll => e.overflow_y_hidden(),
        };
    }
    {
        let r = e.style();
        let [top, right, bottom, left] = sides(&s.padding, definite);
        (r.padding.top, r.padding.right, r.padding.bottom, r.padding.left) =
            (top.or(r.padding.top), right.or(r.padding.right), bottom.or(r.padding.bottom), left.or(r.padding.left));
        let [top, right, bottom, left] = sides(&s.margin, length);
        (r.margin.top, r.margin.right, r.margin.bottom, r.margin.left) =
            (top.or(r.margin.top), right.or(r.margin.right), bottom.or(r.margin.bottom), left.or(r.margin.left));
        let [top, right, bottom, left] = sides(&s.inset, length);
        (r.inset.top, r.inset.right, r.inset.bottom, r.inset.left) =
            (top.or(r.inset.top), right.or(r.inset.right), bottom.or(r.inset.bottom), left.or(r.inset.left));
        if let Some(width) = s.width {
            r.size.width = Some(length(width));
        }
        if let Some(height) = s.height {
            r.size.height = Some(length(height));
        }
        if let Some(width) = s.min_width {
            r.min_size.width = Some(length(width));
        }
        if let Some(height) = s.min_height {
            r.min_size.height = Some(length(height));
        }
        if let Some(width) = s.max_width {
            r.max_size.width = Some(length(width));
        }
        if let Some(height) = s.max_height {
            r.max_size.height = Some(length(height));
        }
        if let Some(grow) = s.grow {
            r.flex_grow = Some(grow);
        }
        if let Some(shrink) = s.shrink {
            r.flex_shrink = Some(shrink);
        }
        if let Some(basis) = s.basis {
            r.flex_basis = Some(length(basis));
        }
        if let Some(aspect) = s.aspect {
            r.aspect_ratio = Some(aspect);
        }
        if let Some(border) = &s.border {
            let [top, right, bottom, left] = sides(&border.width, absolute);
            (r.border_widths.top, r.border_widths.right, r.border_widths.bottom, r.border_widths.left) = (top, right, bottom, left);
            r.border_color = Some(paint(border.color, theme));
            if border.dashed {
                r.border_style = Some(gpui::BorderStyle::Dashed);
            }
        }
        if let Some(radius) = s.radius {
            let corner = |rem: f32| Some(AbsoluteLength::from(px(rem * reference())));
            (r.corner_radii.top_left, r.corner_radii.top_right, r.corner_radii.bottom_right, r.corner_radii.bottom_left) =
                (corner(radius.top_left), corner(radius.top_right), corner(radius.bottom_right), corner(radius.bottom_left));
        }
        if !s.shadows.is_empty() {
            let shadow = |shadow: &tau_protocol::Shadow| BoxShadow {
                color: paint(shadow.color, theme),
                offset: point(px(pixels(shadow.x, 0.).unwrap_or_default()), px(pixels(shadow.y, 0.).unwrap_or_default())),
                blur_radius: px(pixels(shadow.blur, 0.).unwrap_or_default()),
                spread_radius: px(pixels(shadow.spread, 0.).unwrap_or_default()),
                inset: false,
            };
            r.box_shadow = Some(s.shadows.iter().map(shadow).collect());
        }
        if let Some(opacity) = s.opacity {
            r.opacity = Some(opacity);
        }
    }
    if let Some(background) = s.background {
        e = match background {
            Background::Paint(fill) => e.bg(paint(fill, theme)),
            Background::Linear { angle, from, to } => {
                e.bg(linear_gradient(angle, linear_color_stop(paint(from, theme), 0.), linear_color_stop(paint(to, theme), 1.)))
            }
        };
    }
    if let Some(cursor) = s.cursor {
        e = e.cursor(match cursor {
            Cursor::Arrow => CursorStyle::Arrow,
            Cursor::Pointer => CursorStyle::PointingHand,
            Cursor::Text => CursorStyle::IBeam,
            Cursor::Grab => CursorStyle::OpenHand,
            Cursor::Grabbing => CursorStyle::ClosedHand,
            Cursor::ResizeColumn => CursorStyle::ResizeColumn,
            Cursor::ResizeRow => CursorStyle::ResizeRow,
            Cursor::NotAllowed => CursorStyle::OperationNotAllowed,
        });
    }
    if let Some(color) = s.color {
        e = e.text_color(paint(color, theme));
    }
    if let Some(size) = s.size {
        e = e.text_size(px(pixels(size, reference()).unwrap_or(reference()))).line_height(relative(s.leading.unwrap_or(1.3)));
    } else if let Some(leading) = s.leading {
        e = e.line_height(relative(leading));
    }
    if let Some(weight) = s.weight {
        e = e.font_weight(FontWeight(f32::from(weight)));
    }
    if let Some(italic) = s.italic {
        e.text_style().font_style = Some(if italic { FontStyle::Italic } else { FontStyle::Normal });
    }
    if let Some(font) = &s.font {
        e = e.font_family(match font {
            Font::Ui => theme.ui_font.clone(),
            Font::Mono => theme.mono_font.clone(),
            Font::Named(name) => name.clone().into(),
        });
    }
    if let Some(align) = s.text_align {
        e.text_style().text_align = Some(match align {
            TextAlign::Left => GpuiAlign::Left,
            TextAlign::Center => GpuiAlign::Center,
            TextAlign::Right => GpuiAlign::Right,
        });
    }
    if s.underline == Some(true) {
        e = e.underline();
    }
    if s.strike == Some(true) {
        e = e.line_through();
    }
    if let Some(nowrap) = s.nowrap {
        e.text_style().white_space = Some(if nowrap { WhiteSpace::Nowrap } else { WhiteSpace::Normal });
    }
    if s.truncate == Some(true) {
        e.text_style().white_space = Some(WhiteSpace::Nowrap);
        e.text_style().text_overflow = Some(TextOverflow::Truncate("…".into()));
    }
    if let Some(lines) = s.lines {
        e = e.line_clamp(usize::from(lines));
    }
    e
}
