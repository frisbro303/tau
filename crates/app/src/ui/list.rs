use gpui::{Div, ElementId, Stateful, div, prelude::*};

use crate::theme::Theme;
use crate::zoom::px;

pub const ROWS: usize = 12;

const JUMP: usize = ROWS / 2;

pub fn step(picked: usize, by: isize, count: usize) -> usize {
    if count == 0 { 0 } else { (picked as isize + by).rem_euclid(count as isize) as usize }
}

pub fn jump(picked: usize, by: isize, count: usize) -> usize {
    picked.saturating_add_signed(by * JUMP as isize).min(count.saturating_sub(1))
}

pub fn row(id: impl Into<ElementId>, picked: bool, theme: &Theme) -> Stateful<Div> {
    div().id(id).flex().gap_3().px_2().py(px(3.)).rounded_sm().cursor_pointer().when(picked, |d| d.bg(theme.user_message))
}
