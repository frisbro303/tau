//! A scrollbar for a scrolled `div`: a thumb along its right edge, as long as the part
//! of what's in it that shows. Drag the thumb to scroll; click the track to go there.
//! Not shown when everything fits.

use gpui::{
    Bounds, CursorStyle, DispatchPhase, Hsla, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, ScrollHandle, Styled, canvas,
    point, px, quad, size,
};

const WIDTH: f32 = 10.;

/// While a thumb's dragged: where the mouse went down, and where the content was then.
/// The canvas is made anew each frame; this outlasts it.
#[derive(Default)]
struct Dragging(Option<(f32, f32)>);

impl gpui::Global for Dragging {}
const MIN_THUMB: f32 = 24.;

/// Where the thumb is, and how far it can go: in the track's pixels.
struct Geometry {
    track: Bounds<Pixels>,
    thumb: Bounds<Pixels>,
    /// How far the content scrolls, and the thumb travels.
    scroll: f32,
    travel: f32,
}

fn geometry(handle: &ScrollHandle, track: Bounds<Pixels>) -> Option<Geometry> {
    let viewport = f32::from(handle.bounds().size.height);
    let scroll = f32::from(handle.max_offset().y);
    // A pixel or two over is rounding, not more to see.
    if scroll <= 2. || viewport <= 0. {
        return None;
    }
    let length = f32::from(track.size.height);
    let thumb = (length * viewport / (viewport + scroll)).max(MIN_THUMB).min(length);
    let travel = length - thumb;
    let at = (-f32::from(handle.offset().y)).clamp(0., scroll) / scroll * travel;
    let thumb = Bounds::new(track.origin + point(px(2.), px(at)), size(px(WIDTH - 4.), px(thumb)));
    Some(Geometry { track, thumb, scroll, travel })
}

/// The scrollbar for `handle`'s `div`: put it beside the div, in a `relative` parent
/// as tall. `color` is the thumb's.
pub fn scrollbar(handle: &ScrollHandle, color: Hsla) -> impl IntoElement {
    let handle = handle.clone();
    canvas(
        |bounds, window, _| window.insert_hitbox(bounds, gpui::HitboxBehavior::Normal),
        move |bounds, hitbox, window, _| {
            let Some(g) = geometry(&handle, bounds) else { return };
            window.set_cursor_style(CursorStyle::Arrow, &hitbox);
            let hovered = hitbox.is_hovered(window);
            let alpha = if hovered { 0.6 } else { 0.35 };
            window.paint_quad(quad(g.thumb, px((WIDTH - 4.) / 2.), color.opacity(alpha), px(0.), gpui::transparent_black(), Default::default()));

            let to = {
                let handle = handle.clone();
                move |offset: f32| {
                    let mut at = handle.offset();
                    at.y = px(-offset.clamp(0., g.scroll));
                    handle.set_offset(at);
                }
            };
            {
                let (handle, hitbox, to) = (handle.clone(), hitbox.clone(), to.clone());
                window.on_mouse_event(move |e: &MouseDownEvent, phase, window, cx| {
                    if phase != DispatchPhase::Bubble || e.button != MouseButton::Left || !hitbox.is_hovered(window) {
                        return;
                    }
                    let now = -f32::from(handle.offset().y);
                    if !g.thumb.contains(&e.position) {
                        // On the track: the thumb's middle goes there.
                        let y = f32::from(e.position.y - g.track.top()) - f32::from(g.thumb.size.height) / 2.;
                        let offset = (y / g.travel.max(1.)) * g.scroll;
                        to(offset);
                        cx.set_global(Dragging(Some((f32::from(e.position.y), offset.clamp(0., g.scroll)))));
                    } else {
                        cx.set_global(Dragging(Some((f32::from(e.position.y), now))));
                    }
                    cx.stop_propagation();
                    window.refresh();
                });
            }
            window.on_mouse_event(move |e: &MouseMoveEvent, phase, window, cx| {
                if phase != DispatchPhase::Bubble {
                    return;
                }
                let Some((from, start)) = cx.try_global::<Dragging>().and_then(|d| d.0) else { return };
                if e.pressed_button != Some(MouseButton::Left) {
                    return cx.set_global(Dragging(None));
                }
                let moved = f32::from(e.position.y) - from;
                to(start + moved / g.travel.max(1.) * g.scroll);
                window.refresh();
            });
            window.on_mouse_event(|_: &MouseUpEvent, _, _, cx| cx.set_global(Dragging(None)));
        },
    )
    .absolute()
    .top_0()
    .right_0()
    .bottom_0()
    .w(px(WIDTH))
}
