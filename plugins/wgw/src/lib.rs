//! wgw: an interactive 3D figure (github.com/frisbro303/wgw) on a canvas, drawn by wgw's own
//! renderer on the CPU: a `.wgw` widget or mesh, or an `.obj`, the file it's given. Dragging
//! turns it (and it glides on), ⌘ and the wheel zoom, and a click picks what's under it. It's
//! as big as it's given. A widget's controls (sliders, checkboxes and buttons) are under it,
//! and the line of text its scene has. How it's seen at first comes in a note from the
//! surface it's in, as JSON: `view` (turn, tilt, scale), `up`, and `pick` ("none": no picks).

#[cfg(target_arch = "wasm32")]
mod guest;
#[allow(unsafe_op_in_unsafe_fn, dead_code, clippy::all)]
mod soft;
pub mod stage;
mod widget;

use serde_json::{Map, Value, json};
use tau_protocol::{Effect, Event, Frame, Node, Plugin, Pointer, Text, Tone};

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
    /// A widget's controls, in its order, and their values as it's told them; its picks; and
    /// whether the mesh's grid is shown, if readers may choose.
    controls: Vec<(String, Control)>,
    values: Map<String, Value>,
    picks: Vec<Value>,
    keep_picks: bool,
    pick: Option<String>,
    grid: Option<bool>,
}

