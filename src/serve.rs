use crate::config::Config;
use crate::filter::clean_body;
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
    let cleaned = clean_body(body, matcher);
    if !cleaned.changed() {
        return;
    }
    edits.push(Edit {
        method: method.to_string(),
        api_path: format!("/repos/{repo}/{api_path_suffix}"),
        body: cleaned.text,
        description: format!(
            "{} (removed {} attribution line(s))",
            what,
            cleaned.removed.len()
        ),
    });
}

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
            if let (Some(n), Some(body)) = (number, body) {
                push_edit(
                    &mut edits,
                    &repo,
                    &format!("pulls/{n}"),
                    body,
                    "pull request body",
                    matcher,
                    "PATCH",
                );
            }
        }
        "issues" => {
            let number = payload.pointer("/issue/number").and_then(|n| n.as_u64());
            let body = payload.pointer("/issue/body").and_then(|b| b.as_str());
            if let (Some(n), Some(body)) = (number, body) {
                push_edit(
                    &mut edits,
                    &repo,
                    &format!("issues/{n}"),
                    body,
                    "issue body",
                    matcher,
                    "PATCH",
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

fn patch_body(api_base: &str, token: &str, method: &str, api_path: &str, body: &str) -> Result<()> {
    let url = format!("{}{}", api_base.trim_end_matches('/'), api_path);
    let auth = format!("Bearer {}", token);
    let req = ureq::request(method, &url)
        .set("Authorization", &auth)
        .set("Accept", "application/vnd.github+json")
        .set("X-GitHub-Api-Version", "2022-11-28")
        .set("User-Agent", "shameless");
    match req.send_json(serde_json::json!({ "body": body })) {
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
        .or_else(|| env::var("GITHUB_TOKEN").ok())
        .or_else(|| env::var("INPUT_GITHUB_TOKEN").ok())
        .filter(|s| !s.trim().is_empty());
    if token.is_none() && !opts.dry_run {
        return Err(anyhow!(
            "GitHub token missing: set ${} (or GITHUB_TOKEN), or use --dry-run",
            opts.token_env
        ));
    }
    let api_base = env::var("SHAMELESS_GITHUB_API_URL")
        .unwrap_or_else(|_| "https://api.github.com".to_string());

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
        let event = header(&request, "X-GitHub-Event").unwrap_or_default();
        let delivery = header(&request, "X-GitHub-Delivery").unwrap_or_default();
        let sig = header(&request, "X-Hub-Signature-256").unwrap_or_default();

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
            if !verify_signature(secret, &body, &sig) {
                eprintln!(
                    "[webhook] {} signature verification failed (delivery={})",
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
            match patch_body(&api_base, token, &edit.method, &edit.api_path, &edit.body) {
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
            "issue": {"number": 12, "body": "Bug\n\nGenerated with [Codex](https://openai.com/codex/)."}
        });
        let edits = plan_edits("issues", &issue, &m);
        assert_eq!(edits.len(), 1);
        assert_eq!(edits[0].api_path, "/repos/o/r/issues/12");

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
