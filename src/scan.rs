use crate::filter::TextKind;
use crate::rules::Matcher;
use crate::util;
use anyhow::{Context, Result};
use serde::Serialize;
use std::collections::HashSet;

#[derive(Debug, Clone, Serialize)]
pub struct ScanFinding {
    pub source: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<usize>,
    pub rule: String,
    pub brand: String,
    pub text: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ScanReport {
    pub findings: Vec<ScanFinding>,
}

impl ScanReport {
    pub fn is_clean(&self) -> bool {
        self.findings.is_empty()
    }
}

/// Scans arbitrary text, honoring fenced code blocks like the filter does.
pub fn scan_text(
    matcher: &Matcher,
    text: &str,
    kind: TextKind,
    source: &str,
    aggressive_override: bool,
) -> Vec<ScanFinding> {
    let mut out = Vec::new();
    if text.is_empty() || !matcher.might_match(text) {
        return out;
    }
    let raw_lines: Vec<&str> = text.split('\n').collect();
    let mut fence: Option<(char, usize)> = None;
    for (idx, raw) in raw_lines.iter().enumerate() {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        let s = line.trim_start();
        let ch_opt = s.chars().next();
        let marker = ch_opt.and_then(|ch| {
            if ch == '`' || ch == '~' {
                let run = s.chars().take_while(|c| *c == ch).count();
                if run >= 3 {
                    return Some((ch, run));
                }
            }
            None
        });
        if let Some((ch, run)) = marker {
            match fence {
                None => {
                    fence = Some((ch, run));
                    continue;
                }
                Some((open_ch, open_len)) => {
                    let rest: String = s.chars().skip(run).collect();
                    if ch == open_ch && run >= open_len && rest.trim().is_empty() {
                        fence = None;
                    }
                    continue;
                }
            }
        }
        if fence.is_some() {
            continue;
        }
        if kind == TextKind::Commit {
            if let Some((_rewritten, finding)) = matcher.rewrite_line_prefix(line) {
                out.push(ScanFinding {
                    source: source.to_string(),
                    commit: None,
                    line: Some(idx + 1),
                    rule: finding.rule,
                    brand: finding.brand,
                    text: line.trim().to_string(),
                });
                continue;
            }
        }
        if let Some(finding) = matcher.classify_line(line, aggressive_override) {
            out.push(ScanFinding {
                source: source.to_string(),
                commit: None,
                line: Some(idx + 1),
                rule: finding.rule,
                brand: finding.brand,
                text: line.trim().to_string(),
            });
        }
    }
    out
}

#[derive(Debug, Clone)]
struct LogRecord {
    hash: String,
    author_name: String,
    author_email: String,
    committer_name: String,
    committer_email: String,
    message: String,
}

fn parse_log_records(raw: &str) -> Vec<LogRecord> {
    let mut out = Vec::new();
    for rec in raw.split('\u{1e}') {
        let rec = rec.trim_start_matches('\n');
        if rec.trim().is_empty() {
            continue;
        }
        let parts: Vec<&str> = rec.splitn(6, '\u{1f}').collect();
        if parts.len() < 6 {
            continue;
        }
        let hash = parts[0].trim();
        if hash.is_empty() {
            continue;
        }
        let msg = parts[5].strip_suffix('\n').unwrap_or(parts[5]);
        out.push(LogRecord {
            hash: hash.to_string(),
            author_name: parts[1].trim().to_string(),
            author_email: parts[2].trim().to_string(),
            committer_name: parts[3].trim().to_string(),
            committer_email: parts[4].trim().to_string(),
            message: msg.to_string(),
        });
    }
    out
}

fn identity_findings(matcher: &Matcher, rec: &LogRecord, source: &str) -> Vec<ScanFinding> {
    let mut out = Vec::new();
    for (rule, name, email) in [
        ("identity:author", &rec.author_name, &rec.author_email),
        (
            "identity:committer",
            &rec.committer_name,
            &rec.committer_email,
        ),
    ] {
        if let Some(hit) = matcher.identity_agent(name, email) {
            out.push(ScanFinding {
                source: source.to_string(),
                commit: Some(rec.hash.clone()),
                line: None,
                rule: rule.to_string(),
                brand: hit.label,
                text: format!("{name} <{email}>"),
            });
        }
    }
    out
}

/// Scans commits selected by `git log` revision arguments.
pub fn scan_git_revs(
    matcher: &Matcher,
    rev_args: &[String],
    aggressive_override: bool,
) -> Result<Vec<ScanFinding>> {
    let mut args: Vec<String> = vec![
        "log".to_string(),
        "--no-color".to_string(),
        "--format=%H%x1f%an%x1f%ae%x1f%cn%x1f%ce%x1f%B%x1e".to_string(),
    ];
    args.extend(rev_args.iter().cloned());
    let arg_refs: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    let raw = util::run_real_checked("git", &arg_refs)?;
    let mut out = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for rec in parse_log_records(&raw) {
        if !seen.insert(rec.hash.clone()) {
            continue;
        }
        for mut f in scan_text(
            matcher,
            &rec.message,
            TextKind::Commit,
            &rec.hash,
            aggressive_override,
        ) {
            f.commit = Some(rec.hash.clone());
            f.source = "commit".to_string();
            f.line = None;
            out.push(f);
        }
        out.extend(identity_findings(matcher, &rec, "identity"));
    }
    Ok(out)
}

pub fn scan_commit_range(
    matcher: &Matcher,
    range: &str,
    aggressive_override: bool,
) -> Result<Vec<ScanFinding>> {
    trace_log(matcher, &[range.to_string()], aggressive_override)
}

fn trace_log(
    matcher: &Matcher,
    rev_args: &[String],
    aggressive_override: bool,
) -> Result<Vec<ScanFinding>> {
    scan_git_revs(matcher, rev_args, aggressive_override)
}

/// Scans commit messages supplied directly (e.g. from a GitHub push payload).
pub fn scan_messages(
    matcher: &Matcher,
    messages: &[(String, String)],
    aggressive_override: bool,
) -> Vec<ScanFinding> {
    let mut out = Vec::new();
    for (hash, msg) in messages {
        for mut f in scan_text(matcher, msg, TextKind::Commit, hash, aggressive_override) {
            f.commit = Some(hash.clone());
            f.source = "commit".to_string();
            f.line = None;
            out.push(f);
        }
    }
    out
}

pub fn format_findings_text(report: &ScanReport) -> String {
    let mut s = String::new();
    for f in &report.findings {
        if let Some(commit) = &f.commit {
            let short = util::short_sha(commit);
            s.push_str(&format!(
                "{}: [{}] {} — {}\n",
                short, f.brand, f.rule, f.text
            ));
        } else if let Some(line) = f.line {
            s.push_str(&format!(
                "{}:{}: [{}] {} — {}\n",
                f.source, line, f.brand, f.rule, f.text
            ));
        } else {
            s.push_str(&format!(
                "{}: [{}] {} — {}\n",
                f.source, f.brand, f.rule, f.text
            ));
        }
    }
    s
}

pub fn ensure_git_repo() -> Result<()> {
    util::run_real_checked("git", &["rev-parse", "--git-dir"])
        .map(|_| ())
        .context("not in a git repository")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    #[test]
    fn parses_log_records() {
        let raw = "abc123\u{1f}Alice\u{1f}alice@example.com\u{1f}Alice\u{1f}alice@example.com\u{1f}Subject\n\nBody\n\u{1e}def456\u{1f}Bot\u{1f}bot@example.com\u{1f}Bot\u{1f}bot@example.com\u{1f}Second\n\nCo-authored-by: Codex <noreply@openai.com>\n\u{1e}";
        let recs = parse_log_records(raw);
        assert_eq!(recs.len(), 2);
        assert_eq!(recs[0].hash, "abc123");
        assert_eq!(recs[0].author_name, "Alice");
        assert!(recs[1].message.contains("Codex"));
    }

    #[test]
    fn scans_text_lines() {
        let m = Matcher::new(&Config::default()).unwrap();
        let text = "Hello\nCo-authored-by: Claude <noreply@anthropic.com>\nDone\n";
        let f = scan_text(&m, text, TextKind::Commit, "stdin", false);
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].line, Some(2));
    }
}
