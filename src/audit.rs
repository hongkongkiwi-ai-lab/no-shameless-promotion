use crate::action::{self, GhApi};
use crate::config::Config;
use crate::filter::{clean_body, clean_title};
use crate::rules::Matcher;
use anyhow::{anyhow, Result};
use serde_json::{json, Value};

#[derive(Debug, Clone)]
pub struct AuditOptions {
    pub repo: String,
    pub fix: bool,
    pub dry_run: bool,
    pub limit: usize,
}

struct State {
    found: usize,
    fixed: usize,
    failed: usize,
    skipped: usize,
}

struct CleanedFields {
    body: Option<String>,
    title: Option<String>,
    removed: usize,
}

fn clean_fields(
    body: Option<&str>,
    title: Option<&str>,
    matcher: &Matcher,
) -> Option<CleanedFields> {
    let mut out = CleanedFields {
        body: None,
        title: None,
        removed: 0,
    };
    if let Some(b) = body {
        let cleaned = clean_body(b, matcher);
        if cleaned.changed() && !cleaned.text.trim().is_empty() {
            out.removed += cleaned.removed.len();
            out.body = Some(cleaned.text);
        }
    }
    if let Some(t) = title {
        if let Some(cleaned) = clean_title(t, matcher) {
            out.removed += 1;
            out.title = Some(cleaned);
        }
    }
    if out.body.is_none() && out.title.is_none() {
        None
    } else {
        Some(out)
    }
}

#[allow(clippy::too_many_arguments)]
fn handle_rest(
    api: &GhApi,
    opts: &AuditOptions,
    state: &mut State,
    matcher: &Matcher,
    method: &str,
    path: &str,
    what: &str,
    body: Option<&str>,
    title: Option<&str>,
) {
    let Some(cleaned) = clean_fields(body, title, matcher) else {
        return;
    };
    state.found += 1;
    let mut fields = serde_json::Map::new();
    if let Some(b) = &cleaned.body {
        fields.insert("body".to_string(), Value::String(b.clone()));
    }
    if let Some(t) = &cleaned.title {
        fields.insert("title".to_string(), Value::String(t.clone()));
    }
    if opts.fix && !opts.dry_run {
        match api.update_fields(method, path, Value::Object(fields)) {
            Ok(()) => {
                state.fixed += 1;
                println!(
                    "[github-audit] fixed {what} {path} (removed {})",
                    cleaned.removed
                );
            }
            Err(e) => {
                state.failed += 1;
                eprintln!("[github-audit] failed {what} {path}: {e}");
            }
        }
    } else {
        let verb = if opts.dry_run && opts.fix {
            "would fix"
        } else {
            "found"
        };
        println!(
            "[github-audit] {verb} {what} {path} (removed {})",
            cleaned.removed
        );
    }
}

fn fetch_pages(api: &GhApi, endpoint: &str, limit: usize) -> Result<Vec<Value>> {
    let per_page = 100usize;
    let max_pages = 20usize;
    let mut out = Vec::new();
    for page in 1..=max_pages {
        let sep = if endpoint.contains('?') { '&' } else { '?' };
        let path = format!("{endpoint}{sep}per_page={per_page}&page={page}");
        let v = api.get_json(&path)?;
        let Some(items) = v.as_array() else {
            break;
        };
        out.extend(items.iter().cloned());
        if items.len() < per_page || out.len() >= limit {
            break;
        }
    }
    out.truncate(limit);
    Ok(out)
}

fn handle_pull_reviews(
    api: &GhApi,
    opts: &AuditOptions,
    state: &mut State,
    matcher: &Matcher,
    repo: &str,
    number: u64,
) {
    let path = format!("/repos/{repo}/pulls/{number}/reviews?per_page=100&page=1");
    match api.get_json(&path) {
        Ok(Value::Array(items)) => {
            for r in items {
                let Some(id) = r.get("id").and_then(|v| v.as_u64()) else {
                    continue;
                };
                let body = r.get("body").and_then(|v| v.as_str());
                handle_rest(
                    api,
                    opts,
                    state,
                    matcher,
                    "PUT",
                    &format!("/repos/{repo}/pulls/{number}/reviews/{id}"),
                    "pull request review",
                    body,
                    None,
                );
            }
        }
        Ok(_) => {}
        Err(e) => {
            state.skipped += 1;
            eprintln!("[github-audit] skipped reviews for PR #{number}: {e}");
        }
    }
}

