use std::collections::BTreeMap;

use tau_protocol::{Area, Color, Dot, Graph};

use crate::course::{Concept, Course};
use crate::fsrs::Fsrs;

const SPACING: f32 = 15.;
const GAP: f32 = 14.;

pub fn members<'a>(courses: &'a [Course], map: &str) -> Vec<&'a Course> {
    courses.iter().filter(|course| course.outline.group == map || (course.outline.group.is_empty() && course.folder == map)).collect()
}

pub fn name(course: &Course) -> &str {
    course.folder.rsplit('/').next().unwrap_or(&course.folder)
}

pub fn resolve(members: &[&Course], from: usize, need: &str) -> Option<(usize, usize)> {
    let (course, id) = match need.split_once('/') {
        Some((folder, id)) => (members.iter().position(|course| name(course) == folder)?, id),
        None => (from, need),
    };
    Some((course, members[course].concepts.iter().position(|concept| concept.id == id)?))
}

pub fn unresolved(members: &[&Course]) -> Vec<(usize, String)> {
    let mut missing = vec![];
    for (at, course) in members.iter().enumerate() {
        for concept in &course.concepts {
            for need in &concept.needs {
                if resolve(members, at, need).is_none() {
                    missing.push((at, format!("{} needs {need}, which isn't a concept here or in its group", concept.id)));
                }
            }
        }
    }
    missing
}

pub fn pack(radii: &[f32], links: &[(usize, usize, f32)]) -> Vec<(f32, f32)> {
    let n = radii.len();
    let mean = radii.iter().sum::<f32>() / n.max(1) as f32;
    let golden = std::f32::consts::PI * (3. - 5f32.sqrt());
    let mut at: Vec<(f32, f32)> = (0..n)
        .map(|i| {
            let r = 2.2 * mean * ((i as f32) + 0.5).sqrt();
            (r * (i as f32 * golden).cos(), r * (i as f32 * golden).sin())
        })
        .collect();
    if n < 2 {
        return vec![(0., 0.); n];
    }
    let rounds = 400;
    for round in 0..rounds {
        let heat = 1. - round as f32 / rounds as f32;
        let mut push = vec![(0f32, 0f32); n];
        for &(a, b, weight) in links {
            if a == b || a >= n || b >= n {
                continue;
            }
            let (dx, dy) = (at[b].0 - at[a].0, at[b].1 - at[a].1);
            let d = (dx * dx + dy * dy).sqrt().max(1e-3);
            let rest = radii[a] + radii[b] + GAP;
            let f = 0.08 * weight * (d - rest) / d;
            push[a].0 += f * dx;
            push[a].1 += f * dy;
            push[b].0 -= f * dx;
            push[b].1 -= f * dy;
        }
        let (cx, cy) = at.iter().fold((0., 0.), |s, p| (s.0 + p.0 / n as f32, s.1 + p.1 / n as f32));
        for i in 0..n {
            push[i].0 += 0.01 * (cx - at[i].0);
            push[i].1 += 0.01 * (cy - at[i].1);
            for j in 0..n {
                if i == j {
                    continue;
                }
                let (dx, dy) = (at[i].0 - at[j].0, at[i].1 - at[j].1);
                let d = (dx * dx + dy * dy).sqrt().max(1e-3);
                let room = radii[i] + radii[j] + GAP;
                let f = if d < room { 0.5 * (room - d) / d } else { 0.6 * mean * mean / (d * d * d) };
                push[i].0 += f * dx;
                push[i].1 += f * dy;
            }
        }
        let cap = mean * (0.05 + heat);
        for i in 0..n {
            let len = (push[i].0 * push[i].0 + push[i].1 * push[i].1).sqrt();
            let scale = if len > cap { cap / len } else { 1. };
            at[i].0 += push[i].0 * scale;
            at[i].1 += push[i].1 * scale;
        }
    }
    for _ in 0..200 {
        let mut moved = false;
        for i in 0..n {
            for j in i + 1..n {
                let (dx, dy) = (at[j].0 - at[i].0, at[j].1 - at[i].1);
                let d = (dx * dx + dy * dy).sqrt().max(1e-3);
                let room = radii[i] + radii[j] + GAP * 0.5;
                if d < room {
                    let f = 0.5 * (room - d) / d;
                    at[i].0 -= f * dx;
                    at[i].1 -= f * dy;
                    at[j].0 += f * dx;
                    at[j].1 += f * dy;
                    moved = true;
                }
            }
        }
        if !moved {
            break;
        }
    }
    at
}

