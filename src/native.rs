use crate::util;
use anyhow::{anyhow, Result};
use serde_json::{json, Map, Value};
use std::fs;
use std::path::Path;

pub const PROTOCOLS: &[&str] = &[
    "claude",
    "codex",
    "gemini",
    "antigravity",
    "cursor",
    "copilot",
    "qoder",
    "codebuddy",
    "devin",
    "droid",
];

fn bin_quote(bin: &Path) -> String {
    util::cli_quote(&bin.to_string_lossy())
}

fn hook_command(bin: &Path, kind: &str, protocol: &str) -> String {
    format!("{} hook {} --protocol {}", bin_quote(bin), kind, protocol)
}

fn marker(kind: &str, protocol: &str) -> String {
    format!("hook {} --protocol {}", kind, protocol)
}

fn value_has_protocol_marker(v: &Value, protocol: &str) -> bool {
    match v {
        Value::String(s) => {
            s.contains(&marker("pretooluse", protocol))
                || s.contains(&marker("session-start", protocol))
        }
        Value::Array(a) => a.iter().any(|x| value_has_protocol_marker(x, protocol)),
        Value::Object(o) => o.values().any(|x| value_has_protocol_marker(x, protocol)),
        _ => false,
    }
}

fn value_has_any_protocol_marker(v: &Value) -> bool {
    PROTOCOLS.iter().any(|p| value_has_protocol_marker(v, p))
}

fn program_or_dir(prog: &str, dir: &Path) -> bool {
    util::command_exists_in_path(prog) || dir.exists()
}

pub fn detected_protocols() -> Vec<&'static str> {
    let home = util::home_dir();
    let mut out = Vec::new();
    if program_or_dir("claude", &home.join(".claude")) {
        out.push("claude");
    }
    if program_or_dir("codex", &home.join(".codex")) {
        out.push("codex");
    }
    if program_or_dir("gemini", &home.join(".gemini")) {
        out.push("gemini");
    }
    if home.join(".gemini/config").exists()
        || home.join(".gemini/antigravity").exists()
        || home.join(".gemini/antigravity-cli").exists()
        || home.join(".gemini/antigravity-ide").exists()
        || util::command_exists_in_path("agy")
    {
        out.push("antigravity");
    }
    if program_or_dir("cursor", &home.join(".cursor"))
        || util::command_exists_in_path("cursor-agent")
    {
        out.push("cursor");
    }
    if program_or_dir("copilot", &home.join(".copilot")) {
        out.push("copilot");
    }
    if program_or_dir("qoder", &home.join(".qoder")) {
        out.push("qoder");
    }
    if program_or_dir("codebuddy", &home.join(".codebuddy")) {
        out.push("codebuddy");
    }
    if program_or_dir("devin", &home.join(".config/devin")) {
        out.push("devin");
    }
    if program_or_dir("droid", &home.join(".factory")) {
        out.push("droid");
    }
    out
}

fn load_json_object(path: &Path) -> Result<Map<String, Value>> {
    if !path.exists() {
        return Ok(Map::new());
    }
    let text = fs::read_to_string(path)?;
    match util::parse_json_or_jsonc(&text)? {
        Value::Object(m) => Ok(m),
        _ => Err(anyhow!("top-level value is not a JSON object")),
    }
}

fn write_config(
    path: &Path,
    value: &Value,
    existed: bool,
    dry_run: bool,
    description: &str,
    actions: &mut Vec<String>,
    errors: &mut Vec<String>,
) {
    if dry_run {
        actions.push(format!("would {description} in {}", path.display()));
        return;
    }
    let backup = if existed {
        match util::backup_file(path) {
            Ok(b) => b,
            Err(e) => {
                errors.push(format!("{}: {e}", path.display()));
                return;
            }
        }
    } else {
        None
    };
    match util::write_json_file(path, value) {
        Ok(()) => {
            if let Some(b) = backup {
                actions.push(format!(
                    "{description} in {} (backup: {})",
                    path.display(),
                    b.display()
                ));
            } else {
                actions.push(format!("{description} in {}", path.display()));
            }
        }
        Err(e) => errors.push(format!("{}: {e}", path.display())),
    }
}

