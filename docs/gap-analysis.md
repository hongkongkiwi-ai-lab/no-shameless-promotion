# Gap Analysis — Agent, Hook, and Attribution Coverage

Audit date: 2026-12-17. Scope: all locally installed coding agents plus documented major harnesses, hook systems, attribution strings, and interception surfaces.

## Coverage matrix

| Agent | Detection | Attribution behavior / switch | Native hook helper | Other helpers |
|---|---|---|---|---|
| Claude Code | `claude`, `~/.claude` | `attribution: false` or `attribution.commit/pr: ""`; legacy `includeCoAuthoredBy`; project/local scopes can override user | `claude` protocol (`~/.claude/settings.json`, nested `hookSpecificOutput.updatedInput`) | `doctor --fix`, git hooks, shims, filters, webhook/Action |
| OpenAI Codex CLI | `codex`, `~/.codex` | No local switch — backend workspace policy `commit_attribution_enabled` | `codex` protocol (`~/.codex/hooks.json`; `permissionDecision: "allow"` + `updatedInput`; trust via `/hooks`) | git hooks, shims, filters, webhook/Action |
| Gemini CLI | `gemini`, `~/.gemini` | No vendor commit trailer found | `gemini` protocol (`~/.gemini/settings.json`, `BeforeTool` + `tool_input` merge, ms timeout) | git hooks, shims, filters, webhook/Action |
| Google Antigravity | `agy`, `~/.gemini/antigravity*`, `~/.gemini/config` | No vendor commit trailer found (feature request open) | `antigravity` protocol (`~/.gemini/config/hooks.json`, `PreToolUse` shallow `overwrite`, `SessionStart.injectSteps`) | git hooks, shims, filters, webhook/Action |
| Cursor | `cursor`/`cursor-agent`, `~/.cursor` | GUI Settings → Git & PRs → Attribution; enterprise admin override | `cursor` protocol (`~/.cursor/hooks.json`, `preToolUse` `updated_input`; cloud uses project hooks only) | git hooks, shims, filters, webhook/Action |
| GitHub Copilot CLI | `copilot`, `~/.copilot` | `includeCoAuthoredBy: false` (repo `.github/copilot/settings.json` wins) | `copilot` protocol (`~/.copilot/hooks/shameless.json`, `modifiedArgs`) | `doctor --fix`, git hooks, shims, filters, webhook/Action |
| Qoder CLI | `qoder`, `~/.qoder` | None documented | `qoder` protocol (`~/.qoder/settings.json`, Claude-compatible `updatedInput`) | git hooks, shims, filters, webhook/Action |
| CodeBuddy CLI | `codebuddy`, `~/.codebuddy` | None documented | `codebuddy` protocol (`~/.codebuddy/settings.json`, `modifiedInput` rewrite field) | git hooks, shims, filters, webhook/Action |
| Devin CLI / Cloud | `devin`, `~/.config/devin` | Cloud commits as its own bot account; local CLI no attribution switch | `devin` protocol (`~/.config/devin/config.json`; shell tool `exec`; `updatedInput`) | git hooks, shims, filters, webhook/Action |
| Factory Droid | `droid`, `~/.factory` | `includeCoAuthoredByDroid: false` in `~/.factory/settings.json` | `droid` protocol (`~/.factory/settings.json` merged `hooks` key; shell tool `Execute`; `updatedInput` + `preserveRiskLevel: true`) | `doctor --fix`, git hooks, shims, filters, webhook/Action |
| Amp | `amp`, `~/.config/amp` | `amp.git.commit.ampThread.enabled:false`, `amp.git.commit.coauthor.enabled:false` | None documented | `doctor --fix`, git hooks, shims, filters, webhook/Action |
| Aider | `aider`, `.aider.conf.yml` | `attribute-*: false`, `git-commit-verify: true` (default passes `--no-verify`) | None (no external hook system) | `doctor --fix`, git shim (covers `--no-verify`), pre-push guard, prefix stripping |
| Codebuff / Freebuff | `freebuff`/`codebuff`, `~/.config/freebuff`, `~/.config/manicode/codebuff` | No user switch; agent-definition `suppressCommitAttribution` only for sponsored runs | None (no external lifecycle-hook system) | git hooks, shims, filters (Codebuff/Freebuff exact strings), webhook/Action |
| Grok Build | `grok`, `~/.grok` | None documented | Not installed: Terminal UI hook docs only support allow/deny, no arg rewrite; reads Claude compat hooks | shims, git hooks, filters, webhook/Action |
| OpenCode | `opencode`, `~/.config/opencode`, `~/.opencode` | `includeCoAuthoredBy: false` in `opencode.json` | Not installed: plugin `tool.execute.before` exists, but upstream reports arg mutations not reliably propagated | `doctor --fix`, shims, git hooks, filters, webhook/Action |
| Goose | `goose`, `~/.config/goose` | None documented | Not installed: Open Plugins hooks can block but do not document argument rewrite | shims, git hooks, filters, webhook/Action |
| Cline | `cline`, `~/.cline`, `~/.config/cline` | None documented; trailer `Co-Authored-By: Cline <noreply@cline.bot>` | Not installed (SDK hooks exist) | shims, git hooks, filters, webhook/Action |
| Windsurf / Codeium, Kimi, Qwen, ZCode/Z.ai, Muse, Paseo, Hermes, Kiro, Zed, Warp, Junie, Tabnine, Qodo, Replit, Command Code | Registry paths/binaries | None documented for most; Replit bot/trailer patterns | Detection only unless listed above | shims, git hooks, filters, webhook/Action |
| Cloud agents (Copilot coding agent, Jules, Devin cloud, Cursor cloud, Codex cloud) | Not local | Bot/agent accounts, `Agent-Logs-Url`, Jules authorship settings | Not applicable locally | webhook server + GitHub Action; rule DB (`google-labs-jules`, bots) |

