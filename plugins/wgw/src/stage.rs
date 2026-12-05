//! A figure on the CPU, as wgw-headless draws one, kept to draw again as it's turned: its
//! renderer, on a GL that draws into an image, with the page's default colors.

use std::collections::HashMap;
use std::rc::Rc;

use crate::soft::SoftGl;
use serde_json::Value;
use wgw_render::Renderer;
use wgw_render::shaders::Shaders;
use wgw_scene::array::Data;
use wgw_scene::{mesh_file, patch};

use crate::widget::Widget;

/// What a figure shows: a mesh file, or a widget and the scene it last gave.
pub enum Source {
    Mesh(Vec<u8>),
    Widget { widget: Box<Widget>, scene: Vec<u8> },
}

impl Source {
    /// A `.wgw` (a widget, or a mesh) or `.obj` file's bytes: a widget's started.
    pub fn read(bytes: Vec<u8>) -> Result<Source, String> {
        if bytes.starts_with(b"\0asm") { Ok(Source::Widget { widget: Box::new(Widget::new(&bytes)?), scene: vec![] }) } else { Ok(Source::Mesh(bytes)) }
    }
}

/// How it's seen at first: as the call to `#widget` says.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct View {
    pub up: Option<String>,
    /// Turn and tilt in degrees, then a scale.
    pub view: Vec<f32>,
}

/// A GL to draw into, and the shaders made on it.
struct Target {
    gl: SoftGl,
    shaders: Rc<Shaders>,
    width: u32,
    height: u32,
    scale: f32,
}

impl Target {
    fn new((width, height): (f32, f32), scale: f32) -> Result<Target, String> {
        let (w, h) = ((width * scale).round().max(1.) as u32, (height * scale).round().max(1.) as u32);
        let gl = SoftGl::new(w as usize, h as usize);
        let shaders = Rc::new(Shaders::new(&gl)?);
        Ok(Target { gl, shaders, width: w, height: h, scale })
    }
}

/// Most of an animation's frames kept, while the view's still: in bytes.
const KEPT: usize = 48 << 20;

/// A figure, drawn sharp, or rough (a quarter of the pixels) while it moves under the pointer.
/// While the view's still, an animation's frames are kept as they're drawn, and shown again.
pub struct Stage {
    renderer: Renderer,
    sharp: Target,
    rough: Target,
    roughly: bool,
    /// Its animation: how many frames, and how many a second (it loops from 0 at time 0).
    frames: usize,
    looped: bool,
    fps: f64,
    kept: Vec<Option<Vec<u8>>>,
    image: Vec<u8>,
    /// The line of text its scene shows under it.
    pub text: Option<String>,
}

impl Stage {
    /// `source`, seen as `view`, `width` by `height` points at `scale` pixels to a point.
    pub fn new(source: &Source, view: &View, (width, height): (f32, f32), scale: f32) -> Result<Stage, String> {
        let null = Value::Null;
        let (mesh, setup, scene): (&[u8], &Value, &[u8]) = match source {
            Source::Mesh(bytes) => (bytes, &null, &[]),
            Source::Widget { widget, scene } => (&[], &widget.setup, scene),
        };
        let grid = match &setup["grid"] {
            Value::Bool(b) => *b,
            Value::Object(o) => o.get("toggle").and_then(Value::as_bool).unwrap_or(false),
            _ => false,
        };
        let sharp = Target::new((width, height), scale)?;
        let rough = Target::new((width, height), scale / 2.)?;
        let mut r = Renderer::with_shaders(Box::new(sharp.gl.clone()), sharp.shaders.clone());
        let colormap = [[0.847, 0.839, 0.812, 1.0], [0.722, 0.251, 0.184, 1.0]];
        r.set_style(colormap.iter().flatten().copied().collect(), colormap[1].to_vec(), vec![0.0, 0.0, 0.0, 0.3]);
        r.set_grid(grid);
        let at = |i: usize, d: f32| view.view.get(i).copied().unwrap_or(d);
        r.set_options(view.up.as_deref().unwrap_or("z"), at(0, -60.0), at(1, 20.0), at(2, 1.0), false);
        let numbers = |v: &Value| v.as_array().map(|a| a.iter().filter_map(|x| x.as_f64().map(|x| x as f32)).collect::<Vec<f32>>()).unwrap_or_default();
        r.set_pane_widths(numbers(&setup["panes"]));
        r.set_pane_layout(setup["layout"].as_array().map(|rects| rects.iter().flat_map(numbers).collect()).unwrap_or_default());
        r.set_pane_links(
            setup["links"]
                .as_array()
                .map(|groups| {
                    groups
                        .iter()
                        .flat_map(|g| {
                            let mut v = numbers(g);
                            v.push(-1.0);
                            v
                        })
                        .collect()
                })
                .unwrap_or_default(),
        );
        if !mesh.is_empty() {
            let format = if mesh.starts_with(b"WGW1") { "wgw" } else { "obj" };
            r.set_mesh_file("mesh", &mesh_file::parse(mesh, format)?)?;
        }
        let mut text = None;
        if !scene.is_empty() {
            let scene = patch::decode(scene)?;
            apply(&mut r, &scene)?;
            text = scene.text;
        }
        let fps = setup["fps"].as_f64().unwrap_or(30.0).max(1.0);
        let looped = setup["loop"].as_bool().unwrap_or(false);
        r.play(0.0, fps, looped, false);
        let frames = if looped { r.frame_count() } else { 1 };
        Ok(Stage { renderer: r, sharp, rough, roughly: false, frames, looped, fps, kept: vec![], image: vec![], text })
    }