fn handle_discussions(
    api: &GhApi,
    opts: &AuditOptions,
    state: &mut State,
    matcher: &Matcher,
    repo: &str,
) {
    let Some((owner, name)) = repo.split_once('/') else {
        return;
    };
    let query = "query($owner:String!,$name:String!,$after:String){repository(owner:$owner,name:$name){discussions(first:50,after:$after){pageInfo{hasNextPage endCursor} nodes{id number title body comments(first:50){nodes{id body}}}}}}";
    let update_discussion = "mutation($id:ID!,$body:String,$title:String){updateDiscussion(input:{discussionId:$id,body:$body,title:$title}){discussion{id}}}";
    let update_comment = "mutation($id:ID!,$body:String!){updateDiscussionComment(input:{commentId:$id,body:$body}){comment{id}}}";
    let mut after: Option<String> = None;
    for _ in 0..20 {
        let vars = match &after {
            Some(a) => json!({"owner": owner, "name": name, "after": a}),
            None => json!({"owner": owner, "name": name}),
        };
        let resp = match api.graphql(query, vars) {
            Ok(v) => v,
            Err(e) => {
                state.skipped += 1;
                eprintln!("[github-audit] skipped discussions: {e}");
                return;
            }
        };
        let Some(nodes) = resp
            .pointer("/data/repository/discussions/nodes")
            .and_then(|v| v.as_array())
        else {
            return;
        };
        for node in nodes {
            let Some(id) = node.get("id").and_then(|v| v.as_str()) else {
                continue;
            };
            let body = node.get("body").and_then(|v| v.as_str());
            let title = node.get("title").and_then(|v| v.as_str());
            let number = node.get("number").and_then(|v| v.as_u64()).unwrap_or(0);
            if let Some(cleaned) = clean_fields(body, title, matcher) {
                state.found += 1;
                let mut vars = serde_json::Map::new();
                vars.insert("id".to_string(), Value::String(id.to_string()));
                if let Some(b) = &cleaned.body {
                    vars.insert("body".to_string(), Value::String(b.clone()));
                }
                if let Some(t) = &cleaned.title {
                    vars.insert("title".to_string(), Value::String(t.clone()));
                }
                if opts.fix && !opts.dry_run {
                    match api.graphql(update_discussion, Value::Object(vars)) {
                        Ok(_) => {
                            state.fixed += 1;
                            println!(
                                "[github-audit] fixed discussion #{number} (removed {})",
                                cleaned.removed
                            );
                        }
                        Err(e) => {
                            state.failed += 1;
                            eprintln!("[github-audit] failed discussion #{number}: {e}");
                        }
                    }
                } else {
                    let verb = if opts.dry_run && opts.fix {
                        "would fix"
                    } else {
                        "found"
                    };
                    println!(
                        "[github-audit] {verb} discussion #{number} (removed {})",
                        cleaned.removed
                    );
                }
            }
            if let Some(comments) = node.pointer("/comments/nodes").and_then(|v| v.as_array()) {
                for c in comments {
                    let Some(cid) = c.get("id").and_then(|v| v.as_str()) else {
                        continue;
                    };
                    let Some(cbody) = c.get("body").and_then(|v| v.as_str()) else {
                        continue;
                    };
                    let cleaned = clean_body(cbody, matcher);
                    if !cleaned.changed() || cleaned.text.trim().is_empty() {
                        continue;
                    }
                    state.found += 1;
                    if opts.fix && !opts.dry_run {
                        match api.graphql(update_comment, json!({"id": cid, "body": cleaned.text}))
                        {
                            Ok(_) => {
                                state.fixed += 1;
                                println!(
                                    "[github-audit] fixed discussion comment on #{number} (removed {})",
                                    cleaned.removed.len()
                                );
                            }
                            Err(e) => {
                                state.failed += 1;
                                eprintln!(
                                    "[github-audit] failed discussion comment on #{number}: {e}"
                                );
                            }
                        }
                    } else {
                        let verb = if opts.dry_run && opts.fix {
                            "would fix"
                        } else {
                            "found"
                        };
                        println!(
                            "[github-audit] {verb} discussion comment on #{number} (removed {})",
                            cleaned.removed.len()
                        );
                    }
                }
            }
        }
        let has_next = resp
            .pointer("/data/repository/discussions/pageInfo/hasNextPage")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let cursor = resp
            .pointer("/data/repository/discussions/pageInfo/endCursor")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());
        if !has_next || cursor.is_none() {
            break;
        }
        after = cursor;
    }
}

