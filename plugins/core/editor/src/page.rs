//! The page a Typst document is set on, as its own `#set page`, `#set text` and `#set par`
//! rules say: what the editor's column is made like, so lines wrap about where Typst's do.

use std::collections::HashMap;

#[derive(Clone, Debug, PartialEq)]
pub struct Page {
    /// In points.
    pub width: f32,
    pub text_width: f32,
    pub text_height: f32,
    pub size: f32,
    pub font: String,
    /// A line's height, in ems.
    pub leading: f32,
}

/// The named arguments in `a: 1, b: (x: 2), "c"`, split at its top-level commas.
fn arguments(source: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let (mut depth, mut string, mut escaped, mut current) = (0i32, false, false, String::new());
    let mut flush = |current: &mut String| {
        if let Some((name, value)) = current.split_once(':') {
            let name = name.trim();
            if !name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || c == '-' || c == '_') {
                out.insert(name.to_string(), value.trim().to_string());
            }
        }
        current.clear();
    };
    for c in source.chars() {
        if string {
            current.push(c);
            match c {
                _ if escaped => escaped = false,
                '\\' => escaped = true,
                '"' => string = false,
                _ => {}
            }
            continue;
        }
        match c {
            '"' => string = true,
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            _ => {}
        }
        if c == ',' && depth == 0 { flush(&mut current) } else { current.push(c) }
    }
    flush(&mut current);
    out
}

/// What every `#set <function>(…)` in `source` says, later ones over earlier.
fn set_rules(source: &str, function: &str) -> HashMap<String, String> {
    let mut all = HashMap::new();
    let mut rest = source;
    while let Some(at) = rest.find("#set") {
        rest = &rest[at + 4..];
        let Some(after) = rest.trim_start().strip_prefix(function) else { continue };
        let Some(inside) = after.trim_start().strip_prefix('(') else { continue };
        let (mut depth, mut string, mut escaped, mut end) = (1, false, false, None);
        for (ix, c) in inside.char_indices() {
            if string {
                match c {
                    _ if escaped => escaped = false,
                    '\\' => escaped = true,
                    '"' => string = false,
                    _ => {}
                }
                continue;
            }
            match c {
                '"' => string = true,
                '(' => depth += 1,
                ')' => depth -= 1,
                _ => {}
            }
            if depth == 0 {
                end = Some(ix);
                break;
            }
        }
        if let Some(end) = end {
            all.extend(arguments(&inside[..end]));
        }
    }
    all
}

/// A Typst length, in points: ems are of `em`; anything more than a sum of lengths isn't read.
fn length(value: Option<&String>, em: f32) -> Option<f32> {
    let mut total = None;
    for part in value?.split('+') {
        let part = part.trim();
        let unit = part.trim_start_matches(|c: char| c.is_ascii_digit() || c == '.' || c == '-');
        let number: f32 = part[..part.len() - unit.len()].trim().parse().ok()?;
        let unit = match unit.trim() {
            "pt" => 1.,
            "mm" => 72. / 25.4,
            "cm" => 72. / 2.54,
            "in" => 72.,
            "em" => em,
            _ => return None,
        };
        total = Some(total.unwrap_or(0.) + number * unit);
    }
    total
}

fn unquoted(value: &str) -> &str {
    value.trim().trim_matches('"')
}

fn paper(name: &str) -> Option<(f32, f32)> {
    Some(match name {
        "a3" => (841.89, 1190.55),
        "a4" => (595.28, 841.89),
        "a5" => (419.53, 595.28),
        "a6" => (297.64, 419.53),
        "iso-b5" => (498.9, 708.66),
        "us-letter" => (612., 792.),
        "us-legal" => (612., 1008.),
        "us-executive" => (522., 756.),
        "presentation-16-9" => (841.89, 473.56),
        "presentation-4-3" => (793.7, 595.28),
        _ => return None,
    })
}

pub fn read(source: &str) -> Page {
    let (text, page, par) = (set_rules(source, "text"), set_rules(source, "page"), set_rules(source, "par"));
    let size = length(text.get("size"), 11.).unwrap_or(11.);
    let font = match text.get("font").map(|font| font.trim()) {
        Some(list) if list.starts_with('(') => list.trim_matches(|c| c == '(' || c == ')').split(',').map(unquoted).find(|f| !f.is_empty()).map(str::to_string),
        Some(one) => Some(unquoted(one).to_string()).filter(|f| !f.is_empty()),
        None => None,
    };
    let (mut width, mut height) = page.get("paper").and_then(|name| paper(unquoted(name))).unwrap_or((595.28, 841.89));
    width = length(page.get("width"), size).unwrap_or(width);
    height = length(page.get("height"), size).unwrap_or(height);
    if page.get("flipped").map(String::as_str) == Some("true") {
        (width, height) = (height, width);
    }
    // Typst's own margin: 2.5/21 of the shorter side.
    let auto = 2.5 / 21. * width.min(height);
    let (mut left, mut right, mut top, mut bottom) = (auto, auto, auto, auto);
    match page.get("margin").map(|margin| margin.trim()) {
        Some(margin) if margin.starts_with('(') => {
            let sides = arguments(&margin[1..margin.len().saturating_sub(1)]);
            let side = |name: &str| match sides.get(name).map(String::as_str) {
                Some("auto") => Some(auto),
                _ => length(sides.get(name), size),
            };
            if let Some(rest) = side("rest") {
                (left, right, top, bottom) = (rest, rest, rest, rest);
            }
            if let Some(x) = side("x") {
                (left, right) = (x, x);
            }
            if let Some(y) = side("y") {
                (top, bottom) = (y, y);
            }
            top = side("top").unwrap_or(top);
            bottom = side("bottom").unwrap_or(bottom);
            left = side("left").or(side("inside")).unwrap_or(left);
            right = side("right").or(side("outside")).unwrap_or(right);
        }
        Some("auto") | None => {}
        Some(_) => {
            if let Some(all) = length(page.get("margin"), size) {
                (left, right, top, bottom) = (all, all, all, all);
            }
        }
    }
    let leading = length(par.get("leading"), size).map_or(0.65, |leading| leading / size);
    Page { width, text_width: (width - left - right).max(72.), text_height: (height - top - bottom).max(72.), size, font: font.unwrap_or_else(|| "Libertinus Serif".into()), leading: 0.85 + leading }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_is_as_the_document_sets_it() {
        let plain = read("= Hi");
        assert_eq!((plain.width, plain.size, plain.font.as_str()), (595.28, 11., "Libertinus Serif"));
        assert!((plain.text_width - (595.28 - 2. * 2.5 / 21. * 595.28)).abs() < 0.01);
        let set = read(
            "#set page(paper: \"us-letter\", margin: (x: 1in, y: 2cm))\n#set text(size: 12pt, font: (\"New Computer Modern\", \"x\"))\n#set par(leading: 0.6em)",
        );
        assert_eq!((set.width, set.text_width, set.size, set.font.as_str()), (612., 612. - 144., 12., "New Computer Modern"));
        assert!((set.leading - 1.45).abs() < 0.001);
        let slides = read("#set page(width: 25.4cm, height: 14.29cm, margin: (x: 1.4cm, top: 1.1cm, bottom: 0.9cm))");
        assert!((slides.text_height - (14.29 - 2.) * 72. / 2.54).abs() < 0.01);
        assert_eq!(read("#set page(margin: 1cm + 2mm)").text_width, 595.28 - 2. * (72. / 2.54 + 2. * 72. / 25.4));
    }
}
