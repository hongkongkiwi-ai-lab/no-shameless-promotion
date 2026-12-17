use crate::util;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::Path;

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
        }
    }
}

impl Config {
    pub fn is_aggressive(&self) -> bool {
        self.mode.eq_ignore_ascii_case("aggressive")
    }

    pub fn load() -> Result<Self> {
        let path = util::config_path();
        if !path.exists() {
            return Ok(Self::default());
        }
        Self::load_from(&path)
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
    }
}
