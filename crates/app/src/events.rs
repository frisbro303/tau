use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Bounds, DispatchPhase, ElementId, HitboxBehavior, Keystroke, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point,
    ScrollEvent, Window, canvas, prelude::*, px,
};
use tau_protocol::{Key, Msg, On, Pointer, ViewBox};

pub type Tell = Rc<dyn Fn(Msg, &mut Window, &mut App)>;

#[derive(Clone, Copy)]
pub struct Frame {
    pub view: Option<ViewBox>,
    pub unit: f32,
}

impl Frame {
    pub fn rems() -> Self {
        Self { view: None, unit: crate::style::reference() }
    }

    pub fn fitted(&self, bounds: Bounds<Pixels>) -> (f32, (f32, f32)) {
        let (left, top) = (f32::from(bounds.origin.x), f32::from(bounds.origin.y));
        let (width, height) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
        match self.view.filter(|view| view.width > 0. && view.height > 0.) {
            Some(view) => {
                let scale = (width / view.width).min(height / view.height);
                (scale, (left + (width - view.width * scale) / 2. - view.x * scale, top + (height - view.height * scale) / 2. - view.y * scale))
            }
            None => (self.unit, (left, top)),
        }
    }

    fn at(&self, bounds: Bounds<Pixels>, position: Point<Pixels>) -> (f32, f32) {
        let (scale, (left, top)) = self.fitted(bounds);
        ((f32::from(position.x) - left) / scale, (f32::from(position.y) - top) / scale)
    }
}

#[derive(Clone, Copy, Default)]
struct Held {
    hovered: bool,
    dragging: bool,
}

pub fn listening(on: &On, press: Option<&String>) -> bool {
    on.pointer() || press.is_some()
}

pub fn layer(key: ElementId, on: &On, press: Option<String>, frame: Frame, tell: Tell) -> AnyElement {
    let on = on.clone();
    canvas(
        move |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
        move |bounds, hitbox, window, cx| {
            let held = window.use_keyed_state(key, cx, |_, _| Rc::new(Cell::new(Held::default()))).read(cx).clone();
            let point = Rc::new(move |tag: &String, what: Pointer, position: Point<Pixels>, window: &mut Window, cx: &mut App| {
                let (x, y) = frame.at(bounds, position);
                tell(Msg::Pointer { tag: tag.clone(), what, x, y }, window, cx);
            });
            {
                let (on, held, point, hitbox) = (on.clone(), held.clone(), point.clone(), hitbox.clone());
                window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                    if phase != DispatchPhase::Bubble || !hitbox.is_hovered(window) {
                        return;
                    }
                    match event.button {
                        MouseButton::Right => {
                            if let Some(tag) = &on.secondary {
                                point(tag, Pointer::Secondary, event.position, window, cx);
                            }
                        }
                        MouseButton::Left => {
                            if let Some(tag) = on.double.as_ref().filter(|_| event.click_count == 2) {
                                point(tag, Pointer::Double, event.position, window, cx);
                            }
                            if let Some(tag) = &press {
                                point(tag, Pointer::Press, event.position, window, cx);
                            }
                            if let Some(tag) = &on.drag {
                                held.set(Held { dragging: true, ..held.get() });
                                point(tag, Pointer::Down, event.position, window, cx);
                            }
                        }
                        _ => {}
                    }
                });
            }
            {
                let (on, held, point, hitbox) = (on.clone(), held.clone(), point.clone(), hitbox.clone());
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                    if phase != DispatchPhase::Bubble {
                        return;
                    }
                    let mut now = held.get();
                    if let Some(tag) = on.drag.as_ref().filter(|_| now.dragging) {
                        match event.pressed_button {
                            Some(MouseButton::Left) => point(tag, Pointer::Move, event.position, window, cx),
                            _ => {
                                now.dragging = false;
                                point(tag, Pointer::Up, event.position, window, cx);
                            }
                        }
                    }
                    let hovered = hitbox.is_hovered(window);
                    if let Some(tag) = on.hover.as_ref().filter(|_| hovered != now.hovered) {
                        point(tag, if hovered { Pointer::Enter } else { Pointer::Leave }, event.position, window, cx);
                    }
                    now.hovered = hovered;
                    held.set(now);
                });
            }
            {
                let (on, held, point) = (on.clone(), held.clone(), point.clone());
                window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                    let now = held.get();
                    if phase != DispatchPhase::Bubble || event.button != MouseButton::Left || !now.dragging {
                        return;
                    }
                    held.set(Held { dragging: false, ..now });
                    if let Some(tag) = &on.drag {
                        point(tag, Pointer::Up, event.position, window, cx);
                    }
                });
            }
            if let Some(tag) = on.wheel.clone() {
                let (scale, _) = frame.fitted(bounds);
                window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
                    if phase != DispatchPhase::Bubble || !hitbox.is_hovered(window) {
                        return;
                    }
                    let delta = event.delta.pixel_delta(px(16.));
                    let what = Pointer::Wheel { dx: f32::from(delta.x) / scale, dy: f32::from(delta.y) / scale };
                    point(&tag, what, event.position, window, cx);
                    cx.stop_propagation();
                });
            }
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
    .into_any_element()
}

pub fn key(stroke: &Keystroke) -> Option<Key> {
    let held = stroke.modifiers;
    if held.control && !held.platform && !held.alt && !held.shift && !held.function && stroke.key.len() == 1 {
        return Some(Key::Shortcut(format!("ctrl-{}", stroke.key.to_ascii_lowercase())));
    }
    if held.platform || held.control || held.function {
        return None;
    }
    Some(match (stroke.key.as_str(), held.alt) {
        ("enter", false) => Key::Enter,
        ("escape", false) => Key::Escape,
        ("tab", false) if held.shift => Key::BackTab,
        ("tab", false) => Key::Tab,
        ("up", false) => Key::Up,
        ("down", false) => Key::Down,
        ("left", false) => Key::Left,
        ("right", false) => Key::Right,
        _ => {
            let typed = stroke.key_char.as_deref()?;
            let mut chars = typed.chars();
            match (chars.next(), chars.next()) {
                (Some(typed), None) if !typed.is_control() => Key::Char(typed),
                _ => return None,
            }
        }
    })
}
