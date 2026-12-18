use crate::config::Config;
use crate::llm;
use crate::rules::branch_agent_with;
use crate::rules::Matcher;
use crate::scan::{format_findings_text, scan_git_revs, scan_messages, ScanFinding, ScanReport};
use crate::util;
use anyhow::{anyhow, Context, Result};
use serde_json::{json, Value};
use std::env;
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, Default)]
pub struct ActionOptions {
    pub dry_run: bool,
    pub no_fix: bool,
}

pub struct GhApi {
    token: String,
    base: String,
}

pub fn resolve_token() -> Option<String> {
    if let Some(v) = env::var("SHAMELESS_GITHUB_TOKEN_FILE")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .and_then(|p| fs::read_to_string(p).ok())
    {
        let t = v.trim();
        if !t.is_empty() {
            return Some(t.to_string());
        }
    }
    if let Some(v) = env::var("SHAMELESS_GITHUB_TOKEN_CMD")
        .ok()
        .filter(|v| !v.trim().is_empty())
    {
        if let Ok(o) = std::process::Command::new("sh").arg("-c").arg(&v).output() {
            if o.status.success() {
                let t = String::from_utf8_lossy(&o.stdout).trim().to_string();
                if !t.is_empty() {
                    return Some(t);
                }
            }
        }
    }
    for key in [
        "SHAMELESS_GITHUB_TOKEN",
        "GITHUB_TOKEN",
        "GH_TOKEN",
        "INPUT_GITHUB_TOKEN",
        "INPUT_GITHUB-TOKEN",
    ] {
        if let Ok(v) = env::var(key) {
            let t = v.trim();
            if !t.is_empty() {
                return Some(t.to_string());
            }
        }
    }
    None
}

pub fn github_graphql_url(api_base: &str) -> String {
    if let Ok(url) = env::var("SHAMELESS_GITHUB_GRAPHQL_URL") {
        if !url.trim().is_empty() {
            return url;
        }
    }
    let base = api_base.trim_end_matches('/');
    if let Some(prefix) = base.strip_suffix("/api/v3") {
        format!("{prefix}/api/graphql")
    } else {
        format!("{base}/graphql")
    }
}

impl GhApi {
    pub fn new(token: String) -> Self {
        let base = env::var("SHAMELESS_GITHUB_API_URL")
            .unwrap_or_else(|_| "https://api.github.com".to_string());
        Self {
            token,
            base: base.trim_end_matches('/').to_string(),
        }
    }

    pub fn request(&self, method: &str, path: &str, body: Option<Value>) -> Result<Value> {
        let url = format!("{}{}", self.base, path);
        self.request_url(method, &url, body)
    }

    fn request_url(&self, method: &str, url: &str, body: Option<Value>) -> Result<Value> {
        let auth = format!("Bearer {}", self.token);
        let req = ureq::request(method, url)
            .set("Authorization", &auth)
            .set("Accept", "application/vnd.github+json")
            .set("X-GitHub-Api-Version", "2022-11-28")
            .set("User-Agent", "shameless");
        let resp = match body {
            Some(b) => req.send_json(b),
            None => req.call(),
        };
        match resp {
            Ok(resp) => {
                let status = resp.status();
                let text = resp.into_string().unwrap_or_default();
                if text.trim().is_empty() {
                    Ok(json!({"status": status}))
                } else {
                    serde_json::from_str::<Value>(&text)
                        .map_err(|e| anyhow!("invalid JSON from GitHub ({status}): {e}"))
                }
            }
            Err(ureq::Error::Status(code, resp)) => {
                let text = resp.into_string().unwrap_or_default();
                Err(anyhow!(
                    "GitHub API {} {} -> {}: {}",
                    method,
                    url,
                    code,
                    text.chars().take(300).collect::<String>()
                ))
            }
            Err(e) => Err(anyhow!("GitHub API {} {} failed: {}", method, url, e)),
        }
    }

    pub fn get_json(&self, path: &str) -> Result<Value> {
        self.request("GET", path, None)
    }

    pub fn update_fields(&self, method: &str, path: &str, fields: Value) -> Result<()> {
        self.request(method, path, Some(fields))?;
        Ok(())
    }

    pub fn update_body(&self, method: &str, path: &str, body: &str) -> Result<()> {
        self.update_fields(method, path, json!({ "body": body }))
    }

