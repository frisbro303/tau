//! The window's keys: the manager's shortcuts, taken before anything else has them, and the
//! keys an instance's own focus gets.

use super::*;

#[derive(Clone, Debug, PartialEq, gpui::Action)]
#[action(namespace = surface, no_json)]
pub struct Shortcut {
    pub keys: String,
}

static TAKEN: std::sync::Mutex<Vec<(String, gpui::Keystroke)>> = std::sync::Mutex::new(vec![]);

pub fn bind_keys(cx: &mut App, shortcuts: &[String]) {
    let ctx = Some("Surface");
    cx.bind_keys([KeyBinding::new("escape", Stop, ctx), KeyBinding::new("cmd-c", CopySelected, ctx)]);
    let own = tau_host::tree::manager::keys().map(str::to_string);
    let mut all: Vec<String> = own.chain(shortcuts.iter().cloned()).collect();
    all.sort();
    all.dedup();
    let os = cx.platform_info().os;
    let taken: Vec<(String, gpui::Keystroke)> = all.iter().filter_map(|keys| Some((keys.clone(), gpui::Keystroke::parse_with_os(keys, os).ok()?))).collect();
    let bindings: Vec<KeyBinding> = taken.iter().filter_map(|(keys, _)| binding(keys, Shortcut { keys: keys.clone() }, None, cx)).collect();
    cx.bind_keys(bindings);
    *TAKEN.lock().unwrap_or_else(|e| e.into_inner()) = taken;
}

/// `keys` bound to `action` where `context` is, if they're keys.
pub fn binding<A: gpui::Action>(keys: &str, action: A, context: Option<&str>, cx: &App) -> Option<KeyBinding> {
    let context = context.map(|context| gpui::KeyBindingContextPredicate::parse(context).map(Rc::new)).transpose().ok()?;
    KeyBinding::load(keys, Box::new(action), context, false, None, cx).ok()
}

pub fn taken(pressed: &gpui::Keystroke) -> Option<String> {
    let taken = TAKEN.lock().unwrap_or_else(|e| e.into_inner());
    taken.iter().find(|(_, key)| key.modifiers == pressed.modifiers && key.key.eq_ignore_ascii_case(&pressed.key)).map(|(keys, _)| keys.clone())
}

pub fn intercept(cx: &mut App) {
    cx.intercept_keystrokes(|event, window, cx| {
        let Some(keys) = taken(&event.keystroke) else { return };
        let Some(Some(root)) = window.root::<Tau>() else { return };
        root.update(cx, |root, cx| root.shortcut(keys, window, cx));
        cx.stop_propagation();
    })
    .detach();
    cx.on_action(|shortcut: &Shortcut, cx| {
        let keys = shortcut.keys.clone();
        cx.defer(move |cx| {
            let Some(handle) = cx.active_window().or_else(|| cx.windows().first().copied()) else { return };
            handle
                .update(cx, |_, window, cx| {
                    if let Some(Some(root)) = window.root::<Tau>() {
                        root.update(cx, |root, cx| root.shortcut(keys, window, cx));
                    }
                })
                .ok();
        });
    });
}

impl Tau {
    pub(super) fn key_down(&mut self, at: Id, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.screens.get(&at).is_some_and(|screen| screen.keys.is_focused(window)) {
            return;
        }
        let Some(key) = crate::events::key(&event.keystroke) else { return };
        cx.stop_propagation();
        if let Key::Char(typed) = key
            && self.type_in(at, typed, window, cx)
        {
            return;
        }
        self.key(at, key, window, cx);
    }

    /// A key the manager declared; with nothing held to let go of (from the menu, say, or not
    /// ⌃Tab), let go of at once.
    pub(super) fn shortcut(&mut self, keys: String, window: &mut Window, cx: &mut Context<Self>) {
        let root = self.tree.root();
        self.key(root, Key::Shortcut(keys), window, cx);
        let held = window.modifiers();
        self.switching = held.control || held.alt;
        if !self.switching {
            self.key(root, Key::LetGo, window, cx);
        } else if !self.watching {
            self.watching = true;
            cx.spawn_in(window, async move |this, cx| {
                loop {
                    cx.background_executor().timer(Duration::from_millis(40)).await;
                    let went = this.update_in(cx, |this: &mut Self, window, cx| {
                        if !this.switching {
                            this.watching = false;
                            return true;
                        }
                        if held_down(window) {
                            return false;
                        }
                        (this.switching, this.watching) = (false, false);
                        let root = this.tree.root();
                        this.key(root, Key::LetGo, window, cx);
                        true
                    });
                    if went.unwrap_or(true) {
                        break;
                    }
                }
            })
            .detach();
        }
    }

    pub(super) fn modifiers_changed(&mut self, event: &ModifiersChangedEvent, window: &mut Window, cx: &mut Context<Self>) {
        crate::pick::modifiers(event.modifiers, window, cx);
        let root = self.tree.root();
        if (self.switching || self.overlaid(root)) && !event.modifiers.control && !event.modifiers.alt {
            self.switching = false;
            self.key(root, Key::LetGo, window, cx);
        }
    }
}

#[cfg(target_os = "macos")]
fn held_down(_: &Window) -> bool {
    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGEventSourceFlagsState(state: i32) -> u64;
    }
    let flags = unsafe { CGEventSourceFlagsState(0) };
    flags & (0x40000 | 0x80000) != 0
}

#[cfg(not(target_os = "macos"))]
fn held_down(window: &Window) -> bool {
    let held = window.modifiers();
    held.control || held.alt
}
