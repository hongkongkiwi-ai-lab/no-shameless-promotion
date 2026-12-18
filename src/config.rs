use crate::util;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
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
}

impl Default for Config {
    fn default() -> Self {
        Self {
            mode: "attribution".to_string(),
            pre_push: "block".to_string(),
            strip_no_verify: false,
            extra_brands: Vec::new(),
            extra_domains: Vec::new(),
            extra_patterns: Vec::new(),
            ignore_patterns: Vec::new(),
            branch_names: "warn".to_string(),
            check_identities: "block".to_string(),
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct ConfigPatch {
    mode: Option<String>,
    pre_push: Option<String>,
    strip_no_verify: Option<bool>,
    extra_brands: Option<Vec<String>>,
    extra_domains: Option<Vec<String>>,
    extra_patterns: Option<Vec<String>>,
    ignore_patterns: Option<Vec<String>>,
    branch_names: Option<String>,
    check_identities: Option<String>,
}

impl ConfigPatch {
    fn apply(self, base: &mut Config) {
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
# mode: "attribution" strips vendor/agent attribution constructs and advertising;
#       "aggressive" also removes any line mentioning a known AI vendor.
mode = "attribution"
# pre_push: "block" (default), "warn", or "off"
pre_push = "block"
# branch_names: "warn" (default), "block", or "off" — flag claude/, codex/, etc. branch prefixes
branch_names = "warn"
# check_identities: "block" (default), "warn", or "off" — flag known AI bot authors/committers
check_identities = "block"
# Remove --no-verify from `git commit` so commit-msg hooks run even when a tool
# passes it (for example Aider does by default).
strip_no_verify = false

# Add your own vendors/domains/regexes here.
extra_brands = []
extra_domains = []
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
extra_brands = ["widget"]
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
    }
}