    pub fn graphql(&self, query: &str, variables: Value) -> Result<Value> {
        let url = github_graphql_url(&self.base);
        self.request_url(
            "POST",
            &url,
            Some(json!({"query": query, "variables": variables})),
        )
    }
}

fn repo_full_name(payload: &Value) -> Option<String> {
    if let Some(s) = payload
        .get("repository")
        .and_then(|r| r.get("full_name"))
        .and_then(|s| s.as_str())
    {
        return Some(s.to_string());
    }
    let owner = payload
        .pointer("/repository/owner/login")
        .and_then(|s| s.as_str())?;
    let name = payload
        .get("repository")
        .and_then(|r| r.get("name"))
        .and_then(|s| s.as_str())?;
    Some(format!("{owner}/{name}"))
}

fn identity_violations(
    matcher: &Matcher,
    sha: &str,
    label: &str,
    name: &str,
    email: &str,
) -> Option<String> {
    matcher.identity_agent(name, email).map(|hit| {
        format!(
            "commit {} identity:{} is {} — {} <{}>",
            util::short_sha(sha),
            label,
            hit.label,
            name,
            email
        )
    })
}

fn identity_violations_from_commit_json(
    matcher: &Matcher,
    commit: &Value,
    api_shape: bool,
) -> Vec<String> {
    let root = if api_shape {
        commit.get("commit").unwrap_or(commit)
    } else {
        commit
    };
    let sha = commit
        .get("sha")
        .or_else(|| commit.get("id"))
        .and_then(|s| s.as_str())
        .unwrap_or("");
    let mut out = Vec::new();
    for label in ["author", "committer"] {
        if let Some(obj) = root.get(label) {
            let name = obj.get("name").and_then(|s| s.as_str()).unwrap_or("");
            let email = obj.get("email").and_then(|s| s.as_str()).unwrap_or("");
            if let Some(v) = identity_violations(matcher, sha, label, name, email) {
                out.push(v);
            }
        }
    }
    out
}

fn finding_lines(findings: &[ScanFinding]) -> Vec<String> {
    findings
        .iter()
        .map(|f| {
            if let Some(c) = &f.commit {
                format!(
                    "commit {} [{}] {} — {}",
                    util::short_sha(c),
                    f.brand,
                    f.rule,
                    f.text
                )
            } else {
                format!("[{}] {} — {}", f.brand, f.rule, f.text)
            }
        })
        .collect()
}

type PrCommitScan = (Vec<(String, String)>, Vec<String>);

fn fetch_pr_commits(
    api: &GhApi,
    repo: &str,
    number: u64,
    matcher: &Matcher,
) -> Result<PrCommitScan> {
    let mut out = Vec::new();
    let mut identity_bad = Vec::new();
    for page in 1..=10 {
        let path = format!("/repos/{repo}/pulls/{number}/commits?per_page=100&page={page}");
        let arr = api.get_json(&path)?;
        let Some(items) = arr.as_array() else {
            return Err(anyhow!("unexpected PR commits response"));
        };
        for item in items {
            let sha = item
                .get("sha")
                .and_then(|s| s.as_str())
                .unwrap_or("")
                .to_string();
            let msg = item
                .pointer("/commit/message")
                .and_then(|s| s.as_str())
                .unwrap_or("")
                .to_string();
            if !sha.is_empty() {
                identity_bad.extend(identity_violations_from_commit_json(matcher, item, true));
                out.push((sha, msg));
            }
        }
        if items.len() < 100 {
            break;
        }
    }
    Ok((out, identity_bad))
}

struct Ctx<'a> {
    matcher: &'a Matcher,
    cfg: &'a Config,
    opts: &'a ActionOptions,
    api: Option<GhApi>,
    fix_body_enabled: bool,
    violations: Vec<String>,
    fixed: Vec<String>,
    info: Vec<String>,
}

impl<'a> Ctx<'a> {
    fn add_identities(&mut self, found: Vec<String>) {
        if found.is_empty() {
            return;
        }
        match self.cfg.check_identities.to_ascii_lowercase().as_str() {
            "off" => {}
            "warn" => {
                for f in found {
                    self.info.push(format!("warning: {f}"));
                }
            }
            _ => self.violations.extend(found),
        }
    }

