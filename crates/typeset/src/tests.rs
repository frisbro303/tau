use super::*;

fn palette() -> Vec<String> {
    let ours = ["dee0e1", "9da5a9", "dee0e1", "6aadd0", "a798d7", "282c34", "768186", "a798d7"];
    let syntax = ["9da5a9", "6aadd0", "cd9a1f", "de8d59", "62b88b", "a798d7"];
    let theirs = ["7e888e", "eb7f80", "21252c", "282c34", "213b49", "34383a", "224230", "5d2629"];
    ours.into_iter().chain(syntax).chain(theirs).map(String::from).collect()
}

#[test]
fn a_reply_is_typeset_in_pis_look() {
    let t = palette();
    let look = look(600., 2., 1., &t);
    let mut doc = world::Doc::new();
    let source = "= Mean\n\nThe *sample mean* is $overline(x) = 1/n sum_(i=1)^n x_i$, with `xs`:\n\n```rust\nfn mean(xs: &[f64]) -> f64 { xs.iter().sum::<f64>() / xs.len() as f64 }\n```\n\n- one\n- two\n\n#table(columns: 2, [a], [b])\n";
    let page = doc.typeset(source, &look).unwrap();
    assert!((page.width - 600.).abs() < 1. && page.height > 100., "{} x {}", page.width, page.height);
    assert!(doc.typeset("an unclosed $x", &look).is_err());
    let text: String = page.glyphs.iter().filter(|g| g.line == page.glyphs[0].line).map(|g| g.text.as_str()).collect();
    assert_eq!(text, "Mean", "the heading's glyphs, in order");
    let linked = doc.typeset("see #link(\"https://typst.app\")[Typst]", &look).unwrap();
    assert_eq!(linked.links.iter().map(|l| l.url.as_str()).collect::<Vec<_>>(), ["https://typst.app"]);
}

#[test]
fn code_lines_linked_to_their_file_keep_their_links_and_text() {
    let theme = palette();
    let mut doc = world::Doc::new();
    let look = Look { bare: true, ..look(800., 1., 1., &theme) };
    let source = "#let file = \"/p/a.rs\"\n\
        #let at(n, line) = if n == none { line } else { link(\"tau-code:\" + str(n) + \":\" + file, line) }\n\
        #show link: set text(fill: tau-theme.foreground)\n\
        #show raw.where(block: true): it => grid(columns: (auto, 1fr), column-gutter: 0.9em, \
        ..it.lines.map(line => (str(6 + line.number), at(6 + line.number, line))).flatten())\n\
        #raw(block: true, lang: \"rs\", \"fn f() {\\n    g(1)\\n}\")";
    let page = doc.typeset(source, &look).unwrap();
    let mut urls: Vec<&str> = page.links.iter().map(|l| l.url.as_str()).collect();
    urls.dedup();
    assert_eq!(urls, ["tau-code:7:/p/a.rs", "tau-code:8:/p/a.rs", "tau-code:9:/p/a.rs"]);
    let second: String = page.glyphs.iter().filter(|g| g.line == 2).map(|g| g.text.as_str()).collect();
    assert_eq!(second, "8    g(1)");
    let g = page.glyphs.iter().find(|g| g.text == "g").unwrap();
    let start = page.links.iter().filter(|l| l.url == "tau-code:8:/p/a.rs").map(|l| l.x).fold(f32::MAX, f32::min);
    assert_eq!(((g.x - start) / g.w).round(), 4.);
}

#[test]
fn code_in_a_reply_is_linked_by_its_language_and_keeps_its_text() {
    let theme = palette();
    let mut doc = world::Doc::new();
    let look = look(800., 1., 1., &theme);
    let page = doc.typeset("Call `parse` here:\n\n```rust\nlet x = parse(s);\n```", &look).unwrap();
    let mut urls: Vec<&str> = page.links.iter().map(|l| l.url.as_str()).collect();
    urls.dedup();
    assert_eq!(urls, ["tau-word:", "tau-word:rust"]);
    let text: String = page.glyphs.iter().map(|g| g.text.as_str()).collect();
    assert!(text.contains("let x = parse(s);"), "{text}");
}

