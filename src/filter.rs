use crate::rules::{is_horizontal_rule, Finding, Matcher};
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextKind {
    Commit,
    Body,
    Auto,
}

impl TextKind {
    pub fn parse(s: &str) -> Self {
        match s.to_ascii_lowercase().as_str() {
            "commit" | "commit-msg" | "message" | "msg" => TextKind::Commit,
            "body" | "pr" | "pr-body" | "issue" | "comment" | "review" => TextKind::Body,
            _ => TextKind::Auto,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            TextKind::Commit => "commit",
            TextKind::Body => "body",
            TextKind::Auto => "auto",
        }
    }
}

#[derive(Debug, Clone)]
pub struct RemovedLine {
    pub line: usize,
    pub text: String,
    pub finding: Finding,
}

#[derive(Debug, Clone)]
pub struct FilterResult {
    pub text: String,
    pub removed: Vec<RemovedLine>,
}

impl FilterResult {
    pub fn changed(&self) -> bool {
        !self.removed.is_empty()
    }

    pub fn is_clean(&self) -> bool {
        self.removed.is_empty()
    }
}

struct LineRec {
    text: String,
    removed: bool,
}

/// Returns (fence_char, run_length) if the line starts a fence marker.
fn fence_marker(line: &str) -> Option<(char, usize)> {
    let s = line.trim_start();
    let ch = s.chars().next()?;
    if ch != '`' && ch != '~' {
        return None;
    }
    let run = s.chars().take_while(|c| *c == ch).count();
    if run >= 3 {
        Some((ch, run))
    } else {
        None
    }
}

fn is_fence_close(line: &str, open_char: char, open_len: usize) -> bool {
    let Some((ch, run)) = fence_marker(line) else {
        return false;
    };
    if ch != open_char || run < open_len {
        return false;
    }
    let s = line.trim_start();
    let rest: String = s.chars().skip(run).collect();
    rest.trim().is_empty()
}

pub fn clean_text(
    input: &str,
    kind: TextKind,
    matcher: &Matcher,
    aggressive_override: bool,
) -> FilterResult {
    clean_text_with_removals(input, kind, matcher, aggressive_override, None)
}

pub fn clean_text_with_removals(
    input: &str,
    kind: TextKind,
    matcher: &Matcher,
    aggressive_override: bool,
    extra_removals: Option<&std::collections::HashMap<usize, Finding>>,
) -> FilterResult {
    let has_extra = extra_removals.map(|e| !e.is_empty()).unwrap_or(false);
    if input.is_empty() || (!has_extra && !matcher.might_match(input)) {
        return FilterResult {
            text: input.to_string(),
            removed: Vec::new(),
        };
    }

    let had_trailing_newline = input.ends_with('\n');
    let eol = if input.contains("\r\n") { "\r\n" } else { "\n" };
    let mut raw_lines: Vec<&str> = input.split('\n').collect();
    if had_trailing_newline {
        raw_lines.pop();
    }

    let mut records: Vec<LineRec> = Vec::with_capacity(raw_lines.len());
    let mut removed: Vec<RemovedLine> = Vec::new();
    let mut fence: Option<(char, usize)> = None;

    for (idx, raw) in raw_lines.iter().enumerate() {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        let trimmed_start = line.trim_start();

        // Manage fenced code blocks so examples in code are never rewritten.
        if let Some((ch, run)) = fence_marker(trimmed_start) {
            match fence {
                None => {
                    fence = Some((ch, run));
                    records.push(LineRec {
                        text: line.to_string(),
                        removed: false,
                    });
                    continue;
                }
                Some((open_ch, open_len)) => {
                    if is_fence_close(line, open_ch, open_len) {
                        fence = None;
                    }
                    records.push(LineRec {
                        text: line.to_string(),
                        removed: false,
                    });
                    continue;
                }
            }
        }
        if fence.is_some() {
            records.push(LineRec {
                text: line.to_string(),
                removed: false,
            });
            continue;
        }

        if let Some(extra) = extra_removals {
            if let Some(finding) = extra.get(&(idx + 1)) {
                removed.push(RemovedLine {
                    line: idx + 1,
                    text: line.to_string(),
                    finding: finding.clone(),
                });
                records.push(LineRec {
                    text: line.to_string(),
                    removed: true,
                });
                continue;
            }
        }

        if kind == TextKind::Commit {
            if let Some((rewritten, finding)) = matcher.rewrite_line_prefix(line) {
                removed.push(RemovedLine {
                    line: idx + 1,
                    text: line.to_string(),
                    finding,
                });
                records.push(LineRec {
                    text: rewritten,
                    removed: false,
                });
                continue;
            }
        }
        if let Some(finding) = matcher.classify_line(line, aggressive_override) {
            removed.push(RemovedLine {
                line: idx + 1,
                text: line.to_string(),
                finding,
            });
            records.push(LineRec {
                text: line.to_string(),
                removed: true,
            });
        } else {
            records.push(LineRec {
                text: line.to_string(),
                removed: false,
            });
        }
    }

    // If a footer was removed at the end, also drop a decorative horizontal
    // rule that only existed to separate it from the body.
    if !removed.is_empty() {
        loop {
            let last_kept = records
                .iter()
                .rposition(|r| !r.removed && !r.text.trim().is_empty());
            let Some(lk) = last_kept else {
                break;
            };
            let any_removed_after = records[lk + 1..].iter().any(|r| r.removed);
            if any_removed_after && is_horizontal_rule(&records[lk].text) {
                records[lk].removed = true;
                records[lk].text.clear();
            } else {
                break;
            }
        }
    }

    // Trim trailing blank lines.
    while let Some(last) = records.last() {
        if last.removed || last.text.trim().is_empty() {
            records.pop();
        } else {
            break;
        }
    }

    let mut out_lines: Vec<&str> = Vec::new();
    for r in &records {
        if !r.removed {
            out_lines.push(r.text.as_str());
        }
    }

    let mut out = out_lines.join(eol);
    if !out.is_empty() && had_trailing_newline {
        out.push_str(eol);
    }

    FilterResult { text: out, removed }
}