    fn check_branch(&mut self, branch: &str) {
        let mode = self.cfg.branch_names.to_ascii_lowercase();
        if mode == "off" {
            return;
        }
        if let Some(hit) = branch_agent_with(branch, &self.cfg.extra_branch_prefixes) {
            let msg = format!("branch name '{}' carries the {} prefix", branch, hit.label);
            if mode == "warn" {
                self.info.push(format!("warning: {msg}"));
            } else {
                self.violations.push(msg);
            }
        }
    }

    fn fix_title(&mut self, what: &str, api_path: &str, title: &str) {
        let Some(cleaned) = llm::clean_title_auto(title, self.matcher, self.cfg, "title", false)
        else {
            return;
        };
        let can_fix = self.fix_body_enabled && !self.opts.dry_run && self.api.is_some();
        if self.fix_body_enabled && self.opts.dry_run {
            self.info
                .push(format!("[dry-run] would clean {what} at {api_path}: title"));
            return;
        }
        if can_fix {
            let api = self.api.as_ref().unwrap();
            match api.update_fields("PATCH", api_path, json!({ "title": cleaned })) {
                Ok(()) => {
                    self.fixed.push(format!("cleaned {what} at {api_path}"));
                    return;
                }
                Err(e) => self
                    .violations
                    .push(format!("{what} has attribution and PATCH failed: {e}")),
            }
        }
        self.violations.push(format!("{what}: title attribution"));
    }

    fn fix_graphql(&mut self, what: &str, node_id: &str, body: &str, query: &str) {
        let cleaned = llm::clean_body_auto(body, self.matcher, self.cfg, "body", false);
        if !cleaned.changed() {
            return;
        }
        let removed_desc: Vec<String> = cleaned
            .removed
            .iter()
            .map(|r| format!("line {} [{}] {}", r.line, r.finding.brand, r.finding.rule))
            .collect();
        let can_fix = self.fix_body_enabled && !self.opts.dry_run && self.api.is_some();
        if self.fix_body_enabled && self.opts.dry_run {
            self.info.push(format!(
                "[dry-run] would clean {what}: {}",
                removed_desc.join("; ")
            ));
            return;
        }
        if can_fix {
            let api = self.api.as_ref().unwrap();
            match api.graphql(query, json!({ "id": node_id, "body": cleaned.text })) {
                Ok(_) => {
                    self.fixed.push(format!(
                        "cleaned {what} (removed {} line(s))",
                        cleaned.removed.len()
                    ));
                    return;
                }
                Err(e) => {
                    self.violations
                        .push(format!("{what} has attribution and GraphQL failed: {e}"));
                }
            }
        }
        for desc in removed_desc {
            self.violations.push(format!("{what}: {desc}"));
        }
    }

    fn fix_body(&mut self, what: &str, api_path: &str, body: &str) {
        self.fix_body_method(what, api_path, body, "PATCH");
    }

    fn fix_body_method(&mut self, what: &str, api_path: &str, body: &str, method: &str) {
        let cleaned = llm::clean_body_auto(body, self.matcher, self.cfg, "body", false);
        if !cleaned.changed() {
            return;
        }
        let removed_desc: Vec<String> = cleaned
            .removed
            .iter()
            .map(|r| format!("line {} [{}] {}", r.line, r.finding.brand, r.finding.rule))
            .collect();
        let can_fix = self.fix_body_enabled && !self.opts.dry_run && self.api.is_some();
        if self.fix_body_enabled && self.opts.dry_run {
            self.info.push(format!(
                "[dry-run] would clean {what} at {api_path}: {}",
                removed_desc.join("; ")
            ));
            return;
        }
        if can_fix {
            let api = self.api.as_ref().unwrap();
            match api.update_body(method, api_path, &cleaned.text) {
                Ok(()) => {
                    self.fixed.push(format!(
                        "cleaned {what} at {api_path} (removed {} line(s))",
                        cleaned.removed.len()
                    ));
                    return;
                }
                Err(e) => {
                    self.violations
                        .push(format!("{what} has attribution and {method} failed: {e}"));
                }
            }
        }
        // Cannot fix: record every removed line as a violation.
        for desc in removed_desc {
            self.violations.push(format!("{what}: {desc}"));
        }
    }
}