/// Adds our entries to a Claude/Codex-style config (`{"hooks": {Event: [...]}}`)
/// or an unwrapped event map (`{Event: [...]}`) when `wrapped` is false.
fn install_event_hooks(
    protocol: &str,
    path: &Path,
    event_specs: &[(&str, Option<&str>, &str, u64, bool)],
    wrapped: bool,
    dry_run: bool,
    actions: &mut Vec<String>,
    errors: &mut Vec<String>,
) -> Result<()> {
    let existed = path.exists();
    let before = load_json_object(path)?;
    let (mut hooks, mut rest) = if wrapped {
        let mut rest = before.clone();
        let hv = match rest.remove("hooks") {
            Some(Value::Object(o)) => o,
            Some(_) => return Err(anyhow!("'hooks' is not an object")),
            None => Map::new(),
        };
        (hv, rest)
    } else {
        (before.clone(), Map::new())
    };

    // Remove stale entries for this protocol from every event array.
    for (_k, arr_val) in hooks.iter_mut() {
        if let Some(arr) = arr_val.as_array_mut() {
            arr.retain(|entry| !value_has_protocol_marker(entry, protocol));
        }
    }
    for (event, matcher, command, timeout, preserve_risk) in event_specs {
        let arr_val = hooks
            .entry((*event).to_string())
            .or_insert_with(|| Value::Array(Vec::new()));
        let Some(arr) = arr_val.as_array_mut() else {
            return Err(anyhow!("hooks.{event} is not an array"));
        };
        let mut handler = json!({
            "type": "command",
            "command": command,
            "timeout": timeout
        });
        if *preserve_risk {
            handler["preserveRiskLevel"] = json!(true);
        }
        let entry = match matcher {
            Some(m) => json!({ "matcher": m, "hooks": [handler] }),
            None => json!({ "hooks": [handler] }),
        };
        arr.push(entry);
    }
    let after = if wrapped {
        rest.insert("hooks".to_string(), Value::Object(hooks));
        Value::Object(rest)
    } else {
        Value::Object(hooks)
    };
    if after == Value::Object(before) {
        return Ok(());
    }
    write_config(
        path,
        &after,
        existed,
        dry_run,
        &format!("installed native hooks for {}", protocol),
        actions,
        errors,
    );
    Ok(())
}

fn install_antigravity(
    path: &Path,
    bin: &Path,
    dry_run: bool,
    actions: &mut Vec<String>,
    errors: &mut Vec<String>,
) -> Result<()> {
    let existed = path.exists();
    let before = load_json_object(path)?;
    let mut map = before.clone();
    map.insert(
        "shameless".to_string(),
        json!({
            "enabled": true,
            "SessionStart": [
                {
                    "type": "command",
                    "command": hook_command(bin, "session-start", "antigravity"),
                    "timeout": 15
                }
            ],
            "PreToolUse": [
                {
                    "matcher": "run_command|call_mcp_tool|mcp_.*",
                    "hooks": [
                        {
                            "type": "command",
                            "command": hook_command(bin, "pretooluse", "antigravity"),
                            "timeout": 15
                        }
                    ]
                }
            ]
        }),
    );
    let after = Value::Object(map);
    if after == Value::Object(before) {
        return Ok(());
    }
    write_config(
        path,
        &after,
        existed,
        dry_run,
        "installed native hooks for antigravity",
        actions,
        errors,
    );
    Ok(())
}

fn install_cursor(
    path: &Path,
    bin: &Path,
    dry_run: bool,
    actions: &mut Vec<String>,
    errors: &mut Vec<String>,
) -> Result<()> {
    let existed = path.exists();
    let before = load_json_object(path)?;
    let mut map = before.clone();
    map.entry("version".to_string()).or_insert(json!(1));
    let hooks_val = map
        .entry("hooks".to_string())
        .or_insert_with(|| Value::Object(Map::new()));
    let Some(hooks) = hooks_val.as_object_mut() else {
        return Err(anyhow!("'hooks' is not an object"));
    };
    for arr_val in hooks.values_mut() {
        if let Some(arr) = arr_val.as_array_mut() {
            arr.retain(|entry| !value_has_protocol_marker(entry, "cursor"));
        }
    }
    let start_cmd = hook_command(bin, "session-start", "cursor");
    let pre_cmd = hook_command(bin, "pretooluse", "cursor");
    hooks
        .entry("sessionStart".to_string())
        .or_insert_with(|| Value::Array(Vec::new()))
        .as_array_mut()
        .ok_or_else(|| anyhow!("hooks.sessionStart is not an array"))?
        .push(json!({ "command": start_cmd, "timeout": 15 }));
    hooks
        .entry("preToolUse".to_string())
        .or_insert_with(|| Value::Array(Vec::new()))
        .as_array_mut()
        .ok_or_else(|| anyhow!("hooks.preToolUse is not an array"))?
        .push(json!({
            "command": pre_cmd,
            "matcher": "Shell|MCP:.*",
            "timeout": 15
        }));
    let after = Value::Object(map);
    if after == Value::Object(before) {
        return Ok(());
    }
    write_config(
        path,
        &after,
        existed,
        dry_run,
        "installed native hooks for cursor",
        actions,
        errors,
    );
    Ok(())
}