pub fn clean_commit(input: &str, matcher: &Matcher) -> FilterResult {
    clean_text(input, TextKind::Commit, matcher, false)
}

/// Cleans a PR/issue/discussion title. Returns None when unchanged or empty after cleaning.
pub fn clean_title(input: &str, matcher: &Matcher) -> Option<String> {
    let cleaned = clean_body(input, matcher);
    if !cleaned.changed() {
        return None;
    }
    let trimmed = cleaned.text.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

pub fn clean_body(input: &str, matcher: &Matcher) -> FilterResult {
    clean_text(input, TextKind::Body, matcher, false)
}

pub fn clean_file_in_place(
    path: &Path,
    kind: TextKind,
    matcher: &Matcher,
) -> anyhow::Result<FilterResult> {
    let input = std::fs::read_to_string(path)?;
    let result = clean_text(&input, kind, matcher, false);
    if result.changed() {
        crate::util::write_atomic(path, result.text.as_bytes())?;
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use crate::rules::Matcher;

    fn m() -> Matcher {
        Matcher::new(&Config::default()).unwrap()
    }

    #[test]
    fn strips_claude_commit_trailer_and_keeps_body() {
        let input = "Fix parser cache bug\n\nAvoid recomputing cached results.\n\nCo-Authored-By: Claude Opus 4.5 <noreply@anthropic.com>\n";
        let out = clean_commit(input, &m());
        assert_eq!(
            out.text,
            "Fix parser cache bug\n\nAvoid recomputing cached results.\n"
        );
        assert_eq!(out.removed.len(), 1);
    }

    #[test]
    fn cleans_titles() {
        let m = m();
        assert_eq!(
            clean_title(
                "Fix bug\n\n🤖 Generated with [Claude Code](https://claude.com/claude-code)",
                &m
            )
            .as_deref(),
            Some("Fix bug")
        );
        assert!(clean_title("Generated with Codebuff", &m).is_none());
        assert!(clean_title("Normal title", &m).is_none());
    }

    #[test]
    fn strips_aider_prefix_in_commit_mode() {
        let input = "aider: Fix parser cache\n\nCo-authored-by: aider (gpt-5) <aider@aider.chat>\n";
        let out = clean_commit(input, &m());
        assert_eq!(out.text, "Fix parser cache\n");
        assert_eq!(out.removed.len(), 2);
        // Body mode leaves unrelated prose alone.
        let body = clean_body("aider: note in body\n", &m());
        assert_eq!(body.text, "aider: note in body\n");
    }

    #[test]
    fn strips_codex_commit_trailer() {
        let input = "Refactor build\n\nCo-authored-by: Codex <noreply@openai.com>\n";
        let out = clean_commit(input, &m());
        assert_eq!(out.text, "Refactor build\n");
    }

    #[test]
    fn keeps_human_coauthor_and_signed_off() {
        let input = "Fix thing\n\nCo-authored-by: Jane Doe <jane@example.com>\nSigned-off-by: Jane Doe <jane@example.com>\n";
        let out = clean_commit(input, &m());
        assert_eq!(out.text, input);
        assert!(out.is_clean());
    }

    #[test]
    fn cleans_pr_body_and_removes_footer_rule() {
        let input = "## Summary\n\nFix the bug.\n\n---\n\n🤖 Generated with [Claude Code](https://claude.com/claude-code)\n";
        let out = clean_body(input, &m());
        assert_eq!(out.text, "## Summary\n\nFix the bug.\n");
    }

    #[test]
    fn cleans_codex_and_cursor_bodies() {
        let input = "Changes:\n- thing\n\nGenerated with [Codex](https://openai.com/codex/).\n\nMade with Cursor\n";
        let out = clean_body(input, &m());
        assert_eq!(out.text, "Changes:\n- thing\n");
    }

    #[test]
    fn preserves_code_fences() {
        let input = "Docs update:\n\n```md\nMade with Cursor\nCo-authored-by: Codex <noreply@openai.com>\n```\n\nMade with Cursor\n";
        let out = clean_body(input, &m());
        assert_eq!(
            out.text,
            "Docs update:\n\n```md\nMade with Cursor\nCo-authored-by: Codex <noreply@openai.com>\n```\n"
        );
    }

    #[test]
    fn preserves_crlf_and_no_trailing_newline() {
        let input = "Fix\r\n\r\nCo-authored-by: Cursor Agent <cursoragent@cursor.com>";
        let out = clean_commit(input, &m());
        assert_eq!(out.text, "Fix");
    }

    #[test]
    fn strips_amp_trailers_and_footer() {
        let input = "Add feature\n\nAmp-Thread-ID: https://ampcode.com/threads/T-123\nCo-authored-by: Amp <amp@ampcode.com>\n";
        let out = clean_commit(input, &m());
        assert_eq!(out.text, "Add feature\n");
        assert_eq!(out.removed.len(), 2);
    }

    #[test]
    fn strips_devin_issue_footer() {
        let input = "Bug report\n\nSteps to reproduce...\n\n_Built with [Devin](https://devin.ai)_";
        let out = clean_body(input, &m());
        assert_eq!(out.text, "Bug report\n\nSteps to reproduce...");
    }
}
