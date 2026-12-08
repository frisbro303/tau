//! Completing what's typed: in math, Typst's symbols by name (`alp` → `alpha`, `arrow.` →
//! `arrow.r`), its math functions (`sq` → `sqrt()`, the cursor between the brackets) and
//! operators (`lim`, `sin`); after `#` in markup, its functions and keywords (`#ima` →
//! `#image()`, `#se` → `#set `). The likeliest first: the common ones, then the shortest.

use codex::{Def, SYM, Symbol};
use typst_syntax::{LinkedNode, Side, SyntaxKind, SyntaxNode};

/// One way to finish what's typed: `name`, shown with `glyph`, put in as `insert` with the
/// cursor `back` characters from its end.
#[derive(Clone, Debug, PartialEq)]
pub struct Choice {
    pub name: String,
    pub glyph: String,
    pub insert: String,
    pub back: usize,
}

/// What's typed at `from..to`, and the ways to finish it, `chosen` the one offered.
#[derive(Clone, Debug, PartialEq)]
pub struct Completion {
    pub from: usize,
    pub to: usize,
    pub choices: Vec<Choice>,
    pub chosen: usize,
}

impl Completion {
    pub fn choice(&self) -> &Choice {
        &self.choices[self.chosen]
    }

    /// What the chosen one adds to what's typed.
    pub fn rest(&self) -> &str {
        let choice = self.choice();
        choice.insert.get(self.to - self.from..).unwrap_or("")
    }
}

const SHOWN: usize = 8;

const FUNCTIONS: &[(&str, &str)] = &[
    ("sqrt", "√x"),
    ("frac", "a⁄b"),
    ("abs", "|x|"),
    ("norm", "‖x‖"),
    ("vec", "(x y)"),
    ("mat", "matrix"),
    ("cases", "{ cases"),
    ("binom", "(n k)"),
    ("hat", "x̂"),
    ("tilde", "x̃"),
    ("overline", "x̄"),
    ("underline", "x̲"),
    ("arrow", "x⃗"),
    ("floor", "⌊x⌋"),
    ("ceil", "⌈x⌉"),
    ("root", "ⁿ√x"),
    ("cancel", "x̸"),
    ("bb", "ℝ"),
    ("cal", "𝒜"),
    ("frak", "𝔄"),
    ("bold", "𝐱"),
    ("upright", "x"),
    ("lr", "(x)"),
    ("op", "op"),
];

const OPERATORS: &[&str] = &[
    "lim", "log", "ln", "exp", "sin", "cos", "tan", "max", "min", "sup", "inf", "det", "arg", "dim", "ker", "deg", "gcd", "lcm", "liminf", "limsup",
    "arcsin", "arccos", "arctan", "sinh", "cosh", "tanh", "dif", "Dif",
];

const MARKUP: &[&str] = &[
    "image", "figure", "grid", "table", "link", "align", "block", "box", "text", "emph", "strong", "heading", "list", "enum", "terms", "footnote",
    "cite", "bibliography", "outline", "pagebreak", "colbreak", "linebreak", "v", "h", "columns", "stack", "place", "pad", "rect", "square", "circle",
    "ellipse", "line", "polygon", "raw", "quote", "lorem", "par", "page", "underline", "overline", "strike", "highlight", "smallcaps", "sub", "super",
    "upper", "lower", "numbering", "counter", "measure", "layout", "repeat", "hide", "scale", "rotate", "move", "label", "ref", "datetime", "read",
    "csv", "json", "yaml", "toml", "plugin", "math.equation",
];

const KEYWORDS: &[&str] = &["set", "show", "let", "import", "include", "context", "if", "for", "while"];

/// Ranked before the rest, in this order.
const COMMON: &[&str] = &[
    "alpha", "beta", "gamma", "delta", "epsilon", "zeta", "eta", "theta", "lambda", "mu", "nu", "xi", "pi", "rho", "sigma", "tau", "phi", "chi", "psi", "omega",
    "Gamma", "Delta", "Theta", "Lambda", "Pi", "Sigma", "Phi", "Psi", "Omega", "sqrt", "frac", "sum", "product", "integral", "infinity", "partial", "nabla",
    "times", "dot", "approx", "in", "subset", "union", "sect", "forall", "exists", "emptyset", "arrow", "lim", "log", "ln", "exp", "sin", "cos", "abs",
    "norm", "vec", "mat", "hat", "bar", "plus", "minus", "prop", "equiv", "eq", "lt", "gt", "dots", "prime", "degree", "angle", "perp", "parallel", "RR",
    "NN", "ZZ", "QQ", "CC", "dif", "binom", "cases", "set", "show", "let", "import", "image", "figure", "grid", "table", "link", "align", "block",
    "box", "text", "heading", "footnote", "cite", "pagebreak", "v", "h",
];

fn glyph_of(symbol: &Symbol) -> String {
    symbol.variants().next().map(|(_, glyph, _)| glyph.to_string()).unwrap_or_default()
}

fn in_math(root: &SyntaxNode, at: usize) -> bool {
    let node = LinkedNode::new(root);
    let Some(leaf) = node.leaf_at(at, Side::Before) else { return false };
    std::iter::successors(Some(leaf), |node| node.parent().cloned()).any(|node| node.kind() == SyntaxKind::Equation)
}