#[test]
fn a_files_lines_read_are_linked_and_keep_their_indent() {
    let theme = palette();
    let mut doc = world::Doc::new();
    let look = Look { bare: true, ..look(800., 1., 1., &theme) };
    let source = "#let file = \"/p/a.rs\"\n\
        #let at(n, line) = if n == none { line } else { link(\"tau-code:\" + str(n) + \":\" + file, line) }\n\
        #show link: set text(fill: tau-theme.foreground)\n\
        #let first = 40\n\
        #show raw.line: line => at(first + line.number - 1, line)\n\
        #set raw(theme: none)\n\
        #text(fill: tau-theme.muted, raw(block: true, \"fn f() {\\n    g(1)\\n\\n}\"))";
    let page = doc.typeset(source, &look).unwrap();
    let mut urls: Vec<&str> = page.links.iter().map(|l| l.url.as_str()).collect();
    urls.dedup();
    assert_eq!(urls, ["tau-code:40:/p/a.rs", "tau-code:41:/p/a.rs", "tau-code:43:/p/a.rs"]);
    let second: String = page.glyphs.iter().filter(|g| g.line == 2).map(|g| g.text.as_str()).collect();
    assert_eq!(second, "    g(1)");
    let top = |c: &str| page.glyphs.iter().find(|g| g.text == c).unwrap();
    let (f, g, brace) = (top("f"), top("g"), page.glyphs.iter().rfind(|g| g.text == "}").unwrap());
    assert!(g.y >= f.y + f.h, "lines don't overlap: {} {} {}", f.y, f.h, g.y);
    assert!(brace.y - g.y > 1.8 * (g.y - f.y), "a blank line keeps its room");
}

#[test]
fn names_in_a_command_are_linked_to_what_they_press() {
    let theme = palette();
    let mut doc = world::Doc::new();
    let look = Look { bare: true, ..look(800., 1., 1., &theme) };
    let source = "#show \"src/elab.rs\": it => link(\"tau-press:open:3:0\", it)\n\
        #raw(block: true, lang: \"bash\", \"cd ~/p && sed -n 1,30p src/elab.rs\")";
    let page = doc.typeset(source, &look).unwrap();
    let urls: Vec<&str> = page.links.iter().map(|l| l.url.as_str()).collect();
    assert!(!urls.is_empty() && urls.iter().all(|u| *u == "tau-press:open:3:0"), "{urls:?}");
    let x = page.links.iter().map(|l| l.x).fold(f32::MAX, f32::min);
    let text: Vec<&str> = page.glyphs.iter().map(|g| g.text.as_str()).collect();
    let at = text.windows(3).rposition(|w| w == ["s", "r", "c"]).unwrap();
    assert!((x - page.glyphs[at].x).abs() < 1., "the link starts at the name");
}

#[test]
fn a_markdown_heading_is_read_as_the_heading_it_meant() {
    assert_eq!(headings("#### Tail calls (`ce3f44b`)\nText #x"), "==== Tail calls (`ce3f44b`)\nText #x");
    assert_eq!(headings("```sh\n# a comment\n```\n#let a = 1\n#\n"), "```sh\n# a comment\n```\n#let a = 1\n#\n");
    let theme = palette();
    let mut doc = world::Doc::new();
    assert!(doc.typeset(&headings("## Done\n\nAll *good*."), &look(800., 1., 1., &theme)).is_ok());
}

#[test]
fn code_is_typeset_bare_and_its_text_kept() {
    let theme = palette();
    let mut doc = world::Doc::new();
    let look = Look { bare: true, ..look(800., 1., 1., &theme) };
    let command = r#"#raw(block: true, lang: "bash", "cargo test -p \"tau\" 2>&1 | grep -E 'ok|\\d+' # and \\ more\nls    x")"#;
    let page = doc.typeset(command, &look).unwrap();
    let lines: Vec<String> = (1..=2).map(|n| page.glyphs.iter().filter(|g| g.line == n).map(|g| g.text.as_str()).collect()).collect();
    assert_eq!(lines, ["cargo test -p \"tau\" 2>&1 | grep -E 'ok|\\d+' # and \\ more", "ls    x"]);
    assert!(page.height < 40., "two lines, no box around them: {}", page.height);
    let plain = r#"#set raw(theme: none)
#text(fill: tau-theme.dim, raw(block: true, "plain #text $ ["))"#;
    assert!(doc.typeset(plain, &look).is_ok(), "markup in it is only text, in the theme's colors");
}

