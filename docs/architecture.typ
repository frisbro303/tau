#import "@preview/fletcher:0.5.8" as fletcher: diagram, node, edge
#set page(width: auto, height: auto, margin: 18pt, fill: white)
#set text(font: "New Computer Modern", size: 11pt)

#let app = rgb("#dbe9f9")
#let host = rgb("#f6ecd9")
#let plug = rgb("#e6f4e1")
#let proto = rgb("#eee6f6")
#let muted(body) = text(fill: luma(90), size: 9pt, body)
#let crate(name) = text(font: "DejaVu Sans Mono", size: 9.5pt, weight: "bold", name)

#align(center, text(weight: "bold")[One instance, across the crates])
#v(8pt)
#diagram(
  node-stroke: 0.8pt,
  node-corner-radius: 6pt,
  spacing: (55pt, 70pt),

  node((0, -0.75), crate("crates/app"), stroke: none, name: <app-name>),
  node((1.75, -0.75), crate("crates/host"), stroke: none, name: <host-name>),
  node((3.5, -0.75), crate("plugins/core/chat") + muted[ (wasm)], stroke: none, name: <plug-name>),

  node((0, 0), [*screen* \ #muted[a Screen per instance]], fill: app, width: 105pt, height: 48pt, name: <screen>),
  node((1.15, 0), [*tree* \ #muted[every instance]], fill: host, width: 95pt, height: 48pt, name: <tree>),
  node((2.35, 0), [*plugins* \ #muted[wasmtime, own thread]], fill: host, width: 105pt, height: 48pt, name: <sandbox>),
  node((3.5, 0), [*Chat* \ #muted[its model, update, view]], fill: plug, width: 105pt, height: 48pt, name: <plugin>),

  edge(<screen>, <tree>, "-|>", shift: 6pt, label: muted[what happens], label-side: left),
  edge(<tree>, <screen>, "-|>", shift: 6pt, label: muted[Outs], label-side: left),
  edge(<tree>, <sandbox>, "-|>", shift: 6pt, label: [Msg], label-side: left),
  edge(<sandbox>, <tree>, "-|>", shift: 6pt, label: [View + Cmds], label-side: left),
  edge(<sandbox>, <plugin>, "-|>", shift: 6pt, label: muted[JSON], label-side: left),
  edge(<plugin>, <sandbox>, "-|>", shift: 6pt, label: muted[JSON], label-side: left),

  node((0, 1.4), [*the window* \ #muted[ui, blocks, fields, scrolling; \ typeset by] #crate("crates/typeset")], fill: app.lighten(40%), width: 115pt, name: <window>),
  node((1.75, 1.4), [#crate("crates/agent"), #crate("crates/natives"), #crate("crates/services") \ #muted[models; files, shell, web; language servers]], fill: host, width: 270pt, name: <services>),
  node((3.5, 1.4), [#crate("crates/sdk") \ #muted[App, Runtime, app!]], fill: plug.lighten(30%), width: 115pt, name: <sdk>),

  edge(<screen>, <window>, "-|>", label: muted[drawn], label-side: right),
  edge(<tree>, <services>, "<|-|>", label: muted[made to match \ each View], label-side: right),
  edge(<plugin>, <sdk>, "-", stroke: (dash: "dotted"), label: muted[built on], label-side: left),

  node(enclose: (<app-name>, <screen>, <window>), stroke: app.darken(30%) + 1pt, fill: app.lighten(75%), inset: 10pt, corner-radius: 10pt, layer: -1),
  node(enclose: (<host-name>, <tree>, <sandbox>, <services>), stroke: host.darken(30%) + 1pt, fill: host.lighten(65%), inset: 10pt, corner-radius: 10pt, layer: -1),
  node(enclose: (<plug-name>, <plugin>, <sdk>), stroke: plug.darken(30%) + 1pt, fill: plug.lighten(65%), inset: 10pt, corner-radius: 10pt, layer: -1),

  node((1.75, 2.45), [#crate("crates/protocol") #h(8pt) #muted[the types all three share: Msg, View, Cmd, Node, Flags, Manifest]],
    fill: proto, stroke: proto.darken(35%) + 1pt, width: 520pt, height: 30pt, corner-radius: 10pt),
)
