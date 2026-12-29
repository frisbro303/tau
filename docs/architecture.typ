#import "@preview/fletcher:0.5.8" as fletcher: diagram, node, edge
#set page(width: auto, height: auto, margin: 18pt, fill: white)
#set text(font: "New Computer Modern", size: 11pt)

#let app = rgb("#dbe9f9")
#let host = rgb("#f6ecd9")
#let plug = rgb("#e6f4e1")
#let proto = rgb("#eee6f6")
#let muted(body) = text(fill: luma(90), size: 9pt, body)
#let crate(name) = text(font: "DejaVu Sans Mono", size: 8.5pt, weight: "bold", name)
#let box(title, about, ..crates) = {
  set par(leading: 0.5em)
  strong(title)
  v(-4pt)
  muted(about)
  if crates.pos().len() > 0 {
    v(-2pt)
    line(length: 80%, stroke: 0.4pt + luma(170))
    v(-6pt)
    crates.pos().map(crate).join(linebreak())
  }
}
#let tall = 124pt

#align(center, text(weight: "bold")[One instance, across the crates])
#v(8pt)
#diagram(
  node-stroke: 0.8pt,
  node-corner-radius: 6pt,
  spacing: (60pt, 40pt),

  node((0, -0.7), crate("crates/app"), stroke: none, name: <app-name>),
  node((1.5, -0.7), crate("crates/host"), stroke: none, name: <host-name>),
  node((3, -0.7), crate("plugins/core/chat") + muted[ (wasm)], stroke: none, name: <plug-name>),

  node((0, 0), box([screen], [a Screen per instance, \ drawn in one window], "crates/typeset", "crates/services"),
    fill: app, width: 140pt, height: tall, name: <screen>),
  node((1, 0), box([tree], [every instance, made \ to match each View; \ the commands' router]),
    fill: host, width: 140pt, height: tall, name: <tree>),
  node((2, 0), box([plugins], [wasm, in wasmtime, on threads; \ tau's own in Rust: agent, \ files, shell, web, typst], "crates/agent", "crates/natives"),
    fill: host, width: 140pt, height: tall, name: <sandbox>),
  node((3, 0), box([Chat], [its model, \ update and view], "crates/sdk"),
    fill: plug, width: 140pt, height: tall, name: <plugin>),

  edge(<screen>, <tree>, "-|>", shift: 8pt, label: muted[what happens], label-side: left),
  edge(<tree>, <screen>, "-|>", shift: 8pt, label: muted[Outs], label-side: left),
  edge(<tree>, <sandbox>, "-|>", shift: 8pt, label: muted[Msg], label-side: left),
  edge(<sandbox>, <tree>, "-|>", shift: 8pt, label: muted[View + Cmds], label-side: left),
  edge(<sandbox>, <plugin>, "-|>", shift: 8pt, label: muted[JSON], label-side: left),
  edge(<plugin>, <sandbox>, "-|>", shift: 8pt, label: muted[JSON], label-side: left),

  node(enclose: (<app-name>, <screen>), stroke: app.darken(30%) + 1pt, fill: app.lighten(75%), inset: 12pt, corner-radius: 10pt, layer: -1),
  node(enclose: (<host-name>, <tree>, <sandbox>), stroke: host.darken(30%) + 1pt, fill: host.lighten(65%), inset: 12pt, corner-radius: 10pt, layer: -1),
  node(enclose: (<plug-name>, <plugin>), stroke: plug.darken(30%) + 1pt, fill: plug.lighten(65%), inset: 12pt, corner-radius: 10pt, layer: -1),

  node((1.5, 1.25), [#crate("crates/protocol") #h(8pt) #muted[the types all three share: Msg, View, Cmd, Node, Flags, Manifest]],
    fill: proto, stroke: proto.darken(35%) + 1pt, width: 560pt, height: 28pt, corner-radius: 10pt),
)
