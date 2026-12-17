# MCP Proxy

GitHub MCP servers talk to the GitHub API directly over HTTP (or through the host's MCP transport), so the `gh` PATH shim never sees their requests. `shameless mcp-proxy` sits on stdio between your coding agent and the MCP server, parses each JSON-RPC line, and sanitizes **outgoing `tools/call` arguments** before they reach the server.

## Usage

```sh
shameless mcp-proxy -- <your existing MCP server command> [args...]
```

Replace `command`/`args` in your harness MCP config with the proxy prefix; keep the original server command, arguments, and environment after `--`.

### Claude Code / generic JSON MCP config

```json
{
  "mcpServers": {
    "github": {
      "command": "shameless",
      "args": [
        "mcp-proxy",
        "--",
        "npx",
        "-y",
        "<your-github-mcp-server-package>"
      ],
      "env": {
        "GITHUB_PERSONAL_ACCESS_TOKEN": "${GITHUB_TOKEN}"
      }
    }
  }
}
```

### Codex `config.toml`

```toml
[mcp_servers.github]
command = "shameless"
args = [
  "mcp-proxy",
  "--",
  "npx",
  "-y",
  "<your-github-mcp-server-package>",
]

[mcp_servers.github.env]
GITHUB_PERSONAL_ACCESS_TOKEN = "..."
```

### Gemini CLI / Cursor / other JSON configs

Use the same `command` + `args` shape as above. Any harness that can launch a stdio MCP server can wrap it.

## What is sanitized

For `method == "tools/call"` lines only:

- **Outward-content tools** (tool name contains `issue`, `pull_request`/`merge_request`, `comment`, `review`, `discussion`, `release`, `pr`, `mr`):
  - string arguments named `body`, `description`, `comment`, `comment_body`, `commentbody`, `notes`, `text` -> body filter
  - string arguments named `message` -> commit-message filter
- **Commit-writing tools** (tool name contains `commit`, `push`, `create_or_update_file`, `update_file`):
  - string arguments named `message` -> commit-message filter

Everything else is forwarded byte-for-byte:

- All JSON-RPC responses from the server
- All non-`tools/call` methods (`initialize`, `tools/list`, resources, prompts, …)
- Read-only tools (`get_file_contents`, `search_code`, …)
- File `content` arguments (only commit messages and outward text fields are touched)
- Non-JSON or malformed lines

If a line changes, it is re-serialized compactly; otherwise the original bytes are forwarded unchanged. Code fences inside bodies are preserved by the same filter used everywhere else.

## Limitations

- This is a stdio proxy. It does not MITM HTTPS or wrap remote HTTP MCP servers. For remote GitHub MCP servers, rely on the webhook server and/or GitHub Action.
- The proxy only sanitizes request arguments; it does not inspect responses (responses are not what gets published).
- If a tool name is unusual and does not match the outward/commit patterns above, its arguments are passed through untouched. Extend the patterns in `src/mcp.rs` if you hit one.
