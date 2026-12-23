use std::ops::Range;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

pub const LONGEST: usize = 160;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Plan {
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub overview: String,
    #[serde(default)]
    pub ideas: Vec<Idea>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Idea {
    #[serde(default)]
    pub part: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub needs: Vec<usize>,
    #[serde(default)]
    pub file: String,
    #[serde(default)]
    pub from: Option<usize>,
    #[serde(default)]
    pub to: Option<usize>,
    #[serde(default)]
    pub focus: Vec<usize>,
    #[serde(default)]
    pub teach: String,
    #[serde(default)]
    pub example: String,
    #[serde(default)]
    pub question: String,
    #[serde(default)]
    pub answer: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Verdict {
    Right,
    Partly,
    Wrong,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Marked {
    pub verdict: Verdict,
    #[serde(default)]
    pub feedback: String,
    #[serde(default)]
    pub question: String,
    #[serde(default)]
    pub answer: String,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Posed {
    pub question: String,
    #[serde(default)]
    pub answer: String,
}

impl Idea {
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

fn json<T: DeserializeOwned>(said: &str) -> Option<T> {
    let fenced = said.rmatch_indices("```json").filter_map(|(at, fence)| {
        let body = &said[at + fence.len()..];
        let end = body.find("```")?;
        Some(&body[..end])
    });
    let braced = said.find('{').zip(said.rfind('}')).filter(|(from, to)| from < to).map(|(from, to)| &said[from..=to]);
    fenced.chain(braced).find_map(|body| serde_json::from_str::<T>(body.trim()).ok())
}

pub fn plan(said: &str) -> Option<Plan> {
    json::<Plan>(said).filter(|plan| !plan.ideas.is_empty())
}

pub fn marked(said: &str) -> Option<Marked> {
    json(said)
}

pub fn posed(said: &str) -> Option<Posed> {
    json::<Posed>(said).filter(|posed| !posed.question.trim().is_empty())
}

pub fn parts(ideas: &[Idea]) -> Vec<(String, Range<usize>)> {
    let mut parts: Vec<(String, Range<usize>)> = vec![];
    for (ix, idea) in ideas.iter().enumerate() {
        let name = idea.part.trim();
        match parts.last_mut() {
            Some((last, range)) if !name.is_empty() && last == name => range.end = ix + 1,
            _ => parts.push((name.to_string(), ix..ix + 1)),
        }
    }
    parts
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
