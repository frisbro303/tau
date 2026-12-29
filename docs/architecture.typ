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
#let header(name, about) = align(center, crate(name) + linebreak() + muted(about))
#let group(color, ..parts) = node(enclose: parts.pos(), stroke: color.darken(30%) + 1pt, fill: color.lighten(70%), inset: 12pt, corner-radius: 10pt, layer: -1)
#let w = 165pt

#align(center, text(weight: "bold")[tau, across the crates])
#v(8pt)
#diagram(
  node-stroke: 0.8pt,
  node-corner-radius: 6pt,
  spacing: (60pt, 42pt),

  node((0, -0.75), header("crates/app", [the window, drawn with gpui; \ the tunnel to a model machine]), stroke: none, name: <app-name>),
  node((1, -0.75), header("crates/host", [no UI: the instances \ and the commands]), stroke: none, name: <host-name>),
  node((2, -0.75), header("plugins/core/*", [wasm32, written the Elm way \ with crates/sdk]), stroke: none, name: <wasm-name>),

  node((0, 0), box([screen], [each instance drawn; \ what's typed and pressed], "crates/typeset", "crates/services", "crates/agent"),
    fill: app, width: w, name: <screen>),

  node((1, 0), box([tree], [every instance, on a thread of its own, \ made to match its View; \ sessions saved; the questions asked]),
    fill: host, width: w, name: <tree>),
  node((1, 1), box([router], [the commands registered: tau's own, \ and those plugins' manifests provide; \ each sent on, if the caller may use it]),
    fill: host, width: w, name: <router>),
  node((1, 2), box([tau's own plugins], [in Rust, built in: agent; \ files, shell, web, typst], "crates/agent", "crates/natives", "crates/typeset"),
    fill: host, width: w, name: <natives>),

  node((2, 0), box([a session], [Chat, say: its model, \ update and view]),
    fill: plug, width: w, name: <session>),
  node((2, 1), box([a command's code], [another plugin's (`cards.add`), \ run by the router: a fresh instance, \ out of the tree, let go once done]),
    fill: plug, width: w, name: <provider>),

  group(app, <app-name>, <screen>),
  group(host, <host-name>, <tree>, <router>, <natives>),
  group(plug, <wasm-name>, <session>, <provider>),

  edge(<screen>, <tree>, "-|>", shift: 7pt, label: muted[keys, presses, \ answers], label-side: left),
  edge(<tree>, <screen>, "-|>", shift: 7pt, label: muted[views, questions; \ fields, scrolling], label-side: left),
  edge(<tree>, <session>, "-|>", shift: 7pt, label: muted[Msg], label-side: left),
  edge(<session>, <tree>, "-|>", shift: 7pt, label: muted[View + Cmds], label-side: left),
  edge(<tree>, <router>, "-|>", shift: 7pt, label: muted[Use], label-side: left),
  edge(<router>, <tree>, "-|>", shift: 7pt, label: muted[Reply], label-side: left),
  edge(<router>, <natives>, "<|-|>", label: muted[called, on a thread], label-side: left),
  edge(<router>, <provider>, "<|-|>", label: muted[Used, Reply], label-side: right),

  node((1, 3), [#crate("crates/protocol") #h(8pt) #muted[the types all share: Msg, View, Cmd, Node, Manifest, Command]],
    fill: proto, stroke: proto.darken(35%) + 1pt, width: 560pt, height: 28pt, corner-radius: 10pt),
)
