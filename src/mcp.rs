use crate::config::Config;
use crate::filter::{clean_body, clean_commit};
use crate::rules::Matcher;
use anyhow::{anyhow, Result};
use serde_json::Value;
use std::ffi::OsString;
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Command, Stdio};

fn tool_is_outward(name: &str) -> bool {
    let l = name.to_lowercase();
    if l.contains("pull_request") || l.contains("pullrequest") || l.contains("merge_request") {
        return true;
    }
    for tok in l.split(|c: char| !c.is_ascii_alphanumeric()) {
        if matches!(
            tok,
            "issue"
                | "issues"
                | "comment"
                | "comments"
                | "review"
                | "reviews"
                | "discussion"
                | "discussions"
                | "release"
                | "releases"
                | "pr"
                | "prs"
                | "mr"
                | "mrs"
        ) {
            return true;
        }
    }
    false
}

fn tool_is_commit(name: &str) -> bool {
    let l = name.to_lowercase();
    l.contains("commit")
        || l.contains("push")
        || l.contains("create_or_update_file")
        || l.contains("update_file")
        || l.contains("push_files")
}

const BODY_ARG_KEYS: &[&str] = &[
    "body",
    "description",
    "comment",
    "comment_body",
    "commentbody",
    "notes",
    "text",
];

fn sanitize_args_value(v: &mut Value, matcher: &Matcher, outward: bool, commit_log: bool) -> bool {
    match v {
        Value::Object(map) => {
            let mut changed = false;
            for (k, val) in map.iter_mut() {
                let kl = k.to_lowercase();
                if let Some(s) = val.as_str() {
                    if outward && BODY_ARG_KEYS.contains(&kl.as_str()) {
                        let cleaned = clean_body(s, matcher).text;
                        if cleaned != s {
                            *val = Value::String(cleaned);
                            changed = true;
                        }
                    } else if (outward || commit_log) && kl == "message" {
                        let cleaned = clean_commit(s, matcher).text;
                        if cleaned != s {
                            *val = Value::String(cleaned);
                            changed = true;
                        }
                    }
                } else if sanitize_args_value(val, matcher, outward, commit_log) {
                    changed = true;
                }
            }
            changed
        }
        Value::Array(arr) => {
            let mut changed = false;
            for val in arr {
                if sanitize_args_value(val, matcher, outward, commit_log) {
                    changed = true;
                }
            }
            changed
        }
        _ => false,
    }
}

/// Public helper used by native agent hooks: sanitizes an MCP tool-call
/// arguments object. Returns true if anything changed.
pub fn sanitize_tool_args(tool_name: &str, args: &mut Value, matcher: &Matcher) -> bool {
    let outward = tool_is_outward(tool_name);
    let commit_log = tool_is_commit(tool_name);
    if !outward && !commit_log {
        return false;
    }
    sanitize_args_value(args, matcher, outward, commit_log)
}

/// Sanitizes an outward-facing tool-call arguments object without checking the
/// tool name (for wrappers that store the real tool name separately).
pub fn sanitize_outward_args(args: &mut Value, matcher: &Matcher) -> bool {
    sanitize_args_value(args, matcher, true, true)
}

/// Sanitizes one newline-terminated JSON-RPC line. Non-JSON-RPC or irrelevant
/// messages are returned byte-for-byte unchanged.
pub fn sanitize_mcp_line(line: &str, matcher: &Matcher) -> String {
    let body = line.trim_end_matches(['\r', '\n']);
    let suffix = &line[body.len()..];
    let Ok(mut val) = serde_json::from_str::<Value>(body) else {
        return line.to_string();
    };
    let method = val.get("method").and_then(|m| m.as_str()).unwrap_or("");
    if method != "tools/call" {
        return line.to_string();
    }
    let Some(tool_name) = val
        .get("params")
        .and_then(|p| p.get("name"))
        .and_then(|n| n.as_str())
    else {
        return line.to_string();
    };
    if !tool_is_outward(tool_name) && !tool_is_commit(tool_name) {
        return line.to_string();
    }
    let outward = tool_is_outward(tool_name);
    let commit_log = tool_is_commit(tool_name);
    let changed = val
        .get_mut("params")
        .and_then(|p| p.get_mut("arguments"))
        .map(|args| sanitize_args_value(args, matcher, outward, commit_log))
        .unwrap_or(false);
    if !changed {
        return line.to_string();
    }
    match serde_json::to_string(&val) {
        Ok(mut s) => {
            s.push_str(suffix);
            s
        }
        Err(_) => line.to_string(),
    }
}

