# tau

τ = 2π: a small coding agent, in a gpui window.

Claude is reached through the Claude Agent SDK, under your Claude login (`claude auth login`), in a
Node sidecar (`agent/sidecar.mjs`). Claude Code's own tools, settings, hooks and MCP servers are all
off: the model's only tools are tau's (`read`, `write`, `edit`, `bash`), and each call is run by tau,
in Rust (`crates/agent/src/tools.rs`).

```sh
(cd agent && npm install)          # the Agent SDK, once
cargo run -- path/to/project       # defaults to the current folder
TAU_MODEL=claude-opus-5-5 cargo run
TAU_BACKEND=api ANTHROPIC_API_KEY=… cargo run   # the Messages API with a key instead
TAU_DEBUG=1 cargo run              # the sidecar's traffic, on stderr
```

Tests: `cargo test`; live, under your login: `cargo test -p tau-agent -- --ignored`.
