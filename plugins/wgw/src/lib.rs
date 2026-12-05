//! wgw: an interactive 3D figure (github.com/frisbro303/wgw) on a canvas, drawn by wgw's own
//! renderer on the CPU: a `.wgw` widget or mesh, or an `.obj`, the file it's given. Dragging
//! turns it (and it glides on), ⌘ and the wheel zoom. It's as big as it's given. How it's
//! seen at first comes in a note from the surface it's in, as JSON: `view` (turn, tilt,
//! scale) and `up`.

#[cfg(target_arch = "wasm32")]
mod guest;
pub mod stage;

use serde_json::{Value, json};
use tau_protocol::{Effect, Event, Node, Plugin, Pointer, Text, Tone};

use stage::{Source, Stage, View};

const CANVAS: &str = "figure";
/// Between frames, while it glides.
const FRAME: u64 = 16;
/// After the pointer lets go: drawn rough this long, while it glides; still after this.
const GLIDING: u64 = 600;
const STILL: u64 = 2000;

#[derive(Default)]
pub struct Wgw {
    path: Option<String>,
    view: View,
    source: Option<Source>,
    /// Its canvas's size, in points, and pixels to a point.
    size: Option<(f32, f32, f32)>,
    stage: Option<Stage>,
    drawn: Vec<u8>,
    /// A frame's been asked for.
    waking: bool,
    /// It can be seen: while it can't, it doesn't play, and keeps no frames.
    shown: bool,
    /// The pointer's held down on it, or when it let go.
    pressed: bool,
    released: Option<u64>,
    failed: Option<String>,
}


impl Plugin for Wgw {
    fn name(&self) -> &str {
        "wgw"
    }

    fn save(&self) -> Option<String> {
        let path = self.path.as_ref()?;
        Some(json!({ "path": path, "up": self.view.up, "view": self.view.view }).to_string())
    }

    fn pixels(&mut self, _canvas: &str) -> Vec<u8> {
        std::mem::take(&mut self.drawn)
    }

    fn handle(&mut self, event: Event, now: u64) -> Vec<Effect> {
        let mut out = vec![];
        match event {
            Event::Opened { saved } => {
                if let Some(saved) = saved.and_then(|saved| serde_json::from_str::<Value>(&saved).ok()) {
                    self.told(&saved);
                    if let Some(path) = saved["path"].as_str() {
                        self.open(path.to_string(), &mut out);
                    }
                }
            }
            Event::Given(path) => self.open(path, &mut out),
            Event::Notice(note) => {
                if let Ok(said) = serde_json::from_str::<Value>(&note) {
                    let before = self.view.clone();
                    self.told(&said);
                    if before != self.view {
                        self.stage = None;
                        self.draw(now, &mut out);
                    }
                }
            }
            Event::Loaded { path, bytes } if Some(&path) == self.path.as_ref() => {
                match bytes.map_err(|why| format!("Couldn't read {path}: {why}")).and_then(|bytes| Source::read(bytes.0)) {
                    Ok(source) => (self.source, self.failed) = (Some(source), None),
                    Err(why) => self.failed = Some(why),
                }
                self.stage = None;
                self.draw(now, &mut out);
            }
            Event::Sized { width, height, scale, .. } => {
                if self.size != Some((width, height, scale)) {
                    self.size = Some((width, height, scale));
                    self.stage = None;
                    self.draw(now, &mut out);
                }
            }
            Event::Pointer { pointer, x, y, .. } => {
                let now = now as f64;
                self.pressed = matches!(pointer, Pointer::Down | Pointer::Move);
                if pointer == Pointer::Up {
                    self.released = Some(now as u64);
                }
                if let Some(stage) = &mut self.stage {
                    stage.forget();
                    let renderer = stage.renderer();
                    match pointer {
                        Pointer::Down => renderer.pointer_down(0, x, y, now),
                        Pointer::Move => drop(renderer.pointer_move(0, x, y, now)),
                        Pointer::Up => drop(renderer.pointer_up(0, now, false)),
                        Pointer::Scroll { dy, .. } => renderer.zoom_by((-dy * 0.004).exp()),
                    }
                }
                self.draw(now as u64, &mut out);
            }
            Event::Woke(tag) if tag == "frame" => {
                self.waking = false;
                if self.shown {
                    self.draw(now, &mut out);
                }
            }
            Event::Shown { shown, .. } => {
                self.shown = shown;
                match &mut self.stage {
                    Some(_) if shown => self.draw(now, &mut out),
                    Some(stage) => stage.forget(),
                    None => {}
                }
            }
            _ => {}
        }
        out.push(Effect::Layout(self.layout()));
        out
    }
}

impl Wgw {
    fn open(&mut self, path: String, out: &mut Vec<Effect>) {
        let name = path.rsplit('/').next().unwrap_or(&path).to_string();
        out.extend([Effect::Describe(name), Effect::Load(path.clone())]);
        (self.path, self.source, self.stage) = (Some(path), None, None);
    }

