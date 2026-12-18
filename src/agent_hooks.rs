use crate::config::Config;
use crate::mcp::sanitize_tool_args;
use crate::rules::Matcher;
use crate::util;
use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Protocol {
    Claude,
    Codex,
    Gemini,
    Antigravity,
    Cursor,
    Copilot,
    Qoder,
    CodeBuddy,
    Devin,
    Droid,
}

impl Protocol {
    pub fn parse(s: &str) -> Result<Self> {
        match s.to_ascii_lowercase().as_str() {
            "claude" | "claude-code" => Ok(Protocol::Claude),
            "codex" | "codex-cli" => Ok(Protocol::Codex),
            "gemini" | "gemini-cli" => Ok(Protocol::Gemini),
            "antigravity" | "agy" => Ok(Protocol::Antigravity),
            "cursor" | "cursor-cli" | "grok" | "grok-build" => Ok(Protocol::Cursor),
            "copilot" | "copilot-cli" => Ok(Protocol::Copilot),
            "qoder" | "qoder-cli" => Ok(Protocol::Qoder),
            "codebuddy" | "codebuddy-cli" | "workbuddy" => Ok(Protocol::CodeBuddy),
            "devin" | "devin-cli" => Ok(Protocol::Devin),
            "droid" | "factory" | "factory-droid" => Ok(Protocol::Droid),
            other => Err(anyhow!(
                "unknown hook protocol '{other}' (use claude, codex, gemini, antigravity, cursor, copilot, qoder, codebuddy, devin, droid)"
            )),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Protocol::Claude => "claude",
            Protocol::Codex => "codex",
            Protocol::Gemini => "gemini",
            Protocol::Antigravity => "antigravity",
            Protocol::Cursor => "cursor",
            Protocol::Copilot => "copilot",
            Protocol::Qoder => "qoder",
            Protocol::CodeBuddy => "codebuddy",
            Protocol::Devin => "devin",
            Protocol::Droid => "droid",
        }
    }
}

pub const SESSION_REMINDER: &str = "Policy (shameless): Never add AI-vendor attribution, co-author trailers, or advertising to git commits, pull requests, issues, comments, reviews, or releases. Do not add Co-Authored-By/Co-authored-by, Made-with, Assisted-by, Generated with/by, or emoji credit lines, and do not add AI company or product names as attribution. Write messages as a human author would.";

/// Prefixes a simple shell command's leading git/gh/glab invocation with
/// `<shameless> shim <tool>` so the transparent shim rewrites the arguments.
/// Returns None when the command does not begin with one of those tools.
pub fn prefix_shim_command(cmd: &str, bin: &Path) -> Option<String> {
    let bytes = cmd.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    loop {
        if i >= bytes.len() {
            return None;
        }
        let start = i;
        let mut j = i;
        let mut quote: Option<u8> = None;
        let mut escaped = false;
        while j < bytes.len() {
            let c = bytes[j];
            if escaped {
                escaped = false;
                j += 1;
                continue;
            }
            if let Some(q) = quote {
                if c == b'\\' && q == b'"' {
                    escaped = true;
                } else if c == q {
                    quote = None;
                }
                j += 1;
                continue;
            }
            if c == b'\'' || c == b'"' {
                quote = Some(c);
                j += 1;
                continue;
            }
            if c.is_ascii_whitespace() {
                break;
            }
            j += 1;
        }
        if j == start {
            return None;
        }
        let tok = &cmd[start..j];
        if let Some((name, _)) = tok.split_once('=') {
            let valid_name = !name.is_empty()
                && !name.as_bytes()[0].is_ascii_digit()
                && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
            if valid_name {
                i = j;
                while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                    i += 1;
                }
                continue;
            }
        }
        if tok.starts_with('\'') || tok.starts_with('"') {
            return None;
        }
        let base = Path::new(tok)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(tok);
        let tool = match base {
            "git" | "gh" | "glab" => base,
            _ => return None,
        };
        let replacement = format!("{} shim {}", util::cli_quote(&bin.to_string_lossy()), tool);
        let mut out = String::with_capacity(cmd.len() + replacement.len() + 1);
        out.push_str(&cmd[..start]);
        out.push_str(&replacement);
        out.push_str(&cmd[j..]);
        return Some(out);
    }
}

