use crate::util;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Master switch for automatic interception (hooks, shims, native hooks, Action).
    pub enabled: bool,
    /// "clean" (default) or "off" for the commit-msg hook.
    pub commit_msg: String,
    /// Enable PATH shim rewriting (git/gh/glab).
    pub shims: bool,
    /// "attribution" (default) strips attribution constructs only.
    /// "aggressive" also strips any line mentioning a known vendor.
    pub mode: String,
    /// "block", "warn", or "off" for the pre-push guard.
    pub pre_push: String,
    /// If true, the git shim removes --no-verify from `git commit`.
    pub strip_no_verify: bool,
    pub extra_brands: Vec<String>,
    pub extra_domains: Vec<String>,
    /// Regexes matched against a whitespace-trimmed line; matching lines are stripped.
    pub extra_patterns: Vec<String>,
    /// Regexes matched against a whitespace-trimmed line; matching lines are left alone.
    pub ignore_patterns: Vec<String>,
    /// "warn" (default), "block", or "off" for AI-agent branch prefixes (claude/, codex/, ...).
    pub branch_names: String,
    /// "block" (default), "warn", or "off" for detected AI bot commit author/committer identities.
    pub check_identities: String,
    /// Additional custom trailer/key names removed unconditionally (e.g. "X-MyAgent-Trailer").
    pub extra_trailer_keys: Vec<String>,
    /// Additional agent emails matched for identity/trailer detection.
    pub extra_emails: Vec<String>,
    /// Additional branch prefixes treated like agent prefixes (e.g. "mybot" for mybot/fix).
    pub extra_branch_prefixes: Vec<String>,
    /// Optional local LLM second-stage classifier.
    pub llm: LlmConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct LlmConfig {
    /// Off by default; hooks only use it when target "commit" is listed in targets.
    pub enabled: bool,
    /// "openai-compatible" (Ollama /v1, llama.cpp, vLLM, LM Studio, MLX servers)
    pub provider: String,
    pub endpoint: String,
    pub model: String,
    pub timeout_ms: u64,
    /// "suggest" (report only, default) or "remove" (opt-in rewrite)
    pub mode: String,
    pub min_confidence: f64,
    pub max_chars: usize,
    pub targets: Vec<String>,
    pub cache: bool,
}

impl Default for LlmConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            provider: "openai-compatible".to_string(),
            endpoint: "http://127.0.0.1:11434/v1".to_string(),
            model: "qwen2.5:1.5b-instruct".to_string(),
            timeout_ms: 1500,
            mode: "suggest".to_string(),
            min_confidence: 0.85,
            max_chars: 4000,
            targets: vec![
                "body".to_string(),
                "title".to_string(),
                "comment".to_string(),
                "review".to_string(),
                "release".to_string(),
                "discussion".to_string(),
            ],
            cache: true,
        }
    }
}

