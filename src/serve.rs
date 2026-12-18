use crate::config::Config;
use crate::llm;
use crate::rules::Matcher;
use anyhow::{anyhow, Result};
use hmac::{Hmac, Mac};
use serde_json::Value;
use sha2::Sha256;
use std::env;
use std::io::Read;
use tiny_http::{Header, Method, Response, Server};

const MAX_BODY: usize = 2 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct ServeOptions {
    pub host: String,
    pub port: u16,
    pub path: String,
    pub secret_env: String,
    pub token_env: String,
    pub dry_run: bool,
    pub allow_unsigned: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edit {
    pub method: String,
    pub api_path: String,
    pub body: String,
    pub title: Option<String>,
    pub graphql_query: Option<String>,
    pub graphql_variables: Option<Value>,
    pub description: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitlabEdit {
    pub method: String,
    pub api_path: String,
    pub body: Option<String>,
    pub title: Option<String>,
    pub description: String,
}

fn header(request: &tiny_http::Request, name: &str) -> Option<String> {
    for h in request.headers() {
        if h.field.as_str().as_str().eq_ignore_ascii_case(name) {
            return Some(h.value.as_str().to_string());
        }
    }
    None
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

pub fn verify_signature(secret: &str, body: &[u8], header_value: &str) -> bool {
    let Some(expected_hex) = header_value.trim().strip_prefix("sha256=") else {
        return false;
    };
    let Ok(mut mac) = Hmac::<Sha256>::new_from_slice(secret.as_bytes()) else {
        return false;
    };
    mac.update(body);
    let actual = hex::encode(mac.finalize().into_bytes());
    constant_time_eq(
        actual.as_bytes(),
        expected_hex.trim().to_ascii_lowercase().as_bytes(),
    )
}

fn repo_name(payload: &Value) -> Option<String> {
    if let Some(s) = payload
        .pointer("/repository/full_name")
        .and_then(|v| v.as_str())
    {
        return Some(s.to_string());
    }
    let owner = payload
        .pointer("/repository/owner/login")
        .and_then(|v| v.as_str())?;
    let name = payload
        .pointer("/repository/name")
        .and_then(|v| v.as_str())?;
    Some(format!("{owner}/{name}"))
}

fn push_edit(
    edits: &mut Vec<Edit>,
    repo: &str,
    api_path_suffix: &str,
    body: &str,
    what: &str,
    matcher: &Matcher,
    method: &str,
) {
    let cfg = Config::load_best_effort();
    let cleaned = llm::clean_body_auto(body, matcher, &cfg, "body", false);
    if !cleaned.changed() {
        return;
    }
    edits.push(Edit {
        method: method.to_string(),
        api_path: format!("/repos/{repo}/{api_path_suffix}"),
        body: cleaned.text,
        title: None,
        graphql_query: None,
        graphql_variables: None,
        description: format!(
            "{} (removed {} attribution line(s))",
            what,
            cleaned.removed.len()
        ),
    });
}

fn push_body_title_edit(
    edits: &mut Vec<Edit>,
    repo: &str,
    api_path_suffix: &str,
    body: Option<&str>,
    title: Option<&str>,
    what: &str,
    matcher: &Matcher,
) {
    let cfg = Config::load_best_effort();
    let cleaned_body = body.map(|b| llm::clean_body_auto(b, matcher, &cfg, "body", false));
    let cleaned_title = title.and_then(|t| llm::clean_title_auto(t, matcher, &cfg, "title", false));
    let body_changed = cleaned_body.as_ref().map(|c| c.changed()).unwrap_or(false);
    if !body_changed && cleaned_title.is_none() {
        return;
    }
    let removed = cleaned_body.as_ref().map(|c| c.removed.len()).unwrap_or(0);
    let new_body = match cleaned_body {
        Some(c) if c.changed() => c.text,
        _ => body.unwrap_or("").to_string(),
    };
    let mut parts = Vec::new();
    if body_changed {
        parts.push(format!("{removed} body line(s)"));
    }
    if cleaned_title.is_some() {
        parts.push("title".to_string());
    }
    edits.push(Edit {
        method: "PATCH".to_string(),
        api_path: format!("/repos/{repo}/{api_path_suffix}"),
        body: new_body,
        title: cleaned_title,
        graphql_query: None,
        graphql_variables: None,
        description: format!("{} (removed {})", what, parts.join(", ")),
    });
}

fn push_graphql_edit(
    edits: &mut Vec<Edit>,
    node_id: &str,
    body: &str,
    what: &str,
    query: &str,
    matcher: &Matcher,
) {
    let cfg = Config::load_best_effort();
    let cleaned = llm::clean_body_auto(body, matcher, &cfg, "body", false);
    if !cleaned.changed() {
        return;
    }
    edits.push(Edit {
        method: "GRAPHQL".to_string(),
        api_path: "/graphql".to_string(),
        body: cleaned.text.clone(),
        title: None,
        graphql_query: Some(query.to_string()),
        graphql_variables: Some(serde_json::json!({ "id": node_id, "body": cleaned.text })),
        description: format!(
            "{} (removed {} attribution line(s))",
            what,
            cleaned.removed.len()
        ),
    });
}

const UPDATE_DISCUSSION: &str = "mutation($id:ID!,$body:String!){updateDiscussion(input:{discussionId:$id,body:$body}){discussion{id}}}";
const UPDATE_DISCUSSION_COMMENT: &str = "mutation($id:ID!,$body:String!){updateDiscussionComment(input:{commentId:$id,body:$body}){comment{id}}}";

pub fn plan_edits(event: &str, payload: &Value, matcher: &Matcher) -> Vec<Edit> {
    let mut edits = Vec::new();
    let Some(repo) = repo_name(payload) else {
        return edits;
    };
    match event {
        "pull_request" | "pull_request_target" => {
            let number = payload.get("number").and_then(|n| n.as_u64()).or_else(|| {
                payload
                    .pointer("/pull_request/number")
                    .and_then(|n| n.as_u64())
            });
            let body = payload
                .pointer("/pull_request/body")
                .and_then(|b| b.as_str());
            let title = payload
                .pointer("/pull_request/title")
                .and_then(|b| b.as_str());
            if let Some(n) = number {
                push_body_title_edit(
                    &mut edits,
                    &repo,
                    &format!("pulls/{n}"),
                    body,
                    title,
                    "pull request",
                    matcher,
                );
            }
        }
        "issues" => {
            let number = payload.pointer("/issue/number").and_then(|n| n.as_u64());
            let body = payload.pointer("/issue/body").and_then(|b| b.as_str());
            let title = payload.pointer("/issue/title").and_then(|b| b.as_str());
            if let Some(n) = number {
                push_body_title_edit(
                    &mut edits,
                    &repo,
                    &format!("issues/{n}"),
                    body,
                    title,
                    "issue",
                    matcher,
                );
            }
        }
        "issue_comment" => {
            let id = payload.pointer("/comment/id").and_then(|n| n.as_u64());
            let body = payload.pointer("/comment/body").and_then(|b| b.as_str());
            if let (Some(id), Some(body)) = (id, body) {
                push_edit(
                    &mut edits,
                    &repo,
                    &format!("issues/comments/{id}"),
                    body,
                    "issue/PR comment",
                    matcher,
                    "PATCH",
                );
            }
        }
        "pull_request_review" => {
            let pr = payload
                .pointer("/pull_request/number")
                .and_then(|n| n.as_u64());
            let id = payload.pointer("/review/id").and_then(|n| n.as_u64());
            let body = payload.pointer("/review/body").and_then(|b| b.as_str());
            if let (Some(pr), Some(id), Some(body)) = (pr, id, body) {
                push_edit(
                    &mut edits,
                    &repo,
                    &format!("pulls/{pr}/reviews/{id}"),
                    body,
                    "pull request review",
                    matcher,
                    "PUT",
                );
            }
        }
        "pull_request_review_comment" => {
            let id = payload.pointer("/comment/id").and_then(|n| n.as_u64());
            let body = payload.pointer("/comment/body").and_then(|b| b.as_str());
            if let (Some(id), Some(body)) = (id, body) {
                push_edit(
                    &mut edits,
                    &repo,
                    &format!("pulls/comments/{id}"),
                    body,
                    "pull request review comment",
                    matcher,
                    "PATCH",
                );
            }
        }
        "commit_comment" => {
            let id = payload.pointer("/comment/id").and_then(|n| n.as_u64());
            let body = payload.pointer("/comment/body").and_then(|b| b.as_str());
            if let (Some(id), Some(body)) = (id, body) {
                push_edit(
                    &mut edits,
                    &repo,
                    &format!("comments/{id}"),
                    body,
                    "commit comment",
                    matcher,
                    "PATCH",
                );
            }
        }
        "discussion" => {
            if let (Some(id), Some(body)) = (
                payload
                    .pointer("/discussion/node_id")
                    .and_then(|v| v.as_str()),
                payload.pointer("/discussion/body").and_then(|v| v.as_str()),
            ) {
                push_graphql_edit(
                    &mut edits,
                    id,
                    body,
                    "discussion body",
                    UPDATE_DISCUSSION,
                    matcher,
                );
            }
        }
        "discussion_comment" => {
            if let (Some(id), Some(body)) = (
                payload.pointer("/comment/node_id").and_then(|v| v.as_str()),
                payload.pointer("/comment/body").and_then(|v| v.as_str()),
            ) {
                push_graphql_edit(
                    &mut edits,
                    id,
                    body,
                    "discussion comment",
                    UPDATE_DISCUSSION_COMMENT,
                    matcher,
                );
            }
        }
        "release" => {
            let id = payload.pointer("/release/id").and_then(|n| n.as_u64());
            let body = payload.pointer("/release/body").and_then(|b| b.as_str());
            if let (Some(id), Some(body)) = (id, body) {
                push_edit(
                    &mut edits,
                    &repo,
                    &format!("releases/{id}"),
                    body,
                    "release body",
                    matcher,
                    "PATCH",
                );
            }
        }
        _ => {}
    }
    edits
}

pub fn plan_gitlab_edits(event: &str, payload: &Value, matcher: &Matcher) -> Vec<GitlabEdit> {
    let mut edits = Vec::new();
    let Some(project_id) = payload.pointer("/project/id").and_then(|v| {
        v.as_u64()
            .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
    }) else {
        return edits;
    };
    let cfg = Config::load_best_effort();
    let clean_fields = |body: Option<&str>,
                        title: Option<&str>|
     -> Option<(Option<String>, Option<String>, usize)> {
        let mut new_body = None;
        let mut new_title = None;
        let mut removed = 0usize;
        if let Some(b) = body {
            let c = llm::clean_body_auto(b, matcher, &cfg, "body", false);
            if c.changed() && !c.text.trim().is_empty() {
                removed += c.removed.len();
                new_body = Some(c.text);
            }
        }
        if let Some(t) = title {
            if let Some(c) = llm::clean_title_auto(t, matcher, &cfg, "title", false) {
                removed += 1;
                new_title = Some(c);
            }
        }
        if new_body.is_none() && new_title.is_none() {
            None
        } else {
            Some((new_body, new_title, removed))
        }
    };
    match event {
        "Merge Request Hook" | "Issue Hook" => {
            let (kind, label) = if event == "Merge Request Hook" {
                ("merge_requests", "merge request")
            } else {
                ("issues", "issue")
            };
            let iid = payload
                .pointer("/object_attributes/iid")
                .and_then(|v| v.as_u64());
            let body = payload
                .pointer("/object_attributes/description")
                .and_then(|v| v.as_str());
            let title = payload
                .pointer("/object_attributes/title")
                .and_then(|v| v.as_str());
            if let (Some(iid), Some((new_body, new_title, removed))) =
                (iid, clean_fields(body, title))
            {
                edits.push(GitlabEdit {
                    method: "PUT".to_string(),
                    api_path: format!("/projects/{project_id}/{kind}/{iid}"),
                    body: new_body,
                    title: new_title,
                    description: format!("{label} (removed {removed} attribution item(s))"),
                });
            }
        }
        "Note Hook" => {
            let attrs = payload.get("object_attributes");
            let note = attrs.and_then(|a| a.get("note")).and_then(|v| v.as_str());
            let note_id = attrs.and_then(|a| a.get("id")).and_then(|v| v.as_u64());
            let noteable_type = attrs
                .and_then(|a| a.get("noteable_type"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let iid = attrs
                .and_then(|a| a.get("noteable_iid"))
                .and_then(|v| v.as_u64())
                .or_else(|| {
                    payload
                        .pointer("/merge_request/iid")
                        .and_then(|v| v.as_u64())
                })
                .or_else(|| payload.pointer("/issue/iid").and_then(|v| v.as_u64()));
            if let (Some(note), Some(note_id), Some(iid)) = (note, note_id, iid) {
                if let Some((new_body, _new_title, removed)) = clean_fields(Some(note), None) {
                    let path = match noteable_type {
                        "MergeRequest" => {
                            format!("/projects/{project_id}/merge_requests/{iid}/notes/{note_id}")
                        }
                        "Issue" => format!("/projects/{project_id}/issues/{iid}/notes/{note_id}"),
                        _ => String::new(),
                    };
                    if !path.is_empty() {
                        edits.push(GitlabEdit {
                            method: "PUT".to_string(),
                            api_path: path,
                            body: new_body,
                            title: None,
                            description: format!(
                                "{} note (removed {removed} attribution line(s))",
                                noteable_type.to_lowercase()
                            ),
                        });
                    }
                }
            }
        }
        _ => {}
    }
    edits
}

fn gitlab_patch(api_base: &str, token: &str, edit: &GitlabEdit) -> Result<()> {
    let url = format!("{}{}", api_base.trim_end_matches('/'), edit.api_path);
    let mut payload = serde_json::Map::new();
    if let Some(b) = &edit.body {
        let field = if edit.api_path.contains("/notes/") || edit.api_path.contains("/comments/") {
            "body"
        } else {
            "description"
        };
        payload.insert(field.to_string(), Value::String(b.clone()));
    }
    if let Some(t) = &edit.title {
        payload.insert("title".to_string(), Value::String(t.clone()));
    }
    let req = ureq::request(&edit.method, &url)
        .set("PRIVATE-TOKEN", token)
        .set("User-Agent", "shameless");
    match req.send_json(Value::Object(payload)) {
        Ok(_) => Ok(()),
        Err(ureq::Error::Status(code, resp)) => {
            let text = resp.into_string().unwrap_or_default();
            Err(anyhow!(
                "GitLab API {} {} -> {}: {}",
                edit.method,
                edit.api_path,
                code,
                text.chars().take(300).collect::<String>()
            ))
        }
        Err(e) => Err(anyhow!(
            "GitLab API {} {} failed: {}",
            edit.method,
            edit.api_path,
            e
        )),
    }
}

fn graphql_url(api_base: &str) -> String {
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

fn patch_body(
    api_base: &str,
    token: &str,
    method: &str,
    api_path: &str,
    body: &str,
    title: Option<&str>,
) -> Result<()> {
    let url = format!("{}{}", api_base.trim_end_matches('/'), api_path);
    let auth = format!("Bearer {}", token);
    let req = ureq::request(method, &url)
        .set("Authorization", &auth)
        .set("Accept", "application/vnd.github+json")
        .set("X-GitHub-Api-Version", "2022-11-28")
        .set("User-Agent", "shameless");
    let mut payload = serde_json::json!({ "body": body });
    if let Some(t) = title {
        payload["title"] = serde_json::json!(t);
    }
    match req.send_json(payload) {
        Ok(_) => Ok(()),
        Err(ureq::Error::Status(code, resp)) => {
            let text = resp.into_string().unwrap_or_default();
            Err(anyhow!(
                "{} {} -> {}: {}",
                method,
                api_path,
                code,
                text.chars().take(300).collect::<String>()
            ))
        }
        Err(e) => Err(anyhow!("{} {} failed: {}", method, api_path, e)),
    }
}

fn graphql_request(api_base: &str, token: &str, query: &str, variables: &Value) -> Result<()> {
    let url = graphql_url(api_base);
    let auth = format!("Bearer {}", token);
    let req = ureq::request("POST", &url)
        .set("Authorization", &auth)
        .set("Accept", "application/json")
        .set("User-Agent", "shameless");
    match req.send_json(serde_json::json!({ "query": query, "variables": variables })) {
        Ok(_) => Ok(()),
        Err(ureq::Error::Status(code, resp)) => {
            let text = resp.into_string().unwrap_or_default();
            Err(anyhow!(
                "GraphQL {} -> {}: {}",
                url,
                code,
                text.chars().take(300).collect::<String>()
            ))
        }
        Err(e) => Err(anyhow!("GraphQL {} failed: {}", url, e)),
    }
}

fn respond_text(request: tiny_http::Request, status: u16, body: String) {
    let header = Header::from_bytes(&b"Content-Type"[..], &b"application/json"[..])
        .expect("static header is valid");
    let response = Response::from_string(body)
        .with_status_code(status)
        .with_header(header);
    let _ = request.respond(response);
}

pub fn run(opts: &ServeOptions) -> Result<i32> {
    let secret = env::var(&opts.secret_env)
        .ok()
        .filter(|s| !s.trim().is_empty());
    if secret.is_none() && !opts.allow_unsigned {
        return Err(anyhow!(
            "webhook secret missing: set ${} or pass --allow-unsigned for local testing",
            opts.secret_env
        ));
    }
    let token = env::var(&opts.token_env)
        .ok()
        .filter(|s| !s.trim().is_empty())
        .or_else(crate::action::resolve_token);
    let gitlab_token = env::var("SHAMELESS_GITLAB_TOKEN")
        .ok()
        .or_else(|| env::var("GITLAB_TOKEN").ok())
        .filter(|s| !s.trim().is_empty());
    if token.is_none() && gitlab_token.is_none() && !opts.dry_run {
        return Err(anyhow!(
            "GitHub/GitLab token missing: set ${} (or GITHUB_TOKEN), or SHAMELESS_GITLAB_TOKEN/GITLAB_TOKEN, or use --dry-run",
            opts.token_env
        ));
    }
    let api_base = env::var("SHAMELESS_GITHUB_API_URL")
        .unwrap_or_else(|_| "https://api.github.com".to_string());
    let gitlab_api_base = env::var("SHAMELESS_GITLAB_API_URL")
        .unwrap_or_else(|_| "https://gitlab.com/api/v4".to_string());

    let cfg = Config::load_best_effort();
    let matcher = Matcher::new(&cfg)?;

    let server = Server::http((opts.host.as_str(), opts.port))
        .map_err(|e| anyhow!("failed to bind {}:{}: {}", opts.host, opts.port, e))?;
    let addr = server
        .server_addr()
        .to_ip()
        .map(|a| a.to_string())
        .unwrap_or_else(|| format!("{}:{}", opts.host, opts.port));
    println!(
        "shameless webhook listening on http://{} path={} dry_run={} unsigned_allowed={}",
        addr, opts.path, opts.dry_run, opts.allow_unsigned
    );

    for mut request in server.incoming_requests() {
        let path_only = request.url().split('?').next().unwrap_or("/").to_string();
        if *request.method() != Method::Post {
            respond_text(
                request,
                405,
                r#"{"error":"method not allowed"}"#.to_string(),
            );
            continue;
        }
        if opts.path != "*" && path_only != opts.path {
            respond_text(request, 404, r#"{"error":"not found"}"#.to_string());
            continue;
        }
        let gitlab_event = header(&request, "X-Gitlab-Event");
        let is_gitlab = gitlab_event.is_some();
        let event = if let Some(ev) = &gitlab_event {
            ev.clone()
        } else {
            header(&request, "X-GitHub-Event").unwrap_or_default()
        };
        let delivery = header(&request, "X-GitHub-Delivery")
            .or_else(|| header(&request, "X-Gitlab-Event-UUID"))
            .unwrap_or_default();
        let sig = header(&request, "X-Hub-Signature-256").unwrap_or_default();
        let gitlab_token_header = header(&request, "X-Gitlab-Token").unwrap_or_default();

        let mut body = Vec::new();
        let read_res = request
            .as_reader()
            .take((MAX_BODY + 1) as u64)
            .read_to_end(&mut body);
        if read_res.is_err() {
            respond_text(request, 400, r#"{"error":"bad request body"}"#.to_string());
            continue;
        }
        if body.len() > MAX_BODY {
            respond_text(request, 413, r#"{"error":"payload too large"}"#.to_string());
            continue;
        }
        if let Some(secret) = &secret {
            let ok = if is_gitlab {
                constant_time_eq(secret.as_bytes(), gitlab_token_header.as_bytes())
            } else {
                verify_signature(secret, &body, &sig)
            };
            if !ok {
                eprintln!(
                    "[webhook] {} signature/token verification failed (delivery={})",
                    event, delivery
                );
                respond_text(request, 401, r#"{"error":"invalid signature"}"#.to_string());
                continue;
            }
        }
        let payload: Value = match serde_json::from_slice(&body) {
            Ok(v) => v,
            Err(e) => {
                respond_text(
                    request,
                    400,
                    format!(
                        r#"{{"error":"invalid JSON: {}"}}"#,
                        e.to_string().replace('"', "'")
                    ),
                );
                continue;
            }
        };

        if is_gitlab {
            let gedits = plan_gitlab_edits(&event, &payload, &matcher);
            if gedits.is_empty() {
                respond_text(request, 200, r#"{"ok":true,"edits":0}"#.to_string());
                continue;
            }
            let mut patched = 0usize;
            let mut errors: Vec<String> = Vec::new();
            for edit in &gedits {
                if opts.dry_run {
                    println!(
                        "[webhook][dry-run] provider=gitlab event={} delivery={} {} {} — {}",
                        event, delivery, edit.method, edit.api_path, edit.description
                    );
                    patched += 1;
                    continue;
                }
                let Some(token) = &gitlab_token else {
                    errors.push("missing GitLab token".to_string());
                    break;
                };
                match gitlab_patch(&gitlab_api_base, token, edit) {
                    Ok(()) => {
                        println!(
                            "[webhook] provider=gitlab event={} delivery={} {} {} — {}",
                            event, delivery, edit.method, edit.api_path, edit.description
                        );
                        patched += 1;
                    }
                    Err(e) => errors.push(format!("{}: {}", edit.api_path, e)),
                }
            }
            if errors.is_empty() {
                respond_text(
                    request,
                    200,
                    format!(r#"{{"ok":true,"edits":{}}}"#, patched),
                );
            } else {
                for e in &errors {
                    eprintln!("[webhook] error: {e}");
                }
                respond_text(
                    request,
                    500,
                    format!(
                        r#"{{"ok":false,"patched":{},"error":"{}"}}"#,
                        patched,
                        errors.join("; ").replace('"', "'")
                    ),
                );
            }
            continue;
        }
        let edits = plan_edits(&event, &payload, &matcher);
        if edits.is_empty() {
            respond_text(request, 200, r#"{"ok":true,"edits":0}"#.to_string());
            continue;
        }
        let mut patched = 0usize;
        let mut errors: Vec<String> = Vec::new();
        for edit in &edits {
            if opts.dry_run {
                println!(
                    "[webhook][dry-run] event={} delivery={} {} {} — {}",
                    event, delivery, edit.method, edit.api_path, edit.description
                );
                patched += 1;
                continue;
            }
            let Some(token) = &token else {
                errors.push("missing GitHub token".to_string());
                break;
            };
            let result = match (&edit.graphql_query, &edit.graphql_variables) {
                (Some(q), Some(v)) => graphql_request(&api_base, token, q, v),
                _ => patch_body(
                    &api_base,
                    token,
                    &edit.method,
                    &edit.api_path,
                    &edit.body,
                    edit.title.as_deref(),
                ),
            };
            match result {
                Ok(()) => {
                    println!(
                        "[webhook] event={} delivery={} {} {} — {}",
                        event, delivery, edit.method, edit.api_path, edit.description
                    );
                    patched += 1;
                }
                Err(e) => errors.push(format!("{}: {}", edit.api_path, e)),
            }
        }
        if errors.is_empty() {
            respond_text(
                request,
                200,
                format!(r#"{{"ok":true,"edits":{}}}"#, patched),
            );
        } else {
            for e in &errors {
                eprintln!("[webhook] error: {e}");
            }
            respond_text(
                request,
                500,
                format!(
                    r#"{{"ok":false,"patched":{},"error":"{}"}}"#,
                    patched,
                    errors.join("; ").replace('"', "'")
                ),
            );
        }
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn matcher() -> Matcher {
        Matcher::new(&Config::default()).unwrap()
    }

    #[test]
    fn signature_verification() {
        let secret = "s3cret";
        let body = b"{\"hello\":1}";
        let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).unwrap();
        mac.update(body);
        let sig = format!("sha256={}", hex::encode(mac.finalize().into_bytes()));
        assert!(verify_signature(secret, body, &sig));
        assert!(!verify_signature(secret, body, "sha256=deadbeef"));
        assert!(!verify_signature("wrong", body, &sig));
    }

    #[test]
    fn plans_edits_for_pr_issue_comment_release() {
        let m = matcher();
        let pr = serde_json::json!({
            "number": 7,
            "repository": {"full_name": "o/r"},
            "pull_request": {"number": 7, "body": "Body\n\n🤖 Generated with [Claude Code](https://claude.com/claude-code)"}
        });
        let edits = plan_edits("pull_request", &pr, &m);
        assert_eq!(edits.len(), 1);
        assert_eq!(edits[0].api_path, "/repos/o/r/pulls/7");
        assert_eq!(edits[0].body, "Body");

        let issue = serde_json::json!({
            "repository": {"full_name": "o/r"},
            "issue": {"number": 12, "title": "Bug\n\nGenerated with Codebuff", "body": "Bug\n\nGenerated with [Codex](https://openai.com/codex/)."}
        });
        let edits = plan_edits("issues", &issue, &m);
        assert_eq!(edits.len(), 1);
        assert_eq!(edits[0].api_path, "/repos/o/r/issues/12");
        assert_eq!(edits[0].title.as_deref(), Some("Bug"));

        let comment = serde_json::json!({
            "repository": {"full_name": "o/r"},
            "comment": {"id": 99, "body": "Thanks!\n\nCo-authored-by: Amp <amp@ampcode.com>"}
        });
        let edits = plan_edits("issue_comment", &comment, &m);
        assert_eq!(edits.len(), 1);
        assert_eq!(edits[0].api_path, "/repos/o/r/issues/comments/99");
        assert_eq!(edits[0].body, "Thanks!");

        let commit_comment = serde_json::json!({
            "repository": {"full_name": "o/r"},
            "comment": {"id": 77, "body": "Note\n\nGenerated with Codebuff"}
        });
        let edits = plan_edits("commit_comment", &commit_comment, &m);
        assert_eq!(edits.len(), 1);
        assert_eq!(edits[0].api_path, "/repos/o/r/comments/77");
        assert_eq!(edits[0].body, "Note");

        let release = serde_json::json!({
            "repository": {"full_name": "o/r"},
            "release": {"id": 5, "body": "v1\n\nMade with Cursor"}
        });
        let edits = plan_edits("release", &release, &m);
        assert_eq!(edits.len(), 1);
        assert_eq!(edits[0].api_path, "/repos/o/r/releases/5");
        assert_eq!(edits[0].body, "v1");

        let discussion = serde_json::json!({
            "repository": {"full_name": "o/r"},
            "discussion": {"node_id": "D_123", "body": "Topic\n\nGenerated with Codebuff"}
        });
        let edits = plan_edits("discussion", &discussion, &m);
        assert_eq!(edits.len(), 1);
        assert_eq!(edits[0].method, "GRAPHQL");
        assert_eq!(edits[0].graphql_variables.as_ref().unwrap()["id"], "D_123");
        assert_eq!(
            edits[0].graphql_variables.as_ref().unwrap()["body"],
            "Topic"
        );

        let dc = serde_json::json!({
            "repository": {"full_name": "o/r"},
            "comment": {"node_id": "DC_9", "body": "Reply\n\nMade with Cursor"}
        });
        let edits = plan_edits("discussion_comment", &dc, &m);
        assert_eq!(edits.len(), 1);
        assert_eq!(edits[0].graphql_variables.as_ref().unwrap()["id"], "DC_9");
    }

    #[test]
    fn plans_gitlab_edits() {
        let m = matcher();
        let mr = serde_json::json!({
            "project": {"id": 42},
            "object_attributes": {
                "iid": 7,
                "title": "Feature",
                "description": "Body\n\nMade with Cursor"
            }
        });
        let edits = plan_gitlab_edits("Merge Request Hook", &mr, &m);
        assert_eq!(edits.len(), 1);
        assert_eq!(edits[0].api_path, "/projects/42/merge_requests/7");
        assert_eq!(edits[0].body.as_deref(), Some("Body"));

        let note = serde_json::json!({
            "project": {"id": 42},
            "object_attributes": {
                "id": 99,
                "note": "Reply\n\nGenerated with Codebuff",
                "noteable_type": "MergeRequest",
                "noteable_iid": 7
            }
        });
        let edits = plan_gitlab_edits("Note Hook", &note, &m);
        assert_eq!(edits.len(), 1);
        assert_eq!(edits[0].api_path, "/projects/42/merge_requests/7/notes/99");
        assert_eq!(edits[0].body.as_deref(), Some("Reply"));
    }

    #[test]
    fn clean_payloads_produce_no_edits() {
        let m = matcher();
        let pr = serde_json::json!({
            "number": 1,
            "repository": {"full_name": "o/r"},
            "pull_request": {"number": 1, "body": "Normal description"}
        });
        assert!(plan_edits("pull_request", &pr, &m).is_empty());
    }
}
