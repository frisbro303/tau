use std::sync::Arc;

use gpui::{Hsla, RenderImage};
pub use tau_typeset::{Glyph, Link, Page, Shown, check, complete, ready, take_dirty, take_pending};
use tau_typeset::{Hooks, Picture, Pixels};

use crate::theme::Theme;

pub fn init() {
    tau_typeset::init(Hooks { picture, seen: crate::hover::seen });
}

fn picture(pixels: Pixels) -> Picture {
    let frame = image::RgbaImage::from_raw(pixels.width, pixels.height, pixels.bgra).unwrap_or_default();
    Arc::new(RenderImage::new(vec![image::Frame::new(frame)]))
}

pub fn image(picture: &Picture) -> Option<Arc<RenderImage>> {
    picture.clone().downcast().ok()
}

pub fn unused() -> Vec<Arc<RenderImage>> {
    tau_typeset::unused().iter().filter_map(image).collect()
}

pub fn reply(slot: &str, source: &str, streaming: bool, width: f32, scale: f32, zoom: f32, theme: &Theme) -> Vec<Shown> {
    tau_typeset::reply(slot, source, streaming, width, scale, zoom, &colors(theme))
}

pub fn whole(slot: &str, source: &str, width: f32, window: &gpui::Window, theme: &Theme) -> Shown {
    tau_typeset::whole(slot, source, width, window.scale_factor(), crate::zoom::get(), &colors(theme))
}

pub fn math(source: &str, root: Option<&str>, size: f32, color: Hsla, scale: f32, theme: &Theme) -> Option<Page> {
    tau_typeset::math(source, root, size, &hex(color), scale, &colors(theme))
}

fn hex(color: Hsla) -> String {
    let c = gpui::Rgba::from(color);
    let byte = |v: f32| (v.clamp(0., 1.) * 255.).round() as u8;
    format!("{:02x}{:02x}{:02x}", byte(c.r), byte(c.g), byte(c.b))
}

fn colors(t: &Theme) -> Vec<String> {
    let theirs = [t.dim, t.danger, t.background, t.surface, t.user_message, t.tool_pending, t.tool_success, t.tool_error];
    [t.foreground, t.muted_foreground, t.heading, t.link, t.inline_code, t.code_bg, t.border, t.accent]
        .into_iter()
        .chain(t.syntax)
        .chain(theirs)
        .map(hex)
        .collect()
}