/// A page ends below its last line's descenders, not at its baseline.
#[test]
fn a_tall_page_is_drawn_in_strips_a_texture_holds() {
    let theme = palette();
    let look = Look { bare: true, ..look(400., 2., 1., &theme) };
    let lines: Vec<String> = (0..1200).map(|n| format!("echo {n}")).collect();
    let page = world::Doc::new().typeset(&format!("#raw(block: true, \"{}\")", lines.join("\\n")), &look).unwrap();
    let tall: f32 = page.images.iter().map(|(_, height)| height).sum();
    assert!(page.images.len() > 1 && (tall - page.height).abs() < 1., "{} strips, {tall} of {}", page.images.len(), page.height);
}

#[test]
fn the_bottoms_of_letters_are_on_the_page() {
    let theme = palette();
    let mut doc = world::Doc::new();
    let reply = look(600., 2., 1., &theme);
    let bare = Look { bare: true, ..reply.clone() };
    let pages = [
        ("text", doc.typeset("bundled plugins on top, _gently_", &reply)),
        ("heading", doc.typeset("= Typography", &reply)),
        ("list", doc.typeset("- jumpy", &reply)),
        ("inline code", doc.typeset("see `typeset.rs`", &reply)),
        ("tool", doc.typeset(r#"#raw(block: true, lang: "bash", "grep -rn typography")"#, &bare)),
        ("output", doc.typeset("#set raw(theme: none)\n#text(fill: tau-theme.dim, raw(block: true, \"a\\npygmy_jq\"))", &bare)),
    ];
    for (what, page) in pages {
        let page = page.unwrap();
        let lowest = page.glyphs.iter().map(|g| g.y + g.h).fold(0., f32::max);
        assert!(lowest <= page.height, "{what}: glyphs reach {lowest}, the page {}", page.height);
    }
}

#[test]
fn tall_math_gets_the_room_it_needs_instead_of_being_cut_off() {
    let theme = palette();
    let mut doc = world::Doc::new();
    let reply = look(600., 2., 1., &theme);
    let tall = "$bb(E)_(p(x)) [ norm(nabla_x log p(x) - s_theta (x))_2^2 ]$";
    let first = doc.laid_out("plain words", &reply).unwrap();
    assert_eq!(world::spill(&first), (0., 0.), "plain text fits as it is");
    let naive = doc.compile(&format!("{}{tall}\n", preamble(&reply))).unwrap();
    assert!(world::spill(&naive).0 > 0.5, "as it was, the square reached above the page: {:?}", world::spill(&naive));
    let laid = doc.laid_out(tall, &reply).unwrap();
    let (above, below) = world::spill(&laid);
    assert!(above < 0.01 && below < 0.01, "{above} {below}");
    assert!(laid.pages()[0].frame.size().y > first.pages()[0].frame.size().y, "it's given more room");
}

#[test]
fn typst_completes_the_documents_own_names_parameters_and_files() {
    let complete = |source: &str, root: Option<std::path::PathBuf>| world::Doc::new().complete(source, source.len(), root, None).unwrap_or((0, vec![]));
    let labels = |source: &str, root: Option<std::path::PathBuf>| complete(source, root).1.into_iter().map(|c| (c.label, c.kind)).collect::<Vec<_>>();
    let source = "#let slide(title, body) = body\n#sli";
    assert_eq!(complete(source, None).0, source.len() - 3, "it replaces what's typed of the name");
    assert!(labels(source, None).iter().any(|(label, _)| label == "slide"), "the document's own function");
    assert!(labels("#image(\"a.png\", hei", None).iter().any(|(label, kind)| label == "height" && kind == "param"), "a function's parameters");
    let folder = std::env::temp_dir().join("tau-complete-test");
    std::fs::create_dir_all(folder.join("figures")).unwrap();
    std::fs::write(folder.join("figures/wing.png"), b"").unwrap();
    let source = "#image()";
    let paths: Vec<String> = world::Doc::new()
        .complete(source, source.len() - 1, Some(folder), None)
        .map(|(_, offered)| offered.into_iter().map(|c| c.label).collect())
        .unwrap_or_default();
    assert!(paths.iter().any(|label| label.contains("figures/wing.png")), "files in its folder: {paths:?}");
}

#[test]
fn blocks_are_between_blank_lines_and_fences_are_whole() {
    let source = "= Mean\n\nOne\ntwo\n\n\n```py\na = 1\n\nb = 2\n```\nafter\n\nlast";
    let texts: Vec<&str> = blocks(source).into_iter().map(|r| &source[r]).collect();
    assert_eq!(texts, ["= Mean", "One\ntwo", "```py\na = 1\n\nb = 2\n```\nafter", "last"]);
}

#[test]
fn a_list_split_into_blocks_goes_on_counting() {
    let source = "+ One\n\n  more of one\n\n+ Two\n  - sub\n\n+ Three\n\nApart\n\n+ Again";
    let texts: Vec<&str> = blocks(source).into_iter().map(|r| &source[r]).collect();
    assert_eq!(numbered(&texts), ["", "#set enum(start: 2)\n", "#set enum(start: 3)\n", "", ""]);
}

#[test]
fn a_block_with_a_blank_line_in_its_brackets_is_whole() {
    let source = "Before\n\n#quote(block: true)[\nOne.\n\nTwo.\n]\n\nAfter $x\n\nlast";
    let texts: Vec<&str> = blocks(source).into_iter().map(|r| &source[r]).collect();
    assert_eq!(texts, ["Before", "#quote(block: true)[\nOne.\n\nTwo.\n]", "After $x", "last"]);
    assert!(world::Doc::new().typeset(texts[1], &look(500., 1., 1., &palette())).is_ok());
}

#[test]
fn what_is_open_is_closed_while_it_streams() {
    assert_eq!(repair("The *mean is $x_i"), "The *mean is $x_i$*");
    assert_eq!(repair("```rust\nfn a() {"), "```rust\nfn a() {\n```");
    assert_eq!(repair("#table(columns: 2, [a], [b"), "#table(columns: 2, [a], [b])");
    assert_eq!(repair("#link(\"https://ty"), "#link(\"https://ty\")");
    assert_eq!(repair("done: `x` and $y$ and *z*"), "done: `x` and $y$ and *z*");
    let mut doc = world::Doc::new();
    let look = look(500., 1., 1., &palette());
    for cut in ["= Mean\n\nThe *sample", "$ sum_(i=1", "```rust\nfn mean(xs: &[f64]", "#table(columns: 2, [a], [b"] {
        assert!(doc.typeset(&repair(cut), &look).is_ok(), "{cut:?} repaired: {:?}", repair(cut));
    }
}

#[test]
fn what_the_prompt_advises_typesets_with_nothing_lost() {
    let mut doc = world::Doc::new();
    let look = look(500., 1., 1., &palette());
    let mut shown = |source: &str| {
        let page = doc.typeset(source, &look).unwrap_or_else(|why| panic!("{source}: {why}"));
        page.glyphs.iter().map(|g| g.text.to_string()).collect::<String>()
    };
    for (source, text) in [(r"\$5", "$5"), (r"C\#12", "C#12"), (r"a\@b.com", "a@b.com"), (r"\<name>", "<name>"), (r"\~5", "~5"), (r"\_a\* \[b\]", "_a*[b]")] {
        assert_eq!(shown(source).replace(' ', ""), text, "{source}");
    }
    assert_eq!(shown("`src/**/*.rs`").replace(['\u{a0}', ' '], ""), "src/**/*.rs");
    shown("#quote(block: true)[\nOne.\n\nTwo.\n]");
    shown(r#"$frac(a, b) sqrt(x) overline(x) alpha bb(E) RR sum_(i=1)^n times dot <= != -> approx infinity a b dif x "loss" x_"max"$"#);
}

#[test]
fn the_theme_is_a_tm_theme() {
    let theme = tm_theme(&look(600., 2., 1., &palette()));
    assert!(theme.contains("<string>comment</string>") && theme.matches("<dict><key>scope</key>").count() == 6);
}

#[test]
fn a_diff_is_typeset_with_its_marks_and_nothing_lost() {
    let t = palette();
    let look = Look { bare: true, ..look(500., 1., 1., &t) };
    let diff = r#"#let marks = ("@", " ", "-", "+", )
#let band(mark) = if mark == "+" { tau-theme.passed } else if mark == "-" { tau-theme.failed } else { none }
#let sign(mark) = text(fill: tau-theme.dim, if mark == "@" { " " } else { mark })
#show raw.where(block: true): it => grid(
columns: (1.3em, 1fr), inset: (y: 0.2em), fill: (_, y) => band(marks.at(y, default: " ")),
..it.lines.map(line => (sign(marks.at(line.number - 1, default: " ")), line)).flatten(),
)
#raw(block: true, lang: "rs", "⋯\nfn a() {}\nlet x = 1;\nlet x = \"two\";")"#;
    let page = world::Doc::new().typeset(diff, &look).unwrap();
    let text: String = page.glyphs.iter().map(|g| g.text.as_str()).collect::<String>().replace([' ', '\u{a0}'], "");
    assert_eq!(text, "⋯fna(){}-letx=1;+letx=\"two\";");
}

#[test]
fn a_document_checked_in_its_folder_imports_from_it() {
    let dir = std::env::temp_dir().join(format!("tau-import-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("defs.typ"), "#let name = [Sezai]\n#let broken = (").unwrap();
    let mut doc = world::Doc::new();
    let source = "#import \"defs.typ\": name\n= #name";
    assert!(!doc.check(source, None).0.is_empty(), "no folder, nothing to import");
    let (problems, _) = doc.check(source, Some(dir.clone()));
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert_eq!((problems[0].from, problems[0].to), (1, source.find("\n").unwrap()), "what's wrong in it is where it's imported");
    std::fs::write(dir.join("defs.typ"), "#let name = [Sezai]").unwrap();
    assert!(doc.check(source, Some(dir.clone())).0.is_empty());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
#[ignore = "it downloads from Typst Universe"]
fn a_package_is_fetched_and_typeset() {
    let look = look(500., 1., 1., &palette());
    let source = "#import \"@preview/example:0.1.0\": add\n#add(2, 3)";
    assert!(world::Doc::new().check(source, None).0.is_empty());
    assert!(world::Doc::new().typeset(source, &look).is_ok());
}

#[test]
#[ignore = "it downloads from Typst Universe"]
fn figures_from_universe_packages() {
    let look = look(500., 1., 1., &palette());
    let mut doc = world::Doc::new();
    for source in [
        "#import \"@preview/cetz:0.5.3\": canvas, draw\n#context canvas({ import draw: *; set-style(stroke: text.fill); line((0, 0), (2, 1)); circle((1, 1), radius: 0.5, fill: blue.transparentize(60%)) })",
        "#import \"@preview/fletcher:0.6.0\" as fletcher: diagram, node, edge\n#diagram(node((0, 0), $A$), edge(\"->\", $f$), node((1, 0), $B$))",
        "#import \"@preview/lilaq:0.6.0\" as lq\n#lq.diagram(lq.plot((0, 1, 2, 3), (0, 1, 4, 9)))",
    ] {
        assert!(doc.typeset(source, &look).is_ok(), "{source}: {:?}", doc.typeset(source, &look).err());
    }
}

#[test]
fn what_a_block_imports_the_ones_after_it_have_too() {
    let had = imported(&["#import \"a.typ\": x\nA", "B", "#import \"b.typ\"", "C"]);
    assert_eq!(had, ["", "#import \"a.typ\": x\n", "#import \"a.typ\": x\n", "#import \"a.typ\": x\n#import \"b.typ\"\n"]);
}

#[test]
fn pictures_are_shown_and_nothing_else_is_read() {
    let dir = std::env::temp_dir().join(format!("tau-picture-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (svg, secret) = (dir.join("a.svg"), dir.join("secret.txt"));
    std::fs::write(&svg, r#"<svg xmlns="http://www.w3.org/2000/svg" width="4000" height="1000"><rect width="4000" height="1000"/></svg>"#).unwrap();
    std::fs::write(&secret, "secret").unwrap();
    let look = look(500., 1., 1., &palette());
    let mut doc = world::Doc::new();
    let page = doc.typeset(&format!("#image(\"{}\")", svg.display()), &look).unwrap();
    assert!((page.width - 500.).abs() < 1. && page.height > 100. && page.height < 160., "{} x {}", page.width, page.height);
    assert!(doc.typeset(&format!("#read(\"{}\")", secret.display()), &look).is_err());
    std::fs::remove_dir_all(dir).unwrap();
}

fn tiny_pdf(width: u32, height: u32) -> Vec<u8> {
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {width} {height}] >>"),
    ];
    let mut out = b"%PDF-1.4\n".to_vec();
    let mut offsets = vec![];
    for (ix, object) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend(format!("{} 0 obj\n{object}\nendobj\n", ix + 1).bytes());
    }
    let xref = out.len();
    out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).bytes());
    for offset in offsets {
        out.extend(format!("{offset:010} 00000 n \n").bytes());
    }
    out.extend(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objects.len() + 1).bytes());
    out
}

#[test]
fn a_pdfs_page_is_drawn_from_its_path() {
    let file = std::env::temp_dir().join(format!("tau-typeset-{}.pdf", std::process::id()));
    std::fs::write(&file, tiny_pdf(612, 792)).unwrap();
    let t = palette();
    let look = Look { bare: true, ..look(600., 2., 1., &t) };
    let mut doc = world::Doc::new();
    let source = format!("#set page(margin: 0pt)\n#block(fill: white, image(\"{}\", page: 1, width: 100%))", file.display());
    let page = doc.typeset(&source, &look);
    std::fs::remove_file(&file).ok();
    let page = page.unwrap();
    assert!((page.height - 600. * 792. / 612.).abs() < 2., "{} x {}", page.width, page.height);
}

#[test]
fn a_band_of_a_pdfs_page_is_shown_from_a_link() {
    let file = std::env::temp_dir().join(format!("tau-typeset-band-{}.pdf", std::process::id()));
    std::fs::write(&file, tiny_pdf(612, 792)).unwrap();
    let t = palette();
    let look = Look { bare: true, ..look(560., 1., 1., &t) };
    let mut doc = world::Doc::new();
    let peek = format!(
        "#set page(width: 560pt, height: 110pt, margin: (top: -270pt, rest: 0pt), fill: white)\n#image(\"{}\", page: 1, width: 100%)\n#place(top + left, dx: 10pt, dy: 300pt, rect(width: 50pt, height: 12pt, fill: rgb(194, 65, 12, 70)))",
        file.display()
    );
    let band = doc.typeset(&peek, &look);
    let link = doc.typeset("#link(\"tau-press:at:1:y\\u{1f}#image()\")[z]", &look).unwrap();
    std::fs::remove_file(&file).ok();
    let band = band.unwrap();
    assert!((band.height - 110.).abs() < 1., "{} x {}", band.width, band.height);
    let lit = band.images.iter().any(|(picture, _)| {
        let pixels = picture.clone().downcast::<crate::Pixels>().unwrap();
        pixels.bgra.chunks(4).any(|c| c[2] as i32 - c[0] as i32 > 30)
    });
    assert!(lit, "the words lit, where they are in the band");
    assert!(link.links.iter().all(|l| l.url == "tau-press:at:1:y\u{1f}#image()"), "{:?}", link.links.iter().map(|l| &l.url).collect::<Vec<_>>());
}

#[test]
fn a_reference_to_nothing_is_shown_as_written_not_failed() {
    let mut doc = world::Doc::new();
    let reply = look(600., 2., 1., &palette());
    assert!(doc.laid_out("As in @sawhney2017, see @nowhere.", &reply).is_ok());
}

#[test]
fn a_document_is_previewed_page_by_page_and_its_last_pages_kept_while_it_does_not_compile() {
    let wait = |source: &str| {
        for _ in 0..600 {
            let shown = crate::preview("preview-test", source, None, 400., 2.);
            if !shown.waiting {
                return shown;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        panic!("never typeset");
    };
    let two = wait("#set page(width: 200pt, height: 100pt)\nOne\n#pagebreak()\nTwo");
    assert_eq!(two.pages.len(), 2);
    assert!((two.pages[0].width - 400.).abs() < 1. && (two.pages[0].height - 200.).abs() < 1., "as wide as it's given");
    let broken = wait("#set page(width: 200pt, height: 100pt)\nOne #(");
    assert_eq!(broken.pages.len(), 2, "the last pages, kept");
    assert!(broken.failed.is_some());
}