fn install_copilot(
    path: &Path,
    bin: &Path,
    dry_run: bool,
    actions: &mut Vec<String>,
    errors: &mut Vec<String>,
) -> Result<()> {
    let existed = path.exists();
    let value = json!({
        "version": 1,
        "hooks": {
            "sessionStart": [
                {
                    "type": "command",
                    "command": hook_command(bin, "session-start", "copilot"),
                    "timeoutSec": 15
                }
            ],
            "preToolUse": [
                {
                    "type": "command",
                    "command": hook_command(bin, "pretooluse", "copilot"),
                    "timeoutSec": 15
                }
            ]
        }
    });
    let unchanged = existed
        && util::read_json_file(path)
            .map(|v| v == value)
            .unwrap_or(false);
    if unchanged {
        return Ok(());
    }
    write_config(
        path,
        &value,
        existed,
        dry_run,
        "installed native hooks for copilot",
        actions,
        errors,
    );
    Ok(())
}

pub fn install_native_hooks(
    bin: &Path,
    dry_run: bool,
    actions: &mut Vec<String>,
    errors: &mut Vec<String>,
) -> Vec<&'static str> {
    let home = util::home_dir();
    let mut installed = Vec::new();
    for protocol in detected_protocols() {
        let res: Result<()> = match protocol {
            "claude" => {
                let pre = hook_command(bin, "pretooluse", "claude");
                let start = hook_command(bin, "session-start", "claude");
                install_event_hooks(
                    protocol,
                    &home.join(".claude/settings.json"),
                    &[
                        ("PreToolUse", Some("Bash|mcp__.*"), pre.as_str(), 10, false),
                        ("SessionStart", None, start.as_str(), 10, false),
                    ],
                    true,
                    dry_run,
                    actions,
                    errors,
                )
            }
            "codex" => {
                let pre = hook_command(bin, "pretooluse", "codex");
                let start = hook_command(bin, "session-start", "codex");
                install_event_hooks(
                    protocol,
                    &home.join(".codex/hooks.json"),
                    &[
                        ("PreToolUse", Some("Bash|mcp__.*"), pre.as_str(), 10, false),
                        ("SessionStart", None, start.as_str(), 10, false),
                    ],
                    true,
                    dry_run,
                    actions,
                    errors,
                )
            }
            "gemini" => {
                let pre = hook_command(bin, "pretooluse", "gemini");
                let start = hook_command(bin, "session-start", "gemini");
                install_event_hooks(
                    protocol,
                    &home.join(".gemini/settings.json"),
                    &[
                        (
                            "BeforeTool",
                            Some("run_shell_command|mcp_.*"),
                            pre.as_str(),
                            10_000,
                            false,
                        ),
                        ("SessionStart", None, start.as_str(), 10_000, false),
                    ],
                    true,
                    dry_run,
                    actions,
                    errors,
                )
            }
            "antigravity" => install_antigravity(
                &home.join(".gemini/config/hooks.json"),
                bin,
                dry_run,
                actions,
                errors,
            ),
            "cursor" => install_cursor(
                &home.join(".cursor/hooks.json"),
                bin,
                dry_run,
                actions,
                errors,
            ),
            "copilot" => install_copilot(
                &home.join(".copilot/hooks/shameless.json"),
                bin,
                dry_run,
                actions,
                errors,
            ),
            "qoder" => {
                let pre = hook_command(bin, "pretooluse", "qoder");
                let start = hook_command(bin, "session-start", "qoder");
                install_event_hooks(
                    protocol,
                    &home.join(".qoder/settings.json"),
                    &[
                        ("PreToolUse", Some("Bash|mcp__.*"), pre.as_str(), 10, false),
                        ("SessionStart", None, start.as_str(), 10, false),
                    ],
                    true,
                    dry_run,
                    actions,
                    errors,
                )
            }
            "codebuddy" => {
                let pre = hook_command(bin, "pretooluse", "codebuddy");
                let start = hook_command(bin, "session-start", "codebuddy");
                install_event_hooks(
                    protocol,
                    &home.join(".codebuddy/settings.json"),
                    &[
                        ("PreToolUse", Some("Bash|mcp__.*"), pre.as_str(), 10, false),
                        ("SessionStart", None, start.as_str(), 10, false),
                    ],
                    true,
                    dry_run,
                    actions,
                    errors,
                )
            }
            "devin" => {
                let pre = hook_command(bin, "pretooluse", "devin");
                let start = hook_command(bin, "session-start", "devin");
                install_event_hooks(
                    protocol,
                    &home.join(".config/devin/config.json"),
                    &[
                        (
                            "PreToolUse",
                            Some("^(exec|Bash)$|^mcp__.*"),
                            pre.as_str(),
                            10,
                            false,
                        ),
                        ("SessionStart", None, start.as_str(), 10, false),
                    ],
                    true,
                    dry_run,
                    actions,
                    errors,
                )
            }
            "droid" => {
                let pre = hook_command(bin, "pretooluse", "droid");
                let start = hook_command(bin, "session-start", "droid");
                install_event_hooks(
                    protocol,
                    &home.join(".factory/settings.json"),
                    &[
                        ("PreToolUse", Some("*"), pre.as_str(), 15, true),
                        ("SessionStart", None, start.as_str(), 15, false),
                    ],
                    true,
                    dry_run,
                    actions,
                    errors,
                )
            }
            _ => continue,
        };
        match res {
            Ok(()) => installed.push(protocol),
            Err(e) => errors.push(format!("native hooks ({protocol}): {e}")),
        }
    }
    installed
}

