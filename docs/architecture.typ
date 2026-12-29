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
  spacing: (70pt, 40pt),

  node((0, -0.8), align(center, crate("crates/app") + linebreak() + muted[the window, drawn with gpui; \ what's typed and pressed]), stroke: none, name: <app-name>),
  node((1, -0.8), align(center, crate("crates/host") + linebreak() + muted[the tree: every instance, made to match its View; \ sessions saved and resumed; the questions asked]), stroke: none, name: <host-name>),
  node((2, -0.8), align(center, crate("plugins/core/chat") + linebreak() + muted[a plugin, written the Elm way; \ built for wasm32]), stroke: none, name: <plug-name>),

  node((0, 0), box([screen], [a Screen per instance, \ drawn in one window], "crates/typeset", "crates/services"),
    fill: app, width: 170pt, height: tall, name: <screen>),
  node((1, 0), box([plugins], [wasm, in wasmtime, on threads; \ tau's own in Rust: agent, \ files, shell, web, typst; \ commands routed between them], "crates/agent", "crates/natives"),
    fill: host, width: 170pt, height: tall, name: <sandbox>),
  node((2, 0), box([Chat], [its model, \ update and view], "crates/sdk"),
    fill: plug, width: 170pt, height: tall, name: <plugin>),

  node((0, 0.72), [], stroke: none, height: 1pt, name: <app-foot>),
  node((1, 0.72), [], stroke: none, height: 1pt, name: <host-foot>),
  node((2, 0.72), [], stroke: none, height: 1pt, name: <chat-foot>),

  node(enclose: (<app-name>, <screen>, <app-foot>), stroke: app.darken(30%) + 1pt, fill: app.lighten(75%), inset: 12pt, corner-radius: 10pt, layer: -1, name: <app>),
  node(enclose: (<host-name>, <sandbox>, <host-foot>), stroke: host.darken(30%) + 1pt, fill: host.lighten(65%), inset: 12pt, corner-radius: 10pt, layer: -1, name: <host>),
  node(enclose: (<plug-name>, <plugin>, <chat-foot>), stroke: plug.darken(30%) + 1pt, fill: plug.lighten(65%), inset: 12pt, corner-radius: 10pt, layer: -1, name: <chat>),

  edge((0, 0), (1, 0), snap-to: (<app>, <host>), "-|>", shift: 8pt, label: muted[keys, presses, typing, \ answers to questions], label-side: left),
  edge((1, 0), (0, 0), snap-to: (<host>, <app>), "-|>", shift: 8pt, label: muted[views to draw, questions to ask; \ fields, scrolling, the clipboard], label-side: left),
  edge((1, 0), (2, 0), snap-to: (<host>, <chat>), "-|>", shift: 8pt, label: muted[Msg], label-side: left),
  edge((2, 0), (1, 0), snap-to: (<chat>, <host>), "-|>", shift: 8pt, label: muted[View + Cmds], label-side: left),

  node((1, 1.5), [#crate("crates/protocol") #h(8pt) #muted[the types all three share: Msg, View, Cmd, Node, Flags, Manifest]],
    fill: proto, stroke: proto.darken(35%) + 1pt, width: 560pt, height: 28pt, corner-radius: 10pt),
)