fn sunflower(n: usize) -> (Vec<(f32, f32)>, f32) {
    let golden = std::f32::consts::PI * (3. - 5f32.sqrt());
    let spots = (0..n)
        .map(|k| match n {
            1 => (0., 0.),
            _ => {
                let r = SPACING * ((k as f32) + 0.6).sqrt();
                let angle = k as f32 * golden - std::f32::consts::FRAC_PI_2;
                (r * angle.cos(), r * angle.sin())
            }
        })
        .collect();
    let radius = if n == 1 { 10. } else { SPACING * (n as f32 - 0.4).sqrt() + 10. };
    (spots, radius)
}

fn enclosing(spots: &[(f32, f32, f32)]) -> (f32, f32, f32) {
    let n = spots.len().max(1) as f32;
    let (cx, cy) = spots.iter().fold((0., 0.), |s, p| (s.0 + p.0 / n, s.1 + p.1 / n));
    let r = spots.iter().map(|p| ((p.0 - cx).powi(2) + (p.1 - cy).powi(2)).sqrt() + p.2).fold(0f32, f32::max);
    (cx, cy, r)
}

pub fn rows(radii: &[f32]) -> Vec<(f32, f32)> {
    let across = (radii.len() as f32).sqrt().ceil().max(1.) as usize;
    let mut placed = vec![];
    let mut top = 0.;
    for row in radii.chunks(across) {
        let width: f32 = row.iter().map(|r| 2. * r).sum::<f32>() + GAP * 2. * (row.len() as f32 - 1.);
        let tall = row.iter().fold(0f32, |m, r| m.max(*r));
        let mut x = -width / 2.;
        for r in row {
            placed.push((x + r, top + tall));
            x += 2. * r + GAP * 2.;
        }
        top += 2. * tall + GAP * 2.;
    }
    placed
}

pub enum Mastery {
    Unseen { ready: bool },
    Seen { recall: f64, stability: f64 },
}

pub fn mastery(course: &Course, members: &[&Course], at: usize, index: usize, today: i64) -> Mastery {
    let concept = &course.concepts[index];
    if let Some(state) = course.states.get(&concept.id) {
        let recall = Fsrs::default().retrievability((today - state.last_day) as f64, state.memory.stability);
        return Mastery::Seen { recall, stability: state.memory.stability };
    }
    let before = index == 0 || course.seen(&course.concepts[index - 1]);
    let needs = concept.needs.iter().filter_map(|need| resolve(members, at, need)).all(|(c, i)| members[c].seen(&members[c].concepts[i]));
    Mastery::Unseen { ready: before && needs }
}

fn look(mastery: &Mastery) -> (f32, Color, bool) {
    match *mastery {
        Mastery::Unseen { ready: true } => (4.5, Color::Accent, true),
        Mastery::Unseen { ready: false } => (3.5, Color::Dim, true),
        Mastery::Seen { recall, stability } => {
            let size = 4. + 3. * ((1. + stability.max(0.)).ln() / (1f64 + 120.).ln()).min(1.) as f32;
            let color = match recall {
                r if r >= 0.88 => Color::Success,
                r if r >= 0.7 => Color::Warning,
                _ => Color::Danger,
            };
            (size, color, false)
        }
    }
}

pub fn press(course: &Course, concept: &Concept) -> String {
    format!("spot:{}|{}", course.folder, concept.id)
}

type Laid = (Vec<(f32, f32, f32)>, Vec<(f32, f32, f32, String, String)>, f32, Vec<usize>);

#[derive(Clone)]
pub struct Spot {
    pub id: String,
    pub parent: Option<usize>,
    pub x: f32,
    pub y: f32,
    pub area: Option<usize>,
    pub dot: Option<usize>,
    pub children: Vec<usize>,
}

#[derive(Clone)]
pub struct Corpus {
    pub graph: Graph,
    pub spots: Vec<Spot>,
}

impl Corpus {
    pub fn find(&self, id: &str) -> Option<usize> {
        self.spots.iter().position(|spot| spot.id == id)
    }

    pub fn holds(&self, spot: usize, inner: usize) -> bool {
        let mut at = Some(inner);
        while let Some(here) = at {
            if here == spot {
                return true;
            }
            at = self.spots[here].parent;
        }
        false
    }

    pub fn siblings(&self, spot: Option<usize>) -> Vec<usize> {
        let parent = spot.and_then(|spot| self.spots[spot].parent);
        match parent {
            Some(parent) => self.spots[parent].children.clone(),
            None => (0..self.spots.len()).filter(|&i| self.spots[i].parent.is_none()).collect(),
        }
    }

