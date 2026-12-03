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

`script/bundle` builds `target/release/Tau.app`, with its icon (τ, drawn by `script/icon.swift`).

Tests: `cargo test`; live, under your login: `cargo test -p tau-agent -- --ignored`.
