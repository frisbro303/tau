use tau_protocol::calls::lsp::WORD;

use super::{Look, MONO_SIZE, SIZE};

/// Below a page's last baseline, in points: room for descenders, which Typst's height
/// leaves out (it ends at the baseline). Enough for a first-level heading's.
pub(crate) const BELOW: f32 = 7.;

/// What the reply's Typst is set in: pi's look.
pub(crate) fn preamble(look: &Look) -> String {
    let c = |i: usize| format!("rgb(\"#{}\")", look.colors[i]);
    let (fg, muted, heading, link, code, code_bg, border) = (c(0), c(1), c(2), c(3), c(4), c(5), c(6));
    format!(
        "#set page(width: {width}pt, height: auto, margin: (x: 0pt, top: 2pt, bottom: {BELOW}pt), fill: none)\n\
         #set text(font: (\"Helvetica Neue\", \"Libertinus Serif\"), size: {SIZE}pt, fill: {fg})\n\
         #set par(leading: 0.62em, spacing: 1.1em, justify: false)\n\
         #show heading: set text(fill: {heading}, weight: \"semibold\")\n\
         #show heading.where(level: 1): set text(size: 1.3em)\n\
         #show heading.where(level: 2): set text(size: 1.15em)\n\
         #show heading: set block(above: 1.2em, below: 0.7em)\n\
         #show link: set text(fill: {link})\n\
         #show quote: set text(fill: {muted})\n\
         #show ref: it => context {{ if it.element == none and query(bibliography).len() == 0 {{ text(fill: {muted})[\\@#str(it.target)] }} \
         else if it.element != none and it.element.func() == heading and it.element.numbering == none {{ it.element.body }} else {{ it }} }}\n\
         #set raw(theme: \"/pi.tmTheme\")\n\
         #show raw: set text(font: (\"Menlo\", \"DejaVu Sans Mono\"), size: {MONO_SIZE}pt)\n\
         #show raw.where(block: false): it => box(fill: {code_bg}, inset: (x: 3pt), outset: (y: 3pt), radius: 3pt, text(fill: {code}, it))\n\
         {code_block}\n\
         #set table(stroke: 0.5pt + {border}, inset: 7pt)\n\
         #set list(marker: text(fill: {accent})[•])\n\
         #set enum(numbering: n => text(fill: {accent})[#n.])\n\
         #let tau-theme = (foreground: {fg}, muted: {muted}, dim: {dim}, accent: {accent}, danger: {danger}, warning: {warning}, \
         success: {success}, link: {link}, border: {border}, background: {background}, surface: {surface}, user: {user}, \
         pending: {pending}, passed: {passed}, failed: {failed})\n",
        width = look.width,
        accent = c(7),
        warning = c(10),
        success = c(12),
        dim = c(14),
        danger = c(15),
        background = c(16),
        surface = c(17),
        user = c(18),
        pending = c(19),
        passed = c(20),
        failed = c(21),
        code_block = if look.math > 0 {
            format!(
                "#set page(width: auto, height: auto, margin: (x: 1pt, y: 2pt), fill: none)\n#set text(size: {}pt, top-edge: \"ascender\", bottom-edge: \"descender\")",
                look.math as f32 / 100.
            )
        } else if look.bare {
            format!("#set page(margin: (x: 0pt, top: 0pt, bottom: {BELOW}pt))")
        } else {
            format!(
                "#show raw.where(block: true): it => block(width: 100%, fill: {code_bg}, stroke: 0.5pt + {border}, inset: 10pt, radius: 6pt, it)\n\
                 #show raw: it => {{ show raw.line: line => link(\"{word}\" + if it.lang == none {{ \"\" }} else {{ it.lang }}, line); \
                 show link: set text(fill: if it.block {{ {fg} }} else {{ {code} }}); it }}",
                word = WORD,
            )
        },
    )
}

/// The code's colors, pi's, as the theme Typst highlights raw blocks with.
pub(crate) fn tm_theme(look: &Look) -> String {
    let fg = &look.colors[0];
    let s = &look.colors[8..14];
    let rule = |scope: &str, color: &str| {
        format!("<dict><key>scope</key><string>{scope}</string><key>settings</key><dict><key>foreground</key><string>#{color}</string></dict></dict>")
    };
    let rules = [
        rule("comment", &s[0]),
        rule("keyword, storage, keyword.operator.word", &s[1]),
        rule("entity.name.function, support.function, variable.function, meta.function-call.generic", &s[2]),
        rule("string, constant.character.escape", &s[3]),
        rule("constant.numeric, constant.language, constant.character, constant.other", &s[4]),
        rule("entity.name.type, entity.name.class, entity.name.struct, entity.name.enum, support.type, support.class, storage.type", &s[5]),
    ]
    .join("");
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\"><dict><key>name</key><string>pi</string><key>settings</key><array>\
         <dict><key>settings</key><dict><key>foreground</key><string>#{fg}</string></dict></dict>{rules}</array></dict></plist>"
    )
}