pub fn run_proxy(mut command: Vec<OsString>) -> Result<i32> {
    if command.first().map(|s| s == "--").unwrap_or(false) {
        command.remove(0);
    }
    if command.is_empty() {
        return Err(anyhow!("mcp-proxy requires a command after --"));
    }
    let cfg = Config::load_best_effort();
    let matcher = Matcher::new(&cfg)?;

    let mut child = Command::new(&command[0])
        .args(&command[1..])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .map_err(|e| anyhow!("spawning {}: {}", command[0].to_string_lossy(), e))?;

    let child_stdin = child
        .stdin
        .take()
        .ok_or_else(|| anyhow!("child stdin unavailable"))?;
    let child_stdout = child
        .stdout
        .take()
        .ok_or_else(|| anyhow!("child stdout unavailable"))?;

    // We read client -> server lines, sanitize outgoing tool arguments, write
    // to child. The child's stdout is forwarded unchanged on this thread.
    let writer_thread = std::thread::spawn(move || {
        let stdin = std::io::stdin();
        let mut reader = BufReader::new(stdin.lock());
        let mut out = std::io::BufWriter::new(child_stdin);
        let mut buf: Vec<u8> = Vec::new();
        loop {
            buf.clear();
            match reader.read_until(b'\n', &mut buf) {
                Ok(0) => break,
                Ok(_) => {
                    let line = String::from_utf8_lossy(&buf);
                    let sanitized = sanitize_mcp_line(&line, &matcher);
                    if out.write_all(sanitized.as_bytes()).is_err() {
                        break;
                    }
                    if out.flush().is_err() {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
    });

    let mut reader = BufReader::new(child_stdout);
    let stdout = std::io::stdout();
    let mut stdout = stdout.lock();
    let mut buf: Vec<u8> = Vec::new();
    loop {
        buf.clear();
        match reader.read_until(b'\n', &mut buf) {
            Ok(0) => break,
            Ok(_) => {
                if stdout.write_all(&buf).is_err() {
                    break;
                }
                let _ = stdout.flush();
            }
            Err(_) => break,
        }
    }
    drop(stdout);

    let status = child.wait()?;
    // The writer thread may still be blocked on our stdin; process exit will
    // end it. Do not join indefinitely.
    let _ = writer_thread;
    Ok(status.code().unwrap_or(1))
}

// Keep Read import used in some feature combos.
#[allow(dead_code)]
fn _unused_read(_: &mut dyn Read) {}

#[cfg(test)]
mod tests {
    use super::*;

    fn matcher() -> Matcher {
        Matcher::new(&Config::default()).unwrap()
    }

    #[test]
    fn sanitizes_issue_body_in_tool_call() {
        let m = matcher();
        let line = serde_json::json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {
                "name": "create_issue",
                "arguments": {
                    "owner": "o",
                    "repo": "r",
                    "title": "Bug",
                    "body": "Details\n\n🤖 Generated with [Claude Code](https://claude.com/claude-code)"
                }
            }
        })
        .to_string()
            + "\n";
        let out = sanitize_mcp_line(&line, &m);
        let val: Value = serde_json::from_str(out.trim_end()).unwrap();
        assert_eq!(val["params"]["arguments"]["body"], "Details");
    }

    #[test]
    fn leaves_non_outward_and_responses_alone() {
        let m = matcher();
        let resp = "{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"content\":[]}}\n";
        assert_eq!(sanitize_mcp_line(resp, &m), resp);
        let req = "{\"method\":\"tools/call\",\"params\":{\"name\":\"get_file_contents\",\"arguments\":{\"body\":\"Co-authored-by: Claude <noreply@anthropic.com>\"}}}\n";
        assert_eq!(sanitize_mcp_line(req, &m), req);
    }

    #[test]
    fn cleans_commit_message_args() {
        let m = matcher();
        let line = serde_json::json!({
            "method": "tools/call",
            "params": {
                "name": "push_files",
                "arguments": {"message": "Add docs\n\nCo-authored-by: Codex <noreply@openai.com>"}
            }
        })
        .to_string();
        let out = sanitize_mcp_line(&line, &m);
        let val: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(val["params"]["arguments"]["message"], "Add docs");
    }
}
