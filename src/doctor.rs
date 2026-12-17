use crate::config::Config;
use crate::util;
use anyhow::anyhow;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FixOutcome {
    pub harness: String,
    pub actions: Vec<String>,
    pub errors: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct HarnessReport {
    pub id: String,
    pub name: String,
    pub detected: bool,
    /// clean | dirty | partial | legacy | manual | managed | unknown | not-installed
    pub status: String,
    pub detail: String,
    pub paths: Vec<String>,
    pub fixable: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ProtectionReport {
    pub git_hooks_installed: bool,
    pub git_hooks_path: Option<String>,
    pub expected_hooks_dir: String,
    pub hook_scripts_present: bool,
    pub shims_installed: bool,
    pub shim_dir: String,
    pub shim_dir_in_path: bool,
    pub shell_integration: bool,
    pub pre_push_mode: String,
    pub config_path: String,
    pub native_hooks: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DoctorReport {
    pub harnesses: Vec<HarnessReport>,
    pub protection: ProtectionReport,
}

fn pstr(p: &Path) -> String {
    p.display().to_string()
}

fn program_or_dir(prog: &str, dir: &Path) -> bool {
    util::command_exists_in_path(prog) || dir.exists()
}

fn git_root(cwd: &Path) -> Option<PathBuf> {
    let out = util::run_real(
        "git",
        &["-C", &cwd.to_string_lossy(), "rev-parse", "--show-toplevel"],
    )
    .ok()?;
    if out.status.success() {
        let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if !s.is_empty() {
            return Some(PathBuf::from(s));
        }
    }
    None
}

fn dedup_paths(mut v: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    for p in v.drain(..) {
        if !out.iter().any(|x| x == &p) {
            out.push(p);
        }
    }
    out
}

// ---------------------------------------------------------------------------
// JSON / YAML edit helpers
// ---------------------------------------------------------------------------

fn edit_json_file(
    path: &Path,
    create: bool,
    dry_run: bool,
    description: &str,
    edit: impl FnOnce(&mut Map<String, Value>) -> bool,
    actions: &mut Vec<String>,
    errors: &mut Vec<String>,
) {
    if !path.exists() && !create {
        return;
    }
    let existed = path.exists();
    let mut map: Map<String, Value> = if existed {
        match fs::read_to_string(path)
            .map_err(|e| anyhow!(e))
            .and_then(|s| util::parse_json_or_jsonc(&s))
        {
            Ok(Value::Object(m)) => m,
            Ok(_) => {
                errors.push(format!(
                    "{}: top-level value is not a JSON object",
                    pstr(path)
                ));
                return;
            }
            Err(e) => {
                errors.push(format!("{}: {e}", pstr(path)));
                return;
            }
        }
    } else {
        Map::new()
    };
    if !edit(&mut map) {
        return;
    }
    let value = Value::Object(map);
    if dry_run {
        actions.push(format!("would {description} in {}", pstr(path)));
        return;
    }
    let backup = if existed {
        match util::backup_file(path) {
            Ok(b) => b,
            Err(e) => {
                errors.push(format!("{}: {}", pstr(path), e));
                return;
            }
        }
    } else {
        None
    };
    match util::write_json_file(path, &value) {
        Ok(()) => {
            if let Some(b) = backup {
                actions.push(format!(
                    "{description} in {} (backup: {})",
                    pstr(path),
                    pstr(&b)
                ));
            } else {
                actions.push(format!("{description} in {}", pstr(path)));
            }
        }
        Err(e) => errors.push(format!("{}: {}", pstr(path), e)),
    }
}

const AIDER_REQUIRED: &[(&str, &str)] = &[
    ("attribute-author", "false"),
    ("attribute-committer", "false"),
    ("attribute-commit-message-author", "false"),
    ("attribute-commit-message-committer", "false"),
    ("attribute-co-authored-by", "false"),
    ("git-commit-verify", "true"),
];

fn yaml_flat_get(text: &str, key: &str) -> Option<String> {
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('#') {
            continue;
        }
        let Some((k, v)) = trimmed.split_once(':') else {
            continue;
        };
        if k.trim() == key {
            let mut val = v.trim().to_string();
            // strip inline comment outside quotes (simple)
            if let Some(idx) = val.find(" #") {
                val = val[..idx].trim().to_string();
            }
            val = val.trim_matches('"').trim_matches('\'').to_string();
            return Some(val);
        }
    }
    None
}

fn patch_yaml_flat(text: &str, pairs: &[(&str, &str)]) -> (String, bool) {
    let mut lines: Vec<String> = text.lines().map(|s| s.to_string()).collect();
    let mut changed = false;
    let mut seen: Vec<&str> = Vec::new();
    for (key, val) in pairs {
        let mut found = false;
        for line in lines.iter_mut() {
            let trimmed = line.trim();
            if trimmed.starts_with('#') {
                continue;
            }
            if let Some((k, _)) = trimmed.split_once(':') {
                if k.trim() == *key {
                    let desired = format!("{key}: {val}");
                    if *line != desired {
                        *line = desired;
                        changed = true;
                    }
                    found = true;
                    seen.push(key);
                    break;
                }
            }
        }
        if !found {
            lines.push(format!("{key}: {val}"));
            changed = true;
            seen.push(key);
        }
    }
    let mut out = lines.join("\n");
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    let _ = seen;
    (out, changed)
}

fn edit_yaml_file(
    path: &Path,
    create: bool,
    dry_run: bool,
    description: &str,
    pairs: &[(&str, &str)],
    actions: &mut Vec<String>,
    errors: &mut Vec<String>,
) {
    if !path.exists() && !create {
        return;
    }
    let existed = path.exists();
    let text = if existed {
        match fs::read_to_string(path) {
            Ok(s) => s,
            Err(e) => {
                errors.push(format!("{}: {e}", pstr(path)));
                return;
            }
        }
    } else {
        String::new()
    };
    let (new_text, changed) = patch_yaml_flat(&text, pairs);
    if !changed {
        return;
    }
    if dry_run {
        actions.push(format!("would {description} in {}", pstr(path)));
        return;
    }
    let backup = if existed {
        match util::backup_file(path) {
            Ok(b) => b,
            Err(e) => {
                errors.push(format!("{}: {}", pstr(path), e));
                return;
            }
        }
    } else {
        None
    };
    match util::write_atomic(path, new_text.as_bytes()) {
        Ok(()) => {
            if let Some(b) = backup {
                actions.push(format!(
                    "{description} in {} (backup: {})",
                    pstr(path),
                    pstr(&b)
                ));
            } else {
                actions.push(format!("{description} in {}", pstr(path)));
            }
        }
        Err(e) => errors.push(format!("{}: {}", pstr(path), e)),
    }
}

// ---------------------------------------------------------------------------
// Claude Code
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ClaudeState {
    Absent,
    Off,
    LegacyOff,
    Partial,
    On,
}

fn claude_file_state(v: &Value) -> ClaudeState {
    if let Some(attr) = v.get("attribution") {
        match attr {
            Value::Bool(false) => return ClaudeState::Off,
            Value::Bool(true) => return ClaudeState::On,
            Value::Object(o) => {
                let hidden = |key: &str| match o.get(key) {
                    Some(Value::String(s)) => s.is_empty(),
                    Some(Value::Bool(b)) => !*b,
                    Some(Value::Null) => true,
                    _ => false,
                };
                let commit_hidden = hidden("commit");
                let pr_hidden = hidden("pr");
                if commit_hidden && pr_hidden {
                    return ClaudeState::Off;
                }
                if commit_hidden || pr_hidden {
                    return ClaudeState::Partial;
                }
                if o.get("commit").is_some() || o.get("pr").is_some() {
                    return ClaudeState::On;
                }
                return ClaudeState::On;
            }
            _ => return ClaudeState::On,
        }
    }
    if let Some(v) = v.get("includeCoAuthoredBy") {
        if matches!(v, Value::Bool(false)) {
            return ClaudeState::LegacyOff;
        }
        return ClaudeState::On;
    }
    ClaudeState::Absent
}

fn claude_paths(cwd: &Path) -> (PathBuf, PathBuf, PathBuf, PathBuf) {
    let managed = if cfg!(target_os = "macos") {
        PathBuf::from("/Library/Application Support/ClaudeCode/managed-settings.json")
    } else if cfg!(windows) {
        PathBuf::from("/ProgramData/ClaudeCode/managed-settings.json")
    } else {
        PathBuf::from("/etc/claude-code/managed-settings.json")
    };
    let user = util::home_dir().join(".claude").join("settings.json");
    let root = git_root(cwd).unwrap_or_else(|| cwd.to_path_buf());
    let project_candidates = dedup_paths(vec![
        cwd.join(".claude").join("settings.json"),
        root.join(".claude").join("settings.json"),
    ]);
    let local_candidates = dedup_paths(vec![
        cwd.join(".claude").join("settings.local.json"),
        root.join(".claude").join("settings.local.json"),
    ]);
    // The common case is a single project root; if cwd differs we still inspect
    // the nearest project file first, but report and fix all existing writable scopes.
    let project = project_candidates
        .iter()
        .find(|p| p.exists())
        .cloned()
        .unwrap_or_else(|| project_candidates[0].clone());
    let local = local_candidates
        .iter()
        .find(|p| p.exists())
        .cloned()
        .unwrap_or_else(|| local_candidates[0].clone());
    (managed, user, project, local)
}

fn claude_all_writable(cwd: &Path) -> (PathBuf, Vec<PathBuf>, Vec<PathBuf>) {
    let (managed, user, _, _) = claude_paths(cwd);
    let _ = managed;
    let root = git_root(cwd).unwrap_or_else(|| cwd.to_path_buf());
    let projects = dedup_paths(vec![
        cwd.join(".claude").join("settings.json"),
        root.join(".claude").join("settings.json"),
    ]);
    let locals = dedup_paths(vec![
        cwd.join(".claude").join("settings.local.json"),
        root.join(".claude").join("settings.local.json"),
    ]);
    (user, projects, locals)
}

fn check_claude(cwd: &Path) -> HarnessReport {
    let detected =
        program_or_dir("claude", &util::home_dir().join(".claude")) || cwd.join(".claude").exists();
    let (managed, user, project, local) = claude_paths(cwd);
    let mut paths = Vec::new();
    let mut states: Vec<(String, ClaudeState)> = Vec::new();
    for (label, p, optional) in [
        ("managed", managed.clone(), true),
        ("local", local.clone(), false),
        ("project", project.clone(), false),
        ("user", user.clone(), false),
    ] {
        if p.exists() {
            paths.push(pstr(&p));
            match util::read_json_file(&p) {
                Ok(v) => states.push((label.to_string(), claude_file_state(&v))),
                Err(_) => states.push((label.to_string(), ClaudeState::On)),
            }
        } else if !optional && label == "user" {
            paths.push(pstr(&p));
        }
    }
    let _ = states;
    // Effective precedence: managed > local > project > user. Within each file,
    // settings merge, but reading the highest-present attribution key is the
    // practical model for this setting.
    let effective = claude_effective(cwd);
    let (status, detail, fixable) = match effective {
        ClaudeState::Off => ("clean", "attribution disabled".to_string(), true),
        ClaudeState::LegacyOff => (
            "legacy",
            "legacy includeCoAuthoredBy=false (migrate to attribution:false)".to_string(),
            true,
        ),
        ClaudeState::Partial => (
            "partial",
            "only one of commit/PR attribution is hidden".to_string(),
            true,
        ),
        ClaudeState::On => (
            "dirty",
            "attribution enabled (or default on)".to_string(),
            true,
        ),
        ClaudeState::Absent => (
            "dirty",
            "attribution not disabled (default on)".to_string(),
            true,
        ),
    };
    // high-precedence managed file that enables attribution is not fixable locally
    let managed_locked = if managed.exists() {
        util::read_json_file(&managed)
            .map(|v| {
                !matches!(
                    claude_file_state(&v),
                    ClaudeState::Off | ClaudeState::Absent
                )
            })
            .unwrap_or(false)
    } else {
        false
    };
    let (status, detail, fixable) = if managed_locked {
        (
            "managed",
            "managed settings enable attribution; cannot override locally".to_string(),
            false,
        )
    } else {
        (status, detail, fixable)
    };
    let _ = project;
    HarnessReport {
        id: "claude".to_string(),
        name: "Claude Code".to_string(),
        detected,
        status: status.to_string(),
        detail,
        paths,
        fixable,
    }
}

fn claude_effective(cwd: &Path) -> ClaudeState {
    let (managed, user, project, local) = claude_paths(cwd);
    for p in [&managed, &local, &project, &user] {
        if p.exists() {
            if let Ok(v) = util::read_json_file(p) {
                let st = claude_file_state(&v);
                if st != ClaudeState::Absent {
                    return st;
                }
            }
        }
    }
    ClaudeState::Absent
}

fn fix_claude(cwd: &Path, dry_run: bool) -> FixOutcome {
    let mut actions = Vec::new();
    let mut errors = Vec::new();
    let detected = program_or_dir("claude", &util::home_dir().join(".claude"));
    if !detected && !cwd.join(".claude").exists() {
        return FixOutcome {
            harness: "Claude Code".to_string(),
            actions,
            errors,
        };
    }
    let (user, projects, locals) = claude_all_writable(cwd);
    let set_off = |m: &mut Map<String, Value>| -> bool {
        let mut changed = false;
        if m.get("attribution") != Some(&Value::Bool(false)) {
            m.insert("attribution".to_string(), Value::Bool(false));
            changed = true;
        }
        if m.get("includeCoAuthoredBy") != Some(&Value::Bool(false)) {
            m.insert("includeCoAuthoredBy".to_string(), Value::Bool(false));
            changed = true;
        }
        changed
    };
    edit_json_file(
        &user,
        true,
        dry_run,
        "set attribution=false",
        set_off,
        &mut actions,
        &mut errors,
    );
    for p in projects.iter().chain(locals.iter()) {
        if !p.exists() {
            continue;
        }
        let state = util::read_json_file(p)
            .map(|v| claude_file_state(&v))
            .unwrap_or(ClaudeState::Absent);
        if matches!(state, ClaudeState::Absent) {
            continue;
        }
        edit_json_file(
            p,
            false,
            dry_run,
            "set attribution=false",
            set_off,
            &mut actions,
            &mut errors,
        );
    }
    FixOutcome {
        harness: "Claude Code".to_string(),
        actions,
        errors,
    }
}

// ---------------------------------------------------------------------------
// GitHub Copilot CLI
// ---------------------------------------------------------------------------

fn copilot_paths(cwd: &Path) -> (PathBuf, PathBuf) {
    let user = util::home_dir().join(".copilot").join("settings.json");
    let root = git_root(cwd).unwrap_or_else(|| cwd.to_path_buf());
    let repo = root.join(".github").join("copilot").join("settings.json");
    (user, repo)
}

fn json_bool(v: &Value, key: &str) -> Option<bool> {
    v.get(key).and_then(|x| x.as_bool())
}

fn check_copilot(cwd: &Path) -> HarnessReport {
    let detected = program_or_dir("copilot", &util::home_dir().join(".copilot"));
    let (user, repo) = copilot_paths(cwd);
    let mut paths = vec![pstr(&user)];
    if repo.exists() {
        paths.push(pstr(&repo));
    }
    let mut effective: Option<bool> = None;
    if repo.exists() {
        if let Ok(v) = util::read_json_file(&repo) {
            effective = Some(json_bool(&v, "includeCoAuthoredBy").unwrap_or(true));
        }
    }
    if effective.is_none() && user.exists() {
        if let Ok(v) = util::read_json_file(&user) {
            if let Some(b) = json_bool(&v, "includeCoAuthoredBy") {
                effective = Some(b);
            }
        }
    }
    let (status, detail) = match effective {
        Some(false) => ("clean", "includeCoAuthoredBy=false".to_string()),
        Some(true) => ("dirty", "includeCoAuthoredBy=true".to_string()),
        None => (
            "dirty",
            "includeCoAuthoredBy not disabled (default on)".to_string(),
        ),
    };
    HarnessReport {
        id: "copilot".to_string(),
        name: "GitHub Copilot CLI".to_string(),
        detected,
        status: status.to_string(),
        detail,
        paths,
        fixable: true,
    }
}

fn fix_copilot(cwd: &Path, dry_run: bool) -> FixOutcome {
    let mut actions = Vec::new();
    let mut errors = Vec::new();
    let detected = program_or_dir("copilot", &util::home_dir().join(".copilot"));
    if !detected {
        return FixOutcome {
            harness: "GitHub Copilot CLI".to_string(),
            actions,
            errors,
        };
    }
    let (user, repo) = copilot_paths(cwd);
    let set_false = |m: &mut Map<String, Value>| -> bool {
        if m.get("includeCoAuthoredBy") == Some(&Value::Bool(false)) {
            return false;
        }
        m.insert("includeCoAuthoredBy".to_string(), Value::Bool(false));
        true
    };
    edit_json_file(
        &user,
        true,
        dry_run,
        "set includeCoAuthoredBy=false",
        set_false,
        &mut actions,
        &mut errors,
    );
    if repo.exists() {
        let needs = util::read_json_file(&repo)
            .ok()
            .map(|v| json_bool(&v, "includeCoAuthoredBy") != Some(false))
            .unwrap_or(false);
        if needs {
            edit_json_file(
                &repo,
                false,
                dry_run,
                "set includeCoAuthoredBy=false",
                set_false,
                &mut actions,
                &mut errors,
            );
        }
    }
    FixOutcome {
        harness: "GitHub Copilot CLI".to_string(),
        actions,
        errors,
    }
}

// ---------------------------------------------------------------------------
// Amp
// ---------------------------------------------------------------------------

fn amp_user_path() -> PathBuf {
    let dir = match std::env::var_os("XDG_CONFIG_HOME") {
        Some(x) if !x.is_empty() => PathBuf::from(x).join("amp"),
        _ => util::home_dir().join(".config").join("amp"),
    };
    let js = dir.join("settings.json");
    let jsonc = dir.join("settings.jsonc");
    if !js.exists() && jsonc.exists() {
        jsonc
    } else {
        js
    }
}

fn amp_workspace_path(cwd: &Path) -> Option<PathBuf> {
    let mut dir = Some(cwd.to_path_buf());
    while let Some(d) = dir {
        for name in ["settings.json", "settings.jsonc"] {
            let p = d.join(".amp").join(name);
            if p.exists() {
                return Some(p);
            }
        }
        dir = d.parent().map(|p| p.to_path_buf());
    }
    None
}

fn amp_managed_path() -> Option<PathBuf> {
    let p = if cfg!(target_os = "macos") {
        PathBuf::from("/Library/Application Support/ampcode/managed-settings.json")
    } else if cfg!(windows) {
        PathBuf::from("/ProgramData/ampcode/managed-settings.json")
    } else {
        PathBuf::from("/etc/ampcode/managed-settings.json")
    };
    if p.exists() {
        Some(p)
    } else {
        None
    }
}

const AMP_KEYS: &[&str] = &[
    "amp.git.commit.ampThread.enabled",
    "amp.git.commit.coauthor.enabled",
];

fn check_amp(cwd: &Path) -> HarnessReport {
    let detected = program_or_dir(
        "amp",
        &match std::env::var_os("XDG_CONFIG_HOME") {
            Some(x) if !x.is_empty() => PathBuf::from(x).join("amp"),
            _ => util::home_dir().join(".config").join("amp"),
        },
    );
    let user = amp_user_path();
    let workspace = amp_workspace_path(cwd);
    let managed = amp_managed_path();
    let mut paths = vec![pstr(&user)];
    if let Some(w) = &workspace {
        paths.push(pstr(w));
    }
    if let Some(m) = &managed {
        paths.push(pstr(m));
    }

    let mut locked = false;
    if let Some(m) = &managed {
        if let Ok(v) = util::read_json_file(m) {
            if AMP_KEYS
                .iter()
                .any(|k| matches!(v.get(*k).and_then(|x| x.as_bool()), Some(true)))
            {
                locked = true;
            }
        }
    }
    if locked {
        return HarnessReport {
            id: "amp".to_string(),
            name: "Amp".to_string(),
            detected,
            status: "managed".to_string(),
            detail: "managed settings enable Amp attribution; cannot override locally".to_string(),
            paths,
            fixable: false,
        };
    }

    let effective = |key: &str| -> bool {
        if let Some(w) = &workspace {
            if let Ok(v) = util::read_json_file(w) {
                if let Some(b) = v.get(key).and_then(|x| x.as_bool()) {
                    return b;
                }
            }
        }
        if let Ok(v) = util::read_json_file(&user) {
            if let Some(b) = v.get(key).and_then(|x| x.as_bool()) {
                return b;
            }
        }
        true
    };
    let thread_on = effective(AMP_KEYS[0]);
    let coauthor_on = effective(AMP_KEYS[1]);
    let (status, detail) = if !thread_on && !coauthor_on {
        (
            "clean",
            "Amp thread trailer and coauthor disabled".to_string(),
        )
    } else {
        let mut on = Vec::new();
        if thread_on {
            on.push("thread trailer");
        }
        if coauthor_on {
            on.push("coauthor");
        }
        ("dirty", format!("enabled by default: {}", on.join(", ")))
    };
    HarnessReport {
        id: "amp".to_string(),
        name: "Amp".to_string(),
        detected,
        status: status.to_string(),
        detail,
        paths,
        fixable: true,
    }
}

fn fix_amp(cwd: &Path, dry_run: bool) -> FixOutcome {
    let mut actions = Vec::new();
    let mut errors = Vec::new();
    let detected = program_or_dir(
        "amp",
        &match std::env::var_os("XDG_CONFIG_HOME") {
            Some(x) if !x.is_empty() => PathBuf::from(x).join("amp"),
            _ => util::home_dir().join(".config").join("amp"),
        },
    );
    if !detected {
        return FixOutcome {
            harness: "Amp".to_string(),
            actions,
            errors,
        };
    }
    let user = amp_user_path();
    let workspace = amp_workspace_path(cwd);
    let set_off = |m: &mut Map<String, Value>| -> bool {
        let mut changed = false;
        for k in AMP_KEYS {
            if m.get(*k) != Some(&Value::Bool(false)) {
                m.insert((*k).to_string(), Value::Bool(false));
                changed = true;
            }
        }
        changed
    };
    edit_json_file(
        &user,
        true,
        dry_run,
        "disable Amp thread trailer and coauthor",
        set_off,
        &mut actions,
        &mut errors,
    );
    if let Some(w) = &workspace {
        let needs = util::read_json_file(w)
            .ok()
            .map(|v| {
                AMP_KEYS
                    .iter()
                    .any(|k| matches!(v.get(*k).and_then(|x| x.as_bool()), Some(true)))
            })
            .unwrap_or(false);
        if needs {
            edit_json_file(
                w,
                false,
                dry_run,
                "disable Amp thread trailer and coauthor",
                set_off,
                &mut actions,
                &mut errors,
            );
        }
    }
    FixOutcome {
        harness: "Amp".to_string(),
        actions,
        errors,
    }
}

// ---------------------------------------------------------------------------
// Aider
// ---------------------------------------------------------------------------

fn aider_paths(cwd: &Path) -> (Vec<PathBuf>, PathBuf) {
    let home = util::home_dir().join(".aider.conf.yml");
    let mut configs = Vec::new();
    if let Some(root) = git_root(cwd) {
        configs.push(root.join(".aider.conf.yml"));
    }
    configs.push(cwd.join(".aider.conf.yml"));
    configs.push(home.clone());
    let unique = dedup_paths(configs);
    (unique, home)
}

fn aider_file_ok(text: &str) -> Vec<String> {
    let mut missing = Vec::new();
    for (k, expected) in AIDER_REQUIRED {
        match yaml_flat_get(text, k) {
            Some(v) if v.eq_ignore_ascii_case(expected) => {}
            Some(v) => missing.push(format!("{k}={v} (want {expected})")),
            None => missing.push(format!("{k} unset (want {expected})")),
        }
    }
    missing
}

fn check_aider(cwd: &Path) -> HarnessReport {
    let detected = util::command_exists_in_path("aider")
        || util::home_dir().join(".aider.conf.yml").exists()
        || cwd.join(".aider.conf.yml").exists();
    let (configs, _home) = aider_paths(cwd);
    let existing: Vec<&PathBuf> = configs.iter().filter(|p| p.exists()).collect();
    let mut paths: Vec<String> = configs.iter().map(|p| pstr(p)).collect();
    paths.truncate(paths.len());
    if existing.is_empty() {
        return HarnessReport {
            id: "aider".to_string(),
            name: "Aider".to_string(),
            detected,
            status: "dirty".to_string(),
            detail: "no config; attribution is on by default and hooks are skipped".to_string(),
            paths,
            fixable: true,
        };
    }
    let mut problems = Vec::new();
    for p in &existing {
        let text = fs::read_to_string(p).unwrap_or_default();
        let issues = aider_file_ok(&text);
        if !issues.is_empty() {
            problems.push(format!("{}: {}", pstr(p), issues.join(", ")));
        }
    }
    let (status, detail) = if problems.is_empty() {
        (
            "clean",
            "attribution disabled; hooks not skipped".to_string(),
        )
    } else {
        ("dirty", problems.join(" | "))
    };
    HarnessReport {
        id: "aider".to_string(),
        name: "Aider".to_string(),
        detected,
        status: status.to_string(),
        detail,
        paths,
        fixable: true,
    }
}

fn fix_aider(cwd: &Path, dry_run: bool) -> FixOutcome {
    let mut actions = Vec::new();
    let mut errors = Vec::new();
    let (configs, home) = aider_paths(cwd);
    let detected = util::command_exists_in_path("aider")
        || home.exists()
        || cwd.join(".aider.conf.yml").exists();
    if !detected {
        return FixOutcome {
            harness: "Aider".to_string(),
            actions,
            errors,
        };
    }
    let mut targets: Vec<PathBuf> = Vec::new();
    for p in &configs {
        if p.exists() {
            targets.push(p.clone());
        }
    }
    if !targets.iter().any(|p| p == &home) {
        targets.push(home.clone());
    }
    for p in targets {
        let create = p == home;
        edit_yaml_file(
            &p,
            create,
            dry_run,
            "disable Aider attribution and enable hook verification",
            AIDER_REQUIRED,
            &mut actions,
            &mut errors,
        );
    }
    FixOutcome {
        harness: "Aider".to_string(),
        actions,
        errors,
    }
}

// ---------------------------------------------------------------------------
// VS Code
// ---------------------------------------------------------------------------

fn vscode_settings_paths() -> Vec<PathBuf> {
    let home = util::home_dir();
    let mut v = Vec::new();
    if cfg!(target_os = "macos") {
        v.push(
            home.join("Library")
                .join("Application Support")
                .join("Code")
                .join("User")
                .join("settings.json"),
        );
        v.push(
            home.join("Library")
                .join("Application Support")
                .join("Code - Insiders")
                .join("User")
                .join("settings.json"),
        );
    } else if cfg!(windows) {
        if let Some(appdata) = std::env::var_os("APPDATA") {
            v.push(
                PathBuf::from(appdata)
                    .join("Code")
                    .join("User")
                    .join("settings.json"),
            );
        }
    } else {
        v.push(
            home.join(".config")
                .join("Code")
                .join("User")
                .join("settings.json"),
        );
        v.push(
            home.join(".config")
                .join("Code - Insiders")
                .join("User")
                .join("settings.json"),
        );
    }
    v
}

fn check_vscode() -> HarnessReport {
    let paths_all = vscode_settings_paths();
    let detected = util::command_exists_in_path("code") || paths_all.iter().any(|p| p.exists());
    let mut paths = Vec::new();
    let mut dirty = Vec::new();
    let mut found_any = false;
    for p in &paths_all {
        if !p.exists() {
            continue;
        }
        found_any = true;
        paths.push(pstr(p));
        match util::read_json_file(p) {
            Ok(v) => {
                if let Some(val) = v.get("git.addAICoAuthor") {
                    let s = val.as_str().unwrap_or("");
                    if s != "off" {
                        dirty.push(format!("{}: git.addAICoAuthor={s}", pstr(p)));
                    }
                }
            }
            Err(e) => dirty.push(format!("{}: parse error: {e}", pstr(p))),
        }
    }
    if !found_any {
        for p in &paths_all {
            paths.push(pstr(p));
        }
    }
    let (status, detail) = if dirty.is_empty() {
        (
            "clean",
            "git.addAICoAuthor is off (or default off)".to_string(),
        )
    } else {
        ("dirty", dirty.join(" | "))
    };
    HarnessReport {
        id: "vscode".to_string(),
        name: "VS Code / Copilot agent".to_string(),
        detected,
        status: status.to_string(),
        detail,
        paths,
        fixable: true,
    }
}

fn fix_vscode(dry_run: bool) -> FixOutcome {
    let mut actions = Vec::new();
    let mut errors = Vec::new();
    let paths = vscode_settings_paths();
    let detected = util::command_exists_in_path("code") || paths.iter().any(|p| p.exists());
    if !detected {
        return FixOutcome {
            harness: "VS Code / Copilot agent".to_string(),
            actions,
            errors,
        };
    }
    let mut target: Option<PathBuf> = paths.iter().find(|p| p.exists()).cloned();
    if target.is_none() {
        // Only create when a User settings directory already exists or `code` is installed.
        if util::command_exists_in_path("code") {
            target = paths.into_iter().next();
        }
    }
    let Some(p) = target else {
        return FixOutcome {
            harness: "VS Code / Copilot agent".to_string(),
            actions,
            errors,
        };
    };
    let set_off = |m: &mut Map<String, Value>| -> bool {
        if m.get("git.addAICoAuthor").and_then(|x| x.as_str()) == Some("off") {
            return false;
        }
        m.insert(
            "git.addAICoAuthor".to_string(),
            Value::String("off".to_string()),
        );
        true
    };
    edit_json_file(
        &p,
        true,
        dry_run,
        "set git.addAICoAuthor=off",
        set_off,
        &mut actions,
        &mut errors,
    );
    FixOutcome {
        harness: "VS Code / Copilot agent".to_string(),
        actions,
        errors,
    }
}

fn check_droid() -> HarnessReport {
    let settings = util::home_dir().join(".factory/settings.json");
    let detected =
        util::command_exists_in_path("droid") || util::home_dir().join(".factory").exists();
    let mut paths = vec![pstr(&settings)];
    if util::home_dir().join(".factory/hooks.json").exists() {
        paths.push(pstr(&util::home_dir().join(".factory/hooks.json")));
    }
    let (status, detail) = if settings.exists() {
        match util::read_json_file(&settings) {
            Ok(v) => match json_bool(&v, "includeCoAuthoredByDroid") {
                Some(false) => (
                    "clean".to_string(),
                    "includeCoAuthoredByDroid=false".to_string(),
                ),
                Some(true) => (
                    "dirty".to_string(),
                    "includeCoAuthoredByDroid=true".to_string(),
                ),
                None => (
                    "dirty".to_string(),
                    "includeCoAuthoredByDroid not disabled (default on)".to_string(),
                ),
            },
            Err(e) => ("unknown".to_string(), format!("parse error: {e}")),
        }
    } else {
        (
            "dirty".to_string(),
            "no settings; attribution default on".to_string(),
        )
    };
    HarnessReport {
        id: "droid".to_string(),
        name: "Factory Droid".to_string(),
        detected,
        status,
        detail,
        paths,
        fixable: true,
    }
}

fn fix_droid(dry_run: bool) -> FixOutcome {
    let mut actions = Vec::new();
    let mut errors = Vec::new();
    let detected =
        util::command_exists_in_path("droid") || util::home_dir().join(".factory").exists();
    if !detected {
        return FixOutcome {
            harness: "Factory Droid".to_string(),
            actions,
            errors,
        };
    }
    let settings = util::home_dir().join(".factory/settings.json");
    let set_off = |m: &mut Map<String, Value>| -> bool {
        if m.get("includeCoAuthoredByDroid") == Some(&Value::Bool(false)) {
            return false;
        }
        m.insert("includeCoAuthoredByDroid".to_string(), Value::Bool(false));
        true
    };
    edit_json_file(
        &settings,
        true,
        dry_run,
        "set includeCoAuthoredByDroid=false",
        set_off,
        &mut actions,
        &mut errors,
    );
    FixOutcome {
        harness: "Factory Droid".to_string(),
        actions,
        errors,
    }
}

fn opencode_config_paths() -> Vec<PathBuf> {
    let home = util::home_dir();
    let mut v = vec![home.join(".config/opencode/opencode.json")];
    if let Some(p) = std::env::var_os("OPENCODE_CONFIG") {
        if !p.is_empty() {
            v.insert(0, PathBuf::from(p));
        }
    }
    dedup_paths(v)
}

fn check_opencode() -> HarnessReport {
    let detected = util::command_exists_in_path("opencode")
        || util::home_dir().join(".config/opencode").exists();
    let paths_all = opencode_config_paths();
    let mut paths = Vec::new();
    let mut state: Option<&str> = None;
    for p in &paths_all {
        if p.exists() {
            paths.push(pstr(p));
            if state.is_none() {
                if let Ok(v) = util::read_json_file(p) {
                    state = Some(match json_bool(&v, "includeCoAuthoredBy") {
                        Some(false) => "clean",
                        Some(true) => "dirty",
                        None => "dirty",
                    });
                }
            }
        }
    }
    if paths.is_empty() {
        paths.push(pstr(&paths_all[0]));
    }
    let (status, detail) = match state {
        Some("clean") => ("clean", "includeCoAuthoredBy=false"),
        Some("dirty") => ("dirty", "includeCoAuthoredBy not disabled (default on)"),
        _ => ("dirty", "no config; includeCoAuthoredBy not disabled"),
    };
    HarnessReport {
        id: "opencode".to_string(),
        name: "OpenCode".to_string(),
        detected,
        status: status.to_string(),
        detail: detail.to_string(),
        paths,
        fixable: true,
    }
}

fn fix_opencode(dry_run: bool) -> FixOutcome {
    let mut actions = Vec::new();
    let mut errors = Vec::new();
    let detected = util::command_exists_in_path("opencode")
        || util::home_dir().join(".config/opencode").exists();
    if !detected {
        return FixOutcome {
            harness: "OpenCode".to_string(),
            actions,
            errors,
        };
    }
    let paths = opencode_config_paths();
    let target = paths
        .iter()
        .find(|p| p.exists())
        .cloned()
        .unwrap_or_else(|| paths[0].clone());
    let set_off = |m: &mut Map<String, Value>| -> bool {
        if m.get("includeCoAuthoredBy") == Some(&Value::Bool(false)) {
            return false;
        }
        m.insert("includeCoAuthoredBy".to_string(), Value::Bool(false));
        true
    };
    edit_json_file(
        &target,
        true,
        dry_run,
        "set includeCoAuthoredBy=false",
        set_off,
        &mut actions,
        &mut errors,
    );
    FixOutcome {
        harness: "OpenCode".to_string(),
        actions,
        errors,
    }
}

// ---------------------------------------------------------------------------
// Report / fix orchestration
// ---------------------------------------------------------------------------

pub fn collect_report(cwd: &Path, cfg: &Config) -> DoctorReport {
    let mut harnesses = vec![
        check_claude(cwd),
        check_copilot(cwd),
        check_amp(cwd),
        check_aider(cwd),
        check_vscode(),
        check_droid(),
        check_opencode(),
    ];
    let existing_ids: HashSet<String> = harnesses.iter().map(|h| h.id.clone()).collect();
    for st in crate::agents::detected_statuses() {
        if existing_ids.contains(&st.id) {
            continue;
        }
        let mut paths = st.paths;
        paths.extend(st.binaries);
        harnesses.push(HarnessReport {
            id: st.id,
            name: st.name,
            detected: true,
            status: if st.native_hooks.is_some() {
                "covered".to_string()
            } else {
                "manual".to_string()
            },
            detail: format!(
                "installed; switch: {}; helpers: {}{}",
                st.config_switch,
                st.coverage,
                st.notes
                    .is_empty()
                    .then(String::new)
                    .unwrap_or_else(|| format!("; {}", st.notes))
            ),
            paths,
            fixable: false,
        });
    }
    harnesses.sort_by_key(|h| (h.id != "claude", h.id.clone()));

    let hooks_dir = util::hooks_dir();
    let git_hooks_path = util::run_real("git", &["config", "--global", "--get", "core.hooksPath"])
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|s| !s.is_empty());
    let hook_scripts_present = ["commit-msg", "pre-push"]
        .iter()
        .all(|h| util::is_executable(&hooks_dir.join(h)));
    let git_hooks_installed =
        git_hooks_path.as_deref() == Some(pstr(&hooks_dir).as_str()) && hook_scripts_present;

    let shim_dir = util::shim_dir();
    let shim_ok = {
        let own = fs::canonicalize(std::env::current_exe().unwrap_or_default()).ok();
        ["git", "gh", "glab"].iter().all(|tool| {
            let shim = shim_dir.join(format!("{}{}", tool, std::env::consts::EXE_SUFFIX));
            match (fs::canonicalize(&shim).ok(), &own) {
                (Some(a), Some(b)) => &a == b,
                _ => false,
            }
        })
    };
    let shim_dir_in_path = std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
        .any(|d| fs::canonicalize(&d).ok() == fs::canonicalize(&shim_dir).ok() || d == shim_dir);
    let shell_integration = shell_marker_present();

    let protection = ProtectionReport {
        git_hooks_installed,
        git_hooks_path,
        expected_hooks_dir: pstr(&hooks_dir),
        hook_scripts_present,
        shims_installed: shim_ok,
        shim_dir: pstr(&shim_dir),
        shim_dir_in_path,
        shell_integration,
        pre_push_mode: cfg.pre_push.clone(),
        config_path: pstr(&util::config_path()),
        native_hooks: crate::native::installed_protocols(),
    };

    DoctorReport {
        harnesses,
        protection,
    }
}

fn rc_files_for_marker_check() -> Vec<PathBuf> {
    // Include recorded rc files plus common ones. Marker lines are unambiguous.
    let mut v = Vec::new();
    if let Ok(state_text) = fs::read_to_string(util::state_path()) {
        if let Ok(vj) = serde_json::from_str::<Value>(&state_text) {
            if let Some(arr) = vj.get("shell_rc_files").and_then(|x| x.as_array()) {
                for a in arr {
                    if let Some(s) = a.as_str() {
                        v.push(PathBuf::from(s));
                    }
                }
            }
        }
    }
    let home = util::home_dir();
    v.push(home.join(".zshrc"));
    v.push(home.join(".bashrc"));
    v.push(home.join(".bash_profile"));
    v.push(home.join(".profile"));
    v.push(home.join(".config").join("fish").join("config.fish"));
    dedup_paths(v)
}

pub fn shell_marker_present() -> bool {
    rc_files_for_marker_check().iter().any(|p| {
        fs::read_to_string(p)
            .map(|s| s.contains("# >>> shameless >>>"))
            .unwrap_or(false)
    })
}

pub fn fix_all(cwd: &Path, dry_run: bool) -> Vec<FixOutcome> {
    vec![
        fix_claude(cwd, dry_run),
        fix_copilot(cwd, dry_run),
        fix_amp(cwd, dry_run),
        fix_aider(cwd, dry_run),
        fix_vscode(dry_run),
        fix_droid(dry_run),
        fix_opencode(dry_run),
    ]
}

pub fn format_report_text(report: &DoctorReport) -> String {
    let mut s = String::new();
    s.push_str("Protection:\n");
    let p = &report.protection;
    s.push_str(&format!(
        "  git hooks: {} (hooksPath={}, expected={}, scripts={})\n",
        if p.git_hooks_installed {
            "installed"
        } else {
            "NOT installed"
        },
        p.git_hooks_path.as_deref().unwrap_or("<unset>"),
        p.expected_hooks_dir,
        p.hook_scripts_present
    ));
    s.push_str(&format!(
        "  PATH shims: {} (dir={}, in_PATH={})\n",
        if p.shims_installed {
            "installed"
        } else {
            "NOT installed"
        },
        p.shim_dir,
        p.shim_dir_in_path
    ));
    s.push_str(&format!(
        "  shell integration: {}, pre-push: {}, config: {}\n",
        if p.shell_integration { "yes" } else { "no" },
        p.pre_push_mode,
        p.config_path
    ));
    s.push_str(&format!(
        "  native harness hooks: {}\n",
        if p.native_hooks.is_empty() {
            "none (run `shameless install --native-hooks`)".to_string()
        } else {
            p.native_hooks.join(", ")
        }
    ));
    s.push_str("Harnesses:\n");
    for h in &report.harnesses {
        let tag = if h.detected {
            h.status.as_str()
        } else {
            "not-installed"
        };
        s.push_str(&format!("  [{}] {} — {}\n", tag, h.name, h.detail));
        for path in &h.paths {
            s.push_str(&format!("      {}\n", path));
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claude_state_parsing() {
        assert_eq!(
            claude_file_state(&serde_json::json!({})),
            ClaudeState::Absent
        );
        assert_eq!(
            claude_file_state(&serde_json::json!({"attribution": false})),
            ClaudeState::Off
        );
        assert_eq!(
            claude_file_state(&serde_json::json!({"attribution": {"commit": "", "pr": ""}})),
            ClaudeState::Off
        );
        assert_eq!(
            claude_file_state(&serde_json::json!({"attribution": {"commit": "", "pr": "x"}})),
            ClaudeState::Partial
        );
        assert_eq!(
            claude_file_state(&serde_json::json!({"includeCoAuthoredBy": false})),
            ClaudeState::LegacyOff
        );
        assert_eq!(
            claude_file_state(&serde_json::json!({"attribution": true})),
            ClaudeState::On
        );
    }

    #[test]
    fn yaml_patch_and_read() {
        let text = "model: gpt-5\nattribute-author: true\n";
        let (out, changed) = patch_yaml_flat(
            text,
            &[("attribute-author", "false"), ("git-commit-verify", "true")],
        );
        assert!(changed);
        assert_eq!(
            yaml_flat_get(&out, "attribute-author").as_deref(),
            Some("false")
        );
        assert_eq!(
            yaml_flat_get(&out, "git-commit-verify").as_deref(),
            Some("true")
        );
        assert_eq!(yaml_flat_get(&out, "model").as_deref(), Some("gpt-5"));
    }
}
