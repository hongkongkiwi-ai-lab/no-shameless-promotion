# Changelog

## 0.3.0 — 2026-12-20

### Added

- Offer a prefilled GitHub issue when a Rust panic escapes the CLI. Review the draft before submitting. Panic messages and backtraces stay out of the link.
- Save a local crash report and suppress interactive prompts in hook, shim, server, MCP proxy and Action mode.

## 0.2.0 — 2026-12-18

### Attribution research + optional LLM + custom config

- Expanded rule DB from public detector tables/vendor docs (hundreds of identities/footers/trailers, hidden PR markers, run/session links, model-name footers, anonymous AI disclosures, zero-width/Unicode obfuscation, generic unknown AI bot fallback).
- Custom tags: `extra_trailer_keys`, `extra_emails`, `extra_branch_prefixes` plus existing `extra_brands`/`extra_domains`/`extra_patterns`/`ignore_patterns`.
- Per-repo `.shameless.toml` toggles: `enabled`, `commit_msg`, `shims`, alongside policy/rule settings.
- Optional local LLM stage: OpenAI-, Anthropic-, and Gemini-compatible providers, suggest/remove modes, confidence threshold, caching, timeout/fail-open; integrated into filter/scan/commit-msg/webhook/Action. Research notes in `docs/attribution-research.md`.
- Tests: 72 unit + 23 integration; clippy clean; container/release validated.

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
- 72 unit tests + 23 integration tests; validated on stable Rust, clippy clean, release binary ~4.5 MB, Docker image built with Apple Container.