fn clean_event_hooks_file(
    path: &Path,
    dry_run: bool,
    actions: &mut Vec<String>,
    errors: &mut Vec<String>,
) {
    if !path.exists() {
        return;
    }
    let before = match load_json_object(path) {
        Ok(m) => m,
        Err(e) => {
            errors.push(format!("{}: {e}", path.display()));
            return;
        }
    };
    let mut map = before.clone();
    if let Some(hooks_val) = map.get_mut("hooks") {
        if let Some(hooks) = hooks_val.as_object_mut() {
            for arr_val in hooks.values_mut() {
                if let Some(arr) = arr_val.as_array_mut() {
                    arr.retain(|entry| !value_has_any_protocol_marker(entry));
                }
            }
        }
    }
    let after = Value::Object(map);
    if after == Value::Object(before) {
        return;
    }
    write_config(
        path,
        &after,
        true,
        dry_run,
        "removed shameless native hook entries",
        actions,
        errors,
    );
}

fn clean_unwrapped_event_hooks_file(
    path: &Path,
    dry_run: bool,
    actions: &mut Vec<String>,
    errors: &mut Vec<String>,
) {
    if !path.exists() {
        return;
    }
    let before = match load_json_object(path) {
        Ok(m) => m,
        Err(e) => {
            errors.push(format!("{}: {e}", path.display()));
            return;
        }
    };
    let mut map = before.clone();
    for arr_val in map.values_mut() {
        if let Some(arr) = arr_val.as_array_mut() {
            arr.retain(|entry| !value_has_any_protocol_marker(entry));
        }
    }
    let after = Value::Object(map);
    if after == Value::Object(before) {
        return;
    }
    write_config(
        path,
        &after,
        true,
        dry_run,
        "removed shameless native hook entries",
        actions,
        errors,
    );
}

fn clean_antigravity(
    path: &Path,
    dry_run: bool,
    actions: &mut Vec<String>,
    errors: &mut Vec<String>,
) {
    if !path.exists() {
        return;
    }
    let before = match load_json_object(path) {
        Ok(m) => m,
        Err(e) => {
            errors.push(format!("{}: {e}", path.display()));
            return;
        }
    };
    let mut map = before.clone();
    map.remove("shameless");
    let after = Value::Object(map);
    if after == Value::Object(before) {
        return;
    }
    write_config(
        path,
        &after,
        true,
        dry_run,
        "removed shameless native hooks entry",
        actions,
        errors,
    );
}

