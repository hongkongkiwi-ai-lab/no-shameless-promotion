# Changelog

## 0.1.0 — 2026-12-17

Initial complete product.

### Added

- Single Rust binary `shameless` with `scan`, `filter`, `hook`, `shim`, `doctor`, `install`, `uninstall`, `init`, `rules`, `agents`, `serve`, `mcp-proxy`, and `action` commands.
- Rule engine with Aho-Corasick needle prefilter, construct-based attribution matching, fenced-code preservation, aggressive opt-in mode, custom brands/domains/patterns and ignore patterns.
- Coverage for Claude Code, Codex, Copilot CLI/coding agent, Cursor, Amp, Aider, Codebuff/Freebuff, Jules, Replit, Anthropic/OpenAI/Gemini/Cline/Devin/Qoder/CodeBuddy/Droid/Grok/Kimi/Qwen/ZCode and other vendor identities; trailers/footers/prefixes/identities.
- Git hooks (`commit-msg`, `pre-push`) with chained wrappers for every standard Git hook name, stdin teeing, annotated tag scanning, and residual attribution/identity blocking.
- PATH shims for `git`, `gh`, and `glab`, with temp-file cleanup, stdin/stdout handling, `-C`-relative file resolution, JSON payload sanitization, and combined flag support.
- Harness-native hook adapters for 10 protocols: Claude Code, Codex, Gemini CLI, Antigravity, Cursor, Copilot CLI, Qoder, CodeBuddy, Devin CLI, Factory Droid. `install --native-hooks` writes/merges configs with backups; `uninstall` removes only Shameless entries.
- Agent registry + `shameless agents [--all] [--json]` detection covering 32 coding agents and their config paths/binaries; doctor auto-reports all detected agents and protection state.
- `doctor --fix` config repair for Claude Code, Copilot CLI, Amp, Aider, VS Code, Factory Droid, OpenCode, with backups and dry-run.
- GitHub webhook server with HMAC-SHA256 verification and PR/issue/comment/review/commit-comment/release body cleanup (PATCH/PUT).
- GitHub Actions Docker action with body auto-fix, commit/identity checks, Compare API ranges, and event coverage.
- Stdio MCP proxy sanitizing outward/commit tool arguments.
- Documentation: README, native hooks guide, MCP proxy guide, webhook server guide, gap analysis, config example, GitHub workflow example.
- 60 unit tests + 15 integration tests; validated on stable Rust, clippy clean, release binary ~4.5 MB, Docker image built with Apple Container.
