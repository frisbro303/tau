use serde::{Deserialize, Serialize};

pub const LONGEST: usize = 160;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Tour {
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub overview: String,
    #[serde(default)]
    pub steps: Vec<Step>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Step {
    #[serde(default)]
    pub part: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub file: String,
    #[serde(default)]
    pub from: Option<usize>,
    #[serde(default)]
    pub to: Option<usize>,
    #[serde(default)]
    pub focus: Vec<usize>,
    #[serde(default)]
    pub diff: Option<String>,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub check: Vec<String>,
}

impl Step {
    pub fn diffed(&self) -> Option<&str> {
        self.diff.as_deref().filter(|diff| !diff.trim().is_empty())
    }

    pub fn place(&self) -> String {
        match (self.from, self.to) {
            _ if self.file.is_empty() => String::new(),
            (Some(from), Some(to)) if to > from => format!("{}:{from}–{to}", self.file),
            (Some(from), _) => format!("{}:{from}", self.file),
            _ => self.file.clone(),
        }
    }

    pub fn lang(&self) -> Option<&str> {
        let name = self.file.rsplit('/').next()?;
        let (_, ext) = name.rsplit_once('.')?;
        (!ext.is_empty()).then_some(ext)
    }
}

pub fn parts(steps: &[Step]) -> Vec<(String, std::ops::Range<usize>)> {
    let mut parts: Vec<(String, std::ops::Range<usize>)> = vec![];
    for (ix, step) in steps.iter().enumerate() {
        let name = step.part.trim();
        match parts.last_mut() {
            Some((last, range)) if !name.is_empty() && last == name => range.end = ix + 1,
            _ => parts.push((name.to_string(), ix..ix + 1)),
        }
    }
    parts
}

pub fn answer(said: &str) -> Option<Tour> {
    let fenced = said.rmatch_indices("```json").filter_map(|(at, fence)| {
        let body = &said[at + fence.len()..];
        let end = body.find("```")?;
        Some(&body[..end])
    });
    let braced = said.find('{').zip(said.rfind('}')).filter(|(from, to)| from < to).map(|(from, to)| &said[from..=to]);
    fenced.chain(braced).filter_map(|body| serde_json::from_str::<Tour>(body.trim()).ok()).find(|tour| !tour.steps.is_empty())
}

pub fn excerpt(text: &str, from: Option<usize>, to: Option<usize>) -> (usize, String, bool) {
    let lines: Vec<&str> = text.lines().collect();
    let first = from.unwrap_or(1).clamp(1, lines.len().max(1));
    let last = to.unwrap_or(first + LONGEST - 1).max(first).min(lines.len());
    let cut = last + 1 > first + LONGEST;
    let last = if cut { first + LONGEST - 1 } else { last };
    let shown = if last >= first { lines[first - 1..last].join("\n") } else { String::new() };
    (first, shown, cut)
}