/// What could finish the name being typed at `at` in `text` (parsed as `root`), if it's math.
pub fn complete(text: &str, root: &SyntaxNode, at: usize) -> Option<Completion> {
    if at > text.len() || !text.is_char_boundary(at) || text[at..].chars().next().is_some_and(|c| c.is_ascii_alphanumeric()) {
        return None;
    }
    let from = text[..at].char_indices().rev().take_while(|(_, c)| c.is_ascii_alphanumeric() || *c == '.').last().map_or(at, |(i, _)| i);
    let typed = &text[from..at];
    if !typed.starts_with(|c: char| c.is_ascii_alphabetic()) {
        return None;
    }
    let mut choices: Vec<Choice> = vec![];
    if !in_math(root, at) {
        if !text[..from].ends_with('#') || text[..from].ends_with("\\#") {
            return None;
        }
        for name in KEYWORDS.iter().filter(|name| name.starts_with(typed) && **name != typed) {
            choices.push(Choice { name: (*name).into(), glyph: "keyword".into(), insert: format!("{name} "), back: 0 });
        }
        for name in MARKUP.iter().filter(|name| name.starts_with(typed) && **name != typed) {
            choices.push(Choice { name: (*name).into(), glyph: "function".into(), insert: format!("{name}()"), back: 1 });
        }
        return finish(typed, choices, from, at);
    }
    if typed.len() < 2 && !typed.contains('.') {
        return None;
    }
    let symbol = |name: &str| match SYM.get(name).map(|binding| binding.def) {
        Some(Def::Symbol(symbol)) => Some(symbol),
        _ => None,
    };
    match typed.split_once('.') {
        Some((base, _)) => {
            let symbol = symbol(base)?;
            for (modifiers, glyph, _) in symbol.variants() {
                let name = match modifiers.as_str() {
                    "" => base.to_string(),
                    modifiers => format!("{base}.{modifiers}"),
                };
                if name.starts_with(typed) && name != typed {
                    choices.push(Choice { insert: name.clone(), name, glyph: glyph.to_string(), back: 0 });
                }
            }
        }
        None => {
            for (name, binding) in SYM.iter() {
                if let Def::Symbol(symbol) = binding.def
                    && name.starts_with(typed)
                    && name != typed
                    && binding.deprecation.is_none()
                {
                    choices.push(Choice { name: name.into(), glyph: glyph_of(&symbol), insert: name.into(), back: 0 });
                }
            }
            for (name, glyph) in FUNCTIONS.iter().filter(|(name, _)| name.starts_with(typed)) {
                choices.retain(|choice| choice.name != *name);
                choices.push(Choice { name: (*name).into(), glyph: (*glyph).into(), insert: format!("{name}()"), back: 1 });
            }
            for name in OPERATORS.iter().filter(|name| name.starts_with(typed) && **name != typed) {
                if !choices.iter().any(|choice| choice.name == *name) {
                    choices.push(Choice { name: (*name).into(), glyph: (*name).into(), insert: (*name).into(), back: 0 });
                }
            }
        }
    }
    finish(typed, choices, from, at)
}

fn finish(typed: &str, mut choices: Vec<Choice>, from: usize, at: usize) -> Option<Completion> {
    let rank = |choice: &Choice| {
        let base = choice.name.split('.').next().unwrap_or_default();
        let common = COMMON.iter().position(|name| *name == choice.name || (*name == base && typed.contains('.'))).unwrap_or(COMMON.len());
        (common, choice.name.len(), choice.name.clone())
    };
    choices.sort_by_key(rank);
    choices.dedup_by(|a, b| a.name == b.name);
    choices.truncate(SHOWN);
    (!choices.is_empty()).then_some(Completion { from, to: at, choices, chosen: 0 })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at_end(text: &str) -> Option<Completion> {
        complete(text, &typst_syntax::parse(text), text.len())
    }

    #[test]
    fn names_in_math_are_completed_the_common_ones_first() {
        let alpha = at_end("Let $x = alp").unwrap();
        assert_eq!((alpha.choice().name.as_str(), alpha.choice().glyph.as_str(), alpha.rest()), ("alpha", "α", "ha"));
        let sqrt = at_end("$1 + sq").unwrap();
        assert_eq!((sqrt.choice().insert.as_str(), sqrt.choice().back), ("sqrt()", 1));
        let arrows = at_end("$a arrow.").unwrap();
        assert!(arrows.choices.iter().all(|choice| choice.name.starts_with("arrow.")), "{:?}", arrows.choices);
        assert!(arrows.choices.iter().any(|choice| choice.glyph == "→"));
    }

    #[test]
    fn after_a_hash_typsts_functions_and_keywords_are_completed() {
        let image = at_end("A wing:\n#ima").unwrap();
        assert_eq!((image.choice().insert.as_str(), image.choice().back, image.rest()), ("image()", 1, "ge()"));
        assert_eq!(at_end("#se").unwrap().choice().insert, "set ");
        assert!(at_end("#s").unwrap().choices.iter().any(|choice| choice.name == "show"), "one letter is enough after #");
        assert!(at_end("a \\#ima").is_none(), "an escaped hash is text");
    }

    #[test]
    fn outside_math_or_mid_word_nothing_is_offered() {
        assert!(at_end("Some alp").is_none(), "prose");
        assert!(at_end("$x$ alp").is_none(), "after the equation");
        assert!(at_end("$a").is_none(), "one letter");
        let text = "$alpha$";
        assert!(complete(text, &typst_syntax::parse(text), 3).is_none(), "in the middle of a name");
    }
}