/// A widget's control. A slider that's `log` moves evenly in powers of ten: its range and step
/// are exponents.
#[derive(Clone, Debug, PartialEq)]
enum Control {
    Slider { min: f64, max: f64, step: f64, log: bool },
    Checkbox,
    Button,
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
                self.set_up();
                self.stage = None;
                self.rescene(now, &mut out);
            }
            Event::Slid { id, value } => {
                let control = id.strip_prefix("control:").and_then(|name| self.controls.iter().find(|(named, _)| named == name)).cloned();
                if let Some((name, Control::Slider { log, .. })) = control {
                    self.values.insert(name, json!(if log { 10f64.powf(value) } else { value }));
                    self.rescene(now, &mut out);
                }
            }
            Event::Pressed(what) => {
                if what == "check:grid" && self.grid.is_some() {
                    let on = !self.grid.unwrap_or(false);
                    self.grid = Some(on);
                    if let Some(stage) = &mut self.stage {
                        stage.set_grid(on);
                    }
                    self.draw(now, &mut out);
                } else if let Some(name) = what.strip_prefix("check:") {
                    let checked = self.values.get(name).and_then(Value::as_bool).unwrap_or(false);
                    self.values.insert(name.to_string(), json!(!checked));
                    self.rescene(now, &mut out);
                } else if let Some(name) = what.strip_prefix("press:") {
                    let presses = self.values.get(name).and_then(Value::as_u64).unwrap_or(0);
                    self.values.insert(name.to_string(), json!(presses + 1));
                    self.rescene(now, &mut out);
                }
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
                let mut picked = None;
                if let Some(stage) = &mut self.stage {
                    stage.forget();
                    let renderer = stage.renderer();
                    match pointer {
                        Pointer::Down => renderer.pointer_down(0, x, y, now),
                        Pointer::Move => drop(renderer.pointer_move(0, x, y, now)),
                        Pointer::Up => {
                            let click = renderer.pointer_up(0, now, false);
                            let picking = matches!(self.source, Some(Source::Widget { .. })) && self.pick.as_deref() != Some("none");
                            if click && picking {
                                picked = stage.pick(x, y);
                            }
                        }
                        Pointer::Scroll { dy, .. } => renderer.zoom_by((-dy * 0.004).exp()),
                    }
                }
                match picked {
                    Some(pick) => {
                        if !self.keep_picks {
                            self.picks.clear();
                        }
                        self.picks.push(pick);
                        self.rescene(now as u64, &mut out);
                    }
                    None => self.draw(now as u64, &mut out),
                }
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
        if let Some(pick) = said["pick"].as_str() {
            self.pick = Some(pick.to_string());
        }
        if let Some(view) = said["view"].as_array() {
            self.view.view = view.iter().filter_map(Value::as_f64).map(|v| v as f32).collect();
        }
    }

    /// A widget's controls and picks, as it sets them up.
    fn set_up(&mut self) {
        (self.controls, self.values, self.picks, self.keep_picks, self.grid) = (vec![], Map::new(), vec![], false, None);
        let Some(Source::Widget { widget, .. }) = &self.source else { return };
        let setup = &widget.setup;
        for (name, spec) in setup["controls"].as_object().into_iter().flatten() {
            let (control, value) = match spec {
                Value::Bool(checked) => (Control::Checkbox, json!(checked)),
                Value::String(kind) if kind == "button" => (Control::Button, json!(0)),
                Value::Array(spec) => {
                    let number = |i: usize| spec.get(i).and_then(Value::as_f64).unwrap_or(0.);
                    let log = spec.iter().skip(3).any(|x| x.as_str() == Some("log"));
                    let step = spec.iter().skip(3).find_map(Value::as_f64);
                    let (min, max, start) = if log { (number(0).log10(), number(1).log10(), number(2).log10()) } else { (number(0), number(1), number(2)) };
                    let step = if log { 0.01 } else { step.unwrap_or((max - min) / 200.) };
                    (Control::Slider { min, max, step, log }, json!(if log { 10f64.powf(start) } else { start }))
                }
                _ => continue,
            };
            self.controls.push((name.clone(), control));
            self.values.insert(name.clone(), value);
        }
        if let Some(toggle) = setup["grid"].get("toggle").and_then(Value::as_bool) {
            self.grid = Some(toggle);
        }
        if let Some(vertex) = setup["picked"].as_u64() {
            self.picks = vec![json!({ "vertex": vertex, "layer": "mesh", "point": null, "frame": 0 })];
        }
        self.keep_picks = setup["keepPicks"].as_bool().unwrap_or(false);
    }

    /// The widget's scene for its controls and picks as they are now, drawn.
    fn rescene(&mut self, now: u64, out: &mut Vec<Effect>) {
        if let Some(Source::Widget { widget, scene }) = &mut self.source {
            match widget.scene(&Value::Object(self.values.clone()), &self.picks) {
                Ok(new) => {
                    *scene = new;
                    if let Some(stage) = &mut self.stage
                        && let Err(why) = stage.set_scene(scene)
                    {
                        self.failed = Some(why);
                    }
                }
                Err(why) => self.failed = Some(why),
            }
        }
        self.draw(now, out);
    }

    /// Drawn anew, and painted; another frame asked for while it's still moving.
    fn draw(&mut self, now: u64, out: &mut Vec<Effect>) {
        let (Some(source), Some(size)) = (&self.source, self.size) else { return };
        if self.stage.is_none() {
            match Stage::new(source, &self.view, (size.0, size.1), size.2) {
                Ok(mut stage) => {
                    if let Some(on) = self.grid {
                        stage.set_grid(on);
                    }
                    self.stage = Some(stage);
                }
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
        if let Some(why) = &self.failed {
            return Node::Text(Text { text: format!("wgw: {why}"), tone: Some(Tone::Danger), small: true, ..Text::default() });
        }
        let mut column = vec![Node::Canvas { id: CANVAS.into(), height: 0 }];
        let small = |text: String, tone| Node::Text(Text { text, tone: Some(tone), small: true, ..Text::default() });
        let checkbox =
            |name: &str, checked: bool| Node::Button { label: format!("{} {name}", if checked { "☑" } else { "☐" }), press: format!("check:{name}") };
        let mut controls: Vec<Node> = self
            .controls
            .iter()
            .map(|(name, control)| match control {
                Control::Slider { min, max, step, log } => {
                    let actual = self.values.get(name).and_then(Value::as_f64).unwrap_or(*min);
                    let value = if *log { actual.log10() } else { actual };
                    let smallest = if *log { 10f64.powf(*min) } else { *step };
                    let decimals = (-(smallest.log10() + 1e-9).floor()).clamp(0., 6.) as usize;
                    let slider = Node::Slider { id: format!("control:{name}"), min: *min, max: *max, value, step: Some(*step) };
                    let row = Node::Row {
                        children: vec![small(name.clone(), Tone::Muted), slider, small(format!("{actual:.decimals$}"), Tone::Muted)],
                        gap: 6,
                        center: true,
                    };
                    Node::Frame(Frame { children: vec![row], ..Frame::default() })
                }
                Control::Checkbox => checkbox(name, self.values.get(name).and_then(Value::as_bool).unwrap_or(false)),
                Control::Button => Node::Button { label: name.clone(), press: format!("press:{name}") },
            })
            .collect();
        if let Some(on) = self.grid {
            controls.push(checkbox("grid", on));
        }
        if !controls.is_empty() {
            column.push(Node::Frame(Frame { children: vec![Node::Row { children: controls, gap: 14, center: true }], pad: (8, 4), ..Frame::default() }));
        }
        if let Some(text) = self.stage.as_ref().and_then(|stage| stage.text.clone()) {
            column.push(Node::Frame(Frame { children: vec![small(text, Tone::Muted)], pad: (8, 2), ..Frame::default() }));
        }
        Node::Column(column)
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
    fn a_widgets_sliders_are_under_it_and_moving_one_draws_it_anew() {
        let file = concat!(env!("HOME"), "/Documents/Projects/endless-quest/posts/hopf-fibrations/figures/bundles.wgw");
        let Ok(bytes) = std::fs::read(file) else { return eprintln!("no {file}: skipped") };
        let mut wgw = Wgw::default();
        wgw.handle(Event::Shown { canvas: CANVAS.into(), shown: true }, 0);
        wgw.handle(Event::Given(file.into()), 0);
        wgw.handle(Event::Loaded { path: file.into(), bytes: Ok(Bytes(bytes)) }, 0);
        let laid = wgw.handle(Event::Sized { canvas: CANVAS.into(), width: 300., height: 200., scale: 1. }, 0);
        assert!(wgw.failed.is_none(), "{:?}", wgw.failed);
        let (name, Control::Slider { min, max, .. }) = wgw.controls.iter().find(|(_, c)| matches!(c, Control::Slider { .. })).cloned().expect("a slider")
        else {
            unreachable!()
        };
        let slider = |effects: &[Effect]| format!("{effects:?}").contains(&format!("control:{name}"));
        assert!(slider(&laid), "it's laid out");
        let before = wgw.pixels(CANVAS);
        wgw.handle(Event::Slid { id: format!("control:{name}"), value: if wgw.values[&name].as_f64() == Some(max) { min } else { max } }, 100);
        assert_ne!(wgw.pixels(CANVAS), before, "drawn anew");
    }

    #[test]
    fn a_click_on_a_widget_picks_what_is_under_it() {
        let file = concat!(env!("HOME"), "/Documents/Projects/endless-quest/posts/discrete-tangent-spaces/figures/distance.wgw");
        let Ok(bytes) = std::fs::read(file) else { return eprintln!("no {file}: skipped") };
        let mut wgw = Wgw::default();
        wgw.handle(Event::Shown { canvas: CANVAS.into(), shown: true }, 0);
        wgw.handle(Event::Given(file.into()), 0);
        wgw.handle(Event::Loaded { path: file.into(), bytes: Ok(Bytes(bytes)) }, 0);
        wgw.handle(Event::Sized { canvas: CANVAS.into(), width: 300., height: 200., scale: 1. }, 0);
        assert!(wgw.failed.is_none(), "{:?}", wgw.failed);
        let before = (wgw.picks.clone(), wgw.pixels(CANVAS));
        let at = |pointer| Event::Pointer { canvas: CANVAS.into(), pointer, x: 150., y: 100. };
        wgw.handle(at(Pointer::Down), 5000);
        wgw.handle(at(Pointer::Up), 5010);
        assert!(wgw.failed.is_none(), "{:?}", wgw.failed);
        assert_eq!(wgw.picks.len(), 1);
        assert_ne!(wgw.picks, before.0, "picked anew");
        assert!(wgw.picks[0]["vertex"].is_u64());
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