pub fn run(opts: &AuditOptions) -> Result<i32> {
    if opts.repo.trim().is_empty() || !opts.repo.contains('/') {
        return Err(anyhow!("--repo must be owner/name"));
    }
    let token = action::resolve_token().ok_or_else(|| {
        anyhow!("GitHub token missing: set SHAMELESS_GITHUB_TOKEN (or GITHUB_TOKEN/GH_TOKEN)")
    })?;
    let api = GhApi::new(token);
    let cfg = Config::load_best_effort();
    let matcher = Matcher::new(&cfg)?;
    let repo = opts.repo.trim().trim_matches('/');
    let limit = if opts.limit == 0 { 1000 } else { opts.limit };
    let mut state = State {
        found: 0,
        fixed: 0,
        failed: 0,
        skipped: 0,
    };

    // Pull requests, titles/bodies and their reviews
    match fetch_pages(
        &api,
        &format!("/repos/{repo}/pulls?state=all&sort=updated&direction=desc"),
        limit,
    ) {
        Ok(items) => {
            for p in items {
                let Some(n) = p.get("number").and_then(|v| v.as_u64()) else {
                    continue;
                };
                handle_rest(
                    &api,
                    opts,
                    &mut state,
                    &matcher,
                    "PATCH",
                    &format!("/repos/{repo}/pulls/{n}"),
                    &format!("pull request #{n}"),
                    p.get("body").and_then(|v| v.as_str()),
                    p.get("title").and_then(|v| v.as_str()),
                );
                handle_pull_reviews(&api, opts, &mut state, &matcher, repo, n);
            }
        }
        Err(e) => {
            state.failed += 1;
            eprintln!("[github-audit] failed listing pull requests: {e}");
        }
    }

    // Issues (skip PRs, handled above)
    match fetch_pages(
        &api,
        &format!("/repos/{repo}/issues?state=all&sort=updated&direction=desc"),
        limit,
    ) {
        Ok(items) => {
            for issue in items {
                if issue.get("pull_request").is_some() {
                    continue;
                }
                let Some(n) = issue.get("number").and_then(|v| v.as_u64()) else {
                    continue;
                };
                handle_rest(
                    &api,
                    opts,
                    &mut state,
                    &matcher,
                    "PATCH",
                    &format!("/repos/{repo}/issues/{n}"),
                    &format!("issue #{n}"),
                    issue.get("body").and_then(|v| v.as_str()),
                    issue.get("title").and_then(|v| v.as_str()),
                );
            }
        }
        Err(e) => {
            state.failed += 1;
            eprintln!("[github-audit] failed listing issues: {e}");
        }
    }

    // Issue / PR comments
    match fetch_pages(
        &api,
        &format!("/repos/{repo}/issues/comments?sort=updated&direction=desc"),
        limit,
    ) {
        Ok(items) => {
            for c in items {
                if let Some(id) = c.get("id").and_then(|v| v.as_u64()) {
                    handle_rest(
                        &api,
                        opts,
                        &mut state,
                        &matcher,
                        "PATCH",
                        &format!("/repos/{repo}/issues/comments/{id}"),
                        &format!("issue/PR comment {id}"),
                        c.get("body").and_then(|v| v.as_str()),
                        None,
                    );
                }
            }
        }
        Err(e) => {
            state.failed += 1;
            eprintln!("[github-audit] failed listing issue comments: {e}");
        }
    }

    // Pull request review comments
    match fetch_pages(
        &api,
        &format!("/repos/{repo}/pulls/comments?sort=updated&direction=desc"),
        limit,
    ) {
        Ok(items) => {
            for c in items {
                if let Some(id) = c.get("id").and_then(|v| v.as_u64()) {
                    handle_rest(
                        &api,
                        opts,
                        &mut state,
                        &matcher,
                        "PATCH",
                        &format!("/repos/{repo}/pulls/comments/{id}"),
                        &format!("PR review comment {id}"),
                        c.get("body").and_then(|v| v.as_str()),
                        None,
                    );
                }
            }
        }
        Err(e) => {
            state.failed += 1;
            eprintln!("[github-audit] failed listing PR review comments: {e}");
        }
    }

    // Releases
    match fetch_pages(&api, &format!("/repos/{repo}/releases"), limit) {
        Ok(items) => {
            for r in items {
                if let Some(id) = r.get("id").and_then(|v| v.as_u64()) {
                    handle_rest(
                        &api,
                        opts,
                        &mut state,
                        &matcher,
                        "PATCH",
                        &format!("/repos/{repo}/releases/{id}"),
                        &format!("release {id}"),
                        r.get("body").and_then(|v| v.as_str()),
                        r.get("name").and_then(|v| v.as_str()),
                    );
                }
            }
        }
        Err(e) => {
            state.failed += 1;
            eprintln!("[github-audit] failed listing releases: {e}");
        }
    }

    handle_discussions(&api, opts, &mut state, &matcher, repo);

    let remaining = state.found.saturating_sub(state.fixed);
    println!(
        "[github-audit] repo={} found={} fixed={} remaining={} skipped={} failed={}",
        repo, state.found, state.fixed, remaining, state.skipped, state.failed
    );
    if state.failed > 0 || (remaining > 0 && (!opts.fix || opts.dry_run)) {
        Ok(1)
    } else {
        Ok(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    #[test]
    fn clean_fields_cleans_body_and_title() {
        let m = Matcher::new(&Config::default()).unwrap();
        let f = clean_fields(
            Some("Body\n\nMade with Cursor"),
            Some("Title\n\nGenerated with Codebuff"),
            &m,
        )
        .unwrap();
        assert_eq!(f.body.as_deref(), Some("Body"));
        assert_eq!(f.title.as_deref(), Some("Title"));
        assert!(clean_fields(Some("Clean"), Some("Clean title"), &m).is_none());
    }
}