fn get_tool_arguments_object(v: &Value) -> Option<Value> {
    if v.is_object() {
        Some(v.clone())
    } else if let Some(s) = v.as_str() {
        serde_json::from_str::<Value>(s)
            .ok()
            .filter(|x| x.is_object())
    } else {
        None
    }
}

fn shell_tool_matches(protocol: Protocol, tool: &str) -> bool {
    let t = tool.to_lowercase();
    match protocol {
        Protocol::Devin => matches!(t.as_str(), "exec" | "bash" | "shell"),
        Protocol::Droid => matches!(t.as_str(), "execute" | "bash" | "shell"),
        _ => matches!(t.as_str(), "bash" | "shell"),
    }
}

fn claude_like(protocol: Protocol, input: &Value, matcher: &Matcher, bin: &Path) -> Option<Value> {
    let tool = input.get("tool_name").and_then(|v| v.as_str())?;
    let tool_input = input.get("tool_input")?;
    let mut updated: Option<Value> = None;

    if shell_tool_matches(protocol, tool) {
        if let Some(cmd) = tool_input.get("command").and_then(|v| v.as_str()) {
            if let Some(new_cmd) = prefix_shim_command(cmd, bin) {
                updated = Some(json!({ "command": new_cmd }));
            }
        }
    } else if tool.starts_with("mcp__") || tool.to_lowercase().contains("mcp") {
        if let Some(obj) = tool_input.as_object() {
            let mut args = Value::Object(obj.clone());
            if sanitize_tool_args(tool, &mut args, matcher) {
                updated = Some(args);
            }
        }
    }

    let updated = updated?;
    match protocol {
        Protocol::Claude | Protocol::Qoder | Protocol::Devin | Protocol::Droid => {
            // Omitting permissionDecision keeps the normal permission flow while
            // still applying the modified input (Qoder/Devin/Droid merge it).
            Some(json!({
                "hookSpecificOutput": {
                    "hookEventName": "PreToolUse",
                    "updatedInput": updated
                }
            }))
        }
        Protocol::Codex => {
            // Codex requires permissionDecision:"allow" alongside updatedInput.
            Some(json!({
                "hookSpecificOutput": {
                    "hookEventName": "PreToolUse",
                    "permissionDecision": "allow",
                    "updatedInput": updated
                }
            }))
        }
        Protocol::CodeBuddy => {
            // CodeBuddy uses the Claude-compatible schema but names the rewrite field
            // `modifiedInput` rather than `updatedInput`.
            Some(json!({
                "hookSpecificOutput": {
                    "hookEventName": "PreToolUse",
                    "modifiedInput": updated
                }
            }))
        }
        _ => None,
    }
}

fn gemini(input: &Value, matcher: &Matcher, bin: &Path) -> Option<Value> {
    let tool = input.get("tool_name").and_then(|v| v.as_str())?;
    let tool_input = input.get("tool_input")?;
    if tool == "run_shell_command" {
        let cmd = tool_input.get("command").and_then(|v| v.as_str())?;
        let new_cmd = prefix_shim_command(cmd, bin)?;
        Some(json!({
            "hookSpecificOutput": {
                "tool_input": { "command": new_cmd }
            }
        }))
    } else if tool.starts_with("mcp_") || tool.to_lowercase().contains("mcp") {
        let mut args = get_tool_arguments_object(tool_input)?;
        if sanitize_tool_args(tool, &mut args, matcher) {
            Some(json!({
                "hookSpecificOutput": { "tool_input": args }
            }))
        } else {
            None
        }
    } else {
        None
    }
}

