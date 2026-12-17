use crate::util;
use serde::Serialize;
use std::path::PathBuf;

#[derive(Debug, Clone)]
struct AgentSpec {
    id: &'static str,
    name: &'static str,
    binaries: &'static [&'static str],
    home_paths: &'static [&'static str],
    config_switch: &'static str,
    hook_protocol: Option<&'static str>,
    coverage: &'static str,
    notes: &'static str,
}

#[derive(Debug, Clone, Serialize)]
pub struct AgentStatus {
    pub id: String,
    pub name: String,
    pub detected: bool,
    pub binaries: Vec<String>,
    pub paths: Vec<String>,
    pub config_switch: String,
    pub native_hooks: Option<String>,
    pub coverage: String,
    pub notes: String,
}

const AGENTS: &[AgentSpec] = &[
    AgentSpec {
        id: "claude",
        name: "Claude Code",
        binaries: &["claude"],
        home_paths: &[".claude"],
        config_switch: "settings.json attribution:false / attribution.commit|pr, legacy includeCoAuthoredBy",
        hook_protocol: Some("claude"),
        coverage: "doctor --fix + git hooks + PATH shims + native hooks + webhook/Action",
        notes: "attribution can be hidden in settings; project/local scopes override user.",
    },
    AgentSpec {
        id: "codex",
        name: "OpenAI Codex CLI",
        binaries: &["codex"],
        home_paths: &[".codex"],
        config_switch: "none local — workspace/account policy from backend (commit_attribution_enabled)",
        hook_protocol: Some("codex"),
        coverage: "git hooks + PATH shims + native hooks (trust via /hooks) + webhook/Action",
        notes: "current binary injects Co-authored-by/Generated with attribution and gates it on backend policy.",
    },
    AgentSpec {
        id: "gemini",
        name: "Gemini CLI",
        binaries: &["gemini"],
        home_paths: &[".gemini"],
        config_switch: "none needed — no vendor commit trailer found",
        hook_protocol: Some("gemini"),
        coverage: "git hooks + PATH shims + native hooks + filters + webhook/Action",
        notes: "replaced by Antigravity CLI for unpaid tiers; still supported.",
    },
    AgentSpec {
        id: "antigravity",
        name: "Google Antigravity",
        binaries: &["agy"],
        home_paths: &[
            ".gemini/antigravity",
            ".gemini/antigravity-cli",
            ".gemini/antigravity-ide",
            ".gemini/config",
        ],
        config_switch: "none documented — no vendor commit trailer found",
        hook_protocol: Some("antigravity"),
        coverage: "git hooks + PATH shims + native hooks (App/CLI/IDE) + filters + webhook/Action",
        notes: "PreToolUse overwrite + SessionStart injectSteps; user/workspace hook failures fail-open.",
    },
    AgentSpec {
        id: "cursor",
        name: "Cursor",
        binaries: &["cursor", "cursor-agent"],
        home_paths: &[".cursor", "Library/Application Support/Cursor"],
        config_switch: "GUI: Settings → Git & PRs → Attribution (older: Agent → Attribution); enterprise admin override",
        hook_protocol: Some("cursor"),
        coverage: "native hooks + git hooks + PATH shims + filters + webhook/Action",
        notes: "Made-with: Cursor / Made with Cursor default; cloud agents use project hooks only.",
    },
    AgentSpec {
        id: "copilot",
        name: "GitHub Copilot CLI",
        binaries: &["copilot", "github-copilot"],
        home_paths: &[".copilot"],
        config_switch: "includeCoAuthoredBy:false in ~/.copilot/settings.json (repo settings win)",
        hook_protocol: Some("copilot"),
        coverage: "doctor --fix + native hooks + git hooks + PATH shims + webhook/Action",
        notes: "Copilot coding agent commits as a bot account (Agent-Logs-Url); server-side only.",
    },
    AgentSpec {
        id: "amp",
        name: "Amp (Sourcegraph)",
        binaries: &["amp"],
        home_paths: &[".config/amp"],
        config_switch: "amp.git.commit.ampThread.enabled:false + amp.git.commit.coauthor.enabled:false (or AMP_DISABLE_AMP_THREAD_TRAILER=1 for thread)",
        hook_protocol: None,
        coverage: "doctor --fix + git hooks + PATH shims + filters + webhook/Action",
        notes: "Amp-Thread-ID and Co-authored-by: Amp rules.",
    },
    AgentSpec {
        id: "aider",
        name: "Aider",
        binaries: &["aider"],
        home_paths: &[".aider.conf.yml", ".config/aider"],
        config_switch: "attribute-*: false flags/config; set git-commit-verify: true (default passes --no-verify)",
        hook_protocol: None,
        coverage: "doctor --fix + git shim (covers --no-verify) + pre-push guard + filters",
        notes: "Co-authored-by: aider (<model>) <aider@aider.chat>; also may prefix subject with aider:.",
    },
    AgentSpec {
        id: "codebuff",
        name: "Codebuff / Freebuff",
        binaries: &["freebuff", "codebuff"],
        home_paths: &[".config/freebuff", ".config/manicode/codebuff", ".config/manicode/freebuff"],
        config_switch: "none user-facing — agent-definition suppressCommitAttribution for sponsored runs only",
        hook_protocol: None,
        coverage: "git hooks + PATH shims + filters + webhook/Action",
        notes: "Default footer: 🤖 Generated with Codebuff + Co-Authored-By: Codebuff <noreply@codebuff.com>; Generated with Freebuff variant; no external lifecycle-hook system.",
    },
    AgentSpec {
        id: "qoder",
        name: "Qoder CLI",
        binaries: &["qoder"],
        home_paths: &[".qoder"],
        config_switch: "none documented for attribution",
        hook_protocol: Some("qoder"),
        coverage: "native hooks + git hooks + PATH shims + filters + webhook/Action",
        notes: "Claude-compatible settings/hooks in ~/.qoder/settings.json; PreToolUse updatedInput.",
    },
    AgentSpec {
        id: "codebuddy",
        name: "CodeBuddy CLI",
        binaries: &["codebuddy"],
        home_paths: &[".codebuddy"],
        config_switch: "none documented for attribution",
        hook_protocol: Some("codebuddy"),
        coverage: "native hooks + git hooks + PATH shims + filters + webhook/Action",
        notes: "Claude-compatible hooks in ~/.codebuddy/settings.json; rewrite field is modifiedInput.",
    },
    AgentSpec {
        id: "devin",
        name: "Devin CLI (local)",
        binaries: &["devin"],
        home_paths: &[".config/devin", ".devin"],
        config_switch: "cloud agent uses bot account; local CLI has no attribution switch",
        hook_protocol: Some("devin"),
        coverage: "native hooks + git hooks + PATH shims + filters + webhook/Action",
        notes: "Hooks in ~/.config/devin/config.json (or .devin/hooks.v1.json); shell tool is exec; updatedInput rewrite supported.",
    },
    AgentSpec {
        id: "droid",
        name: "Factory Droid",
        binaries: &["droid"],
        home_paths: &[".factory"],
        config_switch: "includeCoAuthoredByDroid:false in ~/.factory/settings.json",
        hook_protocol: Some("droid"),
        coverage: "doctor --fix + native hooks + git hooks + PATH shims + filters + webhook/Action",
        notes: "Hooks merged into ~/.factory/settings.json; shell tool Execute; preserveRiskLevel set for rewrites.",
    },
    AgentSpec {
        id: "grok",
        name: "Grok Build",
        binaries: &["grok"],
        home_paths: &[".grok"],
        config_switch: "none documented for attribution",
        hook_protocol: None,
        coverage: "PATH shims + git hooks + filters + webhook/Action",
        notes: "Terminal UI hooks (~/.grok/hooks) are documented as allow/deny only (no arg rewrite); reads Claude compat hooks; shims/filters enforce.",
    },
    AgentSpec {
        id: "opencode",
        name: "OpenCode",
        binaries: &["opencode"],
        home_paths: &[".config/opencode", ".opencode"],
        config_switch: "includeCoAuthoredBy:false in opencode.json",
        hook_protocol: None,
        coverage: "doctor --fix + PATH shims + git hooks + filters + webhook/Action",
        notes: "Plugin hooks exist (tool.execute.before), but upstream reports arg mutations not reliably propagated; shims/filters are primary.",
    },
    AgentSpec {
        id: "goose",
        name: "Goose",
        binaries: &["goose"],
        home_paths: &[".config/goose", ".agents/plugins"],
        config_switch: "none documented for attribution",
        hook_protocol: None,
        coverage: "PATH shims + git hooks + filters + webhook/Action",
        notes: "Lifecycle hooks via Open Plugins; PreToolUse can block but does not document argument rewriting.",
    },
    AgentSpec {
        id: "cline",
        name: "Cline",
        binaries: &["cline"],
        home_paths: &[".cline", ".config/cline"],
        config_switch: "none documented for attribution",
        hook_protocol: None,
        coverage: "PATH shims + git hooks + filters + webhook/Action",
        notes: "Known trailer: Co-Authored-By: Cline <noreply@cline.bot>; SDK hooks exist.",
    },
    AgentSpec {
        id: "windsurf",
        name: "Windsurf / Codeium",
        binaries: &["windsurf", "windsurf-ai"],
        home_paths: &[".windsurf", ".codeium", "Library/Application Support/Windsurf"],
        config_switch: "none documented for attribution",
        hook_protocol: None,
        coverage: "PATH shims + git hooks + filters + webhook/Action",
        notes: "noreply@windsurf.com/trailer rules.",
    },
    AgentSpec {
        id: "kimi",
        name: "Kimi / Kimi Code",
        binaries: &["kimi", "kimi-cli"],
        home_paths: &[".kimi", ".config/kimi"],
        config_switch: "none documented for attribution",
        hook_protocol: None,
        coverage: "PATH shims + git hooks + filters + webhook/Action",
        notes: "Legacy kimi-cli reports it is unmaintained; Kimi Code replacement detected by binary.",
    },
    AgentSpec {
        id: "qwen",
        name: "Qwen Code",
        binaries: &["qwen", "qwen-code"],
        home_paths: &[".qwen", ".config/qwen"],
        config_switch: "none documented for attribution",
        hook_protocol: None,
        coverage: "PATH shims + git hooks + filters + webhook/Action",
        notes: "Trailer/footer rules for Qwen/Qwen Code.",
    },
    AgentSpec {
        id: "zcode",
        name: "ZCode / Z.ai",
        binaries: &["zcode"],
        home_paths: &[".zcode", ".config/zcode"],
        config_switch: "none documented for attribution",
        hook_protocol: None,
        coverage: "PATH shims + git hooks + filters + webhook/Action",
        notes: "Rules cover ZCode/Z.ai/Zhipu/GLM identities.",
    },
    AgentSpec {
        id: "muse",
        name: "Muse",
        binaries: &["muse"],
        home_paths: &[".muse", ".config/muse"],
        config_switch: "none documented for attribution",
        hook_protocol: None,
        coverage: "PATH shims + git hooks + filters + webhook/Action",
        notes: "Muse CLI detected; attribution filtered if present.",
    },
    AgentSpec {
        id: "paseo",
        name: "Paseo",
        binaries: &["paseo"],
        home_paths: &[".paseo", ".config/paseo"],
        config_switch: "none documented for attribution",
        hook_protocol: None,
        coverage: "PATH shims + git hooks + filters + webhook/Action",
        notes: "",
    },
    AgentSpec {
        id: "hermes",
        name: "Hermes",
        binaries: &["hermes", "hermes-agent"],
        home_paths: &[".hermes", ".config/hermes"],
        config_switch: "none documented for attribution",
        hook_protocol: None,
        coverage: "PATH shims + git hooks + filters + webhook/Action",
        notes: "",
    },
    AgentSpec {
        id: "kiro",
        name: "Kiro",
        binaries: &["kiro"],
        home_paths: &[".kiro", ".config/kiro"],
        config_switch: "none documented for attribution",
        hook_protocol: None,
        coverage: "PATH shims + git hooks + filters + webhook/Action",
        notes: "",
    },
    AgentSpec {
        id: "zed",
        name: "Zed AI",
        binaries: &["zed"],
        home_paths: &[".zed", ".config/zed"],
        config_switch: "none documented for local attribution",
        hook_protocol: None,
        coverage: "PATH shims + git hooks + filters + webhook/Action",
        notes: "Rules cover Zed Agent/Zed AI.",
    },
    AgentSpec {
        id: "warp",
        name: "Warp",
        binaries: &["warp", "warp-cli"],
        home_paths: &[".warp", ".config/warp"],
        config_switch: "none documented for attribution",
        hook_protocol: None,
        coverage: "PATH shims + git hooks + filters + webhook/Action",
        notes: "",
    },
    AgentSpec {
        id: "junie",
        name: "JetBrains Junie / AI",
        binaries: &["junie"],
        home_paths: &[".junie"],
        config_switch: "none documented for attribution",
        hook_protocol: None,
        coverage: "PATH shims + git hooks + filters + webhook/Action",
        notes: "Rules cover Junie and JetBrains AI bot identities.",
    },
    AgentSpec {
        id: "tabnine",
        name: "Tabnine",
        binaries: &["tabnine"],
        home_paths: &[".tabnine"],
        config_switch: "none documented for attribution",
        hook_protocol: None,
        coverage: "filters + webhook/Action",
        notes: "",
    },
    AgentSpec {
        id: "qodo",
        name: "Qodo / Codium",
        binaries: &["qodo"],
        home_paths: &[".qodo"],
        config_switch: "none documented for attribution",
        hook_protocol: None,
        coverage: "filters + webhook/Action",
        notes: "PR-Agent / CodiumAI PR-Agent rules.",
    },
    AgentSpec {
        id: "replit",
        name: "Replit Agent",
        binaries: &["replit"],
        home_paths: &[".config/replit"],
        config_switch: "cloud — no local attribution switch",
        hook_protocol: None,
        coverage: "filters + webhook/Action",
        notes: "Replit-Commit-Author/Session-Id trailers and Replit attribution patterns.",
    },
    AgentSpec {
        id: "commandcode",
        name: "Command Code",
        binaries: &["commandcode"],
        home_paths: &[".commandcode"],
        config_switch: "none documented for attribution",
        hook_protocol: None,
        coverage: "PATH shims + git hooks + filters + webhook/Action",
        notes: "",
    },
];