    fn target(&self) -> &Target {
        if self.roughly { &self.rough } else { &self.sharp }
    }

    /// Drawn rough from now on, or sharp.
    pub fn rough(&mut self, rough: bool) {
        if self.roughly != rough {
            self.roughly = rough;
            let target = self.target();
            let (gl, shaders) = (Box::new(target.gl.clone()), target.shaders.clone());
            self.renderer.restore(gl, shaders);
        }
    }

    /// How long a frame of its animation lasts, in ms, if it has one.
    pub fn frame_time(&self) -> Option<u64> {
        (self.frames > 1).then(|| (1000. / self.fps).round() as u64)
    }

    /// The view's changed: the frames kept are of how it was.
    pub fn forget(&mut self) {
        self.kept.clear();
    }

    /// Its widget's new scene, in place of the one before (the view stays as it is).
    pub fn set_scene(&mut self, scene: &[u8]) -> Result<(), String> {
        let scene = patch::decode(scene)?;
        apply(&mut self.renderer, &scene)?;
        self.text = scene.text;
        self.frames = if self.looped { self.renderer.frame_count() } else { 1 };
        self.forget();
        Ok(())
    }

    pub fn set_grid(&mut self, on: bool) {
        self.renderer.set_grid(on);
        self.forget();
    }

    /// What's at `x`, `y` (points from its top left), as a widget's told of a pick.
    pub fn pick(&mut self, x: f32, y: f32) -> Option<Value> {
        let hit = self.renderer.pick(x, y)?;
        let layer = self.renderer.layer_name(*hit.first()? as usize)?;
        let point: Vec<f64> = hit.get(2..5)?.to_vec();
        let vertex = *hit.get(1)? as u64;
        Some(serde_json::json!({ "vertex": vertex, "layer": layer, "point": point, "frame": self.renderer.current_frame() }))
    }

    /// Drawn as it is at `now` (ms), or as it was kept if `still`: whether it's still moving
    /// (gliding, or playing).
    pub fn draw(&mut self, now: f64, still: bool) -> Result<bool, String> {
        let keeping = still && !self.roughly && self.frames > 1 && self.sharp.width as usize * self.sharp.height as usize * 4 * self.frames <= KEPT;
        let frame = ((now * self.fps / 1000.).floor() as i64).rem_euclid(self.frames.max(1) as i64) as usize;
        if !keeping {
            self.kept.clear();
        } else if let Some(Some(kept)) = self.kept.get(frame) {
            self.image.clone_from(kept);
            return Ok(true);
        }
        let (width, height, scale) = (self.target().width, self.target().height, self.target().scale);
        let moving = self.renderer.frame(now, width, height, scale);
        let errors = self.renderer.take_errors();
        if !errors.is_empty() {
            return Err(errors);
        }
        if let Some(e) = self.target().gl.errors().into_iter().next() {
            return Err(e);
        }
        self.image = self.target().gl.image();
        if keeping {
            self.kept.resize(self.frames, None);
            self.kept[frame] = Some(self.image.clone());
        }
        Ok(moving)
    }