fn antigravity(input: &Value, matcher: &Matcher, bin: &Path) -> Option<Value> {
    let tool = input.pointer("/toolCall/name").and_then(|v| v.as_str())?;
    let args = input.pointer("/toolCall/args")?;

    if tool == "run_command" {
        let cmd = args.get("CommandLine").and_then(|v| v.as_str())?;
        let new_cmd = prefix_shim_command(cmd, bin)?;
        return Some(json!({ "overwrite": { "CommandLine": new_cmd } }));
    }

    if tool == "call_mcp_tool" {
        let nested_tool = args
            .get("ToolName")
            .and_then(|v| v.as_str())
            .unwrap_or("mcp_tool");
        let nested_args = args.get("Arguments")?;
        let mut val = get_tool_arguments_object(nested_args)?;
        if sanitize_tool_args(nested_tool, &mut val, matcher) {
            return Some(json!({ "overwrite": { "Arguments": val } }));
        }
        return None;
    }

    if tool.starts_with("mcp_") || tool.to_lowercase().contains("mcp") {
        let mut val = args.clone();
        if sanitize_tool_args(tool, &mut val, matcher) {
            return Some(json!({ "overwrite": val }));
        }
    }
    None
}

fn cursor(input: &Value, matcher: &Matcher, bin: &Path) -> Option<Value> {
    let tool = input.get("tool_name").and_then(|v| v.as_str())?;
    let tool_input = input.get("tool_input")?;

    if tool == "Shell" || tool == "shell" {
        let cmd = tool_input.get("command").and_then(|v| v.as_str())?;
        let new_cmd = prefix_shim_command(cmd, bin)?;
        let mut updated = tool_input.clone();
        updated["command"] = Value::String(new_cmd);
        return Some(json!({
            "permission": "allow",
            "updated_input": updated
        }));
    }

    let name = tool.strip_prefix("MCP:").unwrap_or(tool);
    if tool.starts_with("MCP:") || name.to_lowercase().contains("mcp") {
        let mut args = get_tool_arguments_object(tool_input)?;
        if sanitize_tool_args(name, &mut args, matcher) {
            return Some(json!({
                "permission": "allow",
                "updated_input": args
            }));
        }
    }
    None
}

fn copilot(input: &Value, matcher: &Matcher, bin: &Path) -> Option<Value> {
    let tool = input
        .get("toolName")
        .or_else(|| input.get("tool_name"))
        .and_then(|v| v.as_str())?;
    let args_val = input.get("toolArgs").or_else(|| input.get("tool_input"))?;
    let mut args = get_tool_arguments_object(args_val)?;
    let mut changed = false;

    if tool.eq_ignore_ascii_case("bash") {
        if let Some(cmd) = args.get("command").and_then(|v| v.as_str()) {
            if let Some(new_cmd) = prefix_shim_command(cmd, bin) {
                args["command"] = Value::String(new_cmd);
                changed = true;
            }
        }
    } else if sanitize_tool_args(tool, &mut args, matcher) {
        changed = true;
    }

    if changed {
        Some(json!({ "modifiedArgs": args }))
    } else {
        None
    }
}

pub fn transform_pretooluse(
    protocol: Protocol,
    input: &Value,
    matcher: &Matcher,
    bin: &Path,
) -> Option<Value> {
    match protocol {
        Protocol::Claude
        | Protocol::Codex
        | Protocol::Qoder
        | Protocol::CodeBuddy
        | Protocol::Devin
        | Protocol::Droid => claude_like(protocol, input, matcher, bin),
        Protocol::Gemini => gemini(input, matcher, bin),
        Protocol::Antigravity => antigravity(input, matcher, bin),
        Protocol::Cursor => cursor(input, matcher, bin),
        Protocol::Copilot => copilot(input, matcher, bin),
    }
}

pub fn session_start_response(protocol: Protocol) -> Value {
    let text = SESSION_REMINDER;
    match protocol {
        Protocol::Claude
        | Protocol::Codex
        | Protocol::Qoder
        | Protocol::CodeBuddy
        | Protocol::Devin
        | Protocol::Droid => json!({
            "hookSpecificOutput": {
                "hookEventName": "SessionStart",
                "additionalContext": text
            }
        }),
        Protocol::Gemini => json!({
            "hookSpecificOutput": { "additionalContext": text }
        }),
        Protocol::Antigravity => json!({
            "injectSteps": [
                { "systemMessage": { "systemMessage": text } }
            ]
        }),
        Protocol::Cursor => json!({ "additional_context": text }),
        Protocol::Copilot => json!({ "additionalContext": text }),
    }
}

fn current_bin() -> PathBuf {
    let p = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("shameless"));
    std::fs::canonicalize(&p).unwrap_or(p)
}

