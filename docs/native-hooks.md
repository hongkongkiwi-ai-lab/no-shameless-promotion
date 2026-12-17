# Harness-native lifecycle hooks

`shameless install --native-hooks` installs hook entries into detected coding harnesses that support lifecycle hooks. It complements the git hooks, PATH shims, MCP proxy, and server-side webhook/Action layers.

Every native hook calls the same binary:

```sh
shameless hook pretooluse --protocol <claude|codex|gemini|antigravity|cursor|copilot|qoder|codebuddy|devin|droid>
shameless hook session-start --protocol <...>
```

The `pretooluse` adapter reads the harness's JSON payload from stdin, and does two things:

1. **Shell commands:** if `tool_input`/args contains a simple command starting with `git`, `gh`, or `glab`, it prefixes the command with `<this-binary> shim <tool>` so the transparent shim rewrites commit messages, tags, PR/issue bodies, release notes, and API payloads. Original quoting and arguments are left untouched; the shim handles them.
2. **MCP tool calls:** it sanitizes outward-facing arguments (`body`, `description`, `comment`, `notes`, `text`, `message` for commit/push tools) using the same identity/rule database as `shameless filter` and the MCP proxy.

If nothing changes, the adapter prints nothing and exits `0`, leaving the call untouched. It also preserves fenced code blocks and human co-authors.

`session-start` injects a short policy reminder into the agent's context (no attribution, co-author trailers, "Generated with" footers, or vendor/product names in commits, PRs, issues, comments, reviews, releases).

## Installed files and output shapes

