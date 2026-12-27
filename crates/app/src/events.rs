use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Bounds, DispatchPhase, ElementId, Hitbox, HitboxBehavior, Keystroke, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels,
    Point, ScrollEvent, Window, canvas, prelude::*, px,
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
            let it = Rc::new(Listener { on, press, frame, bounds, hitbox, held, tell });
            let down = it.clone();
            window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| down.down(event, phase, window, cx));
            let moved = it.clone();
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| moved.moved(event, phase, window, cx));
            let up = it.clone();
            window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| up.up(event, phase, window, cx));
            if it.on.wheel.is_some() || it.on.pan.is_some() {
                window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| it.wheel(event, phase, window, cx));
            }
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
    .into_any_element()
}

struct Listener {
    on: On,
    press: Option<String>,
    frame: Frame,
    bounds: Bounds<Pixels>,
    hitbox: Hitbox,
    held: Rc<Cell<Held>>,
    tell: Tell,
}

impl Listener {
    fn point(&self, tag: &str, what: Pointer, position: Point<Pixels>, window: &mut Window, cx: &mut App) {
        let (x, y) = self.frame.at(self.bounds, position);
        (self.tell)(Msg::Pointer { tag: tag.to_string(), what, x, y }, window, cx);
    }

    fn down(&self, event: &MouseDownEvent, phase: DispatchPhase, window: &mut Window, cx: &mut App) {
        if phase != DispatchPhase::Bubble || !self.hitbox.is_hovered(window) {
            return;
        }
        let at = event.position;
        match event.button {
            MouseButton::Right => {
                if let Some(tag) = &self.on.secondary {
                    self.point(tag, Pointer::Secondary, at, window, cx);
                }
            }
            MouseButton::Left => {
                if let Some(tag) = self.on.double.as_ref().filter(|_| event.click_count == 2) {
                    self.point(tag, Pointer::Double, at, window, cx);
                }
                if let Some(tag) = &self.press {
                    self.point(tag, Pointer::Press, at, window, cx);
                }
                if let Some(tag) = &self.on.drag {
                    self.held.set(Held { dragging: true, ..self.held.get() });
                    self.point(tag, Pointer::Down, at, window, cx);
                }
            }
            _ => {}
        }
    }

    fn moved(&self, event: &MouseMoveEvent, phase: DispatchPhase, window: &mut Window, cx: &mut App) {
        if phase != DispatchPhase::Bubble {
            return;
        }
        let mut now = self.held.get();
        if let Some(tag) = self.on.drag.as_ref().filter(|_| now.dragging) {
            match event.pressed_button {
                Some(MouseButton::Left) => self.point(tag, Pointer::Move, event.position, window, cx),
                _ => {
                    now.dragging = false;
                    self.point(tag, Pointer::Up, event.position, window, cx);
                }
            }
        }
        let hovered = self.hitbox.is_hovered(window);
        if let Some(tag) = self.on.hover.as_ref().filter(|_| hovered != now.hovered) {
            self.point(tag, if hovered { Pointer::Enter } else { Pointer::Leave }, event.position, window, cx);
        }
        now.hovered = hovered;
        self.held.set(now);
    }

    fn up(&self, event: &MouseUpEvent, phase: DispatchPhase, window: &mut Window, cx: &mut App) {
        let now = self.held.get();
        if phase != DispatchPhase::Bubble || event.button != MouseButton::Left || !now.dragging {
            return;
        }
        self.held.set(Held { dragging: false, ..now });
        if let Some(tag) = &self.on.drag {
            self.point(tag, Pointer::Up, event.position, window, cx);
        }
    }

    fn wheel(&self, event: &ScrollEvent, phase: DispatchPhase, window: &mut Window, cx: &mut App) {
        if let Some(tag) = self.on.pan.as_ref().filter(|_| phase == DispatchPhase::Bubble && self.hitbox.should_handle_scroll(window)) {
            let delta = event.delta.pixel_delta(px(16.));
            if delta.x != px(0.) && self.bounds.size.width > px(0.) {
                self.point(tag, Pointer::Pan { dx: f32::from(delta.x) / f32::from(self.bounds.size.width) }, event.position, window, cx);
            }
        }
        let Some(tag) = self.on.wheel.as_ref().filter(|_| phase == DispatchPhase::Bubble && self.hitbox.should_handle_scroll(window)) else { return };
        let (scale, _) = self.frame.fitted(self.bounds);
        let delta = event.delta.pixel_delta(px(16.));
        self.point(tag, Pointer::Wheel { dx: f32::from(delta.x) / scale, dy: f32::from(delta.y) / scale }, event.position, window, cx);
        cx.stop_propagation();
    }
}

pub fn key(stroke: &Keystroke) -> Option<Key> {
    let held = stroke.modifiers;
    if held.control && !held.platform && !held.alt && !held.shift && !held.function && stroke.key.len() == 1 {
        return Some(Key::Shortcut(format!("ctrl-{}", stroke.key.to_ascii_lowercase())));
    }
    if held.platform && !held.control && !held.alt && !held.function && stroke.key == "z" {
        return Some(Key::Shortcut(if held.shift { "cmd-shift-z" } else { "cmd-z" }.into()));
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