    /// How it's to be seen, as `said` says.
    fn told(&mut self, said: &Value) {
        if let Some(up) = said["up"].as_str() {
            self.view.up = Some(up.to_string());
        }
        if let Some(view) = said["view"].as_array() {
            self.view.view = view.iter().filter_map(Value::as_f64).map(|v| v as f32).collect();
        }
    }

    /// Drawn anew, and painted; another frame asked for while it's still moving.
    fn draw(&mut self, now: u64, out: &mut Vec<Effect>) {
        let (Some(source), Some(size)) = (&self.source, self.size) else { return };
        if self.stage.is_none() {
            match Stage::new(source, &self.view, (size.0, size.1), size.2) {
                Ok(stage) => self.stage = Some(stage),
                Err(why) => return self.failed = Some(why),
            }
        }
        let Some(stage) = &mut self.stage else { return };
        let gliding = self.pressed || self.released.is_some_and(|at| now < at + GLIDING);
        let still = !self.pressed && self.released.is_none_or(|at| now >= at + STILL);
        stage.rough(gliding);
        let drawn = stage.draw(now as f64, still).and_then(|moving| {
            if moving || !gliding || self.pressed {
                return Ok(moving);
            }
            stage.rough(false);
            stage.draw(now as f64, still)
        });
        match drawn {
            Ok(moving) => {
                let (width, height, drawn) = stage.image();
                self.drawn = drawn;
                out.push(Effect::Paint { canvas: CANVAS.into(), width, height });
                if moving && self.shown && !self.waking {
                    self.waking = true;
                    let after = if still { stage.frame_time().unwrap_or(FRAME) } else { FRAME };
                    out.push(Effect::Wake { after, tag: "frame".into() });
                }
            }
            Err(why) => self.failed = Some(why),
        }
    }

    fn layout(&self) -> Node {
        match &self.failed {
            Some(why) => Node::Text(Text { text: format!("wgw: {why}"), tone: Some(Tone::Danger), small: true, ..Text::default() }),
            None => Node::Canvas { id: CANVAS.into(), height: 0 },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tau_protocol::Bytes;

    fn spot() -> Vec<u8> {
        let file = std::env::var("WGW_FILE").unwrap_or_else(|_| concat!(env!("HOME"), "/Documents/Projects/wgw/examples/spot.wgw").into());
        std::fs::read(file).unwrap_or_default()
    }

    #[test]
    fn a_figure_is_drawn_as_big_as_its_canvas_and_turned_by_a_drag() {
        let bytes = spot();
        if bytes.is_empty() {
            return eprintln!("no ~/Documents/Projects/wgw/examples/spot.wgw: skipped");
        }
        let mut wgw = Wgw::default();
        wgw.handle(Event::Shown { canvas: CANVAS.into(), shown: true }, 0);
        let opened = wgw.handle(Event::Given("/f/spot.wgw".into()), 0);
        assert!(opened.contains(&Effect::Load("/f/spot.wgw".into())));
        wgw.handle(Event::Loaded { path: "/f/spot.wgw".into(), bytes: Ok(Bytes(bytes)) }, 0);
        let started = std::time::Instant::now();
        let painted = wgw.handle(Event::Sized { canvas: CANVAS.into(), width: 400., height: 300., scale: 2. }, 0);
        eprintln!("first frame: {:?}", started.elapsed());
        assert!(painted.contains(&Effect::Paint { canvas: CANVAS.into(), width: 800, height: 600 }), "{:?}", wgw.failed);
        let first = wgw.pixels(CANVAS);
        assert_eq!(first.len(), 800 * 600 * 4);
        assert!(first.chunks(4).any(|pixel| pixel[3] > 0), "something's drawn");
        wgw.handle(Event::Pointer { canvas: CANVAS.into(), pointer: Pointer::Down, x: 200., y: 150. }, 10);
        let started = std::time::Instant::now();
        wgw.handle(Event::Pointer { canvas: CANVAS.into(), pointer: Pointer::Move, x: 260., y: 150. }, 30);
        eprintln!("a frame turned: {:?}", started.elapsed());
        assert_eq!(wgw.pixels(CANVAS).len(), 400 * 300 * 4, "rough while it's dragged");
        wgw.handle(Event::Pointer { canvas: CANVAS.into(), pointer: Pointer::Up, x: 260., y: 150. }, 2000);
        let mut now = 2000;
        while wgw.waking && now < 2000 + STILL + 100 {
            now += FRAME;
            wgw.handle(Event::Woke("frame".into()), now);
        }
        let settled = wgw.pixels(CANVAS);
        assert_eq!(settled.len(), 800 * 600 * 4, "sharp once it's let go");
        assert_ne!(settled, first, "it turned");
    }

    #[test]
    fn colors_are_read_as_css_writes_them() {
        assert_eq!(stage::color("#fff"), Some([1., 1., 1., 1.]));
        assert_eq!(stage::color("#ff000080").map(|c| (c[0], (c[3] * 255.).round())), Some((1., 128.)));
        assert_eq!(stage::color("rgb(255, 0, 0)"), Some([1., 0., 0., 1.]));
        assert_eq!(stage::color("rgba(0 0 255 / 50%)"), Some([0., 0., 1., 0.5]));
        assert_eq!(stage::color("nonsense"), None);
    }
}