pub fn remove_native_hooks(dry_run: bool, actions: &mut Vec<String>, errors: &mut Vec<String>) {
    let home = util::home_dir();
    clean_event_hooks_file(
        &home.join(".claude/settings.json"),
        dry_run,
        actions,
        errors,
    );
    clean_event_hooks_file(&home.join(".codex/hooks.json"), dry_run, actions, errors);
    clean_event_hooks_file(
        &home.join(".gemini/settings.json"),
        dry_run,
        actions,
        errors,
    );
    clean_antigravity(
        &home.join(".gemini/config/hooks.json"),
        dry_run,
        actions,
        errors,
    );
    clean_event_hooks_file(&home.join(".cursor/hooks.json"), dry_run, actions, errors);
    clean_event_hooks_file(&home.join(".qoder/settings.json"), dry_run, actions, errors);
    clean_event_hooks_file(
        &home.join(".codebuddy/settings.json"),
        dry_run,
        actions,
        errors,
    );
    clean_event_hooks_file(
        &home.join(".config/devin/config.json"),
        dry_run,
        actions,
        errors,
    );
    clean_event_hooks_file(
        &home.join(".factory/settings.json"),
        dry_run,
        actions,
        errors,
    );
    clean_unwrapped_event_hooks_file(&home.join(".factory/hooks.json"), dry_run, actions, errors);
    let copilot = home.join(".copilot/hooks/shameless.json");
    if copilot.exists() {
        if dry_run {
            actions.push(format!("would remove {}", copilot.display()));
        } else {
            match fs::remove_file(&copilot) {
                Ok(()) => actions.push(format!("removed {}", copilot.display())),
                Err(e) => errors.push(format!("{}: {e}", copilot.display())),
            }
        }
    }
}

fn file_has_marker(path: &Path, protocol: &str) -> bool {
    let Ok(v) = util::read_json_file(path) else {
        return false;
    };
    value_has_protocol_marker(&v, protocol)
}

pub fn installed_protocols() -> Vec<String> {
    let home = util::home_dir();
    let mut out = Vec::new();
    if file_has_marker(&home.join(".claude/settings.json"), "claude") {
        out.push("claude".to_string());
    }
    if file_has_marker(&home.join(".codex/hooks.json"), "codex") {
        out.push("codex".to_string());
    }
    if file_has_marker(&home.join(".gemini/settings.json"), "gemini") {
        out.push("gemini".to_string());
    }
    let ant = home.join(".gemini/config/hooks.json");
    if ant.exists() {
        if let Ok(Value::Object(m)) = util::read_json_file(&ant) {
            if m.contains_key("shameless") {
                out.push("antigravity".to_string());
            }
        }
    }
    if file_has_marker(&home.join(".cursor/hooks.json"), "cursor") {
        out.push("cursor".to_string());
    }
    if file_has_marker(&home.join(".copilot/hooks/shameless.json"), "copilot") {
        out.push("copilot".to_string());
    }
    if file_has_marker(&home.join(".qoder/settings.json"), "qoder") {
        out.push("qoder".to_string());
    }
    if file_has_marker(&home.join(".codebuddy/settings.json"), "codebuddy") {
        out.push("codebuddy".to_string());
    }
    if file_has_marker(&home.join(".config/devin/config.json"), "devin") {
        out.push("devin".to_string());
    }
    if file_has_marker(&home.join(".factory/settings.json"), "droid")
        || file_has_marker(&home.join(".factory/hooks.json"), "droid")
    {
        out.push("droid".to_string());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn detects_protocol_markers_recursively() {
        let v = json!({"hooks":{"PreToolUse":[{"hooks":[{"command":"'/x/shameless' hook pretooluse --protocol claude"}]}]}});
        assert!(value_has_protocol_marker(&v, "claude"));
        assert!(!value_has_protocol_marker(&v, "codex"));
        let other = json!({"hooks":{"SessionStart":[{"hooks":[{"command":"foo"}]}]}});
        assert!(!value_has_any_protocol_marker(&other));
    }

    #[test]
    fn path_marker_helpers() {
        assert!(
            hook_command(Path::new("/bin/shameless"), "pretooluse", "cursor")
                .contains(" hook pretooluse --protocol cursor")
        );
        let q = hook_command(Path::new("/tmp/a'b/shameless"), "pretooluse", "claude");
        assert!(
            q.contains("'/tmp/a'\\''b/shameless' hook pretooluse --protocol claude"),
            "{q}"
        );
    }
}
