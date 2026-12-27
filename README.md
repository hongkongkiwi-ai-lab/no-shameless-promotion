![Developer tools  /  Git · Attribution review](.github/readme.svg)

# Shameless

**Find AI vendor promotions in Git commits and GitHub posts. Review the matches before installing hooks or enabling automatic cleanup.**

[Quick start](#quick-start) · [Patterns](#what-it-strips) · [GitHub Action](#ci-and-github-action) · [Security](#security-notes)

Start with an inventory of installed agents and their attribution settings.

```sh
shameless agents --all
shameless doctor
```

Use `shameless doctor --fix` only when you want to change those settings.

## Where Shameless runs

1. **Config layer** — `shameless doctor --fix` detects installed coding harnesses and repairs their attribution toggles (with backups).
2. **Local artifact layer** — git hooks sanitize commit messages before they exist; `pre-push` blocks residual trailers; PATH shims for `git`, `gh`, and `glab` rewrite messages and PR/issue bodies as commands are invoked.
3. **Remote layer** — GitHub Action for CI checks and body auto-fixes; webhook server for org-wide PR/issue/comment/release cleanup; optional MCP proxy for GitHub MCP servers.

No TLS interception, no daemon required for local use, no mutations to git history.

## Agent skill

Install the [Shameless CLI](https://github.com/hongkongkiwi-ai-lab/no-shameless-promotion/releases) on your PATH, then add the [on-demand skill](.agents/skills/shameless/SKILL.md) to a project.

```sh
npx skills add hongkongkiwi-ai-lab/no-shameless-promotion --skill shameless -a codex
```

Try “Use Shameless to scan the last five commit messages and show me what matched.” Installing the instructions leaves hooks and Git history unchanged.

## Quick start

```sh
cargo build --release
cargo install --path .

# Inspect what is installed and protected
shameless agents --all
shameless doctor

# Disable attribution in harness configs where a safe switch exists (backup written)
shameless doctor --fix

# Install chained git hooks + PATH shims + shell PATH integration
shameless install

# Optional: also install harness-native lifecycle hooks for detected agents
shameless install --native-hooks

# Activate shims in the current shell (or open a new shell)
eval "$(shameless init zsh)"
```

To remove everything local:

```sh
shameless uninstall
```

## What it strips

Attribution **constructs**, not bare words, so legitimate commits like `Fix Claude API client retry` survive.

| Harness | Default attribution | Disable switch | Shameless coverage |
|---|---|---|---|
| Claude Code | `Co-Authored-By: Claude <noreply@anthropic.com>`; PR `🤖 Generated with [Claude Code](…)` | `attribution: false` (or `attribution.commit` / `attribution.pr`) in `settings.json`; legacy `includeCoAuthoredBy: false` | `doctor --fix` + hooks + shims |
| OpenAI Codex CLI | `Co-authored-by: Codex <noreply@openai.com>`; PR `Generated with [Codex](https://openai.com/codex/).` | No local toggle — workspace policy from backend (`commit_attribution_enabled`); API-key logins off | hooks + shims + Message/body filters |
| GitHub Copilot CLI | `Co-authored-by: Copilot <175728472+Copilot@users.noreply.github.com>` | `includeCoAuthoredBy: false` in `~/.copilot/settings.json`; repo `.github/copilot/settings.json` wins | `doctor --fix` + hooks + shims |
| GitHub Copilot coding agent | Commits as bot; `Agent-Logs-Url` trailer | None | CI/Action + webhook (server-side) |
| Cursor | `Made-with: Cursor` / `Made with Cursor` on commits and PRs | Settings → Git & PRs → Attribution (older: Agent → Attribution); enterprise admin override | hooks + shims; doctor reports manual toggle |
| Amp | `Amp-Thread-ID: <thread-url>`; `Co-authored-by: Amp <amp@ampcode.com>` | `amp.git.commit.ampThread.enabled: false`, `amp.git.commit.coauthor.enabled: false` in `~/.config/amp/settings.json`; env `AMP_DISABLE_AMP_THREAD_TRAILER=1` | `doctor --fix` + hooks + shims |
| Aider | `Co-authored-by: aider (<model>) <aider@aider.chat>`; may set author/committer; **skips hooks with `--no-verify` by default** | `--no-attribute-co-authored-by`, `--no-attribute-author`, `--no-attribute-committer`, `--no-attribute-commit-message-*`; set `git-commit-verify: true` | `doctor --fix` (writes config + verification) + hooks + shims |
| Qoder CLI | No vendor commit trailer found | None documented for attribution | native hooks (`updatedInput`, Claude-compatible config) + hooks + shims + filters |
| CodeBuddy CLI | No vendor commit trailer found | None documented for attribution | native hooks (`modifiedInput`, Claude-compatible config) + hooks + shims + filters |
| Devin CLI | Local CLI hooks; cloud agent commits as bot account | Cloud: none; local: none | native hooks (`exec` tool, `updatedInput`) for local CLI; rule DB + webhook/Action for cloud |
| Factory Droid | No vendor commit trailer found | `includeCoAuthoredByDroid: false` in `~/.factory/settings.json` | `doctor --fix` + native hooks (`Execute` tool, `updatedInput` + `preserveRiskLevel`) + shims/filters |
| OpenCode | No vendor commit trailer found | `includeCoAuthoredBy: false` in `opencode.json` | `doctor --fix` + shims/filters (plugin hooks unreliable per upstream) |
| Gemini CLI / Antigravity | No vendor trailer found in source/docs (Antigravity feature request open) | Nothing to disable | native hooks + filters cover bodies and future trailers |
| Codebuff / Freebuff | `🤖 Generated with Codebuff` + `Co-Authored-By: Codebuff <noreply@codebuff.com>`; Freebuff variant `Generated with Freebuff`; `codebuff-team` bot | No user-facing switch; source has `suppressCommitAttribution` agent-definition field for sponsored runs only; default is on | hooks + shims + filters |
| Google Jules (cloud) | `google-labs-jules[bot]` / `Google Labs Jules`; commit authorship mode configurable in Jules settings (Jules / co-authored / user only) | User-level setting in Jules; no local switch | rule DB + webhook + CI/Action (server-side) |
| VS Code Copilot agent | `git.addAICoAuthor` | Set to `"off"` | `doctor --fix` |
| Devin / Copilot coding agent / cloud agents | Bot/agent account or remote service | None | webhook + CI/Action (server-side) |
| Others (Cline, Roo, Kilo, Windsurf, Replit, Lovable, Bolt, v0, Zed, Warp, Grok, Kimi, Qwen, ZCode/Z.ai, OpenHands, Goose, review bots, …) | Version-dependent (e.g. Cline uses `Co-Authored-By: Cline <noreply@cline.bot>`) | Rule database covers known identities/domains; no user switch found for most | detection via `shameless agents` + hooks/shims/filters; see `docs/gap-analysis.md` |

Also caught:

- `Amp-Thread-ID:` / `Agent-Logs-Url:` trailers
- `Made-with:` / `Assisted-by:` / `Generated-by:` / `Written-by:` / `Powered-by:` / `Created-with:` trailers naming a known agent or vendor domain
- Footer/advertising lines: `Generated with …`, `Made with …`, `Built with …`, `🤖 Generated with [Claude Code](…)`, `<sub>Generated by Devin</sub>`, `> **Made with [Cursor](…)**`
- Single-line HTML comment markers containing attribution
- Trailing decorative `---` rules that only separated a removed footer
- Codex rules: `Co-authored-by: Codex <noreply@openai.com>`, `Generated with [Codex](...)`
- Codebuff/Freebuff: `🤖 Generated with Codebuff`, `Co-Authored-By: Codebuff <noreply@codebuff.com>`; `Generated with Freebuff`
- Jules/google-labs-jules, Cline (`noreply@cline.bot`), Cursor, Amp, Aider, Devin, Copilot, Gemini/Antigravity, Grok, Kimi, Qwen, OpenHands, and review-bot identities
- Trailer variants (`Co-authored-by`, `Made-with`, `Generated-by`, `Assisted-by`, `Written-by`, `Built-by`, `Developed-by`, `Created-with`, `Powered-by`, `Agent-Logs-Url`, `Amp-Thread-ID`, …) and footer verbs (`Generated/Made/Built/Developed/Coded/Edited/Refactored with/by/using/via`)
- Human `Co-authored-by`, `Signed-off-by`, and ordinary prose are preserved

## Agent detection and helpers

`shameless agents` lists every detected coding agent with its binaries, config paths, config switch, native-hook protocol, and helper coverage; `--all` prints the full 32-agent registry and `--json` is machine-readable. `shameless doctor` also auto-appends every detected agent from the registry (in addition to config-fixable harnesses).

`shameless install --native-hooks` installs hooks for all detected hook-capable agents: Claude Code, Codex, Gemini, Antigravity, Cursor, Copilot CLI, Qoder, CodeBuddy, Devin CLI, and Factory Droid. Agents without a reliable rewrite hook (Aider, Codebuff/Freebuff, Grok Build, OpenCode, Goose, Cline, etc.) are still covered by PATH shims, git hooks, filters, and the webhook/Action layers. Full matrix and known gaps: [`docs/gap-analysis.md`](docs/gap-analysis.md).

## Layered interception

```
                     ┌──────────────────────────────┐
 harness config  ──► │ doctor --fix                 │  disable at source where possible
                     └──────────────┬───────────────┘
                                    │
 git commit ──► PATH `git` shim ──► | rewrites -m/-F/--trailer, strips --no-verify (optional)
                     │              │
                     ▼              ▼
              commit-msg hook ──► strip file ──► chain repo/previous hooks
                     │
 git push ───► pre-push hook ──► scan pushed commits; block/warn/off
                     │
 gh / glab ──► PATH shim ──► rewrite --body/-F/file/--notes/api fields/JSON input
                     │
 remote ────► GitHub Action + webhook server ──► PATCH PR/issue/comment/release bodies;
                                                 fail check for unfixable commit trailers
                     │
 MCP ───────► `shameless mcp-proxy -- <server>` ──► sanitize tools/call arguments
```

### Git hooks (`shameless install`)

- `commit-msg` runs `shameless hook commit-msg` on the message file.
- `pre-push` scans commits being pushed; default `pre_push = "block"` exits non-zero and prints the offending lines. Configure `"warn"` or `"off"`.
- Installs a global `core.hooksPath` pointing at `~/.config/shameless/hooks`, but **does not hide repo hooks**: generated wrappers exist for every local hook name and chain `.git/hooks/<hook>`, plus any previous global hooks path saved in state.
- For repos that set their own `core.hooksPath` (Husky, lefthook, etc.), run `shameless install --repo` inside the repo. It resolves the repo's effective hooks directory (`git rev-parse --git-path hooks`), preserves existing hooks under `.shameless-prev/`, and chains them; `shameless uninstall --repo` removes only our hooks and restores the originals.
- `pre-push` also checks push branch names (`branch_names = "warn"|"block"|"off"`, default `warn`) and known AI bot author/committer identities (`check_identities = "block"|"warn"|"off"`, default `block`).
- Uninstall restores the previous `core.hooksPath` (or unsets it) and removes wrappers.
- Bypass once: `git push --no-verify`, `git commit --no-verify`, or `SHAMELESS_SKIP=1`.

Limitations: repositories with their own local `core.hooksPath` (e.g. Husky) override the global hooks path; CLI invocations are still covered by the `git` shim. GUI clients/libgit2 that bypass PATH and hooks are covered only by the remote layer.

### PATH shims

`shameless install` places symlinks to the binary in `~/.config/shameless/shims/{git,gh,glab}` and prepends that directory to your shell PATH.

- `git` shim: rewrites `git commit` / `merge` / `commit-tree` message arguments (`-m`, `-F`, `--message`, `--file`, `--trailer`), including combined short flags (`-am`), `-C <dir>`-relative message files, `--amend --no-edit`, and `-C`/`--reuse-message` (preserving author/date). `-F -` stdin is consumed and passed via a temporary file. `strip_no_verify = true` in config removes `--no-verify` from `git commit`.
- `gh` shim: rewrites `pr create|edit|comment|review|merge`, `issue create|edit|comment`, `release create|edit`, plus `gh api` fields (`-f`/`-F`/`--field`/`--raw-field` for `body`/`description`/`comment`/`notes`, and JSON containers `variables`/`input`/`payload`) and `--input` JSON payloads. `--body-file -` stdin is handled.
- `glab` shim: rewrites MR/issue descriptions, notes/comments, and `glab api` payloads.
- All shims pass through untouched when no rewrite applies and resolve the real binary from PATH, skipping their own symlink.

### Harness-native lifecycle hooks (`--native-hooks`)

`shameless install --native-hooks` writes hook configuration for every detected agent that has a lifecycle-hook mechanism. Existing hooks/settings are preserved, backups are written, and `shameless uninstall` removes only our entries.

| Harness | Config file | Events wired | Hook behavior |
|---|---|---|---|
| Claude Code | `~/.claude/settings.json` | `PreToolUse` (`Bash|mcp__.*`), `SessionStart` | `updatedInput` rewrites shell `git`/`gh`/`glab` commands to the shim and sanitizes MCP args; omitted `permissionDecision` keeps normal permission flow; session reminder injected |
| Codex CLI | `~/.codex/hooks.json` | `PreToolUse` (`Bash|mcp__.*`), `SessionStart` | same rewrites, with `permissionDecision: "allow"` (Codex requires it with `updatedInput`); must be trusted via `/hooks` |
| Gemini CLI | `~/.gemini/settings.json` | `BeforeTool` (`run_shell_command|mcp_.*`), `SessionStart` | `hookSpecificOutput.tool_input` merges/overrides command or MCP args; session reminder |
| Antigravity (App/CLI/IDE) | `~/.gemini/config/hooks.json` | `PreToolUse` (`run_command|call_mcp_tool|mcp_.*`), `SessionStart` | shallow `overwrite` of `CommandLine` or `Arguments`; session `injectSteps` reminder |
| Cursor | `~/.cursor/hooks.json` | `preToolUse` (`Shell|MCP:.*`), `sessionStart` | `permission: "allow"` + `updated_input`; session `additional_context` (HTTP MCP ignores `updated_input`; cloud agents only load project/team hooks) |
| Copilot CLI | `~/.copilot/hooks/shameless.json` | `preToolUse`, `sessionStart` | `modifiedArgs` for `bash` commands and outward MCP tools; `additionalContext` reminder (cloud agents only load `.github/hooks/*.json`) |
| Qoder CLI | `~/.qoder/settings.json` | `PreToolUse` (`Bash|mcp__.*`), `SessionStart` | Claude-compatible `updatedInput`; normal permission flow preserved |
| CodeBuddy CLI | `~/.codebuddy/settings.json` | `PreToolUse` (`Bash|mcp__.*`), `SessionStart` | `hookSpecificOutput.modifiedInput` (CodeBuddy's rewrite field) |
| Devin CLI | `~/.config/devin/config.json` | `PreToolUse` (`^(exec|Bash)$|^mcp__.*`), `SessionStart` | `updatedInput` merged into args; shell tool is `exec` |
| Factory Droid | `~/.factory/settings.json` (`hooks` key; existing hooks preserved) | `PreToolUse` (`*`), `SessionStart` | `updatedInput` for `Execute`/MCP; hook entry sets `preserveRiskLevel: true` |

The adapter is also available directly:

```sh
shameless hook pretooluse --protocol claude|codex|gemini|antigravity|cursor|copilot|qoder|codebuddy|devin|droid
shameless hook session-start --protocol <...>
```

It reads the harness's hook JSON on stdin, prefixes a simple leading `git`/`gh`/`glab` command with `<this-binary> shim <tool>` (so the shim does the argument rewrite), sanitizes MCP tool-call arguments using the same rule set, and emits only protocol-valid JSON on stdout. Clean calls produce no output. Full schemas and caveats: [`docs/native-hooks.md`](docs/native-hooks.md).

Harnesses without an external hook system remain covered by their config switch, git/gh/glab shims, MCP proxy, and remote webhook/Action:

- **Aider**: no hooks; config fix disables attribution and turns hook verification on; git shim covers CLI commits even when Aider passes `--no-verify`; `aider: ` subject prefix stripped.
- **Codebuff / Freebuff**: no external lifecycle-hook system (verified in source; `cli/src/hooks` are React hooks); trailers are default-on and enforced through shims, filters, and server-side layers.
- **Amp**: no tool-execution hooks documented; config switch + git/gh shims + filters.
- **OpenCode**: plugin API hooks exist (`tool.execute.before`), but upstream reports arg mutations not reliably propagated; shims/filters/webhook cover outputs.
- **Grok Build**: Terminal UI hooks (`~/.grok/hooks`) are documented as allow/deny only (no arg rewrite); it also reads Claude-compatible hooks. Shims/filters/native coverage remain primary.
- **Goose**: Open Plugins hooks can block but do not document argument rewriting; shims/filters/webhook cover outputs.
- **Git hooks**: wrappers exist for every standard local hook name so repo-owned hooks still chain. Pre-push scans commit messages, annotated tag messages, known AI bot author/committer identities, and AI-agent branch prefixes. `shameless install --repo` handles repos with local `core.hooksPath` (Husky/lefthook).

### Doctor

`shameless doctor` reports protection state plus each harness/agent status (config-fixable harnesses and every detected registry agent). `shameless doctor --fix` edits only safe writable configs and writes `<file>.shameless.bak` backups:

- Claude Code: sets `attribution: false` and `includeCoAuthoredBy: false` in `~/.claude/settings.json`; repairs existing project/local scopes that override it; respects managed settings (reports `managed`, cannot override).
- Copilot CLI: sets `includeCoAuthoredBy: false` in `~/.copilot/settings.json`; repairs an existing repo `.github/copilot/settings.json`.
- Amp: disables `amp.git.commit.ampThread.enabled` and `amp.git.commit.coauthor.enabled` in user settings and existing workspace `.amp/settings.*` files.
- Aider: writes `attribute-co-authored-by: false`, `attribute-author: false`, `attribute-committer: false`, `attribute-commit-message-*: false`, `git-commit-verify: true`.
- VS Code: sets `git.addAICoAuthor: "off"`. JSONC comments are parsed; backups preserve the original file.
- Factory Droid: sets `includeCoAuthoredByDroid: false` in `~/.factory/settings.json`.
- OpenCode: sets `includeCoAuthoredBy: false` in `opencode.json` (respects `OPENCODE_CONFIG`).
- Cursor / Codex / Devin: reported as manual (no local documented toggle).
- Gemini CLI / Antigravity: reported clean (no vendor trailer found); optional native hooks available.
- Codebuff / Freebuff: reported manual (no user switch; default attribution documented).
- Protection report also shows whether git hooks, PATH shims, shell integration, and which harness-native hooks are installed.

`--dry-run` prints planned changes without writing. `--json` emits machine-readable output.

## CLI reference

```text
shameless scan [FILE...] [--commits RANGE | --branch NAME | --title TEXT] [--kind commit|body] [--json] [--quiet] [--aggressive] [--llm]
shameless agents [--all] [--json]
shameless filter [FILE] [--kind commit|body] [--report] [--aggressive] [--llm]
shameless hook commit-msg <FILE>
shameless hook pre-push <REMOTE> <URL>
shameless hook pretooluse --protocol <claude|codex|gemini|antigravity|cursor|copilot|qoder|codebuddy|devin|droid>
shameless hook session-start --protocol <...>
shameless doctor [--fix] [--dry-run] [--json]
shameless install [--dry-run] [--no-hooks] [--no-shims] [--no-shell] [--native-hooks] [--repo]
shameless uninstall [--dry-run] [--repo]
shameless init [sh|bash|zsh|fish|powershell|cmd]
shameless rules [--json]
shameless serve [--host 127.0.0.1] [--port 8787] [--path /webhook]
shameless mcp-proxy -- <command> [args...]
shameless action [--dry-run] [--no-fix]
shameless github-audit --repo OWNER/NAME [--fix] [--dry-run] [--limit N]
shameless rewrite [--range REV-RANGE|--all] [--dry-run]
```

- `scan` exits `1` when it finds attribution (CI-friendly), `0` when clean. `--commits` scans a git revision range; `--branch` checks AI-agent branch prefixes; `--title` scans PR/issue titles.
- `rewrite` cleans existing local commit messages with `git filter-branch --msg-filter` (backups under `refs/original/`); defaults to `@{upstream}..HEAD` when upstream exists, otherwise pass `--range` (or `--range --all`). `--dry-run` only reports.
- `github-audit` scans existing GitHub PRs, issues, comments, PR reviews/review comments, releases, and Discussions via GraphQL; `--fix` updates them through the API.
- `filter` writes the cleaned text to stdout; `--report` prints removed lines to stderr.
- `shameless shim <git|gh|glab> ...` is the internal shim entrypoint; normal use is via the symlinks.

## Configuration

`shameless install` creates `~/.config/shameless/config.toml` if absent. Override path with `SHAMELESS_CONFIG`.

Each repo can commit a `.shameless.toml` at its root (or nearest ancestor inside the repo). It layers over user config: scalar fields override when present; `extra_brands`, `extra_domains`, `extra_patterns`, and `ignore_patterns` append.

```toml
enabled = true             # false disables automatic hooks/shims/native hooks/Action for this repo
commit_msg = "clean"       # "clean" | "off" (commit-msg hook toggle)
shims = true               # false disables git/gh/glab shim rewriting for this repo
mode = "attribution"       # "aggressive" also strips any line mentioning a known vendor
pre_push = "block"         # "block" | "warn" | "off"
branch_names = "warn"      # "warn" | "block" | "off"  (claude/, codex/, ... branch prefixes)
check_identities = "block" # "block" | "warn" | "off" (known AI bot author/committer)
strip_no_verify = false    # true: git shim removes --no-verify from `git commit`

extra_brands = []          # e.g. ["AcmeAI"] (aliases/names in trailers, footers, identities)
extra_domains = []         # e.g. ["acme-ai.example"]
extra_emails = []          # exact agent emails, e.g. ["bot@acme-ai.example"]
extra_trailer_keys = []    # custom attribution trailer tags, e.g. ["X-MyAgent-Trailer"]
extra_branch_prefixes = [] # custom branch prefixes, e.g. ["mybot"] for mybot/fix
extra_patterns = []        # regexes matched against trimmed lines; matching lines removed
ignore_patterns = []       # regexes matched against trimmed lines; matching lines kept
```

Per-repo vs user config: put repo-wide policy in `.shameless.toml` at the repo root (scalars override, lists append). Good repo-level settings are toggles (`enabled`, `commit_msg`, `shims`), `mode`, `pre_push`, branch/identity policy, team-specific `extra_*`/`ignore_patterns`, and `llm` enable/mode/targets. Keep machine-specific settings (LLM endpoint/model/API key env, global shell/hook behavior) in the user config.

### Optional local LLM second stage

Regex/Aho-Corasick remains the deterministic primary. An optional local model can catch paraphrased/unknown vendor attribution in bodies, comments, titles, reviews, releases, and discussions (and commit messages only if `"commit"` is in `llm.targets`). Supports **OpenAI-compatible**, **Anthropic-compatible**, and **Gemini-compatible** endpoints:

```toml
[llm]
enabled = false
provider = "openai-compatible"   # or "anthropic-compatible" | "gemini-compatible"
endpoint = "http://127.0.0.1:11434/v1"
model = "qwen2.5:1.5b-instruct"
timeout_ms = 1500
mode = "suggest"                 # report only; "remove" is explicit opt-in
min_confidence = 0.85
max_chars = 4000
targets = ["body", "title", "comment", "review", "release", "discussion"]
cache = true
```

- Provider URL/body shapes: OpenAI `/chat/completions`, Anthropic `/messages` (`anthropic-version`), Gemini `/models/<model>:generateContent`.
- `SHAMELESS_LLM_API_KEY` is sent when set (`Authorization: Bearer`, `x-api-key`, or `x-goog-api-key` depending on provider).
- Fails open on errors/timeouts; only candidate footer/trailer-like lines that regex didn't already match are sent; fenced code, human trailers, and ordinary clean lines are skipped.
- Returns strict JSON verdicts; line IDs are validated, confidence threshold applied, and removal only happens in `mode = "remove"`. `--llm` on `scan`/`filter` forces the stage for that invocation (suggest/report semantics still follow config mode).
- Source-by-source research notes and added patterns: [`docs/attribution-research.md`](docs/attribution-research.md).

`aggressive` mode is opt-in: it removes entire lines that merely mention a vendor (including prose). Default mode is construct-based to avoid damaging legitimate messages. Fenced code blocks are never rewritten.

## CI and GitHub Action

Scan commit ranges or text directly:

```sh
shameless scan --commits origin/main..HEAD
shameless scan --kind body body.md
```

Reusable Docker Action (`action.yml` + `Dockerfile`):

```yaml
name: shameless
on:
  push:
  pull_request_target:
  issues:
    types: [opened, edited]
  issue_comment:
    types: [created, edited]
  pull_request_review:
    types: [submitted, edited]
  pull_request_review_comment:
    types: [created, edited]
  release:
    types: [published, edited]

permissions:
  contents: read
  pull-requests: write
  issues: write

jobs:
  shameless:
    runs-on: ubuntu-latest
    steps:
      - uses: hongkongkiwi-ai-lab/no-shameless-promotion@v0.2.0
        with:
          github_token: ${{ github.token }}
          fix_body: 'true'
```

- `action` handles `push` (payload commits + Compare API for full ranges), `pull_request`/`pull_request_target` (body/title auto-fix + PR commits via API or local git range + branch-name check), `issues` (body/title), `issue_comment`, `pull_request_review`, `pull_request_review_comment`, `commit_comment`, `release`, `discussion`, and `discussion_comment` (GraphQL; `updateDiscussion`/`updateDiscussionComment`). Review bodies use `PUT`; everything else `PATCH`, except GraphQL.
- Bodies are PATCHed clean when the token has write permission; otherwise they fail the check.
- Commit messages cannot be rewritten server-side without force-pushing; tainted commits fail the check (add it as a required status check / protect branches). Local hooks/shims prevent them at creation.
- `fix_body: 'false'` or `--no-fix` disables body edits; `--dry-run` logs planned actions.

Sample workflow: [`examples/workflows/shameless.yml`](examples/workflows/shameless.yml).

## Webhook server

For org-wide coverage of issues, PRs, comments, reviews, releases, and Discussions (and cloud agents), run `shameless serve`. It verifies GitHub `X-Hub-Signature-256` (HMAC-SHA256) and GitLab `X-Gitlab-Token`, maps events to the right GitHub/GitLab API endpoint, sanitizes body/title, and updates it (PATCH/PUT for GitHub, PUT for GitLab, GraphQL for Discussions). Details and token scopes: [`docs/webhook-server.md`](docs/webhook-server.md).

Token resolution supports `SHAMELESS_GITHUB_TOKEN_FILE` and `SHAMELESS_GITHUB_TOKEN_CMD` (for GitHub App installation-token helpers), plus `SHAMELESS_GITLAB_TOKEN`/`GITLAB_TOKEN` for GitLab. Deployment examples: [`examples/docker-compose.webhook.yml`](examples/docker-compose.webhook.yml), [`examples/shameless-webhook.service`](examples/shameless-webhook.service).

## MCP proxy

GitHub MCP servers call the API directly, so `gh` shims never see them. Wrap the server command instead:

```json
{
  "mcpServers": {
    "github": {
      "command": "shameless",
      "args": ["mcp-proxy", "--", "<your existing GitHub MCP server command>"],
      "env": { "GITHUB_PERSONAL_ACCESS_TOKEN": "..." }
    }
  }
}
```

The proxy sanitizes `tools/call` arguments for issue/PR/comment/review/release tools (`body`, `description`, `comment`, `notes`, `text`, `message` for commit/push tools) and passes everything else through byte-for-byte. Details: [`docs/mcp-proxy.md`](docs/mcp-proxy.md).

## Performance and design

- One Rust binary; no daemon, no Python/Node runtime, no shell wrapper process for hooks.
- Aho-Corasick needle prefilter short-circuits inputs with no vendor/agent identity; regexes and identity matching run only on candidate lines. Typical hook/shim overhead is process startup (~1–2 ms) plus text scan.
- Temp files (for `-F -` / `--input` / `--body-file`) are created in the OS temp dir and removed after the real command exits.
- No TLS interception/MITM proxy: interception happens at artifact/command/API boundaries.

## Security notes

- Local shims/hooks are bypassable by adversarial tools (absolute paths, libgit2, direct HTTP). The remote webhook/Action layer is the enforcement backstop.
- GitHub webhook requests are rejected unless the HMAC signature matches; GitLab requests require matching `X-Gitlab-Token`. `--allow-unsigned` is for local testing only. Tokens are read from environment variables or token file/command helpers and never logged.
- Doctor `--fix` and `install --native-hooks` back up modified config files to `*.shameless.bak`; managed/enterprise policy files are not touched. JSONC files are rewritten as pretty JSON with the backup preserving comments.
- Native hook permission behavior is protocol-specific: Codex requires `permissionDecision: "allow"` with `updatedInput`; Cursor uses `permission: "allow"` + `updated_input`; Claude/Qoder/Devin/Droid omit `permissionDecision` and rely on documented `updatedInput` merging (Droid hook config sets `preserveRiskLevel: true`); CodeBuddy uses `modifiedInput`; Gemini/Antigravity merge replacement args without bypassing permission checks; Copilot returns `modifiedArgs` without a permission override. Codex hooks must be trusted via `/hooks` (or `--dangerously-bypass-hook-trust` in automation). Cursor/Copilot cloud agents load only repo/team hooks, not user-level hooks.
- Shameless never pushes or edits existing remote commit messages. `shameless rewrite` rewrites **local** history only (`git filter-branch`, backup refs under `refs/original/`); `github-audit --fix` edits PR/issue/comment/review/release/discussion text, not commit history.
- Webhook/Action/audit tokens are never logged; GitHub token file/command helpers are read at invocation time.

## Development

```sh
cargo test          # unit + integration tests
cargo build --release
cargo run -- --help
```

Layout: `src/rules.rs` rule database + matcher, `src/filter.rs` commit/body sanitizer, `src/scan.rs` scanner, `src/hook.rs` git hooks, `src/shim.rs` git/gh/glab interception, `src/agent_hooks.rs` native-hook protocol adapter, `src/native.rs` harness hook config install/remove, `src/agents.rs` 32-agent detection registry, `src/doctor.rs` harness config repair, `src/install.rs` install/uninstall/scripts, `src/action.rs` GitHub Actions, `src/serve.rs` webhook server, `src/mcp.rs` MCP stdio proxy.

Gap analysis: [`docs/gap-analysis.md`](docs/gap-analysis.md). Attribution research: [`docs/attribution-research.md`](docs/attribution-research.md). Changelog: [`CHANGELOG.md`](CHANGELOG.md).

Harness hook references used while building this: [Claude Code hooks](https://code.claude.com/docs/en/hooks), [Codex hooks](https://learn.chatgpt.com/docs/hooks), [Gemini CLI hooks](https://geminicli.com/docs/hooks/reference/), [Antigravity hooks](https://antigravity.google/docs/hooks/), [Cursor hooks](https://cursor.com/docs/agent/hooks), [Copilot hooks reference](https://docs.github.com/en/copilot/reference/hooks-reference), [Freebuff attribution source](https://github.com/CodebuffAI/freebuff/blob/main/common/src/tools/params/tool/run-terminal-command.ts), [Qoder hooks](https://docs.qoder.com/cli/hooks), [CodeBuddy hooks](https://www.codebuddy.ai/docs/cli/hooks), [Devin hooks](https://docs.devin.ai/cli/extensibility/hooks/overview), [Factory Droid hooks](https://docs.factory.com/harness/hooks), [Grok Build hooks](https://docs.grok.com/build/features/hooks), [Goose hooks](https://goose-docs.ai/docs/guides/context-engineering/hooks/).

## License

MIT — see [LICENSE](LICENSE).