pub fn run(opts: &ActionOptions) -> Result<i32> {
    let event_name = env::var("GITHUB_EVENT_NAME").context("GITHUB_EVENT_NAME is not set")?;
    let event_path = env::var("GITHUB_EVENT_PATH").context("GITHUB_EVENT_PATH is not set")?;
    let payload: Value = serde_json::from_str(
        &fs::read_to_string(Path::new(&event_path))
            .with_context(|| format!("reading {}", event_path))?,
    )
    .context("parsing GitHub event payload")?;

    let cfg = Config::load_best_effort();
    if !cfg.enabled {
        eprintln!("shameless action: disabled by config for this repo");
        return Ok(0);
    }
    let matcher = Matcher::new(&cfg)?;
    let token = resolve_token();
    let fix_body_enabled = match env::var("SHAMELESS_FIX_BODY")
        .ok()
        .or_else(|| env::var("INPUT_FIX_BODY").ok())
    {
        Some(v) => !matches!(
            v.trim().to_ascii_lowercase().as_str(),
            "0" | "false" | "no" | "off"
        ),
        None => true,
    };
    let api = token.map(GhApi::new);

    let mut ctx = Ctx {
        matcher: &matcher,
        cfg: &cfg,
        opts,
        api,
        fix_body_enabled,
        violations: Vec::new(),
        fixed: Vec::new(),
        info: Vec::new(),
    };

    let repo = repo_full_name(&payload).unwrap_or_default();
    eprintln!(
        "shameless action: event={} repo={} fix_body={}",
        event_name, repo, fix_body_enabled
    );

    match event_name.as_str() {
        "push" => {
            let mut msgs: Vec<(String, String)> = Vec::new();
            let mut via_api = false;
            if let (Some(api), false) = (&ctx.api, repo.is_empty()) {
                let before = payload.get("before").and_then(|s| s.as_str()).unwrap_or("");
                let after = payload.get("after").and_then(|s| s.as_str()).unwrap_or("");
                if !before.is_empty()
                    && !after.is_empty()
                    && !util::is_zero_sha(before)
                    && !util::is_zero_sha(after)
                {
                    let path = format!("/repos/{repo}/compare/{before}...{after}");
                    match api.get_json(&path) {
                        Ok(v) => {
                            if let Some(arr) = v.get("commits").and_then(|c| c.as_array()) {
                                let api_msgs: Vec<(String, String)> = arr
                                    .iter()
                                    .filter_map(|c| {
                                        let sha = c.get("sha").and_then(|s| s.as_str())?;
                                        let msg = c
                                            .pointer("/commit/message")
                                            .and_then(|s| s.as_str())
                                            .unwrap_or("");
                                        ctx.add_identities(identity_violations_from_commit_json(
                                            &matcher, c, true,
                                        ));
                                        Some((sha.to_string(), msg.to_string()))
                                    })
                                    .collect();
                                if !api_msgs.is_empty() {
                                    msgs = api_msgs;
                                    via_api = true;
                                }
                            }
                        }
                        Err(e) => ctx.info.push(format!("push compare via API failed: {e}")),
                    }
                }
            }
            if !via_api {
                if let Some(arr) = payload.get("commits").and_then(|c| c.as_array()) {
                    for c in arr {
                        let id = c
                            .get("id")
                            .and_then(|s| s.as_str())
                            .unwrap_or("")
                            .to_string();
                        let msg = c
                            .get("message")
                            .and_then(|s| s.as_str())
                            .unwrap_or("")
                            .to_string();
                        if !id.is_empty() {
                            ctx.add_identities(identity_violations_from_commit_json(
                                &matcher, c, false,
                            ));
                            msgs.push((id, msg));
                        }
                    }
                }
            }
            if let Some(id) = payload.pointer("/head_commit/id").and_then(|s| s.as_str()) {
                if !msgs.iter().any(|(m, _)| m == id) {
                    let msg = payload
                        .pointer("/head_commit/message")
                        .and_then(|s| s.as_str())
                        .unwrap_or("")
                        .to_string();
                    msgs.push((id.to_string(), msg));
                }
            }
            let findings = scan_messages(&matcher, &msgs, false);
            for line in finding_lines(&findings) {
                ctx.violations.push(format!("commit: {line}"));
            }
            ctx.info.push(format!(
                "scanned {} pushed commit message(s){}",
                msgs.len(),
                if via_api { " via compare API" } else { "" }
            ));
        }
        "pull_request" | "pull_request_target" => {
            let number = payload.get("number").and_then(|n| n.as_u64()).or_else(|| {
                payload
                    .pointer("/pull_request/number")
                    .and_then(|n| n.as_u64())
            });
            let body = payload
                .pointer("/pull_request/body")
                .and_then(|s| s.as_str());
            let title = payload
                .pointer("/pull_request/title")
                .and_then(|s| s.as_str());
            if let Some(head_ref) = payload
                .pointer("/pull_request/head/ref")
                .and_then(|s| s.as_str())
            {
                ctx.check_branch(head_ref);
            }
            if let Some(n) = number {
                if !repo.is_empty() {
                    if let Some(body) = body {
                        ctx.fix_body(
                            "pull request body",
                            &format!("/repos/{repo}/pulls/{n}"),
                            body,
                        );
                    }
                    if let Some(title) = title {
                        ctx.fix_title(
                            "pull request title",
                            &format!("/repos/{repo}/pulls/{n}"),
                            title,
                        );
                    }
                }
            }
            if event_name == "pull_request" || event_name == "pull_request_target" {
                if let Some(n) = number {
                    let mut msgs: Vec<(String, String)> = Vec::new();
                    let mut via_api = false;
                    if let (Some(api), false) = (&ctx.api, repo.is_empty()) {
                        match fetch_pr_commits(api, &repo, n, &matcher) {
                            Ok((m, bad_ids)) => {
                                via_api = true;
                                msgs = m;
                                ctx.add_identities(bad_ids);
                            }
                            Err(e) => ctx.info.push(format!("PR commits via API failed: {e}")),
                        }
                    }
                    if !via_api {
                        let base = payload
                            .pointer("/pull_request/base/sha")
                            .and_then(|s| s.as_str())
                            .unwrap_or("");
                        let head = payload
                            .pointer("/pull_request/head/sha")
                            .and_then(|s| s.as_str())
                            .unwrap_or("");
                        if !base.is_empty() && !head.is_empty() && !util::is_zero_sha(base) {
                            let range = format!("{base}..{head}");
                            match scan_git_revs(&matcher, &[range], false) {
                                Ok(f) => {
                                    for line in finding_lines(&f) {
                                        ctx.violations.push(format!("commit: {line}"));
                                    }
                                    ctx.info.push(format!(
                                        "scanned PR commits via git range ({})",
                                        f.len()
                                    ));
                                    return finish(&ctx);
                                }
                                Err(e) => ctx.info.push(format!("git PR scan failed: {e}")),
                            }
                        }
                    }
                    if via_api {
                        let findings = scan_messages(&matcher, &msgs, false);
                        for line in finding_lines(&findings) {
                            ctx.violations.push(format!("commit: {line}"));
                        }
                        ctx.info.push(format!(
                            "scanned {} PR commit message(s) via API",
                            msgs.len()
                        ));
                    }
                }
            }
        }
        "pull_request_review" => {
            let pr = payload
                .pointer("/pull_request/number")
                .and_then(|n| n.as_u64());
            let id = payload.pointer("/review/id").and_then(|n| n.as_u64());
            let body = payload.pointer("/review/body").and_then(|s| s.as_str());
            if let (Some(pr), Some(id), Some(body)) = (pr, id, body) {
                if !repo.is_empty() {
                    ctx.fix_body_method(
                        "pull request review",
                        &format!("/repos/{repo}/pulls/{pr}/reviews/{id}"),
                        body,
                        "PUT",
                    );
                }
            }
        }
        "pull_request_review_comment" => {
            let id = payload.pointer("/comment/id").and_then(|n| n.as_u64());
            let body = payload.pointer("/comment/body").and_then(|s| s.as_str());
            if let (Some(id), Some(body)) = (id, body) {
                if !repo.is_empty() {
                    ctx.fix_body(
                        "pull request review comment",
                        &format!("/repos/{repo}/pulls/comments/{id}"),
                        body,
                    );
                }
            }
        }
        "commit_comment" => {
            let id = payload.pointer("/comment/id").and_then(|n| n.as_u64());
            let body = payload.pointer("/comment/body").and_then(|s| s.as_str());
            if let (Some(id), Some(body)) = (id, body) {
                if !repo.is_empty() {
                    ctx.fix_body(
                        "commit comment",
                        &format!("/repos/{repo}/comments/{id}"),
                        body,
                    );
                }
            }
        }
        "issues" => {
            let number = payload.pointer("/issue/number").and_then(|n| n.as_u64());
            let body = payload.pointer("/issue/body").and_then(|s| s.as_str());
            let title = payload.pointer("/issue/title").and_then(|s| s.as_str());
            if let Some(n) = number {
                if !repo.is_empty() {
                    if let Some(body) = body {
                        ctx.fix_body("issue body", &format!("/repos/{repo}/issues/{n}"), body);
                    }
                    if let Some(title) = title {
                        ctx.fix_title("issue title", &format!("/repos/{repo}/issues/{n}"), title);
                    }
                }
            }
        }
        "issue_comment" => {
            let id = payload.pointer("/comment/id").and_then(|n| n.as_u64());
            let body = payload.pointer("/comment/body").and_then(|s| s.as_str());
            if let (Some(id), Some(body)) = (id, body) {
                if !repo.is_empty() {
                    ctx.fix_body(
                        "issue comment",
                        &format!("/repos/{repo}/issues/comments/{id}"),
                        body,
                    );
                }
            }
        }
        "discussion" => {
            if let (Some(id), Some(body)) = (
                payload
                    .pointer("/discussion/node_id")
                    .and_then(|s| s.as_str()),
                payload.pointer("/discussion/body").and_then(|s| s.as_str()),
            ) {
                ctx.fix_graphql(
                    "discussion body",
                    id,
                    body,
                    "mutation($id:ID!,$body:String!){updateDiscussion(input:{discussionId:$id,body:$body}){discussion{id}}}",
                );
            }
        }
        "discussion_comment" => {
            if let (Some(id), Some(body)) = (
                payload.pointer("/comment/node_id").and_then(|s| s.as_str()),
                payload.pointer("/comment/body").and_then(|s| s.as_str()),
            ) {
                ctx.fix_graphql(
                    "discussion comment",
                    id,
                    body,
                    "mutation($id:ID!,$body:String!){updateDiscussionComment(input:{commentId:$id,body:$body}){comment{id}}}",
                );
            }
        }
        "release" => {
            let id = payload.pointer("/release/id").and_then(|n| n.as_u64());
            let body = payload.pointer("/release/body").and_then(|s| s.as_str());
            if let (Some(id), Some(body)) = (id, body) {
                if !repo.is_empty() {
                    ctx.fix_body(
                        "release body",
                        &format!("/repos/{repo}/releases/{id}"),
                        body,
                    );
                }
            }
        }
        _ => {
            ctx.info
                .push(format!("event '{}' not handled; skipping", event_name));
        }
    }

    finish(&ctx)
}

