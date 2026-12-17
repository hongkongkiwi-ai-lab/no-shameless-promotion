use crate::config::Config;
use crate::filter::{clean_text, TextKind};
use crate::rules::Matcher;
use crate::scan::{scan_git_revs, scan_text, ScanFinding};
use crate::util;
use anyhow::{Context, Result};
use std::collections::HashSet;
use std::io::Read;
use std::path::Path;

pub fn skip_requested() -> bool {
    match std::env::var("SHAMELESS_SKIP") {
        Ok(v) => !v.is_empty() && v != "0",
        Err(_) => false,
    }
}

pub fn verbose_requested() -> bool {
    match std::env::var("SHAMELESS_VERBOSE") {
        Ok(v) => !v.is_empty() && v != "0",
        Err(_) => false,
    }
}

pub fn commit_msg(path: &Path) -> Result<i32> {
    if skip_requested() {
        return Ok(0);
    }
    let cfg = Config::load_best_effort();
    let matcher = match Matcher::new(&cfg) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("shameless: matcher error (passing commit through): {e}");
            return Ok(0);
        }
    };
    let input = std::fs::read_to_string(path)
        .with_context(|| format!("reading commit message {}", path.display()))?;
    let result = clean_text(&input, TextKind::Commit, &matcher, false);
    if result.changed() {
        util::write_atomic(path, result.text.as_bytes())?;
        if verbose_requested() {
            for r in &result.removed {
                eprintln!(
                    "shameless: removed line {} ({}, {}): {}",
                    r.line, r.finding.brand, r.finding.rule, r.text
                );
            }
        }
    }
    Ok(0)
}

pub fn pre_push_locked(remote: &str, url: &str, matcher: &Matcher, cfg: &Config) -> Result<i32> {
    let mode = cfg.pre_push.to_ascii_lowercase();
    if mode == "off" || skip_requested() {
        return Ok(0);
    }
    let mut input = String::new();
    std::io::stdin().read_to_string(&mut input)?;

    let mut findings: Vec<ScanFinding> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    for line in input.lines() {
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() < 4 {
            continue;
        }
        let local_ref = parts[0];
        let local_sha = parts[1];
        let remote_sha = parts[3];
        if util::is_zero_sha(local_sha) {
            // Deleting a remote ref: nothing new being pushed.
            continue;
        }

        // Annotated tags carry their own message; scan it in addition to commits.
        if local_ref.starts_with("refs/tags/") {
            if let Ok(objtype) = util::run_real_checked("git", &["cat-file", "-t", local_sha]) {
                if objtype.trim() == "tag" {
                    if let Ok(content) =
                        util::run_real_checked("git", &["cat-file", "tag", local_sha])
                    {
                        let msg = content.split_once("\n\n").map(|(_, m)| m).unwrap_or("");
                        for mut f in scan_text(matcher, msg, TextKind::Commit, "tag", false) {
                            f.source = "tag".to_string();
                            f.commit = Some(local_sha.to_string());
                            f.line = None;
                            let key =
                                format!("tag\u{1f}{}\u{1f}{}\u{1f}{}", f.rule, f.brand, f.text);
                            if seen.insert(key) {
                                findings.push(f);
                            }
                        }
                    }
                }
            }
        }

        let rev_args: Vec<String> = if util::is_zero_sha(remote_sha) {
            // New remote branch: scan commits not already in remote-tracking refs.
            let mut probe = vec![
                local_sha.to_string(),
                "--not".to_string(),
                "--remotes".to_string(),
            ];
            if scan_git_revs(matcher, &probe, false).is_err() {
                probe = vec![local_sha.to_string()];
            }
            // If nothing is excluded (e.g. no remote refs), scan the full local history.
            probe
        } else {
            vec![format!("{}..{}", remote_sha, local_sha)]
        };

        match scan_git_revs(matcher, &rev_args, false) {
            Ok(found) => {
                for f in found {
                    let key = format!(
                        "{}\u{1f}{}\u{1f}{}\u{1f}{}",
                        f.commit.as_deref().unwrap_or(""),
                        f.rule,
                        f.brand,
                        f.text
                    );
                    if seen.insert(key) {
                        findings.push(f);
                    }
                }
            }
            Err(e) => {
                if !util::is_zero_sha(remote_sha) {
                    // Remote sha not present locally: fall back to not-yet-fetched refs.
                    let fallback = vec![
                        local_sha.to_string(),
                        "--not".to_string(),
                        "--remotes".to_string(),
                    ];
                    match scan_git_revs(matcher, &fallback, false) {
                        Ok(found) => {
                            for f in found {
                                let key = format!(
                                    "{}\u{1f}{}\u{1f}{}\u{1f}{}",
                                    f.commit.as_deref().unwrap_or(""),
                                    f.rule,
                                    f.brand,
                                    f.text
                                );
                                if seen.insert(key) {
                                    findings.push(f);
                                }
                            }
                        }
                        Err(e2) => {
                            eprintln!(
                                "shameless: pre-push scan skipped for {} ({}): {}",
                                local_ref, local_sha, e2
                            );
                        }
                    }
                } else {
                    eprintln!(
                        "shameless: pre-push scan skipped for {} ({}): {}",
                        local_ref, local_sha, e
                    );
                }
            }
        }
    }

    if findings.is_empty() {
        return Ok(0);
    }

    let header = if mode == "warn" {
        "shameless: WARNING — pushed commits contain vendor attribution:"
    } else {
        "shameless: BLOCKED push — commits contain vendor attribution:"
    };
    eprintln!("{header}");
    for f in findings.iter().take(50) {
        eprintln!(
            "  {} [{}] {} — {}",
            f.commit.as_deref().map(util::short_sha).unwrap_or_default(),
            f.brand,
            f.rule,
            f.text
        );
    }
    if findings.len() > 50 {
        eprintln!("  ... and {} more", findings.len() - 50);
    }
    eprintln!(
        "shameless: rewrite them (git rebase -i / git filter-branch) or strip with `shameless filter --kind commit`."
    );
    eprintln!(
        "shameless: bypass once with `git push --no-verify` or SHAMELESS_SKIP=1 (remote: {} {}).",
        remote, url
    );

    if mode == "warn" {
        Ok(0)
    } else {
        Ok(1)
    }
}

pub fn pre_push(remote: &str, url: &str) -> Result<i32> {
    let cfg = Config::load_best_effort();
    let matcher = match Matcher::new(&cfg) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("shameless: matcher error (pre-push check skipped): {e}");
            return Ok(0);
        }
    };
    pre_push_locked(remote, url, &matcher, &cfg)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use crate::rules::Matcher;

    #[test]
    fn commit_msg_sanitizes_file() {
        let p = util::temp_path("commitmsg-test", ".txt");
        std::fs::write(
            &p,
            "Add thing\n\nCo-Authored-By: Claude Opus 4.5 <noreply@anthropic.com>\n",
        )
        .unwrap();
        commit_msg(&p).unwrap();
        let got = std::fs::read_to_string(&p).unwrap();
        std::fs::remove_file(&p).ok();
        assert_eq!(got, "Add thing\n");
    }

    #[test]
    fn matcher_for_prepush() {
        let m = Matcher::new(&Config::default()).unwrap();
        assert!(m.might_match("Co-authored-by: Codex <noreply@openai.com>"));
    }
}