## Hook and interception inventory

| Layer | Covered surfaces | Gaps / notes |
|---|---|---|
| Git hooks | `commit-msg`, `pre-push`, chain wrappers for all standard local/server hook names, stdin teeing; repo-local `install --repo` chains/restores existing hooks and respects local `core.hooksPath` (Husky/lefthook); pre-push scans messages, tags, identities (`check_identities`), and branch prefixes (`branch_names`); `rewrite` cleans existing local history with backups | `git push --no-verify` bypasses pre-push (remote layers backstop). |
| Git shim | `commit`, `commit-tree`, `merge`, `tag` message cleanup (`-m`, `-F` including stdin and `-C <dir>` relative files, `--message/--file/--trailer`, combined short flags, optional `--no-verify` stripping, `--amend --no-edit`, `-C`/`--reuse-message` with author/date preservation) | `-c`/`--reedit-message` relies on editor + commit-msg hook; pre-push/Action catch residual trailers. |
| `gh` shim | PR/issue/review/merge bodies and body-files (incl. stdin), release notes/files, gist `--desc`, repo `--description`, `gh api` `-f/-F/--field/--raw-field` body/description/comment/notes plus JSON containers (`variables`/`input`/`payload`) and `--input` JSON (incl. stdin) | `--fill` bodies derived from old tainted commits rely on commit cleanup/webhook. |
| `glab` shim | MR/issue description/body, notes/comments, `glab api` fields/input | No server-side GitLab webhook service. |
| Native harness hooks | 10 protocols: claude, codex, gemini, antigravity, cursor, copilot, qoder, codebuddy, devin, droid. Shell rewrite to shim prefix + MCP arg sanitize + SessionStart policy reminder | Opt-in (`install --native-hooks`); Codex requires `/hooks` trust; Cursor/Copilot cloud agents only load project/team hooks; repo hooks need binary in sandbox. Grok/Goose/OpenCode/Cline/Aider have no reliable rewrite hook. |
| MCP proxy | Stdio proxy sanitizes `tools/call` args for outward/commit tools | Remote HTTP MCP unwrapped; webhook/native hooks cover. |
| GitHub/GitLab webhook server | GitHub PR/issue body+title, issue comment, PR review comment, PR review (PUT), commit comment, release body+name, Discussions + comments (GraphQL); GitLab MR/issue description+title and MR/issue notes; GitHub HMAC-SHA256 / GitLab token verification | GitHub Discussions GraphQL requires discussions scope; GitLab commit-note updates not covered. Tokens required; token file/command helpers supported for GitHub App installation tokens. |
| GitHub Action | `push` (payload + Compare API), PR/target (body/title + commits via API/git + branch check), issues (body/title), issue comments, reviews (PUT), review comments, commit comments, releases, Discussions (GraphQL); body/title auto-fix + commit/identity checks | Commit messages cannot be rewritten server-side without force-push; fails check instead. |