fn find_binary(name: &str) -> Option<PathBuf> {
    let p = util::find_real_tool(name)?;
    Some(p)
}

fn status_for(spec: &AgentSpec) -> AgentStatus {
    let home = util::home_dir();
    let mut binaries = Vec::new();
    for b in spec.binaries {
        if let Some(p) = find_binary(b) {
            binaries.push(p.display().to_string());
        }
    }
    let mut paths = Vec::new();
    for rel in spec.home_paths {
        let p = home.join(rel);
        if p.exists() {
            paths.push(p.display().to_string());
        }
    }
    AgentStatus {
        id: spec.id.to_string(),
        name: spec.name.to_string(),
        detected: !binaries.is_empty() || !paths.is_empty(),
        binaries,
        paths,
        config_switch: spec.config_switch.to_string(),
        native_hooks: spec.hook_protocol.map(|s| s.to_string()),
        coverage: spec.coverage.to_string(),
        notes: spec.notes.to_string(),
    }
}

pub fn all_statuses() -> Vec<AgentStatus> {
    AGENTS.iter().map(status_for).collect()
}

pub fn detected_statuses() -> Vec<AgentStatus> {
    all_statuses().into_iter().filter(|s| s.detected).collect()
}

pub fn known_ids() -> Vec<&'static str> {
    AGENTS.iter().map(|s| s.id).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_agents_are_unique() {
        let mut ids: Vec<&str> = AGENTS.iter().map(|a| a.id).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), AGENTS.len());
        assert!(AGENTS.iter().any(|a| a.id == "claude"));
        assert!(AGENTS.iter().any(|a| a.id == "qoder"));
    }
}