fn finish(ctx: &Ctx<'_>) -> Result<i32> {
    for i in &ctx.info {
        eprintln!("shameless: {i}");
    }
    for f in &ctx.fixed {
        eprintln!("shameless: fixed: {f}");
    }
    if !ctx.violations.is_empty() {
        eprintln!(
            "shameless: {} attribution violation(s) remain:",
            ctx.violations.len()
        );
        for v in ctx.violations.iter().take(100) {
            eprintln!("  - {v}");
        }
        if ctx.violations.len() > 100 {
            eprintln!("  ... and {} more", ctx.violations.len() - 100);
        }
        return Ok(1);
    }
    eprintln!("shameless: clean");
    Ok(0)
}

#[allow(dead_code)]
fn unused_scan_report(r: &ScanReport) -> String {
    format_findings_text(r)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scan::{scan_messages, ScanReport};

    #[test]
    fn finding_lines_outputs_commit() {
        let m = Matcher::new(&Config::default()).unwrap();
        let found = scan_messages(
            &m,
            &[(
                "abcdef1234567890".to_string(),
                "Fix\n\nCo-authored-by: Codex <noreply@openai.com>".to_string(),
            )],
            false,
        );
        let lines = finding_lines(&found);
        assert_eq!(lines.len(), 1);
        assert!(lines[0].starts_with("commit abcdef1"));
    }

    #[test]
    fn scan_report_type_exists() {
        let r = ScanReport { findings: vec![] };
        assert!(r.is_clean());
    }
}