## Attribution pattern coverage

Confirmed/covered default attribution:

- Claude Code: `Co-Authored-By: Claude ... <noreply@anthropic.com>`, `🤖 Generated with [Claude Code](https://claude.com/claude-code)`.
- Codex CLI: `Co-authored-by: Codex <noreply@openai.com>`, `Generated with [Codex](https://openai.com/codex/)`; backend policy gated.
- Copilot CLI: `Co-authored-by: Copilot <175728472+Copilot@users.noreply.github.com>`, `copilot@github.com`; cloud bot author/`Agent-Logs-Url`.
- Cursor: `Made-with: Cursor`, `Made with Cursor`.
- Amp: `Amp-Thread-ID: <url>`, `Co-authored-by: Amp <amp@ampcode.com>`.
- Aider: `Co-authored-by: aider (<model>) <aider@aider.chat>`, `aider@aider.chat`/`noreply@aider.chat`, subject prefix `aider: `.
- Codebuff / Freebuff: `🤖 Generated with Codebuff`, `Generated with Freebuff`, `Co-Authored-By: Codebuff <noreply@codebuff.com>`, `codebuff-team`, Freebuff repo URL line `Generated with: github.com/.../<...codebuff...>@sha`.
- Cline: `Co-Authored-By: Cline <noreply@cline.bot>`.
- Jules: `google-labs-jules[bot]`, `Google Labs Jules`, `Jules`.
- Replit: `Replit-Commit-Author: Agent|Assistant`, `Replit-Commit-Session-Id`, `Replit-Commit-*` metadata.
- OrbisAI: `Automated security fix generated by OrbisAI Security`.
- EntireIO metadata trailers (`Entire-Metadata`, `Entire-Strategy`, `Entire-Session`, `Entire-Checkpoint`, etc.).
- Known bot GitHub noreply identities (Claude/Anthropic, Copilot variants, Cursor, Codex/ChatGPT connector, Gemini Code Assist, Amazon Q Developer, Devin, Cline, Continue, Sourcegraph Cody, JetBrains AI, CodeRabbit, CodiumAI PR-Agent, Codebuff/Freebuff).
- Additional future-proof vendor aliases: Antigravity-Manager, Z.ai/ZCode/Zhipu/GLM, Trae, Sweep AI, CodeGeeX, Supermaven, PearAI, OpenClaw, Bito, Phind, GitKraken AI, Grok/xAI, Kimi/Moonshot, OpenHands, Qwen.
- Statement/footer verbs: generated/written/created/made/authored/built/powered/crafted/produced/assisted/co-authored/suggested/maintained/reviewed/developed/coded/edited/refactored/automated/optimized/scaffolded/drafted/prepared + with/by/using/via; AI disclosure lines.

Intentionally not stripped by default: model names (GPT-4/5, Llama, Mistral, DeepSeek, etc.) and bare tool names in normal prose. Default mode matches attribution constructs; `mode = "aggressive"` opts into line removal on any known vendor token. Fenced code blocks are never rewritten.

## Audit rounds (2026-12-17)

