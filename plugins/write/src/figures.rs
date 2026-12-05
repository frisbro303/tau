//! wgw figures, live: under each `#widget(path("figures/x.wgw"), …)` (tdg's figure for wgw),
//! the figure as the page will have it, a session of the `wgw` plugin that turns as it's
//! dragged, as in Sezai. Its file is next to the document, or (a path starting with `/`) in
//! its project, as in Typst; what it reads of the call: `view` (a turn and tilt, then a
//! scale), `up`, `pick` and `height`.

use serde_json::{Value, json};
use typst_syntax::ast::{self, Expr};
use typst_syntax::{LinkedNode, SyntaxKind, SyntaxNode};

/// How tall a figure is, unless its call says.
const HEIGHT: f64 = 440.;

/// A call to `#widget`: where it ends, its file (as written), and how it's to be seen.
#[derive(Clone, Debug, PartialEq)]
pub struct Call {
    pub to: usize,
    pub src: String,
    pub view: Value,
    pub height: u16,
}

/// The calls to `#widget` in `root`, in order.
pub fn calls(root: &SyntaxNode) -> Vec<Call> {
    let mut out = vec![];
    find(&LinkedNode::new(root), &mut out);
    out
}

fn find(node: &LinkedNode, out: &mut Vec<Call>) {
    if node.kind() == SyntaxKind::FuncCall
        && let Some(call) = node.get().cast::<ast::FuncCall>()
        && let Some(found) = read(call, node.range().end)
    {
        out.push(found);
        return;
    }
    for child in node.children() {
        find(&child, out);
    }
}

fn read(call: ast::FuncCall, to: usize) -> Option<Call> {
    let Expr::Ident(name) = call.callee() else { return None };
    if name.as_str() != "widget" {
        return None;
    }
    let (mut src, mut view, mut height) = (None, json!({}), HEIGHT);
    for arg in call.args().items() {
        match arg {
            ast::Arg::Pos(expr) if src.is_none() => src = file(expr),
            ast::Arg::Named(named) => match (named.name().as_str(), named.expr()) {
                ("view", Expr::Array(array)) => {
                    let numbers: Vec<f64> = array.items().filter_map(|item| if let ast::ArrayItem::Pos(expr) = item { number(expr) } else { None }).collect();
                    view["view"] = json!(numbers);
                }
                ("up", Expr::Str(up)) => view["up"] = json!(up.get().as_str()),
                ("pick", Expr::Str(pick)) => view["pick"] = json!(pick.get().as_str()),
                ("height", expr) => height = length(expr).unwrap_or(HEIGHT),
                _ => {}
            },
            _ => {}
        }
    }
    let height = height.clamp(80., 2000.).round() as u16;
    view["height"] = json!(height);
    Some(Call { to, src: src?, view, height })
}

/// `"x.wgw"`, or `path("x.wgw")`.
fn file(expr: Expr) -> Option<String> {
    match expr {
        Expr::Str(text) => Some(text.get().to_string()),
        Expr::FuncCall(call) => match call.args().items().next()? {
            ast::Arg::Pos(Expr::Str(text)) => Some(text.get().to_string()),
            _ => None,
        },
        _ => None,
    }
}

fn number(expr: Expr) -> Option<f64> {
    match expr {
        Expr::Int(n) => Some(n.get() as f64),
        Expr::Float(n) => Some(n.get()),
        Expr::Unary(unary) if unary.op() == ast::UnOp::Neg => number(unary.expr()).map(|n| -n),
        Expr::Unary(unary) if unary.op() == ast::UnOp::Pos => number(unary.expr()),
        _ => None,
    }
}

/// A height, in points: `"380px"`, `360pt`, `24em`.
fn length(expr: Expr) -> Option<f64> {
    let (value, unit) = match expr {
        Expr::Str(text) => {
            let text = text.get();
            let at = text.find(|c: char| !(c.is_ascii_digit() || c == '.'))?;
            (text[..at].parse().ok()?, text[at..].trim().to_string())
        }
        Expr::Numeric(numeric) => {
            let (value, unit) = numeric.get();
            (value, format!("{unit:?}").to_lowercase())
        }
        _ => return None,
    };
    match unit.as_str() {
        "px" => Some(value),
        "pt" => Some(value * 4. / 3.),
        "em" => Some(value * 16.),
        _ => None,
    }
}

/// What marks a project's folder.
const MARKERS: [&str; 7] = [".git/", "package.json", "Cargo.toml", "typst.toml", "pyproject.toml", "go.mod", ".sezai/"];

/// The folders a document's project could be, nearest first: its own and up to five above
/// it, none of them a home folder or above one.
pub fn candidates(document: &str) -> Vec<String> {
    let mut folder = document.rsplit_once('/').map_or("", |(folder, _)| folder).to_string();
    let mut out = vec![];
    while out.len() < 6 && folder.matches('/').count() > 2 {
        out.push(folder.clone());
        folder = folder.rsplit_once('/').map_or("", |(above, _)| above).to_string();
    }
    out
}

/// A folder with these in it is a project's.
pub fn marks_a_project(files: &[String]) -> bool {
    files.iter().any(|file| MARKERS.contains(&file.as_str()))
}

/// A figure's file: next to the document, or in its project (`root`) if it starts with `/`.
pub fn resolved(src: &str, document: &str, root: Option<&str>) -> Option<String> {
    let folder = match src.strip_prefix('/') {
        Some(_) => root?,
        None => document.rsplit_once('/').map_or("", |(folder, _)| folder),
    };
    let mut parts: Vec<&str> = folder.split('/').collect();
    for part in src.split('/') {
        match part {
            "" | "." => {}
            ".." => drop(parts.pop()),
            part => parts.push(part),
        }
    }
    Some(parts.join("/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_widgets_file_and_view_are_read_from_its_call() {
        let text = "= Hi\n#widget(\n  path(\"figures/hook.wgw\"), view: (-30, 89, 1.5), pick: \"none\",\n  caption: [Drag to turn it.],\n) <fig>\n\n#widget(\"b.wgw\", height: \"380px\", up: \"y\")\n#image(\"c.png\")\n";
        let found = calls(&typst_syntax::parse(text));
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].src, "figures/hook.wgw");
        assert_eq!(found[0].view, json!({ "view": [-30.0, 89.0, 1.5], "pick": "none", "height": 440 }));
        assert_eq!(&text[found[0].to - 1..found[0].to], ")");
        assert_eq!(found[1].height, 380);
        assert_eq!(found[1].view["up"], "y");
    }

    #[test]
    fn a_figure_is_found_next_to_its_document() {
        assert_eq!(resolved("figures/a.wgw", "/blog/post/main.typ", None).as_deref(), Some("/blog/post/figures/a.wgw"));
        assert_eq!(resolved("../shared/a.wgw", "/blog/post/main.typ", None).as_deref(), Some("/blog/shared/a.wgw"));
        assert_eq!(resolved("/figures/a.wgw", "/blog/post/main.typ", None), None);
        assert_eq!(resolved("/figures/a.wgw", "/blog/post/main.typ", Some("/blog")).as_deref(), Some("/blog/figures/a.wgw"));
        assert_eq!(candidates("/Users/me/blog/posts/a/main.typ"), ["/Users/me/blog/posts/a", "/Users/me/blog/posts", "/Users/me/blog"]);
        assert!(marks_a_project(&["src/".into(), ".git/".into()]) && !marks_a_project(&["git".into()]));
    }
}
