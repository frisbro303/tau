# tau

τ = 2π: a small coding agent, in a gpui window.

Models come from providers (`crates/agent/src/provider.rs`): `claude` (your Claude login, below),
`anthropic` (with an API key), `ollama` (when it's running), and any OpenAI-compatible server listed
in `~/.tau/settings.json` under `"providers"`. `/model` switches between them mid-conversation.

Claude is reached through the Claude Agent SDK, under your Claude login (`claude auth login`), in a
Node sidecar (`agent/sidecar.mjs`). Claude Code's own tools, settings, hooks and MCP servers are all
off: the model's only tools are tau's (`read`, `write`, `edit`, `bash`), and each call is run by tau,
in Rust (`crates/agent/src/tools.rs`).

```sh
(cd agent && npm install)          # the Agent SDK, once
cargo run -- path/to/project       # defaults to the current folder
TAU_MODEL=claude/opus cargo run             # any provider's model: claude/…, anthropic/…, ollama/…
ANTHROPIC_API_KEY=… cargo run                # adds the `anthropic` provider (the Messages API)
TAU_DEBUG=1 cargo run              # the sidecar's traffic, on stderr
```

`read` also shows the model an image (PNG, JPEG, GIF, WebP), so a screenshot dropped on the window
can be looked at.

Conversations are saved after each turn, per project, in `~/.tau/sessions/`; `/resume` goes on with
one, and `/clear` starts a new one.

## Plugins

Plugins add tools, whichever provider runs. A plugin is a WebAssembly component against
`wit/plugin.wit` (it lists its tools, and runs them): the `.wasm` files in `~/.tau/plugins/` and
in the project's `.tau/plugins/`, loaded in the background as tau starts (`crates/agent/src/plugins.rs`).
Each is compiled once, the machine code kept in `~/.tau/cache/plugins/`. `/plugins` lists them.

A plugin runs sandboxed: it sees the project's folder, read-only, and nothing else. More is granted
in `~/.tau/settings.json`:

```json
{ "plugins": { "count": { "write": true, "network": true } } }
```

`plugins/count` is an example, in Rust:

```sh
rustup target add wasm32-wasip2    # once
(cd plugins/count && cargo build --release --target wasm32-wasip2)
mkdir -p ~/.tau/plugins && cp plugins/count/target/wasm32-wasip2/release/count.wasm ~/.tau/plugins/
```

`script/bundle` builds `target/release/Tau.app`, with its icon (τ, drawn by `script/icon.swift`).

Tests: `cargo test --workspace`; live, under your login: `cargo test -p tau-agent -- --ignored`.