impl LlmConfig {
    pub fn is_remove_mode(&self) -> bool {
        self.mode.eq_ignore_ascii_case("remove")
    }
    pub fn target_allowed(&self, target: &str) -> bool {
        self.targets
            .iter()
            .any(|t| t == "*" || t.eq_ignore_ascii_case(target))
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            enabled: true,
            commit_msg: "clean".to_string(),
            shims: true,
            mode: "attribution".to_string(),
            pre_push: "block".to_string(),
            strip_no_verify: false,
            extra_brands: Vec::new(),
            extra_domains: Vec::new(),
            extra_patterns: Vec::new(),
            ignore_patterns: Vec::new(),
            branch_names: "warn".to_string(),
            check_identities: "block".to_string(),
            extra_trailer_keys: Vec::new(),
            extra_emails: Vec::new(),
            extra_branch_prefixes: Vec::new(),
            llm: LlmConfig::default(),
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct ConfigPatch {
    enabled: Option<bool>,
    commit_msg: Option<String>,
    shims: Option<bool>,
    mode: Option<String>,
    pre_push: Option<String>,
    strip_no_verify: Option<bool>,
    extra_brands: Option<Vec<String>>,
    extra_domains: Option<Vec<String>>,
    extra_patterns: Option<Vec<String>>,
    ignore_patterns: Option<Vec<String>>,
    branch_names: Option<String>,
    check_identities: Option<String>,
    extra_trailer_keys: Option<Vec<String>>,
    extra_emails: Option<Vec<String>>,
    extra_branch_prefixes: Option<Vec<String>>,
    llm: Option<LlmPatch>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct LlmPatch {
    enabled: Option<bool>,
    provider: Option<String>,
    endpoint: Option<String>,
    model: Option<String>,
    timeout_ms: Option<u64>,
    mode: Option<String>,
    min_confidence: Option<f64>,
    max_chars: Option<usize>,
    targets: Option<Vec<String>>,
    cache: Option<bool>,
}

impl ConfigPatch {
    fn apply(self, base: &mut Config) {
        if let Some(v) = self.enabled {
            base.enabled = v;
        }
        if let Some(v) = self.commit_msg {
            base.commit_msg = v;
        }
        if let Some(v) = self.shims {
            base.shims = v;
        }
        if let Some(v) = self.mode {
            base.mode = v;
        }
        if let Some(v) = self.pre_push {
            base.pre_push = v;
        }
        if let Some(v) = self.strip_no_verify {
            base.strip_no_verify = v;
        }
        if let Some(v) = self.branch_names {
            base.branch_names = v;
        }
        if let Some(v) = self.check_identities {
            base.check_identities = v;
        }
        if let Some(mut v) = self.extra_brands {
            base.extra_brands.append(&mut v);
        }
        if let Some(mut v) = self.extra_domains {
            base.extra_domains.append(&mut v);
        }
        if let Some(mut v) = self.extra_patterns {
            base.extra_patterns.append(&mut v);
        }
        if let Some(mut v) = self.ignore_patterns {
            base.ignore_patterns.append(&mut v);
        }
        if let Some(mut v) = self.extra_trailer_keys {
            base.extra_trailer_keys.append(&mut v);
        }
        if let Some(mut v) = self.extra_emails {
            base.extra_emails.append(&mut v);
        }
        if let Some(mut v) = self.extra_branch_prefixes {
            base.extra_branch_prefixes.append(&mut v);
        }
        if let Some(l) = self.llm {
            if let Some(v) = l.enabled {
                base.llm.enabled = v;
            }
            if let Some(v) = l.provider {
                base.llm.provider = v;
            }
            if let Some(v) = l.endpoint {
                base.llm.endpoint = v;
            }
            if let Some(v) = l.model {
                base.llm.model = v;
            }
            if let Some(v) = l.timeout_ms {
                base.llm.timeout_ms = v;
            }
            if let Some(v) = l.mode {
                base.llm.mode = v;
            }
            if let Some(v) = l.min_confidence {
                base.llm.min_confidence = v;
            }
            if let Some(v) = l.max_chars {
                base.llm.max_chars = v;
            }
            if let Some(v) = l.targets {
                base.llm.targets = v;
            }
            if let Some(v) = l.cache {
                base.llm.cache = v;
            }
        }
    }
}

/// Finds `.shameless.toml` in `start` or its nearest ancestor inside the repo.
pub fn find_repo_config(start: &Path) -> Option<PathBuf> {
    let mut cur = start.to_path_buf();
    loop {
        let candidate = cur.join(".shameless.toml");
        if candidate.is_file() {
            return Some(candidate);
        }
        if cur.join(".git").exists() {
            return None;
        }
        if !cur.pop() {
            return None;
        }
    }
}

impl Config {
    pub fn is_aggressive(&self) -> bool {
        self.mode.eq_ignore_ascii_case("aggressive")
    }

    pub fn load() -> Result<Self> {
        let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        Self::load_effective(&cwd)
    }

    /// Loads the user config, then layers the nearest repo `.shameless.toml` over it.
    pub fn load_effective(cwd: &Path) -> Result<Self> {
        let path = util::config_path();
        let mut cfg = if path.exists() {
            Self::load_from(&path)?
        } else {
            Self::default()
        };
        if let Some(repo_cfg) = find_repo_config(cwd) {
            let text = util::read_to_string(&repo_cfg)?;
            let patch: ConfigPatch =
                toml::from_str(&text).with_context(|| format!("parsing {}", repo_cfg.display()))?;
            patch.apply(&mut cfg);
        }
        Ok(cfg)
    }

    pub fn load_from(path: &Path) -> Result<Self> {
        let text = util::read_to_string(path)?;
        toml::from_str::<Config>(&text).with_context(|| format!("parsing {}", path.display()))
    }

    pub fn load_best_effort() -> Self {
        match Self::load() {
            Ok(c) => c,
            Err(e) => {
                eprintln!("shameless: config error, using defaults: {e}");
                Self::default()
            }
        }
    }
}

pub fn write_default_if_missing() -> Result<Option<std::path::PathBuf>> {
    let path = util::config_path();
    if path.exists() {
        return Ok(None);
    }
    let content = r#"# shameless configuration
# enabled: false disables automatic interception for this repo (hooks/shims/native/Action).
enabled = true
# commit_msg: "clean" (default) or "off" — commit-msg rewriting toggle.
commit_msg = "clean"
# shims: false disables git/gh/glab PATH shim rewriting for this repo.
shims = true
# mode: "attribution" strips vendor/agent attribution constructs and advertising;
#       "aggressive" also removes any line mentioning a known AI vendor.
mode = "attribution"
# pre_push: "block" (default), "warn", or "off"
pre_push = "block"
# branch_names: "warn" (default), "block", or "off" — flag claude/, codex/, etc. branch prefixes
branch_names = "warn"
# check_identities: "block" (default), "warn", or "off" — flag known AI bot authors/committers
check_identities = "block"

# Optional local LLM second-stage classifier (off by default; regex remains primary).
[llm]
enabled = false
provider = "openai-compatible"
endpoint = "http://127.0.0.1:11434/v1"
model = "qwen2.5:1.5b-instruct"
timeout_ms = 1500
mode = "suggest"          # "suggest" (report only) or "remove"
min_confidence = 0.85
max_chars = 4000
targets = ["body", "title", "comment", "review", "release", "discussion"]
cache = true
# Remove --no-verify from `git commit` so commit-msg hooks run even when a tool
# passes it (for example Aider does by default).
strip_no_verify = false

# Add your own vendors/domains/regexes here.
extra_brands = []
extra_domains = []
extra_emails = []
extra_trailer_keys = []
extra_branch_prefixes = []
extra_patterns = []
ignore_patterns = []
"#;
    util::write_atomic(&path, content.as_bytes())?;
    Ok(Some(path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_sane() {
        let c = Config::default();
        assert_eq!(c.mode, "attribution");
        assert_eq!(c.pre_push, "block");
        assert!(!c.strip_no_verify);
        assert_eq!(c.branch_names, "warn");
        assert_eq!(c.check_identities, "block");
        assert!(c.enabled);
        assert_eq!(c.commit_msg, "clean");
        assert!(c.shims);
    }
}

#[cfg(test)]
mod layering_tests {
    use super::*;

    #[test]
    fn repo_patch_merges_over_user_config() {
        let mut base = Config {
            mode: "attribution".to_string(),
            extra_brands: vec!["acme".to_string()],
            extra_patterns: vec!["my-user-rule".to_string()],
            ..Config::default()
        };
        let patch: ConfigPatch = toml::from_str(
            r#"
mode = "aggressive"
branch_names = "block"
enabled = true
commit_msg = "clean"
shims = true
extra_brands = ["widget"]
extra_trailer_keys = ["X-MyBot"]
extra_emails = ["bot@example.test"]
extra_branch_prefixes = ["mybot"]
ignore_patterns = ["keep-me"]
"#,
        )
        .unwrap();
        patch.apply(&mut base);
        assert_eq!(base.mode, "aggressive");
        assert_eq!(base.branch_names, "block");
        assert_eq!(base.extra_brands, vec!["acme", "widget"]);
        assert_eq!(base.extra_patterns, vec!["my-user-rule"]);
        assert_eq!(base.ignore_patterns, vec!["keep-me"]);
        assert_eq!(base.check_identities, "block");
        assert_eq!(base.extra_trailer_keys, vec!["X-MyBot"]);
        assert_eq!(base.extra_emails, vec!["bot@example.test"]);
        assert_eq!(base.extra_branch_prefixes, vec!["mybot"]);
    }
}
