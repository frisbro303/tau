#import "@preview/fletcher:0.5.8" as fletcher: diagram, node, edge
#set page(width: auto, height: auto, margin: 18pt, fill: white)
#set text(font: "New Computer Modern", size: 11pt)

#let app = rgb("#dbe9f9")
#let host = rgb("#f6ecd9")
#let wasm = rgb("#e6f4e1")
#let native = rgb("#fbdcc7")
#let proto = rgb("#eee6f6")
#let muted(body) = text(fill: luma(90), size: 9pt, body)
#let crate(name) = text(font: "DejaVu Sans Mono", size: 8.5pt, weight: "bold", name)
#let named(title, about) = {
  set par(leading: 0.45em)
  strong(title)
  linebreak()
  muted(about)
}
#let w = 104pt
#let over(at, body) = node(at, place(center + horizon, box(width: 900pt, align(center, body))), stroke: none, width: 0.1pt, height: 0.1pt, inset: 0pt)
#let tall(at, h) = node(at, [], stroke: none, width: 1pt, height: h)

#align(center, text(weight: "bold")[tau, across the crates])
#v(8pt)
#diagram(
  node-stroke: 0.8pt,
  node-corner-radius: 6pt,
  spacing: (16pt, 30pt),
  cell-size: (112pt, 10pt),

  // The app.
  tall((0, -0.4), 46pt),
  node(enclose: ((0, -0.4), (5, -0.4)), [], fill: app, stroke: app.darken(30%) + 1pt, corner-radius: 10pt, inset: 8pt, name: <app>),
  over((2.55, -0.4), [#crate("crates/app") \ #muted[the window (gpui): each session drawn, input, the question strip; \ Typst (#crate("crates/typeset")), language servers (#crate("crates/services"))]]),

  // The tree of instances.
  node((2.5, 1.3), named([manager], [the root; owns the window]), fill: host, width: 120pt, name: <manager>),
  node((1, 2.3), named([chat], [a session]), fill: wasm, width: w, name: <chat>),
  node((2, 2.3), named([editor], [a session]), fill: wasm, width: w, name: <editor>),
  node((3, 2.3), named([reader], [a session]), fill: wasm, width: w, name: <reader>),
  node((4, 2.3), named([cards], [a session]), fill: wasm, width: w, name: <cards>),
  edge(<manager>, <chat>, "-"),
  edge(<manager>, <editor>, "-"),
  edge(<manager>, <reader>, "-"),
  edge(<manager>, <cards>, "-"),
  node((5, 1.3), align(left, [*tree* \ #muted[every instance on a thread \ of its own, made to match \ its View; sessions saved; \ the questions asked]]), stroke: none, name: <tree-note>),
  node(enclose: (<manager>, <chat>, <cards>, <tree-note>), stroke: host.darken(30%) + 0.8pt, fill: host.lighten(40%), corner-radius: 8pt, inset: 10pt, layer: -1, name: <tree>),

  edge((2, -0.4), (2, 1.3), snap-to: (<app>, <tree>), "-|>", label: muted[input, answers], label-side: right),
  edge((3, 1.3), (3, -0.4), snap-to: (<tree>, <app>), "-|>", label: muted[views, questions, \ fields, scrolling], label-side: right),

  // The router.
  tall((0, 3.5), 40pt),
  node(enclose: ((0, 3.5), (5, 3.5)), [], fill: host, stroke: 0.8pt, corner-radius: 6pt, inset: 6pt, name: <router>),
  over((2.55, 3.5), [*router* \ #muted[the commands registered, tau's own and those plugins' manifests provide; \ a use goes through only if the caller's manifest lists it]]),
  edge((1, 2.3), (1, 3.5), snap-to: (<chat>, <router>), "<|-|>", label: muted[Use, Reply], label-side: left, label-pos: 0.6),
  edge((2, 2.3), (2, 3.5), snap-to: (<editor>, <router>), "<|-|>"),
  edge((3, 2.3), (3, 3.5), snap-to: (<reader>, <router>), "<|-|>"),
  edge((4, 2.3), (4, 3.5), snap-to: (<cards>, <router>), "<|-|>"),

  // What provides the commands.
  node((0, 4.85), named([files], [read, write, edit, list]), fill: native, width: w, name: <files>),
  node((1, 4.85), named([shell], [bash, jobs, complete]), fill: native, width: w, name: <shell>),
  node((2, 4.85), named([web], [fetch]), fill: native, width: w, name: <web>),
  node((3, 4.85), named([typst], [check, complete]), fill: native, width: w, name: <typst>),
  node((4, 4.85), named([agent], [model turns: \ run, steer, … \ #crate("crates/agent")]), fill: native, width: w, name: <agent>),
  node((5, 4.85), named([plugins' own], [`cards.add`, `editor.open`, \ `reader.open`: each use \ a fresh instance]), fill: wasm, width: 112pt, name: <provided>),
  for (x, at) in ((0, <files>), (1, <shell>), (2, <web>), (3, <typst>), (4, <agent>), (5, <provided>)) {
    edge((x, 3.5), (x, 4.85), snap-to: (<router>, at), "<|-|>")
  },

  node((2, 5.4), crate("crates/natives"), stroke: none, name: <natives-name>),
  node((0, 5.4), align(left, [*plugins* \ #muted[what provides the commands]]), stroke: none, name: <plugins-note>),
  node(enclose: (<files>, <provided>, <natives-name>, <plugins-note>), stroke: luma(150) + 0.8pt, fill: white, corner-radius: 8pt, inset: 10pt, layer: -1, name: <plugins>),

  node((4, 6.5), named([models], [Claude, OpenAI-compatible, \ or on another machine]), fill: luma(245), width: 150pt, name: <models>),
  edge(<agent>, <models>, "<|-|>", label: muted[turns; its tools \ are commands], label-side: left),

  // Which runs where.
  node(enclose: (<manager>, <tree-note>, <router>, <plugins>, <models>, <host-name>), stroke: host.darken(30%) + 1pt, fill: host.lighten(75%), corner-radius: 10pt, inset: 14pt, layer: -2),
  node((0, 1.0), align(left, crate("crates/host") + muted[ #h(4pt) no UI]), stroke: none, name: <host-name>),

  tall((0, 7.6), 16pt),
  node(enclose: ((0, 7.6), (5, 7.6)), [], fill: proto, stroke: proto.darken(35%) + 1pt, corner-radius: 10pt, inset: 8pt),
  over((2.55, 7.6), [#crate("crates/protocol") #h(8pt) #muted[the types all share] #h(16pt) #box(fill: wasm, stroke: 0.6pt, width: 9pt, height: 9pt) #muted[plugins in wasm32 (#crate("crates/sdk"))] #h(8pt) #box(fill: native, stroke: 0.6pt, width: 9pt, height: 9pt) #muted[tau's own plugins, Rust] #h(8pt) #box(fill: host, stroke: 0.6pt, width: 9pt, height: 9pt) #muted[the host, Rust]]),
)
