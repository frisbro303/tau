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
#let nw = 86pt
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
  tall((0, -0.9), 46pt),
  node(enclose: ((0, -0.9), (5, -0.9)), [], fill: app, stroke: app.darken(30%) + 1pt, corner-radius: 10pt, inset: 8pt, name: <app>),
  over((2.5, -0.9), [#crate("crates/app") \ #muted[the window (gpui): each session drawn, input, the question strip; \ Typst (#crate("crates/typeset"))]]),

  // The host: the tree of instances, and the commands they use.
  tall((0, 1.5), 62pt),
  node(enclose: ((0, 1.5), (2, 1.5)), [], fill: host, stroke: 0.8pt, corner-radius: 6pt, inset: 4pt, name: <tree>),
  over((1, 1.5), named([tree], [every instance on a thread of its own, made to \ match its View: the sessions plugins open, saved \ and resumed, the manager at the root])),
  tall((3, 1.5), 62pt),
  node(enclose: ((3, 1.5), (5, 1.5)), [], fill: host, stroke: 0.8pt, corner-radius: 6pt, inset: 4pt, name: <commands>),
  over((4, 1.5), named([commands], [each told one instance of its plugin, kept \ for them; a use let through only if the \ caller's manifest lists it])),

  node((0, 0.7), align(left, crate("crates/host") + muted[ #h(3pt) no UI]), stroke: none, name: <host-name>),
  node(enclose: (<tree>, <commands>, <host-name>), stroke: host.darken(30%) + 1pt, fill: host.lighten(75%), corner-radius: 10pt, inset: 12pt, layer: -2, name: <host>),

  edge((0.85, -0.9), (0.85, 1.5), snap-to: (<app>, <tree>), "-|>", label: muted[input, answers], label-side: right, label-pos: 0.3),
  edge((1.15, 1.5), (1.15, -0.9), snap-to: (<tree>, <app>), "-|>", label: muted[views, questions, \ fields, scrolling], label-side: right, label-pos: 0.7),

  // The plugins: each gives sessions, commands, or both.
  node((0, 3.7), named([chat], [—]), fill: wasm, width: w, name: <chat>),
  node((1, 3.7), named([editor], [open]), fill: wasm, width: w, name: <editor>),
  node((2, 3.7), named([reader], [open]), fill: wasm, width: w, name: <reader>),
  node((3, 3.7), named([cards], [add]), fill: wasm, width: w, name: <cards>),
  node((4.5, 3.7), align(left, crate("plugins/wasm/*") + linebreak() + muted[wasm32, with #crate("crates/sdk"); \ installable]), stroke: none, name: <wasm-note>),

  node((0, 4.75), named([files], [read, write, \ edit, list]), fill: native, width: nw, name: <files>),
  node((5 / 6, 4.75), named([shell], [bash, jobs]), fill: native, width: nw, name: <shell>),
  node((10 / 6, 4.75), named([web], [fetch]), fill: native, width: nw, name: <web>),
  node((15 / 6, 4.75), named([typst], [check, complete]), fill: native, width: nw, name: <typst>),
  node((20 / 6, 4.75), named([agent], [setup, run, \ cancel, …]), fill: native, width: nw, name: <agent>),
  node((25 / 6, 4.75), named([lsp], [problems, \ complete, hover, …]), fill: native, width: nw, name: <lsp>),
  node((5, 4.75), named([ghost], [complete]), fill: native, width: nw, name: <ghost>),
  tall((2, 5.45), 12pt),
  over((2.5, 5.45), [#crate("plugins/native/*") #h(6pt) #muted[Rust, built in and trusted, the same apps; agents are #crate("agent")'s, the SDK sets up those an app declares; \ commands for plugins only are hidden from agents]]),

  tall((0, 6.0), 12pt),
  over((2.5, 6.0), [*plugins* #h(6pt) #muted[each gives commands, and may open sessions]]),
  node((0, 6.0), [], stroke: none, width: 1pt, height: 1pt, name: <plugins-note>),
  node(enclose: (<chat>, <wasm-note>, <files>, <ghost>, <plugins-note>), stroke: luma(150) + 0.8pt, fill: white, corner-radius: 10pt, inset: 12pt, layer: -1, name: <plugins>),

  edge((1, 1.5), (1, 3.7), snap-to: (<tree>, <plugins>), "<|-|>", label: muted[Msg, \ View + Cmds], label-side: right, label-pos: 0.62),
  edge((4, 1.5), (4, 3.7), snap-to: (<commands>, <plugins>), "<|-|>", label: muted[Used, Reply, UseWithin; \ Tell, Doing, Keep], label-side: right, label-pos: 0.62),

  tall((0, 7.0), 16pt),
  node(enclose: ((0, 7.0), (5, 7.0)), [], fill: proto, stroke: proto.darken(35%) + 1pt, corner-radius: 10pt, inset: 8pt),
  over((2.5, 7.0), [#crate("crates/protocol") #h(6pt) #muted[the types all share] #h(16pt) #swatch(wasm) #muted[plugins in wasm32] #h(8pt) #swatch(native) #muted[tau's own plugins, in Rust] #h(8pt) #swatch(host) #muted[the host]]),
)
