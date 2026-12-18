# GitHub Webhook Server

`shameless serve` is a small HTTP server that receives GitHub webhooks and cleans vendor attribution from **PR bodies, issue bodies, issue/PR comments, PR review comments, PR review bodies, and release bodies** by calling the GitHub API.

It covers everything the local shims cannot: cloud coding agents (Copilot coding agent, Devin, Jules, Cursor cloud, Codex cloud), direct API/MCP clients, browser users, and tools that bypass PATH.

## Requirements

- A GitHub token in an environment variable (default `SHAMELESS_GITHUB_TOKEN`, fallback `GITHUB_TOKEN`):
  - Fine-grained token: **Pull requests: read/write**, **Issues: read/write**, **Metadata: read**; add **Contents: read/write** if you clean release bodies.
  - Classic token: `repo` (or `public_repo` for public repositories only).
  - GitHub App installation tokens work too if another process refreshes them and exports the token env var; this server does not mint JWTs itself.
- A webhook secret string in `SHAMELESS_WEBHOOK_SECRET` (constant-time HMAC-SHA256 verification of `X-Hub-Signature-256`).
- Inbound HTTPS reachability (reverse proxy, ingress, or a tunnel).

## Run

```sh
export SHAMELESS_GITHUB_TOKEN="..."
export SHAMELESS_WEBHOOK_SECRET="$(openssl rand -hex 32)"

shameless serve --host 127.0.0.1 --port 8787 --path /webhook
```

Useful flags:

- `--dry-run` — verify signatures, parse events, log the planned PATCH/PUT calls; no API writes and no token required.
- `--allow-unsigned` — skip signature verification. Local testing only.
- `--secret-env` / `--token-env` — override environment variable names.
- `SHAMELESS_GITHUB_API_URL` — override API base URL (for GitHub Enterprise or tests).

## GitHub webhook settings

- **Payload URL**: `https://<your-host>/webhook`
- **Content type**: `application/json`
- **Secret**: same value as `SHAMELESS_WEBHOOK_SECRET`
- **Events**:
  - Pull requests
  - Issues
  - Issue comments
  - Pull request reviews
  - Pull request review comments
  - Commit comments
  - Releases
  - (Push events are accepted and ignored; commit messages cannot be edited via API. Use the GitHub Action / CI check for commits.)

## Event mapping

| Event | Field cleaned | API call |
|---|---|---|
| `pull_request` | `pull_request.body` | `PATCH /repos/{repo}/pulls/{number}` |
| `issues` | `issue.body` | `PATCH /repos/{repo}/issues/{number}` |
| `issue_comment` | `comment.body` | `PATCH /repos/{repo}/issues/comments/{comment_id}` |
| `pull_request_review_comment` | `comment.body` | `PATCH /repos/{repo}/pulls/comments/{comment_id}` |
| `pull_request_review` | `review.body` | `PUT /repos/{repo}/pulls/{pull_number}/reviews/{review_id}` |
| `commit_comment` | `comment.body` | `PATCH /repos/{repo}/comments/{comment_id}` |
| `release` | `release.body` | `PATCH /repos/{repo}/releases/{release_id}` |

A body is edited only if the filter finds attribution constructs. The resulting edit triggers another `edited` webhook; the second pass finds nothing and stops. Rejecting bad signatures returns `401`; body edit failures return `500` so GitHub can retry.

## Security notes

- Signatures are verified with HMAC-SHA256 in constant time before parsing the payload.
- Body size is capped at 2 MiB.
- Tokens and secrets are never printed.
- Run behind TLS; bind to loopback and reverse-proxy if possible.
- With `--dry-run`, no GitHub API writes occur.


## GitLab webhooks

`shameless serve` auto-detects GitLab events via `X-Gitlab-Event`. Configure the webhook secret token and send it as `X-Gitlab-Token`; set `SHAMELESS_GITLAB_TOKEN` (or `GITLAB_TOKEN`) to a token with API write access. Supported events: `Merge Request Hook` (description/title), `Issue Hook` (description/title), and `Note Hook` on merge requests/issues (note body). Override the API base with `SHAMELESS_GITLAB_API_URL` (default `https://gitlab.com/api/v4`).

GitHub token resolution also supports `SHAMELESS_GITHUB_TOKEN_FILE` and `SHAMELESS_GITHUB_TOKEN_CMD`, useful for GitHub App installation-token helpers.