    /// What was drawn: its size in pixels, and its pixels, RGBA, top row first.
    pub fn image(&self) -> (u32, u32, Vec<u8>) {
        let target = self.target();
        (target.width, target.height, self.image.clone())
    }

    pub fn renderer(&mut self) -> &mut Renderer {
        &mut self.renderer
    }
}

/// A widget's scene, as wgw-headless puts one in its renderer.
fn apply(r: &mut Renderer, p: &patch::Patch) -> Result<(), String> {
    for (name, layer) in &p.layers {
        let Some(l) = layer else {
            r.remove_layer(name);
            continue;
        };
        r.set_layer(name, &l.kind)?;
        r.clear_params(name);
        for key in &l.remove {
            r.remove_array(name, key);
        }
        for (key, a) in &l.arrays {
            let shape = a.shape.iter().map(|&s| s as u32).collect();
            match &a.data {
                Data::F32(v) => r.set_f32(name, key, v.clone(), shape)?,
                Data::U32(v) => r.set_u32(name, key, v.clone(), shape)?,
            }
        }
        for (key, value) in &l.params {
            match value {
                Value::Number(x) => r.set_number(name, key, x.as_f64().unwrap_or(0.0)),
                Value::Bool(b) => r.set_number(name, key, if *b { 1.0 } else { 0.0 }),
                Value::String(_) | Value::Array(_) => {
                    let list: Vec<&str> = match value {
                        Value::String(s) => vec![s.as_str()],
                        _ => value.as_array().into_iter().flatten().filter_map(Value::as_str).collect(),
                    };
                    let colors: Vec<f32> = list.iter().filter_map(|c| color(c)).flatten().collect();
                    if colors.len() == 4 * list.len() && !colors.is_empty() {
                        r.set_colors(name, key, colors);
                    }
                }
                _ => {}
            }
        }
    }
    Ok(())
}

/// A CSS color: `#rgb`, `#rrggbb`, `#rrggbbaa`, `rgb(…)` or `rgba(…)`, or a few by name.
pub fn color(text: &str) -> Option<[f32; 4]> {
    let text = text.trim();
    let named: HashMap<&str, &str> =
        [("black", "#000"), ("white", "#fff"), ("red", "#f00"), ("green", "#008000"), ("blue", "#00f"), ("gray", "#808080"), ("grey", "#808080")].into();
    let text = named.get(text.to_ascii_lowercase().as_str()).copied().unwrap_or(text);
    if let Some(hex) = text.strip_prefix('#') {
        let digit = |i: usize, n: usize| u8::from_str_radix(hex.get(i..i + n)?, 16).ok();
        let (r, g, b, a) = match hex.len() {
            3 => (digit(0, 1)? * 17, digit(1, 1)? * 17, digit(2, 1)? * 17, 255),
            6 => (digit(0, 2)?, digit(2, 2)?, digit(4, 2)?, 255),
            8 => (digit(0, 2)?, digit(2, 2)?, digit(4, 2)?, digit(6, 2)?),
            _ => return None,
        };
        return Some([r, g, b, a].map(|v| f32::from(v) / 255.));
    }
    let inside = text.strip_prefix("rgba(").or_else(|| text.strip_prefix("rgb("))?.strip_suffix(')')?;
    let parts: Vec<&str> = inside.split([',', ' ', '/']).filter(|p| !p.is_empty()).collect();
    let channel = |p: &str| match p.strip_suffix('%') {
        Some(percent) => percent.parse::<f32>().ok().map(|v| v / 100.),
        None => p.parse::<f32>().ok().map(|v| v / 255.),
    };
    let alpha = |p: &str| match p.strip_suffix('%') {
        Some(percent) => percent.parse::<f32>().ok().map(|v| v / 100.),
        None => p.parse::<f32>().ok(),
    };
    match parts.as_slice() {
        [r, g, b] => Some([channel(r)?, channel(g)?, channel(b)?, 1.]),
        [r, g, b, a] => Some([channel(r)?, channel(g)?, channel(b)?, alpha(a)?]),
        _ => None,
    }
}