1. **Inventory & external datasets** — scanned installed agents/binaries/configs; pulled chaoss/disclosure, agent-blame, loupe, git-attribution lists; found Codebuff/Freebuff/Qoder/CodeBuddy/Devin/Droid/Grok hook surfaces and Droid/OpenCode attribution switches.
2. **Native hook expansion** — added Qoder, CodeBuddy, Devin, Factory Droid protocols and installers/removal/doctor status; verified schemas against each vendor's docs.
3. **Rule DB gap closure** — Codebuff/Freebuff, Jules bot, Replit/Entire trailers, OrbisAI, Aider prefix, new brands, noreply bot identities, footer verbs/tags.
4. **Shim/hook correctness** — fixed `git -C <dir> -F <relative>` resolution; added annotated tag cleanup, tag pre-push scanning, wrapper coverage for all standard hooks, stdin teeing, shell-script syntax tests.
5. **Webhook/Action coverage** — added review/review-comment/commit-comment handling (PUT for reviews), signed-real-PATCH integration test; Action identity scanning.
6. **Identity detection** — scans commit author/committer identities (known AI bot noreply emails + `[bot]` names) in `scan --commits`, pre-push, and Action push/PR commit paths.
7. **Robustness/security** — fixed UTF-8 corruption in JSONC stripping, added Orbis AC prefilter needle, fixed native cleanup protocol list, audited production `unwrap`/panics, quoting tests.
8. **Tests/flakiness** — fixed fake-server nonblocking stream flake and ephemeral-port races (`--port 0`, bound listeners); added 72 unit + 23 integration tests.
9. **Detection/installers** — added `shameless agents` registry (32 agents) and doctor auto-append of every detected agent; `install --native-hooks` covers all 10 hook-capable protocols; validated Docker Action image with Apple Container (`container build` + `container run`).
10. **Final validation** — fmt, clippy, full tests on nightly and stable, release build, gap docs/README refresh, commit and push to `hongkongkiwi-ai-lab/no-shameless-promotion`.

## Follow-up implementation (feature review follow-ups)

Resolved after the feature review:

- **Repo-local hooks**: `shameless install --repo` / `uninstall --repo` resolve `git rev-parse --git-path hooks`, preserve existing hooks under `.shameless-prev/`, chain them, and restore on uninstall (works with Husky/lefthook `core.hooksPath`).
- **Per-repo config layering**: `.shameless.toml` at repo root (or nearest ancestor) layers over user config; scalar overrides, lists append.
- **History cleanup**: `shameless rewrite [--range R|--all] [--dry-run]` rewrites existing local commit messages via `git filter-branch --msg-filter` with `refs/original/` backups.
- **Existing GitHub cleanup**: `shameless github-audit --repo OWNER/NAME [--fix] [--dry-run]` scans/fixes existing PRs, issues, comments, PR reviews, review comments, releases, Discussions + comments.
- **Titles & branch names**: PR/issue/discussion titles normalized in shim/Action/webhook/audit; AI-agent branch prefixes checked by pre-push/Action (`branch_names = warn|block|off`); `scan --branch`, `scan --title`.
- **GitHub Discussions**: webhook/Action/audit GraphQL `updateDiscussion` / `updateDiscussionComment`.
- **GitHub App-friendly auth**: `SHAMELESS_GITHUB_TOKEN_FILE` / `SHAMELESS_GITHUB_TOKEN_CMD` token helpers (e.g. installation-token script) used by Action, serve, audit.
- **GitLab server parity**: `serve` auto-detects GitLab webhook headers (`X-Gitlab-Event` + `X-Gitlab-Token`) and updates MR/issue descriptions/titles and notes with `SHAMELESS_GITLAB_TOKEN`/`GITLAB_TOKEN`.
- **GraphQL variables**: `gh api` `variables`/`input`/`payload` JSON sanitized via `-f/-F/--field`.
- **Git reuse/amend**: shim sanitizes `--amend --no-edit` and `-C`/`--reuse-message` (preserving author/date for `-C`).
- **Identity/branch policy controls**: `check_identities` and `branch_names` config modes (`block|warn|off`).
- **Deployment examples**: Docker Compose webhook, systemd unit, sample `.shameless.toml`; CI runs clippy.
- **Prebuilt rollout**: `v0.1.0` tag/release and example workflows pinned to it; local machine installed via `doctor --fix` + `install --native-hooks`.

