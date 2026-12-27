//! Small icons, drawn as shapes on a 24 by 24 grid: the mic that dictates, and send.

use gpui::{AnyElement, Context, MouseButton, div, prelude::*, px};
use tau_protocol::{Canvas, Color, Segment, Shape, Stroke, ViewBox};

use crate::theme::theme;

fn line(color: Color) -> Option<Stroke> {
    Some(Stroke { paint: color.into(), width: 2., dashed: false })
}

fn path(segments: Vec<Segment>, color: Color) -> Shape {
    Shape::Path { segments, closed: false, fill: None, stroke: line(color) }
}

pub fn mic(color: Color) -> Vec<Shape> {
    use Segment::*;
    vec![
        Shape::Rect { x: 9., y: 2., width: 6., height: 12., radius: 3., fill: None, stroke: line(color) },
        path(
            vec![
                Move { x: 19., y: 10. },
                Line { x: 19., y: 12. },
                Cubic { c1x: 19., c1y: 15.87, c2x: 15.87, c2y: 19., x: 12., y: 19. },
                Cubic { c1x: 8.13, c1y: 19., c2x: 5., c2y: 15.87, x: 5., y: 12. },
                Line { x: 5., y: 10. },
            ],
            color,
        ),
        path(vec![Move { x: 12., y: 19. }, Line { x: 12., y: 22. }], color),
    ]
}

pub fn send(color: Color) -> Vec<Shape> {
    use Segment::*;
    vec![
        path(vec![Move { x: 12., y: 19. }, Line { x: 12., y: 5. }], color),
        path(vec![Move { x: 5., y: 12. }, Line { x: 12., y: 5. }, Line { x: 19., y: 12. }], color),
    ]
}

/// `shapes` as a button, pressed with `pressed`.
pub fn button<V: 'static>(id: &'static str, shapes: Vec<Shape>, pressed: impl Fn(&mut V, &mut Context<V>) + 'static, cx: &mut Context<V>) -> AnyElement {
    let theme = theme(cx).clone();
    let drawn = Canvas { view: Some(ViewBox { x: 0., y: 0., width: 24., height: 24. }), shapes, ..Canvas::default() };
    div()
        .id(id)
        .flex_none()
        .size(crate::zoom::px(22.))
        .p(crate::zoom::px(4.))
        .rounded(px(5.))
        .cursor_pointer()
        .hover(|s| s.bg(theme.muted_foreground.opacity(0.15)))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |view, _, _, cx| {
                cx.stop_propagation();
                pressed(view, cx);
            }),
        )
        .child(crate::draw::canvas_of(&drawn, &theme))
        .into_any_element()
}
