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
#let cmd(name) = text(font: "DejaVu Sans Mono", size: 8pt, name)
#let named(title, about) = {
  set par(leading: 0.45em)
  strong(title)
  linebreak()
  muted(about)
}
#let w = 104pt
#let over(at, body) = node(at, place(center + horizon, box(width: 900pt, align(center, body))), stroke: none, width: 0.1pt, height: 0.1pt, inset: 0pt)
#let tall(at, h) = node(at, [], stroke: none, width: 1pt, height: h)
#let swatch(color) = box(fill: color, stroke: 0.6pt, width: 9pt, height: 9pt)

#align(center, text(weight: "bold")[tau, across the crates])
#v(8pt)
#diagram(
  node-stroke: 0.8pt,
  node-corner-radius: 6pt,
  spacing: (16pt, 30pt),
  cell-size: (112pt, 10pt),

  // The app.
  tall((0, -0.6), 46pt),
  node(enclose: ((0, -0.6), (4, -0.6)), [], fill: app, stroke: app.darken(30%) + 1pt, corner-radius: 10pt, inset: 8pt, name: <app>),
  over((2, -0.6), [#crate("crates/app") \ #muted[the window (gpui): each session drawn, input, the question strip; \ Typst (#crate("crates/typeset")), language servers (#crate("crates/services"))]]),

  // The host: the tree of sessions, and the router.
  node((1, 1.2), named([manager], [the root; owns the window]), fill: host, width: 120pt, name: <manager>),
  node((0, 2.2), named([chat], [a session]), fill: wasm, width: w, name: <s-chat>),
  node((1, 2.2), named([editor], [a session]), fill: wasm, width: w, name: <s-editor>),
  node((2, 2.2), named([reader], [a session]), fill: wasm, width: w, name: <s-reader>),
  edge(<manager>, <s-chat>, "-"),
  edge(<manager>, <s-editor>, "-"),
  edge(<manager>, <s-reader>, "-"),
  node((0, 1.2), align(left, [*tree* \ #muted[the sessions: each an \ instance of its plugin, \ on a thread of its own]]), stroke: none, name: <tree-note>),
  node(enclose: (<manager>, <s-chat>, <s-reader>, <tree-note>), stroke: host.darken(30%) + 0.8pt, fill: host.lighten(40%), corner-radius: 8pt, inset: 10pt, layer: -1, name: <tree>),

  tall((3, 1.7), 70pt),
  node(enclose: ((3, 1.7), (4, 1.7)), [], fill: host, stroke: 0.8pt, corner-radius: 6pt, inset: 6pt, name: <router>),
  over((3.5, 1.7), [*router* \ #muted[the commands the plugins give; \ each use let through only if the \ caller's manifest lists it]]),
  edge((2, 1.55), (3, 1.55), snap-to: (<tree>, <router>), "-|>", label: muted[Use], label-side: left),
  edge((3, 1.85), (2, 1.85), snap-to: (<router>, <tree>), "-|>", label: muted[Reply], label-side: left),

  node((4, 0.75), align(right, crate("crates/host") + muted[ #h(3pt) no UI]), stroke: none, name: <host-name>),
  node(enclose: (<tree>, <router>, <host-name>), stroke: host.darken(30%) + 1pt, fill: host.lighten(75%), corner-radius: 10pt, inset: 12pt, layer: -2, name: <host>),

  edge((1.6, -0.6), (1.6, 1.2), snap-to: (<app>, <host>), "-|>", label: muted[input, answers], label-side: right),
  edge((2.4, 1.2), (2.4, -0.6), snap-to: (<host>, <app>), "-|>", label: muted[views, questions, \ fields, scrolling], label-side: right),

  // The plugins: each gives sessions, commands, or both.
  node((0, 3.7), named([chat], [sessions]), fill: wasm, width: w, name: <chat>),
  node((1, 3.7), named([editor], [sessions; open]), fill: wasm, width: w, name: <editor>),
  node((2, 3.7), named([reader], [sessions; open]), fill: wasm, width: w, name: <reader>),
  node((3, 3.7), named([cards], [sessions; add]), fill: wasm, width: w, name: <cards>),
  node((4, 3.7), align(left, crate("plugins/core/*") + linebreak() + muted[wasm32, with #crate("crates/sdk"); \ a command: a fresh instance]), stroke: none, name: <wasm-note>),

  node((0, 4.75), named([files], [read, write, edit, list]), fill: native, width: w, name: <files>),
  node((1, 4.75), named([shell], [bash, jobs, complete]), fill: native, width: w, name: <shell>),
  node((2, 4.75), named([web], [fetch]), fill: native, width: w, name: <web>),
  node((3, 4.75), named([typst], [check, complete]), fill: native, width: w, name: <typst>),
  node((4, 4.75), named([agent], [run, steer, cancel, …]), fill: native, width: w, name: <agent>),
  tall((2, 5.45), 12pt),
  over((2, 5.45), [#crate("crates/natives") #h(6pt) #muted[Rust, built in; commands only] #h(10pt) #crate("crates/agent") #h(6pt) #muted[the agent's turns]]),

  node((0, 5.45), align(left, [*plugins*]), stroke: none, name: <plugins-note>),
  node(enclose: (<chat>, <wasm-note>, <files>, <agent>, <plugins-note>), stroke: luma(150) + 0.8pt, fill: white, corner-radius: 10pt, inset: 12pt, layer: -1, name: <plugins>),

  edge((1, 2.2), (1, 3.7), snap-to: (<host>, <plugins>), "-|>", label: muted[sessions opened], label-side: right),
  edge((3.5, 1.7), (3.5, 3.7), snap-to: (<host>, <plugins>), "<|-|>", label: muted[commands run], label-side: right),

  node((4, 7.0), named([models], [Claude, OpenAI-compatible, \ or on another machine]), fill: luma(245), width: 150pt, name: <models>),
  edge((4, 4.75), (4, 7.0), snap-to: (<plugins>, <models>), "<|-|>", label: muted[turns; the tools \ are commands], label-side: left),

  tall((0, 7.9), 16pt),
  node(enclose: ((0, 7.9), (4, 7.9)), [], fill: proto, stroke: proto.darken(35%) + 1pt, corner-radius: 10pt, inset: 8pt),
  over((2, 7.9), [#crate("crates/protocol") #h(6pt) #muted[the types all share] #h(16pt) #swatch(wasm) #muted[plugins in wasm32] #h(8pt) #swatch(native) #muted[tau's own plugins, in Rust] #h(8pt) #swatch(host) #muted[the host]]),
)