## Attribution research pass (2026-12)

- Added research notes and sources in [`docs/attribution-research.md`](attribution-research.md), covering public detector tables (gitstats, vibe-security-radar, alden, TrustLedger, etc.) and vendor docs/issues.
- Expanded brands/emails/domains/model-name matching for Claude/Codex/Copilot/Cursor/Devin/Gemini/Jules/Qoder/CodeBuddy/Droid/Qwen/Kimi/Grok/OpenCode/OpenHands/Windsurf/Warp/Lovable/Bolt/v0/Replit/Cline/Roo/Kilo/Mistral Vibe/Pi/IBM Bob/OpenWork/Blackbox/CodeGPT/GitLab Duo/Rovo/Cosine/Aether/Abacus/Same/Traycer/Zencoder/ForgeCode/Fine/Leap/Letta/Mentat/Plandex/Mux/Tink/Kiro plus review bots.
- Added hidden/obfuscation handling: zero-width/bidi/tag stripping, Unicode dash normalization, hidden HTML comment markers (`START/END COPILOT CODING AGENT`, CodeRabbit auto-generated comments, greptile_comment, Graphite, walkthrough/tips markers), agent run/session links, anonymous AI disclosures, model-name attribution footers, Claude session trailers, flexible prepositions/adverbs/verbs in footer detection, generic unknown AI bot login fallback with non-AI bot exclusion.
- Added custom attribution tags/config: `extra_trailer_keys`, `extra_emails`, `extra_branch_prefixes` (alongside existing `extra_brands`, `extra_domains`, `extra_patterns`, `ignore_patterns`).
- Added per-repo toggles in `.shameless.toml`: `enabled`, `commit_msg`, `shims`, plus existing mode/pre_push/branch_names/check_identities/strip_no_verify/custom lists.
- Added optional local LLM second stage with OpenAI-compatible, Anthropic-compatible, and Gemini-compatible request/response adapters, structured JSON verdicts, suggest/remove modes, confidence threshold, line validation, caching, timeout and fail-open; integrated into `filter --llm`, `scan --llm`, commit-msg hook (opt-in targets), webhook server, and Action. Fenced code/human trailers are skipped; regex remains primary.
- Added tests for expanded patterns, hidden markers, zero-width obfuscation, custom tags/emails/branch prefixes, per-repo toggles, and all three LLM providers (mock server) plus fail-open.

## Remaining known limitations

- No native argument-rewrite hooks for Grok Build (docs allow/deny only), Goose (block-only), OpenCode (upstream arg-mutation bug; config switch + shims cover), Cline (SDK hooks only), Aider (no hook system), Codebuff/Freebuff (no hook system). Shims/filters/server layers cover their outputs.
- Cursor/Copilot cloud agents only load project/team hooks; repository hook files require the shameless binary in the agent sandbox (Action/webhook backstop).
- Remote HTTP/SSE MCP tools are not sanitized by the local stdio MCP proxy; native hooks cover local Cursor/Copilot/etc where supported; webhook/Action cover server-side.
- GitHub squash/merge commit messages generated server-side cannot be edited post-hoc; titles/body are cleaned and commit checks fail on residual trailers.
- `git commit -c`/`--reedit-message` relies on editor + commit-msg hook; `--amend --no-edit` and `-C`/`--reuse-message` are handled.
- GitLab commit-note updates, GitLab CI Action parity, and Bitbucket/Gitea webhooks are not implemented (GitLab webhook covers MR/issue/notes).
- GitHub Discussions GraphQL requires a token with Discussions write scope; audit reports/skips when unavailable.
- Author/committer identity findings are detected and policy-controlled, not rewritten (history rewrite/force-push deliberately out of scope).
- Windows PowerShell/cmd hook quoting/execution are not tested on this macOS audit host; CI runs Linux tests.
- Native hook schemas for niche harnesses (Qoder/CodeBuddy/Devin/Droid) are fixture-validated and docs-validated, not live-tested against every vendor CLI version.