    pub fn step(&self, from: usize, way: (f32, f32)) -> Option<usize> {
        let here = &self.spots[from];
        self.siblings(Some(from))
            .into_iter()
            .filter(|&i| i != from)
            .filter_map(|i| {
                let (dx, dy) = (self.spots[i].x - here.x, self.spots[i].y - here.y);
                let along = dx * way.0 + dy * way.1;
                let across = (dx * way.1 - dy * way.0).abs();
                (along > 0. && across < 2.5 * along).then_some((i, along + 2. * across))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(i, _)| i)
    }
}

pub fn graph(id: &str, members: &[&Course], today: i64) -> Corpus {
    let mut dots: Vec<Dot> = vec![];
    let mut areas: Vec<Area> = vec![];
    let mut index: BTreeMap<(usize, usize), usize> = BTreeMap::new();
    let mut courses: Vec<Laid> = vec![];
    for (at, course) in members.iter().enumerate() {
        let mut slides: Vec<(String, String, Vec<usize>)> = vec![];
        for (i, concept) in course.concepts.iter().enumerate() {
            match slides.last_mut() {
                Some(last) if last.0 == concept.lesson => last.2.push(i),
                _ => slides.push((concept.lesson.clone(), concept.heading.clone(), vec![i])),
            }
        }
        let shapes: Vec<(Vec<(f32, f32)>, f32)> = slides.iter().map(|slide| sunflower(slide.2.len())).collect();
        let radii: Vec<f32> = shapes.iter().map(|s| s.1).collect();
        let slide_of: BTreeMap<usize, usize> = slides.iter().enumerate().flat_map(|(s, slide)| slide.2.iter().map(move |&i| (i, s))).collect();
        let mut links: Vec<(usize, usize, f32)> = (1..slides.len()).map(|s| (s - 1, s, 1.)).collect();
        for (i, concept) in course.concepts.iter().enumerate() {
            for need in &concept.needs {
                if let Some((c, j)) = resolve(members, at, need)
                    && c == at
                    && slide_of[&i] != slide_of[&j]
                {
                    links.push((slide_of[&j], slide_of[&i], 0.6));
                }
            }
        }
        let placed = pack(&radii, &links);
        let mut spots = vec![];
        let mut named = vec![];
        let mut owner = vec![0; course.concepts.len()];
        for (s, slide) in slides.iter().enumerate() {
            let (cx, cy) = placed[s];
            for (k, &i) in slide.2.iter().enumerate() {
                owner[i] = s;
                let (dx, dy) = shapes[s].0[k];
                spots.push((cx + dx, cy + dy, 0.));
                index.insert((at, i), spots.len() - 1);
            }
            named.push((cx, cy, radii[s], slide.1.clone(), slide.0.clone()));
        }
        let circles: Vec<(f32, f32, f32)> = placed.iter().zip(&radii).map(|(p, r)| (p.0, p.1, *r)).collect();
        let (_, _, r) = enclosing(&circles);
        courses.push((spots, named, r + 16., owner));
    }
    let radii: Vec<f32> = courses.iter().map(|c| c.2).collect();
    let mut units: Vec<(String, Vec<usize>)> = vec![];
    for (at, course) in members.iter().enumerate() {
        let group = &course.outline.group;
        match units.last_mut() {
            Some(unit) if !group.is_empty() && unit.0 == *group => unit.1.push(at),
            _ => units.push((group.clone(), vec![at])),
        }
    }
    let mut inner: Vec<Vec<(f32, f32)>> = vec![];
    let mut sizes = vec![];
    for (group, list) in &units {
        if group.is_empty() {
            inner.push(vec![(0., 0.)]);
            sizes.push(radii[list[0]]);
            continue;
        }
        let rs: Vec<f32> = list.iter().map(|&at| radii[at]).collect();
        let laid = rows(&rs);
        let circles: Vec<(f32, f32, f32)> = laid.iter().zip(&rs).map(|(p, r)| (p.0, p.1, *r)).collect();
        let (x0, x1) = circles.iter().fold((f32::MAX, f32::MIN), |m, c| (m.0.min(c.0 - c.2), m.1.max(c.0 + c.2)));
        let (y0, y1) = circles.iter().fold((f32::MAX, f32::MIN), |m, c| (m.0.min(c.1 - c.2), m.1.max(c.1 + c.2)));
        let (cx, cy) = ((x0 + x1) / 2., (y0 + y1) / 2.);
        let r = circles.iter().map(|c| ((c.0 - cx).powi(2) + (c.1 - cy).powi(2)).sqrt() + c.2).fold(0f32, f32::max);
        inner.push(laid.iter().map(|p| (p.0 - cx, p.1 - cy)).collect());
        sizes.push(r + 28.);
    }
    let centres = rows(&sizes);
    let mut placed = vec![(0., 0.); members.len()];
    let mut tree: Vec<Spot> = vec![];
    let mut home: Vec<Option<usize>> = vec![None; members.len()];
    let add = |tree: &mut Vec<Spot>, id: String, parent: Option<usize>, x: f32, y: f32, area: Option<usize>, dot: Option<usize>| {
        tree.push(Spot { id, parent, x, y, area, dot, children: vec![] });
        let at = tree.len() - 1;
        if let Some(parent) = parent {
            tree[parent].children.push(at);
        }
        at
    };
    for (u, (group, list)) in units.iter().enumerate() {
        if !group.is_empty() {
            areas.push(Area { x: centres[u].0, y: centres[u].1, r: sizes[u], name: group.clone(), level: 0, color: Color::Muted });
            let node = add(&mut tree, format!("g:{group}"), None, centres[u].0, centres[u].1, Some(areas.len() - 1), None);
            for &at in list {
                home[at] = Some(node);
            }
        }
        for (k, &at) in list.iter().enumerate() {
            placed[at] = (centres[u].0 + inner[u][k].0, centres[u].1 + inner[u][k].1);
        }
    }
    for (at, course) in members.iter().enumerate() {
        let (spots, named, r, owner) = &courses[at];
        let (cx, cy, _) = enclosing(spots);
        let (ox, oy) = (placed[at].0 - cx, placed[at].1 - cy);
        areas.push(Area { x: placed[at].0, y: placed[at].1, r: *r, name: course.outline.title.clone(), level: 1, color: Color::Muted });
        let node = add(&mut tree, format!("c:{}", course.folder), home[at], placed[at].0, placed[at].1, Some(areas.len() - 1), None);
        let mut slide_nodes = vec![];
        for (x, y, sr, title, lesson) in named {
            areas.push(Area { x: x + ox, y: y + oy, r: *sr, name: title.clone(), level: 2, color: Color::Dim });
            slide_nodes.push(add(&mut tree, format!("s:{}|{lesson}", course.folder), Some(node), x + ox, y + oy, Some(areas.len() - 1), None));
        }
        for (i, concept) in course.concepts.iter().enumerate() {
            let Some(&spot) = index.get(&(at, i)) else { continue };
            let (x, y, _) = spots[spot];
            let (r, color, hollow) = look(&mastery(course, members, at, i, today));
            dots.push(Dot { x: x + ox, y: y + oy, r, color, hollow, name: concept.title.clone(), named: false, press: Some(press(course, concept)) });
            add(&mut tree, press(course, concept), slide_nodes.get(owner[i]).copied(), x + ox, y + oy, None, Some(dots.len() - 1));
        }
    }
    Corpus { graph: Graph { id: id.to_string(), dots, areas, ..Graph::default() }, spots: tree }
}

pub fn within(scope: &str, course: &Course, concept: &Concept) -> bool {
    match scope.split_once(':') {
        Some(("g", group)) => course.outline.group == group,
        Some(("c", folder)) => course.folder == folder,
        Some(("s", place)) => place.split_once('|').is_some_and(|(folder, lesson)| course.folder == folder && concept.lesson == lesson),
        Some(("spot", place)) => place.split_once('|').is_some_and(|(folder, id)| course.folder == folder && concept.id == id),
        _ => true,
    }
}

pub fn fingerprint(courses: &[Course], today: i64) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    today.hash(&mut hasher);
    for course in courses {
        (&course.folder, &course.outline.group, &course.outline.title).hash(&mut hasher);
        for concept in &course.concepts {
            (&concept.id, &concept.title, &concept.lesson, &concept.heading, &concept.needs, concept.cards.is_empty()).hash(&mut hasher);
            if let Some(state) = course.states.get(&concept.id) {
                (state.last_day, state.memory.stability.to_bits()).hash(&mut hasher);
            }
        }
    }
    hasher.finish()
}

pub fn tally(members: &[&Course], today: i64) -> (usize, usize, usize, usize) {
    let (mut sure, mut fading, mut lost, mut all) = (0, 0, 0, 0);
    for (at, course) in members.iter().enumerate() {
        for i in 0..course.concepts.len() {
            all += 1;
            match look(&mastery(course, members, at, i, today)).1 {
                Color::Success => sure += 1,
                Color::Warning => fading += 1,
                Color::Danger => lost += 1,
                _ => {}
            }
        }
    }
    (sure, fading, lost, all)
}