pub fn run_pretooluse(protocol_str: &str) -> Result<i32> {
    let protocol = Protocol::parse(protocol_str)?;
    let cfg = Config::load_best_effort();
    let input_text = util::read_stdin_to_string().unwrap_or_default();
    if !cfg.enabled || !cfg.shims {
        return Ok(0);
    }
    let matcher = match Matcher::new(&cfg) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("shameless: hook matcher error: {e}");
            return Ok(0);
        }
    };
    let Ok(input) = serde_json::from_str::<Value>(&input_text) else {
        return Ok(0);
    };
    let bin = current_bin();
    if let Some(out) = transform_pretooluse(protocol, &input, &matcher, &bin) {
        if std::env::var("SHAMELESS_VERBOSE")
            .map(|v| v != "0")
            .unwrap_or(false)
        {
            eprintln!("shameless: rewrote pretooluse for {:?}", protocol);
        }
        println!("{}", serde_json::to_string(&out)?);
    }
    Ok(0)
}

pub fn run_session_start(protocol_str: &str) -> Result<i32> {
    let protocol = Protocol::parse(protocol_str)?;
    let cfg = Config::load_best_effort();
    let _ = util::read_stdin_to_string();
    if !cfg.enabled {
        return Ok(0);
    }
    println!(
        "{}",
        serde_json::to_string(&session_start_response(protocol))?
    );
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    fn m() -> Matcher {
        Matcher::new(&Config::default()).unwrap()
    }

    fn bin() -> PathBuf {
        PathBuf::from("/opt/shameless")
    }

    #[test]
    fn prefixes_simple_commands() {
        let got = prefix_shim_command("git commit -m \"Fix parser\"", &bin()).unwrap();
        assert_eq!(got, "'/opt/shameless' shim git commit -m \"Fix parser\"");

        let got = prefix_shim_command("FOO=1 /usr/bin/git push", &bin()).unwrap();
        assert_eq!(got, "FOO=1 '/opt/shameless' shim git push");

        let got = prefix_shim_command("gh pr create --body 'x'", &bin()).unwrap();
        assert_eq!(got, "'/opt/shameless' shim gh pr create --body 'x'");

        assert!(prefix_shim_command("cd repo && git commit", &bin()).is_none());
        assert!(prefix_shim_command("sudo git commit", &bin()).is_none());
        assert!(prefix_shim_command("echo git commit", &bin()).is_none());
        assert!(prefix_shim_command("'git' commit", &bin()).is_none());
    }

    #[test]
    fn claude_rewrites_bash_command() {
        let input = json!({
            "tool_name": "Bash",
            "tool_input": {"command": "git commit -m \"Fix bug\""}
        });
        let out = transform_pretooluse(Protocol::Claude, &input, &m(), &bin()).unwrap();
        let cmd = out
            .pointer("/hookSpecificOutput/updatedInput/command")
            .unwrap()
            .as_str()
            .unwrap();
        assert!(cmd.starts_with("'/opt/shameless' shim git commit"));
        assert!(out
            .pointer("/hookSpecificOutput/permissionDecision")
            .is_none());
    }

    #[test]
    fn codex_rewrites_mcp_issue_body() {
        let input = json!({
            "tool_name": "mcp__github__create_issue",
            "tool_input": {
                "owner": "o",
                "repo": "r",
                "title": "Bug",
                "body": "Details\n\n🤖 Generated with [Claude Code](https://claude.com/claude-code)"
            }
        });
        let out = transform_pretooluse(Protocol::Codex, &input, &m(), &bin()).unwrap();
        assert_eq!(
            out.pointer("/hookSpecificOutput/permissionDecision")
                .unwrap(),
            "allow"
        );
        assert_eq!(
            out.pointer("/hookSpecificOutput/updatedInput/body")
                .unwrap(),
            "Details"
        );
    }

    #[test]
    fn claude_leaves_clean_calls_untouched() {
        let input = json!({
            "tool_name": "Bash",
            "tool_input": {"command": "npm test"}
        });
        assert!(transform_pretooluse(Protocol::Claude, &input, &m(), &bin()).is_none());
        let input = json!({
            "tool_name": "mcp__filesystem__read_file",
            "tool_input": {"path": "/tmp/x"}
        });
        assert!(transform_pretooluse(Protocol::Claude, &input, &m(), &bin()).is_none());
    }

    #[test]
    fn gemini_rewrites_shell_and_mcp() {
        let input = json!({
            "tool_name": "run_shell_command",
            "tool_input": {"command": "gh pr create --body \"x\""}
        });
        let out = transform_pretooluse(Protocol::Gemini, &input, &m(), &bin()).unwrap();
        let cmd = out
            .pointer("/hookSpecificOutput/tool_input/command")
            .unwrap()
            .as_str()
            .unwrap();
        assert!(cmd.starts_with("'/opt/shameless' shim gh pr create"));

        let input = json!({
            "tool_name": "mcp_github_create_issue",
            "tool_input": {"body": "Body\n\nMade with Cursor"}
        });
        let out = transform_pretooluse(Protocol::Gemini, &input, &m(), &bin()).unwrap();
        assert_eq!(
            out.pointer("/hookSpecificOutput/tool_input/body").unwrap(),
            "Body"
        );
    }

    #[test]
    fn antigravity_rewrites_shell_and_nested_mcp() {
        let input = json!({
            "toolCall": {"name": "run_command", "args": {"CommandLine": "git commit -m x"}}
        });
        let out = transform_pretooluse(Protocol::Antigravity, &input, &m(), &bin()).unwrap();
        let cmd = out
            .pointer("/overwrite/CommandLine")
            .unwrap()
            .as_str()
            .unwrap();
        assert!(cmd.starts_with("'/opt/shameless' shim git"));

        let input = json!({
            "toolCall": {
                "name": "call_mcp_tool",
                "args": {
                    "ServerName": "github",
                    "ToolName": "create_issue",
                    "Arguments": {"body": "Body\n\nMade with Cursor"}
                }
            }
        });
        let out = transform_pretooluse(Protocol::Antigravity, &input, &m(), &bin()).unwrap();
        assert_eq!(out.pointer("/overwrite/Arguments/body").unwrap(), "Body");
    }

    #[test]
    fn cursor_rewrites_shell_and_mcp() {
        let input = json!({
            "tool_name": "Shell",
            "tool_input": {"command": "git commit -m x", "working_directory": "/repo"}
        });
        let out = transform_pretooluse(Protocol::Cursor, &input, &m(), &bin()).unwrap();
        assert_eq!(out.pointer("/permission").unwrap(), "allow");
        let cmd = out
            .pointer("/updated_input/command")
            .unwrap()
            .as_str()
            .unwrap();
        assert!(cmd.starts_with("'/opt/shameless' shim git"));
        assert_eq!(
            out.pointer("/updated_input/working_directory").unwrap(),
            "/repo"
        );

        let input = json!({
            "tool_name": "MCP:create_issue",
            "tool_input": {"body": "Body\n\nGenerated with Codebuff"}
        });
        let out = transform_pretooluse(Protocol::Cursor, &input, &m(), &bin()).unwrap();
        assert_eq!(out.pointer("/updated_input/body").unwrap(), "Body");
    }

    #[test]
    fn copilot_rewrites_camel_and_pascal_shapes() {
        let input = json!({
            "toolName": "bash",
            "toolArgs": {"command": "git commit -m x"}
        });
        let out = transform_pretooluse(Protocol::Copilot, &input, &m(), &bin()).unwrap();
        let cmd = out
            .pointer("/modifiedArgs/command")
            .unwrap()
            .as_str()
            .unwrap();
        assert!(cmd.starts_with("'/opt/shameless' shim git"));

        let input = json!({
            "hook_event_name": "PreToolUse",
            "tool_name": "github_create_issue",
            "tool_input": {"body": "Body\n\nGenerated with Freebuff"}
        });
        let out = transform_pretooluse(Protocol::Copilot, &input, &m(), &bin()).unwrap();
        assert_eq!(out.pointer("/modifiedArgs/body").unwrap(), "Body");
    }

    #[test]
    fn qoder_rewrites_shell_with_updated_input() {
        let input = json!({
            "hook_event_name": "PreToolUse",
            "tool_name": "Bash",
            "tool_input": {"command": "git commit -m x"}
        });
        let out = transform_pretooluse(Protocol::Qoder, &input, &m(), &bin()).unwrap();
        let cmd = out
            .pointer("/hookSpecificOutput/updatedInput/command")
            .unwrap()
            .as_str()
            .unwrap();
        assert!(cmd.starts_with("'/opt/shameless' shim git"));
    }

    #[test]
    fn codebuddy_uses_modified_input() {
        let input = json!({
            "tool_name": "Bash",
            "tool_input": {"command": "gh pr create --body x"}
        });
        let out = transform_pretooluse(Protocol::CodeBuddy, &input, &m(), &bin()).unwrap();
        let cmd = out
            .pointer("/hookSpecificOutput/modifiedInput/command")
            .unwrap()
            .as_str()
            .unwrap();
        assert!(cmd.starts_with("'/opt/shameless' shim gh"));
        assert!(out.pointer("/hookSpecificOutput/updatedInput").is_none());

        let input = json!({
            "tool_name": "mcp__github__create_issue",
            "tool_input": {"body": "Body\n\nGenerated with Codebuff"}
        });
        let out = transform_pretooluse(Protocol::CodeBuddy, &input, &m(), &bin()).unwrap();
        assert_eq!(
            out.pointer("/hookSpecificOutput/modifiedInput/body")
                .unwrap(),
            "Body"
        );
    }

    #[test]
    fn devin_handles_exec_and_mcp() {
        let input = json!({
            "hook_event_name": "PreToolUse",
            "tool_name": "exec",
            "tool_input": {"command": "git commit -m x"}
        });
        let out = transform_pretooluse(Protocol::Devin, &input, &m(), &bin()).unwrap();
        let cmd = out
            .pointer("/hookSpecificOutput/updatedInput/command")
            .unwrap()
            .as_str()
            .unwrap();
        assert!(cmd.starts_with("'/opt/shameless' shim git"));

        let input = json!({
            "tool_name": "mcp__github__create_issue",
            "tool_input": {"body": "Body\n\nGenerated with Devin"}
        });
        let out = transform_pretooluse(Protocol::Devin, &input, &m(), &bin()).unwrap();
        assert_eq!(
            out.pointer("/hookSpecificOutput/updatedInput/body")
                .unwrap(),
            "Body"
        );
    }

    #[test]
    fn droid_handles_execute_and_mcp() {
        let input = json!({
            "hook_event_name": "PreToolUse",
            "tool_name": "Execute",
            "tool_input": {"command": "git commit -m x"}
        });
        let out = transform_pretooluse(Protocol::Droid, &input, &m(), &bin()).unwrap();
        let cmd = out
            .pointer("/hookSpecificOutput/updatedInput/command")
            .unwrap()
            .as_str()
            .unwrap();
        assert!(cmd.starts_with("'/opt/shameless' shim git"));
        assert!(out
            .pointer("/hookSpecificOutput/permissionDecision")
            .is_none());

        let input = json!({
            "tool_name": "mcp__github__create_issue",
            "tool_input": {"body": "Body\n\nCo-authored-by: Codebuff <noreply@codebuff.com>"}
        });
        let out = transform_pretooluse(Protocol::Droid, &input, &m(), &bin()).unwrap();
        assert_eq!(
            out.pointer("/hookSpecificOutput/updatedInput/body")
                .unwrap(),
            "Body"
        );
    }

    #[test]
    fn session_start_outputs_each_shape() {
        assert!(session_start_response(Protocol::Claude)
            .pointer("/hookSpecificOutput/additionalContext")
            .is_some());
        assert!(session_start_response(Protocol::Codex)
            .pointer("/hookSpecificOutput/additionalContext")
            .is_some());
        assert!(session_start_response(Protocol::Gemini)
            .pointer("/hookSpecificOutput/additionalContext")
            .is_some());
        assert!(session_start_response(Protocol::Antigravity)
            .pointer("/injectSteps/0/systemMessage/systemMessage")
            .is_some());
        assert!(session_start_response(Protocol::Cursor)
            .pointer("/additional_context")
            .is_some());
        assert!(session_start_response(Protocol::Copilot)
            .pointer("/additionalContext")
            .is_some());
    }
}