| Protocol | Config file | Events / matcher | Shameless output shape |
|---|---|---|---|
| `claude` | `~/.claude/settings.json` (existing settings preserved) | `PreToolUse` matcher `Bash|mcp__.*`; `SessionStart` | `{"hookSpecificOutput":{"hookEventName":"PreToolUse","updatedInput":{...}}}` (no `permissionDecision`, so normal permission evaluation still applies); `SessionStart` adds `additionalContext` |
| `codex` | `~/.codex/hooks.json` | `PreToolUse` matcher `Bash|mcp__.*`; `SessionStart` | same as Claude plus `"permissionDecision":"allow"` (Codex requires it with `updatedInput`) |
| `gemini` | `~/.gemini/settings.json` | `BeforeTool` matcher `run_shell_command|mcp_.*`; `SessionStart` (timeout in ms) | `{"hookSpecificOutput":{"tool_input":{...}}}` (merges/overrides arguments); `SessionStart` adds `additionalContext` |
| `antigravity` | `~/.gemini/config/hooks.json`, key `"shameless"` | `PreToolUse` matcher `run_command|call_mcp_tool|mcp_.*`; `SessionStart` | `{"overwrite":{...}}` shallow merge of `CommandLine` / `Arguments` / eager MCP args; `SessionStart` uses `injectSteps` |
| `cursor` | `~/.cursor/hooks.json` | `preToolUse` matcher `Shell|MCP:.*`; `sessionStart` | `{"permission":"allow","updated_input":{...}}` (HTTP/SSE remote MCP ignores `updated_input`); `sessionStart` returns `additional_context` |
| `copilot` | `~/.copilot/hooks/shameless.json` | `preToolUse` (all tools; adapter no-ops unless bash/outward MCP); `sessionStart` | `{"modifiedArgs":{...}}` (no permission override); `sessionStart` returns `additionalContext` |
| `qoder` | `~/.qoder/settings.json` | `PreToolUse` matcher `Bash|mcp__.*`; `SessionStart` | Claude-compatible `hookSpecificOutput.updatedInput`; normal permission flow preserved |
| `codebuddy` | `~/.codebuddy/settings.json` | `PreToolUse` matcher `Bash|mcp__.*`; `SessionStart` | `hookSpecificOutput.modifiedInput` (CodeBuddy's field name) |
| `devin` | `~/.config/devin/config.json` (preserves version/theme keys) | `PreToolUse` matcher `^(exec|Bash)$|^mcp__.*`; `SessionStart` | `hookSpecificOutput.updatedInput` (merged into tool args); shell tool is `exec` |
| `droid` | `~/.factory/settings.json` (`hooks` key; existing hooks preserved) | `PreToolUse` matcher `*`; `SessionStart` | `hookSpecificOutput.updatedInput` for `Execute`/MCP; hook entry sets `preserveRiskLevel: true` |

Installer behavior:

- Detects harnesses by config directory or CLI binary (`~/.claude`, `~/.codex`, `~/.gemini`, `~/.gemini/config`/`antigravity*`, `~/.cursor`, `~/.copilot`, plus binaries).
- Merges into existing JSON settings and preserves unrelated hooks/keys; removes stale entries for the same protocol before appending, so reinstall is idempotent.
- Writes `*.shameless.bak` before modifying existing files.
- `shameless uninstall` removes only entries whose command contains `hook pretooluse --protocol <p>` / `hook session-start --protocol <p>` (and the Antigravity `"shameless"` key and the Copilot `shameless.json` file). Other settings are preserved.
- `shameless doctor` reports active native protocols under `protection.native_hooks`.

## Per-harness caveats

### Claude Code

- Hook precedence/locations match Claude Code settings (`~/.claude/settings.json`, project/local overrides, managed policy).
- `PreToolUse` `updatedInput` is nested inside `hookSpecificOutput` (top-level placement is silently ignored by current Claude Code builds).
- Omitting `permissionDecision` applies the rewritten input and runs the normal permission flow. Add it only if you intentionally want the hook to decide permission.
- On `PreToolUse` failures Claude Code proceeds unless `onFailure: "block"` is set; our hook emits nothing on clean calls and returns 0.

### Codex CLI

- Codex requires non-managed hooks to be reviewed and trusted. After install, open `/hooks` in Codex, review and trust the entries, or pass `--dangerously-bypass-hook-trust` in automation. Changed hooks require re-trust.
- `updatedInput` is only accepted together with `permissionDecision: "allow"`.
- Codex hook events: `PreToolUse` covers `Bash` and MCP/local function tools; file edits via `apply_patch` also match `Edit|Write` but are not rewritten here.
- `[features] hooks = false` disables hooks; managed `requirements.toml` policies can enforce or restrict them.

### Gemini CLI / Antigravity

- Gemini CLI (replaced by Antigravity CLI for unpaid tiers in June 2026) uses `BeforeTool` with `hookSpecificOutput.tool_input` shallow merge. Timeouts are milliseconds in `settings.json`.
- Antigravity App/CLI/IDE use `PreToolUse` and `SessionStart` from `~/.gemini/config/hooks.json` (global) or `.agents/hooks.json` (workspace). User/workspace hook execution failures are fail-open; enterprise-managed hooks are fail-closed. `overwrite` shallow-merges changed keys (`CommandLine` for `run_command`; `Arguments` for `call_mcp_tool`; top-level args for eager `mcp_*` tools).
- For `call_mcp_tool`, the adapter extracts `ToolName` and sanitizes the nested `Arguments` object.

### Cursor (Agents Window / Terminal UI)

- User hooks live in `~/.cursor/hooks.json`; project hooks in `<repo>/.cursor/hooks.json`. Cloud agents load project/team hooks but **not** user-level hooks and run command-based hooks only.
- `preToolUse` accepts `updated_input` with `permission: "allow"` (the `"ask"` value is accepted by the schema but not enforced there); for remote HTTP MCP tools, Cursor can deny but ignores `updated_input`. Local stdio MCP tools and `Shell` commands are rewritten.
- Malformed permission-hook responses block the action; our adapter emits only schema-valid JSON on changed calls and nothing on clean calls.

### GitHub Copilot CLI

- User hooks live in `~/.copilot/hooks/*.json`; repository hooks in `.github/hooks/*.json`; inline `hooks` in `~/.copilot/settings.json` or `.github/copilot/settings.json`; Claude-compatible `.claude/settings*.json` hooks are also read.
- `preToolUse` accepts `modifiedArgs` to substitute arguments; the adapter returns `modifiedArgs` without a permission override. Command `preToolUse` hooks are fail-closed on non-zero exits and exit 2 in Copilot CLI.
- Copilot cloud agents run inside an ephemeral Linux sandbox and load hooks only from `.github/hooks/*.json` in the cloned repo; user-level hooks are not available there.

### Qoder CLI

- Claude-compatible settings/hooks in `~/.qoder/settings.json` (also project `.qoder/settings.json` / `.settings.local.json`). `PreToolUse` accepts `updatedInput`; the adapter omits `permissionDecision` to keep normal permission flow. Shell tool name is `Bash`; MCP names are `mcp__<server>__<tool>`. Hooks are merged across scopes and require project trust for project files.

### CodeBuddy CLI

- Claude-compatible settings/hooks in `~/.codebuddy/settings.json`. Its PreToolUse rewrite field is **`modifiedInput`** (partial field override), not `updatedInput`; the adapter emits that shape. Shell tool names are `Bash`; MCP names are `mcp__<server>__<tool>`. Config additions require review in the `/hooks` panel in new sessions.

### Devin CLI

- Hooks live under the `"hooks"` key of `~/.config/devin/config.json` (or `.devin/hooks.v1.json` / `.claude/settings.json`). Shell tool name is `exec`; MCP tools are `mcp__<server>__<tool>`. PreToolUse `hookSpecificOutput.updatedInput` merges into tool arguments; `SessionStart` supports `additionalContext`. Devin also reads Claude-compatible hooks when `read_config_from.claude` is enabled.

### Factory Droid

- Hooks are merged into `~/.factory/settings.json` under the `"hooks"` key so existing Droid hooks in that file are preserved. (A standalone `~/.factory/hooks.json` event map replaces the same event in `settings.json`, so we avoid writing it when merging is possible.) Shell tool name is `Execute`; MCP tools appear as `mcp__<server>__<tool>` in input (regex matcher names use `<server>___<tool>`). The adapter uses `updatedInput` and the hook entry sets `preserveRiskLevel: true` so a command rewrite keeps the model's risk level. Droid's `includeCoAuthoredByDroid` toggle is repaired by `shameless doctor --fix`.

## Coverage boundaries

- **Detection**: `shameless agents [--all] [--json]` lists all 32 known agents, binaries, config paths, switches, hook protocols, and coverage. `install --native-hooks` installs every detected protocol above.
- **Aider** has no external hook system; `aider: ` commit prefix is stripped by the filter. Its attribution toggle config and hook-verification flag are fixed by `shameless doctor --fix`; the git shim covers CLI commits even when Aider passes `--no-verify`.
- **Codebuff / Freebuff** has no external lifecycle-hook system (its `cli/src/hooks` directory is React UI hooks). The default footer is `🤖 Generated with Codebuff` + `Co-Authored-By: Codebuff <noreply@codebuff.com>`, and only an agent-definition `suppressCommitAttribution` flag disables it for sponsored-proposal runs. The filter/shim/webhook/Action layers strip it.
- **Amp** documents no tool-execution hook system; config + shims + filters cover it.
- **OpenCode** exposes plugin hooks (`tool.execute.before`) rather than a JSON hook file; its outputs are covered by shims, filters, webhook, and Action.
- **Grok Build** has JSON hooks under `~/.grok/hooks/*.json` and `~/.grok/config.toml` layers, but its documented Terminal UI hook contract only allows/denies (uploads/rewrites are not documented); it also reads Claude-compatible settings hooks. Shims + filters remain the enforcement layer.
- **OpenCode** exposes plugin hooks (`tool.execute.before`), but upstream reports that arg mutations are not reliably propagated; `doctor --fix` sets `includeCoAuthoredBy: false` in `opencode.json`, and shims/filters remain primary.
- **Goose** follows Open Plugins hooks; `PreToolUse` can block but does not document argument rewriting.
- **Cline** has SDK hooks; no local config hook installer yet. Its trailer is covered by rules.
- **Repo/cloud hooks**: Copilot cloud and Cursor cloud read project hook files, not user files. A repo-level hook still needs the shameless binary present in the agent's environment; without it, server-side webhook/Action enforcement is the backstop.
- **Managed/enterprise restrictions**: managed settings can disable or lock hooks (`allowManagedHooksOnly`, `disableAllHooks`, strict plugin-only customization). Shameless respects those boundaries and reports what it cannot override.

## References

- [Claude Code hooks reference](https://code.claude.com/docs/en/hooks)
- [Codex hooks](https://learn.chatgpt.com/docs/hooks)
- [Gemini CLI hooks reference](https://geminicli.com/docs/hooks/reference/)
- [Antigravity hooks](https://antigravity.google/docs/hooks/)
- [Cursor hooks](https://cursor.com/docs/agent/hooks)
- [GitHub Copilot hooks reference](https://docs.github.com/en/copilot/reference/hooks-reference)
- [Freebuff attribution source](https://github.com/CodebuffAI/freebuff/blob/main/common/src/tools/params/tool/run-terminal-command.ts)
- [Qoder hooks](https://docs.qoder.com/cli/hooks)
- [CodeBuddy hooks](https://www.codebuddy.ai/docs/cli/hooks)
- [Devin hooks](https://docs.devin.ai/cli/extensibility/hooks/overview)
- [Factory Droid hooks](https://docs.factory.com/harness/hooks)
- [Grok Build hooks](https://docs.grok.com/build/features/hooks)
- [Goose hooks](https://goose-docs.ai/docs/guides/context-engineering/hooks/)
