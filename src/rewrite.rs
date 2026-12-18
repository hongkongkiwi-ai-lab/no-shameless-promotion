use crate::config::Config;
use crate::rules::Matcher;
use crate::scan::{format_findings_text, scan_git_revs};
use crate::util;
use anyhow::{anyhow, Context, Result};
use std::process::Command;

#[derive(Debug, Clone)]
pub struct RewriteOptions {
    pub range: Option<String>,
    pub dry_run: bool,
}

fn resolve_range(range: Option<&str>) -> Result<Vec<String>> {
    if let Some(r) = range.map(|s| s.trim()).filter(|s| !s.is_empty()) {
        if r.starts_with('-') {
            return Ok(r.split_whitespace().map(|s| s.to_string()).collect());
        }
        return Ok(vec![r.to_string()]);
    }
    let upstream = Command::new("git")
        .args([
            "rev-parse",
            "--abbrev-ref",
            "--symbolic-full-name",
            "@{upstream}",
        ])
        .output();
    if let Ok(o) = upstream {
        if o.status.success() {
            let up = String::from_utf8_lossy(&o.stdout).trim().to_string();
            if !up.is_empty() {
                return Ok(vec![format!("{up}..HEAD")]);
            }
        }
    }
    Err(anyhow!(
        "no upstream branch detected; pass --range <rev-range> (for example origin/main..HEAD) or --range --all"
    ))
}

pub fn run(opts: &RewriteOptions) -> Result<i32> {
    let inside = Command::new("git")
        .args(["rev-parse", "--is-inside-work-tree"])
        .output()
        .context("running git")?;
    if !inside.status.success() || String::from_utf8_lossy(&inside.stdout).trim() != "true" {
        return Err(anyhow!("not inside a git work tree"));
    }

    let range_args = resolve_range(opts.range.as_deref())?;
    let cfg = Config::load_best_effort();
    let matcher = Matcher::new(&cfg)?;
    let findings = scan_git_revs(&matcher, &range_args, false)?;
    let has_message_findings = findings.iter().any(|f| !f.rule.starts_with("identity:"));
    let identity_only = !findings.is_empty() && !has_message_findings;

    if opts.dry_run {
        if findings.is_empty() {
            println!("shameless: no attribution found in range");
            return Ok(0);
        }
        print!(
            "{}",
            format_findings_text(&crate::scan::ScanReport { findings })
        );
        if has_message_findings {
            println!(
                "shameless: would rewrite commit messages in range with `git filter-branch --msg-filter`"
            );
        }
        if identity_only {
            println!("shameless: findings are identity-only; commit messages need no rewrite");
        }
        return Ok(if has_message_findings { 1 } else { 0 });
    }

    if !has_message_findings {
        if identity_only {
            println!("shameless: findings are identity-only; commit messages need no rewrite");
            return Ok(0);
        }
        println!("shameless: no attribution found in range");
        return Ok(0);
    }

    let bin = std::env::current_exe()
        .and_then(|p| std::fs::canonicalize(&p).or(Ok(p)))
        .context("resolving shameless binary")?;
    let msg_filter = format!(
        "{} filter --kind commit",
        util::shell_single_quote(&bin.to_string_lossy())
    );

    println!(
        "shameless: rewriting commit messages in {} with backup refs under refs/original/",
        range_args.join(" ")
    );
    let mut cmd = Command::new("git");
    cmd.args([
        "filter-branch",
        "--msg-filter",
        &msg_filter,
        "--force",
        "--",
    ]);
    for a in &range_args {
        cmd.arg(a);
    }
    let status = cmd.status().context("running git filter-branch")?;
    if !status.success() {
        return Err(anyhow!(
            "git filter-branch failed (exit {:?}); check git status/refs/original",
            status.code()
        ));
    }
    println!("shameless: rewrite complete; inspect `git log --oneline` and remove refs/original/* backups when satisfied");
    Ok(0)
}
