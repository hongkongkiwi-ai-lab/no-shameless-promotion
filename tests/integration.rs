use hmac::{Hmac, Mac};
use serde_json::{json, Value};
use sha2::Sha256;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::sleep;
use std::time::Duration;

const BIN: &str = env!("CARGO_BIN_EXE_shameless");
static COUNTER: AtomicU64 = AtomicU64::new(0);

struct TestEnv {
    root: PathBuf,
    home: PathBuf,
    work: PathBuf,
}

impl TestEnv {
    fn new(name: &str) -> Self {
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let root = std::env::temp_dir().join(format!(
            "shameless-it-{}-{}-{}",
            name,
            std::process::id(),
            n
        ));
        let home = root.join("home");
        let work = root.join("work");
        fs::create_dir_all(&home).unwrap();
        fs::create_dir_all(&work).unwrap();
        Self { root, home, work }
    }

    fn cmd(&self, args: &[&str]) -> Command {
        let mut c = Command::new(BIN);
        c.args(args);
        c.current_dir(&self.work);
        self.apply_env(&mut c);
        c
    }

    fn apply_env(&self, c: &mut Command) {
        c.env("HOME", &self.home);
        c.env_remove("XDG_CONFIG_HOME");
        c.env_remove("SHAMELESS_CONFIG_DIR");
        c.env_remove("SHAMELESS_CONFIG");
        c.env_remove("SHAMELESS_SKIP");
        c.env_remove("SHAMELESS_VERBOSE");
        c.env_remove("GITHUB_TOKEN");
        c.env_remove("SHAMELESS_GITHUB_TOKEN");
        c.env_remove("INPUT_GITHUB_TOKEN");
        c.env_remove("SHAMELESS_GITHUB_API_URL");
        c.env("SHELL", "/bin/zsh");
        c.env("GIT_CONFIG_NOSYSTEM", "1");
        c.env("PATH", base_path());
    }

    fn path(&self, p: &str) -> PathBuf {
        self.root.join(p)
    }
}

impl Drop for TestEnv {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn base_path() -> String {
    std::env::var("PATH").unwrap_or_default()
}

fn is_exec(path: &Path) -> bool {
    fs::metadata(path)
        .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

fn real_git() -> PathBuf {
    for dir in std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()) {
        let cand = dir.join("git");
        if is_exec(&cand) {
            return cand;
        }
    }
    PathBuf::from("git")
}

fn git_ok(dir: &Path, home: &Path, args: &[&str]) -> String {
    let out = Command::new(real_git())
        .args(args)
        .current_dir(dir)
        .env("HOME", home)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "Test")
        .env("GIT_AUTHOR_EMAIL", "test@example.com")
        .env("GIT_COMMITTER_NAME", "Test")
        .env("GIT_COMMITTER_EMAIL", "test@example.com")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn init_repo(dir: &Path, home: &Path) {
    git_ok(dir, home, &["init"]);
    git_ok(dir, home, &["config", "user.email", "test@example.com"]);
    git_ok(dir, home, &["config", "user.name", "Test"]);
}

fn run_with_stdin(mut c: Command, input: &str) -> Output {
    c.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = c.spawn().unwrap();
    child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    drop(child.stdin.take());
    child.wait_with_output().unwrap()
}

fn run(c: Command) -> Output {
    run_with_stdin(c, "")
}

fn out_str(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

fn err_str(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

#[test]
fn filter_and_scan_cli() {
    let env = TestEnv::new("filter-scan");
    let input = "Fix parser cache\n\nAvoid recomputing.\n\nCo-Authored-By: Claude Opus 4.5 <noreply@anthropic.com>\n\n🤖 Generated with [Claude Code](https://claude.com/claude-code)\n";
    let o = run_with_stdin(env.cmd(&["filter", "--kind", "commit"]), input);
    assert!(o.status.success(), "{}", err_str(&o));
    assert_eq!(out_str(&o), "Fix parser cache\n\nAvoid recomputing.\n");

    // scan returns 1 on findings and JSON is well-formed
    let o = run_with_stdin(env.cmd(&["scan", "--json"]), input);
    assert_eq!(o.status.code(), Some(1));
    let v: Value = serde_json::from_str(&out_str(&o)).unwrap();
    assert_eq!(v["findings"].as_array().unwrap().len(), 2);

    // scan returns 0 on clean text
    let o = run_with_stdin(env.cmd(&["scan"]), "Clean change\n");
    assert_eq!(o.status.code(), Some(0));

    // extra brand via config
    let cfg_path = env.path("custom.toml");
    fs::write(&cfg_path, "extra_brands = [\"AcmeAI\"]\n").unwrap();
    let mut c = env.cmd(&["filter", "--kind", "commit"]);
    c.env("SHAMELESS_CONFIG", &cfg_path);
    let o = run_with_stdin(
        c,
        "Feature\n\nCo-authored-by: AcmeAI <bot@acme-ai.example>\n",
    );
    assert!(o.status.success());
    assert_eq!(out_str(&o), "Feature\n");
}

#[test]
fn hooks_commit_msg_and_pre_push() {
    let env = TestEnv::new("hooks");
    let repo = env.path("repo");
    fs::create_dir_all(&repo).unwrap();
    init_repo(&repo, &env.home);

    // commit-msg file sanitization
    let msg = env.path("COMMIT_EDITMSG");
    fs::write(
        &msg,
        "Add thing\n\nCo-authored-by: Codex <noreply@openai.com>\n",
    )
    .unwrap();
    let o = run(env.cmd(&["hook", "commit-msg", msg.to_str().unwrap()]));
    assert!(o.status.success(), "{}", err_str(&o));
    assert_eq!(fs::read_to_string(&msg).unwrap(), "Add thing\n");

    // pre-push blocks a tainted commit on a new branch
    git_ok(
        &repo,
        &env.home,
        &[
            "commit",
            "--allow-empty",
            "-m",
            "Feature\n\nCo-authored-by: Cursor <cursoragent@cursor.com>",
        ],
    );
    let sha = git_ok(&repo, &env.home, &["rev-parse", "HEAD"]);
    let zeros = "0000000000000000000000000000000000000000";
    let mut c = env.cmd(&[
        "hook",
        "pre-push",
        "origin",
        "https://example.invalid/repo.git",
    ]);
    c.current_dir(&repo);
    let out = run_with_stdin(
        c,
        &format!("refs/heads/main {sha} refs/heads/main {zeros}\n"),
    );
    assert_eq!(out.status.code(), Some(1), "stderr: {}", err_str(&out));
    assert!(err_str(&out).contains("BLOCKED push"), "{}", err_str(&out));
    assert!(err_str(&out).contains("Cursor"), "{}", err_str(&out));

    // amend to a clean message; now push passes
    git_ok(
        &repo,
        &env.home,
        &["commit", "--amend", "--allow-empty", "-m", "Feature"],
    );
    let sha2 = git_ok(&repo, &env.home, &["rev-parse", "HEAD"]);
    let mut c = env.cmd(&[
        "hook",
        "pre-push",
        "origin",
        "https://example.invalid/repo.git",
    ]);
    c.current_dir(&repo);
    let out = run_with_stdin(
        c,
        &format!("refs/heads/main {sha2} refs/heads/main {zeros}\n"),
    );
    assert_eq!(out.status.code(), Some(0), "stderr: {}", err_str(&out));
}

#[test]
fn install_and_uninstall_isolated() {
    let env = TestEnv::new("install");
    // Pre-existing hooks path must be saved and restored.
    let prev = env.path("prev-hooks");
    git_ok(
        &env.home,
        &env.home,
        &[
            "config",
            "--global",
            "core.hooksPath",
            prev.to_str().unwrap(),
        ],
    );

    // Dry run changes nothing
    let o = run(env.cmd(&["install", "--dry-run"]));
    assert!(o.status.success(), "{}", err_str(&o));
    assert!(!env.home.join(".config/shameless/hooks/commit-msg").exists());

    let o = run(env.cmd(&["install"]));
    assert!(
        o.status.success(),
        "stdout: {} stderr: {}",
        out_str(&o),
        err_str(&o)
    );
    let cfg_dir = env.home.join(".config/shameless");
    let hooks_dir = cfg_dir.join("hooks");
    let shim_dir = cfg_dir.join("shims");
    for h in ["commit-msg", "pre-push"] {
        let p = hooks_dir.join(h);
        assert!(is_exec(&p), "{} should be executable", p.display());
        let text = fs::read_to_string(&p).unwrap();
        assert!(
            text.contains(prev.to_str().unwrap()),
            "previous hooks chained"
        );
    }
    let script = fs::read_to_string(hooks_dir.join("commit-msg")).unwrap();
    assert!(script.contains(BIN));
    let git_shim = shim_dir.join("git");
    assert!(fs::symlink_metadata(&git_shim).is_ok());
    assert_eq!(
        fs::canonicalize(&git_shim).unwrap(),
        fs::canonicalize(BIN).unwrap()
    );
    let rc = fs::read_to_string(env.home.join(".zshrc")).unwrap();
    assert!(rc.contains("# >>> shameless >>>"));
    assert!(rc.contains(shim_dir.to_str().unwrap()));
    assert!(cfg_dir.join("config.toml").exists());
    assert!(cfg_dir.join("state.json").exists());

    let global_hooks = git_ok(
        &env.home,
        &env.home,
        &["config", "--global", "--get", "core.hooksPath"],
    );
    assert_eq!(global_hooks, hooks_dir.to_str().unwrap());

    // doctor sees protection installed
    let o = run(env.cmd(&["doctor", "--json"]));
    assert!(o.status.success());
    let v: Value = serde_json::from_str(&out_str(&o)).unwrap();
    assert_eq!(v["protection"]["git_hooks_installed"], true);
    assert_eq!(v["protection"]["hook_scripts_present"], true);
    assert_eq!(v["protection"]["shims_installed"], true);
    assert_eq!(v["protection"]["shell_integration"], true);

    // Reinstall is idempotent
    let o = run(env.cmd(&["install"]));
    assert!(o.status.success(), "{}", err_str(&o));

    let o = run(env.cmd(&["uninstall"]));
    assert!(
        o.status.success(),
        "stdout: {} stderr: {}",
        out_str(&o),
        err_str(&o)
    );
    let global_hooks = git_ok(
        &env.home,
        &env.home,
        &["config", "--global", "--get", "core.hooksPath"],
    );
    assert_eq!(global_hooks, prev.to_str().unwrap());
    assert!(!hooks_dir.join("commit-msg").exists());
    assert!(fs::symlink_metadata(&git_shim).is_err());
    let rc = fs::read_to_string(env.home.join(".zshrc")).unwrap();
    assert!(!rc.contains("# >>> shameless >>>"));
    assert!(!cfg_dir.join("state.json").exists());
}

#[test]
fn git_shim_rewrites_commit_messages() {
    let env = TestEnv::new("git-shim");
    let repo = env.path("repo");
    fs::create_dir_all(&repo).unwrap();
    init_repo(&repo, &env.home);
    fs::write(repo.join("a.txt"), "hello\n").unwrap();
    git_ok(&repo, &env.home, &["add", "a.txt"]);

    let bin_dir = env.path("shim-bin");
    fs::create_dir_all(&bin_dir).unwrap();
    std::os::unix::fs::symlink(BIN, bin_dir.join("git")).unwrap();

    let mut c = Command::new(bin_dir.join("git"));
    c.args([
        "commit",
        "-m",
        "Fix parser\n\nCo-Authored-By: Claude Opus 4.5 <noreply@anthropic.com>",
    ]);
    c.current_dir(&repo);
    env.apply_env(&mut c);
    c.env("SHAMELESS_REAL_GIT", real_git());
    let o = run(c);
    assert!(o.status.success(), "stderr: {}", err_str(&o));
    let body = git_ok(&repo, &env.home, &["log", "-1", "--format=%B"]);
    assert_eq!(body, "Fix parser");

    // -F message file path is sanitized too
    let msg_file = env.path("msg.txt");
    fs::write(
        &msg_file,
        "Second commit\n\nCo-authored-by: Codex <noreply@openai.com>\n",
    )
    .unwrap();
    let mut c = Command::new(bin_dir.join("git"));
    c.args(["commit", "--allow-empty", "-F", msg_file.to_str().unwrap()]);
    c.current_dir(&repo);
    env.apply_env(&mut c);
    c.env("SHAMELESS_REAL_GIT", real_git());
    let o = run(c);
    assert!(o.status.success(), "stderr: {}", err_str(&o));
    let body = git_ok(&repo, &env.home, &["log", "-1", "--format=%B"]);
    assert_eq!(body, "Second commit");

    // -F - (heredoc/stdin message, as Freebuff/Codebuff agents use) is sanitized too.
    let mut c = Command::new(bin_dir.join("git"));
    c.args(["commit", "--allow-empty", "-F", "-"]);
    c.current_dir(&repo);
    env.apply_env(&mut c);
    c.env("SHAMELESS_REAL_GIT", real_git());
    let o = run_with_stdin(
        c,
        "Third commit\n\n🤖 Generated with Codebuff\nCo-Authored-By: Codebuff <noreply@codebuff.com>\n",
    );
    assert!(o.status.success(), "stderr: {}", err_str(&o));
    let body = git_ok(&repo, &env.home, &["log", "-1", "--format=%B"]);
    assert_eq!(body, "Third commit");
}

#[test]
fn gh_shim_rewrites_body_and_api_input() {
    let env = TestEnv::new("gh-shim");
    let bin_dir = env.path("shim-bin");
    fs::create_dir_all(&bin_dir).unwrap();
    std::os::unix::fs::symlink(BIN, bin_dir.join("gh")).unwrap();

    let fake = env.path("fake-gh");
    fs::write(
        &fake,
        r#"#!/bin/sh
out="${SHAMELESS_TEST_OUT:?}"
: > "$out"
for a in "$@"; do printf '%s\n' "$a" >> "$out"; done
prev=""
for a in "$@"; do
  if [ "$prev" = "--input" ] && [ -f "$a" ]; then cp "$a" "${SHAMELESS_TEST_BODY:?}"; fi
  prev="$a"
done
"#,
    )
    .unwrap();
    fs::set_permissions(&fake, fs::Permissions::from_mode(0o755)).unwrap();

    let args_out = env.path("args.txt");
    let mut c = Command::new(bin_dir.join("gh"));
    c.args([
        "pr",
        "create",
        "--title",
        "Add parser",
        "--body",
        "Does a thing\n\n🤖 Generated with [Claude Code](https://claude.com/claude-code)",
    ]);
    env.apply_env(&mut c);
    c.env("SHAMELESS_REAL_GH", &fake);
    c.env("SHAMELESS_TEST_OUT", &args_out);
    let o = run(c);
    assert!(o.status.success(), "stderr: {}", err_str(&o));
    let args = fs::read_to_string(&args_out).unwrap();
    let lines: Vec<&str> = args.lines().collect();
    let idx = lines.iter().position(|l| *l == "--body").unwrap();
    assert_eq!(lines[idx + 1], "Does a thing");

    let input_file = env.path("issue.json");
    fs::write(
        &input_file,
        r#"{"title":"Bug","body":"Details\n\nMade with Cursor"}"#,
    )
    .unwrap();
    let body_out = env.path("api-body.json");
    let args_out2 = env.path("args2.txt");
    let mut c = Command::new(bin_dir.join("gh"));
    c.args([
        "api",
        "repos/o/r/issues",
        "--input",
        input_file.to_str().unwrap(),
    ]);
    env.apply_env(&mut c);
    c.env("SHAMELESS_REAL_GH", &fake);
    c.env("SHAMELESS_TEST_OUT", &args_out2);
    c.env("SHAMELESS_TEST_BODY", &body_out);
    let o = run(c);
    assert!(o.status.success(), "stderr: {}", err_str(&o));
    let captured: Value = serde_json::from_str(&fs::read_to_string(&body_out).unwrap()).unwrap();
    assert_eq!(captured["body"], "Details");
    assert_eq!(captured["title"], "Bug");
}

#[test]
fn doctor_fixes_all_configs() {
    let env = TestEnv::new("doctor");

    // Claude (legacy key only)
    let claude_dir = env.home.join(".claude");
    fs::create_dir_all(&claude_dir).unwrap();
    fs::write(
        claude_dir.join("settings.json"),
        "{\n  \"includeCoAuthoredBy\": false,\n  \"theme\": \"dark\"\n}\n",
    )
    .unwrap();

    // Copilot CLI (no settings yet) + repo override
    fs::create_dir_all(env.home.join(".copilot")).unwrap();
    fs::create_dir_all(env.work.join(".github/copilot")).unwrap();
    fs::write(
        env.work.join(".github/copilot/settings.json"),
        "{\n  \"includeCoAuthoredBy\": true\n}\n",
    )
    .unwrap();

    // Amp
    let amp_dir = env.home.join(".config/amp");
    fs::create_dir_all(&amp_dir).unwrap();
    fs::write(
        amp_dir.join("settings.json"),
        "{\n  \"amp.git.commit.ampThread.enabled\": true,\n  \"amp.git.commit.coauthor.enabled\": true\n}\n",
    )
    .unwrap();

    // Aider
    fs::write(env.home.join(".aider.conf.yml"), "model: gpt-5\n").unwrap();

    // Factory Droid + OpenCode attribution switches
    fs::create_dir_all(env.home.join(".factory")).unwrap();
    fs::write(
        env.home.join(".factory/settings.json"),
        "{\n  \"includeCoAuthoredByDroid\": true,\n  \"theme\": \"dark\"\n}\n",
    )
    .unwrap();
    fs::create_dir_all(env.home.join(".config/opencode")).unwrap();
    fs::write(
        env.home.join(".config/opencode/opencode.json"),
        "{\n  \"includeCoAuthoredBy\": true,\n  \"theme\": \"tokyo\"\n}\n",
    )
    .unwrap();

    // VS Code (JSONC with comments)
    let vsc = if cfg!(target_os = "macos") {
        env.home
            .join("Library/Application Support/Code/User/settings.json")
    } else if cfg!(windows) {
        env.home.join("AppData/Roaming/Code/User/settings.json")
    } else {
        env.home.join(".config/Code/User/settings.json")
    };
    fs::create_dir_all(vsc.parent().unwrap()).unwrap();
    fs::write(
        &vsc,
        "{\n  // user setting\n  \"git.addAICoAuthor\": \"all\",\n  \"editor.fontSize\": 14,\n}\n",
    )
    .unwrap();

    // Dry run leaves files untouched
    let o = run(env.cmd(&["doctor", "--fix", "--dry-run", "--json"]));
    assert!(o.status.success(), "stderr: {}", err_str(&o));
    assert!(fs::read_to_string(&vsc).unwrap().contains("\"all\""));
    assert!(fs::read_to_string(claude_dir.join("settings.json"))
        .unwrap()
        .contains("includeCoAuthoredBy"));

    // Apply
    let o = run(env.cmd(&["doctor", "--fix", "--json"]));
    assert!(o.status.success(), "stderr: {}", err_str(&o));
    let v: Value = serde_json::from_str(&out_str(&o)).unwrap();
    for f in v["fixes"].as_array().unwrap() {
        assert!(
            f["errors"].as_array().unwrap().is_empty(),
            "fix errors: {}",
            serde_json::to_string_pretty(f).unwrap()
        );
    }

    let claude: Value =
        serde_json::from_str(&fs::read_to_string(claude_dir.join("settings.json")).unwrap())
            .unwrap();
    assert_eq!(claude["attribution"], false);
    assert_eq!(claude["includeCoAuthoredBy"], false);
    assert_eq!(claude["theme"], "dark");
    assert!(claude_dir.join("settings.json.shameless.bak").exists());

    let copilot_user: Value =
        serde_json::from_str(&fs::read_to_string(env.home.join(".copilot/settings.json")).unwrap())
            .unwrap();
    assert_eq!(copilot_user["includeCoAuthoredBy"], false);
    let copilot_repo: Value = serde_json::from_str(
        &fs::read_to_string(env.work.join(".github/copilot/settings.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(copilot_repo["includeCoAuthoredBy"], false);

    let amp: Value =
        serde_json::from_str(&fs::read_to_string(amp_dir.join("settings.json")).unwrap()).unwrap();
    assert_eq!(amp["amp.git.commit.ampThread.enabled"], false);
    assert_eq!(amp["amp.git.commit.coauthor.enabled"], false);

    let aider = fs::read_to_string(env.home.join(".aider.conf.yml")).unwrap();
    for needle in [
        "attribute-co-authored-by: false",
        "attribute-author: false",
        "attribute-committer: false",
        "git-commit-verify: true",
        "model: gpt-5",
    ] {
        assert!(aider.contains(needle), "missing {needle:?} in:\n{aider}");
    }

    let droid: Value =
        serde_json::from_str(&fs::read_to_string(env.home.join(".factory/settings.json")).unwrap())
            .unwrap();
    assert_eq!(droid["includeCoAuthoredByDroid"], false);
    assert_eq!(droid["theme"], "dark");
    let opencode: Value = serde_json::from_str(
        &fs::read_to_string(env.home.join(".config/opencode/opencode.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(opencode["includeCoAuthoredBy"], false);
    assert_eq!(opencode["theme"], "tokyo");

    let vsc_text = fs::read_to_string(&vsc).unwrap();
    let vsc_val: Value = serde_json::from_str(&vsc_text).unwrap();
    assert_eq!(vsc_val["git.addAICoAuthor"], "off");
    assert_eq!(vsc_val["editor.fontSize"], 14);
    assert!(vsc.with_file_name("settings.json.shameless.bak").exists());

    // Report is now clean for auto-fixable harnesses
    let o = run(env.cmd(&["doctor", "--json"]));
    let report: Value = serde_json::from_str(&out_str(&o)).unwrap();
    for id in [
        "claude", "copilot", "amp", "aider", "vscode", "droid", "opencode",
    ] {
        let h = report["harnesses"]
            .as_array()
            .unwrap()
            .iter()
            .find(|h| h["id"] == id)
            .unwrap();
        assert_eq!(
            h["status"],
            "clean",
            "harness {id}: {}",
            serde_json::to_string_pretty(h).unwrap()
        );
        assert_eq!(h["detected"], true, "harness {id} detected");
    }
}

#[test]
fn action_push_and_pr_events() {
    let env = TestEnv::new("action");

    // Push with tainted commit -> violation
    let event = env.path("push.json");
    fs::write(
        &event,
        json!({
            "commits": [{
                "id": "abcdef1234567890abcdef1234567890abcdef12",
                "message": "Fix\n\nCo-authored-by: Codex <noreply@openai.com>"
            }]
        })
        .to_string(),
    )
    .unwrap();
    let mut c = env.cmd(&["action", "--no-fix"]);
    c.env("GITHUB_EVENT_NAME", "push");
    c.env("GITHUB_EVENT_PATH", &event);
    let o = run(c);
    assert_eq!(o.status.code(), Some(1));
    assert!(
        err_str(&o).contains("attribution violation"),
        "{}",
        err_str(&o)
    );

    // Clean push -> 0
    fs::write(
        &event,
        json!({"commits": [{"id": "abc", "message": "Clean change"}]}).to_string(),
    )
    .unwrap();
    let mut c = env.cmd(&["action", "--no-fix"]);
    c.env("GITHUB_EVENT_NAME", "push");
    c.env("GITHUB_EVENT_PATH", &event);
    let o = run(c);
    assert_eq!(o.status.code(), Some(0), "stderr: {}", err_str(&o));

    // PR body tainted without token -> cannot auto-fix -> violation
    let pr_event = env.path("pr.json");
    fs::write(
        &pr_event,
        json!({
            "repository": {"full_name": "o/r"},
            "number": 3,
            "pull_request": {
                "number": 3,
                "body": "Summary\n\n🤖 Generated with [Claude Code](https://claude.com/claude-code)"
            }
        })
        .to_string(),
    )
    .unwrap();
    let mut c = env.cmd(&["action"]);
    c.env("GITHUB_EVENT_NAME", "pull_request");
    c.env("GITHUB_EVENT_PATH", &pr_event);
    let o = run(c);
    assert_eq!(o.status.code(), Some(1), "stderr: {}", err_str(&o));
    assert!(err_str(&o).contains("pull request body"), "{}", err_str(&o));

    // Clean PR body -> 0
    fs::write(
        &pr_event,
        json!({
            "repository": {"full_name": "o/r"},
            "number": 3,
            "pull_request": {"number": 3, "body": "Summary only"}
        })
        .to_string(),
    )
    .unwrap();
    let mut c = env.cmd(&["action"]);
    c.env("GITHUB_EVENT_NAME", "pull_request");
    c.env("GITHUB_EVENT_PATH", &pr_event);
    let o = run(c);
    assert_eq!(o.status.code(), Some(0), "stderr: {}", err_str(&o));
}

#[test]
fn mcp_proxy_real() {
    let env = TestEnv::new("mcp2");
    let payload = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/call",
        "params": {
            "name": "create_issue",
            "arguments": {
                "owner": "o",
                "repo": "r",
                "title": "Bug",
                "body": "Details\n\n🤖 Generated with [Claude Code](https://claude.com/claude-code)"
            }
        }
    })
    .to_string()
        + "\n";
    let o = run_with_stdin(env.cmd(&["mcp-proxy", "--", "cat"]), &payload);
    assert!(o.status.success(), "stderr: {}", err_str(&o));
    let val: Value = serde_json::from_str(out_str(&o).trim()).unwrap();
    assert_eq!(val["params"]["arguments"]["body"], "Details");
    assert_eq!(val["params"]["arguments"]["title"], "Bug");
}

#[test]
fn webhook_server_dry_run() {
    let env = TestEnv::new("webhook");
    let mut c = env.cmd(&[
        "serve",
        "--host",
        "127.0.0.1",
        "--port",
        "0",
        "--path",
        "/webhook",
        "--allow-unsigned",
        "--dry-run",
    ]);
    c.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child: Child = c.spawn().unwrap();
    let stdout = child.stdout.take().unwrap();
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    let n = reader.read_line(&mut line).unwrap();
    assert!(n > 0, "server produced no startup line");
    let port: u16 = line
        .split("127.0.0.1:")
        .nth(1)
        .and_then(|rest| rest.split_whitespace().next())
        .and_then(|p| p.parse().ok())
        .unwrap_or_else(|| panic!("could not parse port from {line:?}"));

    let body = json!({
        "repository": {"full_name": "o/r"},
        "number": 9,
        "pull_request": {
            "number": 9,
            "body": "Changes\n\n🤖 Generated with [Claude Code](https://claude.com/claude-code)"
        }
    })
    .to_string();
    let req = format!(
        "POST /webhook HTTP/1.1\r\nHost: 127.0.0.1\r\nX-GitHub-Event: pull_request\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        body.len(),
        body
    );
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream.write_all(req.as_bytes()).unwrap();
    let mut resp = String::new();
    stream.read_to_string(&mut resp).unwrap();
    let _ = child.kill();
    let _ = child.wait();

    assert!(resp.starts_with("HTTP/1.1 200"), "response: {resp}");
    assert!(resp.contains(r#""edits":1"#), "response: {resp}");

    // Clean payload should be a no-op
    // (server is killed; plan_edits no-op is covered by unit tests)
}

fn git_run_extra(dir: &Path, home: &Path, args: &[&str], extras: &[(&str, &str)]) -> Output {
    let mut c = Command::new(real_git());
    c.args(args)
        .current_dir(dir)
        .env("HOME", home)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "Test")
        .env("GIT_AUTHOR_EMAIL", "test@example.com")
        .env("GIT_COMMITTER_NAME", "Test")
        .env("GIT_COMMITTER_EMAIL", "test@example.com");
    for (k, v) in extras {
        c.env(k, v);
    }
    c.output().unwrap()
}

#[test]
fn installed_hooks_chain_and_block_push() {
    let env = TestEnv::new("hooks-e2e");

    // Previous global hooks dir should keep running via our wrapper.
    let prev = env.path("prev-hooks");
    fs::create_dir_all(&prev).unwrap();
    let prev_cm = prev.join("commit-msg");
    fs::write(
        &prev_cm,
        "#!/bin/sh\necho prev-commit-msg >> \"$SHAMELESS_TEST_MARKERS\"\n",
    )
    .unwrap();
    fs::set_permissions(&prev_cm, fs::Permissions::from_mode(0o755)).unwrap();
    git_ok(
        &env.home,
        &env.home,
        &[
            "config",
            "--global",
            "core.hooksPath",
            prev.to_str().unwrap(),
        ],
    );

    let o = run(env.cmd(&["install"]));
    assert!(
        o.status.success(),
        "stdout: {} stderr: {}",
        out_str(&o),
        err_str(&o)
    );

    let repo = env.path("repo");
    fs::create_dir_all(&repo).unwrap();
    init_repo(&repo, &env.home);

    // Repository-owned hooks must still run when global hooksPath is set.
    let local_hooks = repo.join(".git/hooks");
    fs::create_dir_all(&local_hooks).unwrap();
    for (name, marker) in [
        ("pre-commit", "local-pre-commit"),
        ("commit-msg", "local-commit-msg"),
    ] {
        let p = local_hooks.join(name);
        fs::write(
            &p,
            format!("#!/bin/sh\necho {marker} >> \"$SHAMELESS_TEST_MARKERS\"\n"),
        )
        .unwrap();
        fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
    }

    fs::write(repo.join("a.txt"), "hello\n").unwrap();
    let o = git_run_extra(&repo, &env.home, &["add", "a.txt"], &[]);
    assert!(o.status.success());

    let markers = env.path("markers.log");
    let markers_s = markers.to_string_lossy().into_owned();
    let o = git_run_extra(
        &repo,
        &env.home,
        &[
            "commit",
            "-m",
            "Add thing\n\nCo-Authored-By: Claude Opus 4.5 <noreply@anthropic.com>",
        ],
        &[("SHAMELESS_TEST_MARKERS", &markers_s)],
    );
    assert!(
        o.status.success(),
        "commit failed: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    let body = git_ok(&repo, &env.home, &["log", "-1", "--format=%B"]);
    assert_eq!(body, "Add thing");
    let m = fs::read_to_string(&markers).unwrap();
    assert!(m.contains("local-pre-commit"), "markers:\n{m}");
    assert!(m.contains("local-commit-msg"), "markers:\n{m}");
    assert!(m.contains("prev-commit-msg"), "markers:\n{m}");

    // Bare remote + branch
    let remote = env.path("remote.git");
    fs::create_dir_all(&remote).unwrap();
    git_ok(&remote, &env.home, &["init", "--bare"]);
    git_ok(
        &repo,
        &env.home,
        &["remote", "add", "origin", remote.to_str().unwrap()],
    );
    git_ok(&repo, &env.home, &["branch", "-M", "main"]);

    // Tainted commit made with --no-verify must still be stopped at push time.
    let o = git_run_extra(
        &repo,
        &env.home,
        &[
            "commit",
            "--allow-empty",
            "--no-verify",
            "-m",
            "Sneaky\n\nCo-authored-by: Codex <noreply@openai.com>",
        ],
        &[],
    );
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));

    let o = git_run_extra(
        &repo,
        &env.home,
        &["push", "-u", "origin", "main"],
        &[("SHAMELESS_TEST_MARKERS", &markers_s)],
    );
    assert!(!o.status.success(), "push should be blocked");
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(err.contains("BLOCKED push"), "stderr: {err}");
    assert!(err.contains("Codex"), "stderr: {err}");

    // Fix the message, then push succeeds.
    let o = git_run_extra(
        &repo,
        &env.home,
        &["commit", "--amend", "--allow-empty", "-m", "Sneaky fixed"],
        &[("SHAMELESS_TEST_MARKERS", &markers_s)],
    );
    assert!(
        o.status.success(),
        "amend: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    let o = git_run_extra(
        &repo,
        &env.home,
        &["push", "-u", "origin", "main"],
        &[("SHAMELESS_TEST_MARKERS", &markers_s)],
    );
    assert!(
        o.status.success(),
        "push failed: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    let log = git_ok(&remote, &env.home, &["log", "--format=%B", "-1", "main"]);
    assert_eq!(log, "Sneaky fixed");

    // Annotated tag messages are scanned by the pre-push guard too.
    let o = git_run_extra(
        &repo,
        &env.home,
        &[
            "tag",
            "-a",
            "v1.0",
            "-m",
            "Release\n\nGenerated with Freebuff",
        ],
        &[],
    );
    assert!(
        o.status.success(),
        "tag: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    let o = git_run_extra(
        &repo,
        &env.home,
        &["push", "origin", "v1.0"],
        &[("SHAMELESS_TEST_MARKERS", &markers_s)],
    );
    assert!(!o.status.success(), "tag push should be blocked");
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(err.contains("BLOCKED push"), "stderr: {err}");
    assert!(err.contains("Codebuff / Freebuff"), "stderr: {err}");

    let o = run(env.cmd(&["uninstall"]));
    assert!(o.status.success(), "{}", err_str(&o));
    let global_hooks = git_ok(
        &env.home,
        &env.home,
        &["config", "--global", "--get", "core.hooksPath"],
    );
    assert_eq!(global_hooks, prev.to_str().unwrap());
}

fn write_fake_github(
    listener: TcpListener,
    captured: Arc<Mutex<Vec<(String, String)>>>,
    stop: Arc<AtomicBool>,
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        listener.set_nonblocking(true).unwrap();
        while !stop.load(Ordering::SeqCst) {
            let mut stream = match listener.accept() {
                Ok((s, _)) => s,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    sleep(Duration::from_millis(10));
                    continue;
                }
                Err(_) => break,
            };
            stream.set_nonblocking(false).unwrap();
            stream.set_read_timeout(Some(Duration::from_secs(3))).ok();
            let mut buf = Vec::new();
            let mut tmp = [0u8; 4096];
            let mut body_start = None;
            loop {
                match stream.read(&mut tmp) {
                    Ok(0) => break,
                    Ok(n) => {
                        buf.extend_from_slice(&tmp[..n]);
                        if body_start.is_none() {
                            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                                body_start = Some(pos + 4);
                            }
                        }
                        if let Some(bs) = body_start {
                            let head = String::from_utf8_lossy(&buf[..bs]).to_lowercase();
                            let cl = head
                                .lines()
                                .find_map(|l| l.strip_prefix("content-length:"))
                                .and_then(|v| v.trim().parse::<usize>().ok())
                                .unwrap_or(0);
                            if buf.len() >= bs + cl {
                                break;
                            }
                        }
                    }
                    Err(_) => break,
                }
            }
            if body_start.is_none() {
                continue;
            }
            let bs = body_start.unwrap();
            let head = String::from_utf8_lossy(&buf[..bs]).into_owned();
            let body = String::from_utf8_lossy(&buf[bs..]).into_owned();
            let first_line = head.lines().next().unwrap_or("").to_string();
            let method = first_line
                .split_whitespace()
                .next()
                .unwrap_or("")
                .to_string();
            let path = first_line
                .split_whitespace()
                .nth(1)
                .unwrap_or("")
                .to_string();
            captured
                .lock()
                .unwrap()
                .push((method.clone(), format!("{path}\n{body}")));
            let resp_body = if method == "GET" && path.contains("/commits") {
                r#"[{"sha":"abcdef1234567890","commit":{"message":"Clean commit"}}]"#
            } else if method == "GET" && path.starts_with("/repos/o/r/pulls?") {
                r#"[{"number":5,"title":"Feature","body":"Body\n\nMade with Cursor"}]"#
            } else if method == "GET"
                && (path.starts_with("/repos/o/r/pulls/5/reviews")
                    || path.starts_with("/repos/o/r/issues?")
                    || path.starts_with("/repos/o/r/issues/comments")
                    || path.starts_with("/repos/o/r/pulls/comments")
                    || path.starts_with("/repos/o/r/releases"))
            {
                "[]"
            } else if method == "POST" && path == "/graphql" {
                r#"{"data":{"repository":{"discussions":{"pageInfo":{"hasNextPage":false,"endCursor":null},"nodes":[{"id":"D1","number":1,"title":"Topic","body":"Text\n\nGenerated with Codebuff","comments":{"nodes":[{"id":"C1","body":"Reply"}]}}]}}}}"#
            } else {
                "{}"
            };
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                resp_body.len(),
                resp_body
            );
            let _ = stream.write_all(resp.as_bytes());
            let _ = stream.flush();
        }
    })
}

#[test]
fn action_autofixes_pr_body_via_api() {
    let env = TestEnv::new("action-fix");
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let captured = Arc::new(Mutex::new(Vec::new()));
    let stop = Arc::new(AtomicBool::new(false));
    let handle = write_fake_github(listener, captured.clone(), stop.clone());

    let pr_event = env.path("pr.json");
    fs::write(
        &pr_event,
        json!({
            "repository": {"full_name": "o/r"},
            "number": 3,
            "pull_request": {
                "number": 3,
                "title": "Summary\n\nGenerated with Codebuff",
                "body": "Summary\n\n🤖 Generated with [Claude Code](https://claude.com/claude-code)"
            }
        })
        .to_string(),
    )
    .unwrap();

    let mut c = env.cmd(&["action"]);
    c.env("GITHUB_EVENT_NAME", "pull_request");
    c.env("GITHUB_EVENT_PATH", &pr_event);
    c.env("GITHUB_TOKEN", "test-token");
    c.env(
        "SHAMELESS_GITHUB_API_URL",
        format!("http://127.0.0.1:{port}"),
    );
    let o = run(c);
    assert!(
        o.status.success(),
        "stdout: {}\nstderr: {}",
        out_str(&o),
        err_str(&o)
    );
    assert!(
        err_str(&o).contains("fixed: cleaned pull request body"),
        "{}",
        err_str(&o)
    );

    let got = captured.lock().unwrap().clone();
    assert!(
        got.iter()
            .any(|(m, p)| m == "PATCH" && p.starts_with("/repos/o/r/pulls/3")),
        "captured: {got:?}"
    );
    let patch = got
        .iter()
        .find(|(m, _)| m == "PATCH")
        .map(|(_, p)| p.clone())
        .unwrap();
    let patch_body: Value = serde_json::from_str(patch.split_once('\n').unwrap().1).unwrap();
    assert_eq!(patch_body["body"], "Summary");
    let title_patch = got
        .iter()
        .filter(|(m, p)| m == "PATCH" && p.starts_with("/repos/o/r/pulls/3"))
        .filter_map(|(_, p)| serde_json::from_str::<Value>(p.split_once('\n').unwrap().1).ok())
        .find(|v| v.get("title").is_some());
    assert_eq!(
        title_patch.as_ref().unwrap()["title"],
        "Summary",
        "captured: {got:?}"
    );
    assert!(
        got.iter()
            .any(|(m, p)| m == "GET" && p.contains("/pulls/3/commits")),
        "captured: {got:?}"
    );
    stop.store(true, Ordering::SeqCst);
    let _ = handle.join();
}

#[test]
fn native_hooks_install_guard_and_uninstall() {
    let env = TestEnv::new("native-hooks");

    // Detected harness config roots
    let claude_dir = env.home.join(".claude");
    fs::create_dir_all(&claude_dir).unwrap();
    fs::write(
        claude_dir.join("settings.json"),
        "{\n  \"theme\": \"dark\",\n  \"includeCoAuthoredBy\": false\n}\n",
    )
    .unwrap();
    fs::create_dir_all(env.home.join(".codex")).unwrap();
    fs::create_dir_all(env.home.join(".gemini/config")).unwrap();
    fs::write(env.home.join(".gemini/settings.json"), "{}\n").unwrap();
    fs::create_dir_all(env.home.join(".cursor")).unwrap();
    fs::create_dir_all(env.home.join(".copilot")).unwrap();

    // Additional hook-capable harnesses
    fs::create_dir_all(env.home.join(".qoder")).unwrap();
    fs::write(
        env.home.join(".qoder/settings.json"),
        "{\n  \"model\": \"auto\"\n}\n",
    )
    .unwrap();
    fs::create_dir_all(env.home.join(".codebuddy")).unwrap();
    fs::write(
        env.home.join(".codebuddy/settings.json"),
        "{\n  \"theme\": \"dark\"\n}\n",
    )
    .unwrap();
    fs::create_dir_all(env.home.join(".config/devin")).unwrap();
    fs::write(
        env.home.join(".config/devin/config.json"),
        "{\n  \"version\": 1,\n  \"theme_mode\": \"dark\"\n}\n",
    )
    .unwrap();
    fs::create_dir_all(env.home.join(".factory")).unwrap();
    fs::write(
        env.home.join(".factory/hooks.json"),
        "{\n  \"Stop\": [{\"hooks\": [{\"type\": \"command\", \"command\": \"echo existing\"}]}]\n}\n",
    )
    .unwrap();
    fs::write(
        env.home.join(".factory/settings.json"),
        "{\n  \"includeCoAuthoredByDroid\": false,\n  \"theme\": \"dark\",\n  \"hooks\": {\"Stop\": [{\"hooks\": [{\"type\": \"command\", \"command\": \"echo existing-setting-hook\"}]}]}\n}\n",
    )
    .unwrap();

    let o = run(env.cmd(&[
        "install",
        "--native-hooks",
        "--no-hooks",
        "--no-shims",
        "--no-shell",
    ]));
    assert!(
        o.status.success(),
        "stdout: {} stderr: {}",
        out_str(&o),
        err_str(&o)
    );

    // Claude: existing settings preserved, hooks added
    let claude: Value =
        serde_json::from_str(&fs::read_to_string(claude_dir.join("settings.json")).unwrap())
            .unwrap();
    assert_eq!(claude["theme"], "dark");
    let claude_json = serde_json::to_string(&claude).unwrap();
    assert!(claude_json.contains("hook pretooluse --protocol claude"));
    assert!(claude_json.contains("hook session-start --protocol claude"));

    // Codex hooks.json
    let codex = fs::read_to_string(env.home.join(".codex/hooks.json")).unwrap();
    assert!(codex.contains("hook pretooluse --protocol codex"));
    let codex_v: Value = serde_json::from_str(&codex).unwrap();
    assert!(codex_v.pointer("/hooks/PreToolUse").is_some());
    assert!(codex_v.pointer("/hooks/SessionStart").is_some());

    // Gemini BeforeTool
    let gemini = fs::read_to_string(env.home.join(".gemini/settings.json")).unwrap();
    assert!(gemini.contains("hook pretooluse --protocol gemini"));
    let gemini_v: Value = serde_json::from_str(&gemini).unwrap();
    assert!(gemini_v.pointer("/hooks/BeforeTool").is_some());

    // Antigravity named hook
    let ant: Value = serde_json::from_str(
        &fs::read_to_string(env.home.join(".gemini/config/hooks.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(ant["shameless"]["enabled"], true);
    assert!(ant["shameless"]["PreToolUse"].is_array());

    // Cursor hooks
    let cursor: Value =
        serde_json::from_str(&fs::read_to_string(env.home.join(".cursor/hooks.json")).unwrap())
            .unwrap();
    assert_eq!(cursor["version"], 1);
    assert!(cursor["hooks"]["preToolUse"].is_array());
    assert!(cursor["hooks"]["sessionStart"].is_array());

    // Copilot hooks file
    let copilot = fs::read_to_string(env.home.join(".copilot/hooks/shameless.json")).unwrap();
    assert!(copilot.contains("hook pretooluse --protocol copilot"));

    // Qoder / CodeBuddy / Devin / Droid configs
    let qoder: Value =
        serde_json::from_str(&fs::read_to_string(env.home.join(".qoder/settings.json")).unwrap())
            .unwrap();
    assert_eq!(qoder["model"], "auto");
    assert!(serde_json::to_string(&qoder)
        .unwrap()
        .contains("hook pretooluse --protocol qoder"));
    let codebuddy: Value = serde_json::from_str(
        &fs::read_to_string(env.home.join(".codebuddy/settings.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(codebuddy["theme"], "dark");
    assert!(serde_json::to_string(&codebuddy)
        .unwrap()
        .contains("hook pretooluse --protocol codebuddy"));
    let devin: Value = serde_json::from_str(
        &fs::read_to_string(env.home.join(".config/devin/config.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(devin["theme_mode"], "dark");
    assert!(devin.pointer("/hooks/PreToolUse").is_some());
    assert!(serde_json::to_string(&devin)
        .unwrap()
        .contains("hook pretooluse --protocol devin"));
    let droid: Value =
        serde_json::from_str(&fs::read_to_string(env.home.join(".factory/settings.json")).unwrap())
            .unwrap();
    assert_eq!(droid["theme"], "dark");
    assert!(droid.pointer("/hooks/PreToolUse").is_some());
    assert!(
        droid.pointer("/hooks/Stop").is_some(),
        "existing droid settings hook preserved"
    );
    let droid_s = serde_json::to_string(&droid).unwrap();
    assert!(droid_s.contains("hook pretooluse --protocol droid"));
    assert!(droid_s.contains("preserveRiskLevel"));
    let droid_hooks_file: Value =
        serde_json::from_str(&fs::read_to_string(env.home.join(".factory/hooks.json")).unwrap())
            .unwrap();
    assert!(droid_hooks_file["Stop"].is_array());
    assert!(!serde_json::to_string(&droid_hooks_file)
        .unwrap()
        .contains("--protocol droid"));

    // `shameless agents` detects installed harnesses
    let o = run(env.cmd(&["agents", "--json"]));
    assert!(o.status.success(), "{}", err_str(&o));
    let detected: Value = serde_json::from_str(&out_str(&o)).unwrap();
    let ids: Vec<&str> = detected
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|a| a.get("id").and_then(|v| v.as_str()))
        .collect();
    for id in [
        "claude",
        "qoder",
        "codebuddy",
        "devin",
        "droid",
        "cursor",
        "copilot",
    ] {
        assert!(ids.contains(&id), "agents missing {id}: {ids:?}");
    }
    let o = run(env.cmd(&["agents", "--all", "--json"]));
    let all_agents: Value = serde_json::from_str(&out_str(&o)).unwrap();
    assert!(all_agents.as_array().unwrap().len() >= 20);

    // Doctor reports native hooks
    let o = run(env.cmd(&["doctor", "--json"]));
    let report: Value = serde_json::from_str(&out_str(&o)).unwrap();
    let native = report["protection"]["native_hooks"].as_array().unwrap();
    for p in [
        "claude",
        "codex",
        "gemini",
        "antigravity",
        "cursor",
        "copilot",
        "qoder",
        "codebuddy",
        "devin",
        "droid",
    ] {
        assert!(
            native.iter().any(|x| x == p),
            "missing native hook {p}: {}",
            serde_json::to_string(native).unwrap()
        );
    }

    // Claude PreToolUse rewrites a shell command to go through the shim...
    let cmd_text = "git commit -m 'Fix bug\n\nCo-Authored-By: Claude <noreply@anthropic.com>'";
    let input = json!({
        "tool_name": "Bash",
        "tool_input": {"command": cmd_text}
    });
    let o = run_with_stdin(
        env.cmd(&["hook", "pretooluse", "--protocol", "claude"]),
        &input.to_string(),
    );
    assert!(o.status.success(), "{}", err_str(&o));
    let out_json: Value = serde_json::from_str(out_str(&o).trim()).unwrap();
    let rewritten = out_json
        .pointer("/hookSpecificOutput/updatedInput/command")
        .unwrap()
        .as_str()
        .unwrap()
        .to_string();
    assert!(rewritten.contains(" shim git commit"), "{rewritten}");

    // ...and actually execute the rewritten command; the shim must clean it.
    let repo = env.path("native-repo");
    fs::create_dir_all(&repo).unwrap();
    init_repo(&repo, &env.home);
    fs::write(repo.join("b.txt"), "data\n").unwrap();
    let o = git_run_extra(&repo, &env.home, &["add", "b.txt"], &[]);
    assert!(o.status.success());
    let o = Command::new("sh")
        .arg("-c")
        .arg(&rewritten)
        .current_dir(&repo)
        .env("HOME", &env.home)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "Test")
        .env("GIT_AUTHOR_EMAIL", "test@example.com")
        .env("GIT_COMMITTER_NAME", "Test")
        .env("GIT_COMMITTER_EMAIL", "test@example.com")
        .env("PATH", base_path())
        .env("SHAMELESS_REAL_GIT", real_git())
        .output()
        .unwrap();
    assert!(
        o.status.success(),
        "rewritten commit failed: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    let body = git_ok(&repo, &env.home, &["log", "-1", "--format=%B"]);
    assert_eq!(body, "Fix bug");

    // Codex PreToolUse sanitizes MCP issue args (requires permissionDecision allow)
    let input = json!({
        "tool_name": "mcp__github__create_issue",
        "tool_input": {
            "title": "Bug",
            "body": "Details\n\n🤖 Generated with Codebuff\nCo-Authored-By: Codebuff <noreply@codebuff.com>"
        }
    });
    let o = run_with_stdin(
        env.cmd(&["hook", "pretooluse", "--protocol", "codex"]),
        &input.to_string(),
    );
    assert!(o.status.success(), "{}", err_str(&o));
    let out_json: Value = serde_json::from_str(out_str(&o).trim()).unwrap();
    assert_eq!(
        out_json["hookSpecificOutput"]["permissionDecision"],
        "allow"
    );
    assert_eq!(
        out_json["hookSpecificOutput"]["updatedInput"]["body"],
        "Details"
    );

    // Uninstall removes our native hook entries but preserves unrelated settings
    let o = run(env.cmd(&["uninstall"]));
    assert!(
        o.status.success(),
        "stdout: {} stderr: {}",
        out_str(&o),
        err_str(&o)
    );
    let claude_after: Value =
        serde_json::from_str(&fs::read_to_string(claude_dir.join("settings.json")).unwrap())
            .unwrap();
    assert_eq!(claude_after["theme"], "dark");
    assert!(!serde_json::to_string(&claude_after)
        .unwrap()
        .contains("--protocol claude"));
    let ant_after: Value = serde_json::from_str(
        &fs::read_to_string(env.home.join(".gemini/config/hooks.json")).unwrap(),
    )
    .unwrap();
    assert!(ant_after.get("shameless").is_none());
    assert!(!env.home.join(".copilot/hooks/shameless.json").exists());
    for (rel, marker) in [
        (".qoder/settings.json", "--protocol qoder"),
        (".codebuddy/settings.json", "--protocol codebuddy"),
        (".config/devin/config.json", "--protocol devin"),
        (".factory/settings.json", "--protocol droid"),
    ] {
        let text = fs::read_to_string(env.home.join(rel)).unwrap();
        assert!(!text.contains(marker), "{rel} still contains {marker}");
    }
    let qoder_after: Value =
        serde_json::from_str(&fs::read_to_string(env.home.join(".qoder/settings.json")).unwrap())
            .unwrap();
    assert_eq!(qoder_after["model"], "auto");
    let droid_after: Value =
        serde_json::from_str(&fs::read_to_string(env.home.join(".factory/settings.json")).unwrap())
            .unwrap();
    assert_eq!(droid_after["theme"], "dark");
    assert!(droid_after.pointer("/hooks/Stop").is_some());
    assert!(!serde_json::to_string(&droid_after)
        .unwrap()
        .contains("--protocol droid"));
    let droid_hooks_after: Value =
        serde_json::from_str(&fs::read_to_string(env.home.join(".factory/hooks.json")).unwrap())
            .unwrap();
    assert!(droid_hooks_after["Stop"].is_array());

    let o = run(env.cmd(&["doctor", "--json"]));
    let report: Value = serde_json::from_str(&out_str(&o)).unwrap();
    assert!(report["protection"]["native_hooks"]
        .as_array()
        .unwrap()
        .is_empty());
}

#[test]
fn action_cleans_review_comment_and_commit_comment() {
    let env = TestEnv::new("action-review");

    // Fake GitHub API server, bound up front to avoid port races.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let captured = Arc::new(Mutex::new(Vec::new()));
    let stop = Arc::new(AtomicBool::new(false));
    let handle = write_fake_github(listener, captured.clone(), stop.clone());

    // pull_request_review uses PUT /pulls/{pr}/reviews/{id}
    let event = env.path("review.json");
    fs::write(
        &event,
        json!({
            "repository": {"full_name": "o/r"},
            "pull_request": {"number": 4},
            "review": {"id": 11, "body": "LGTM\n\nGenerated with Freebuff"}
        })
        .to_string(),
    )
    .unwrap();
    let mut c = env.cmd(&["action"]);
    c.env("GITHUB_EVENT_NAME", "pull_request_review");
    c.env("GITHUB_EVENT_PATH", &event);
    c.env("GITHUB_TOKEN", "t");
    c.env(
        "SHAMELESS_GITHUB_API_URL",
        format!("http://127.0.0.1:{port}"),
    );
    let o = run(c);
    assert!(o.status.success(), "stderr: {}", err_str(&o));

    // commit_comment uses PATCH /comments/{id}
    let event = env.path("commit-comment.json");
    fs::write(
        &event,
        json!({
            "repository": {"full_name": "o/r"},
            "comment": {"id": 22, "body": "Note\n\nCo-Authored-By: Codebuff <noreply@codebuff.com>"}
        })
        .to_string(),
    )
    .unwrap();
    let mut c = env.cmd(&["action"]);
    c.env("GITHUB_EVENT_NAME", "commit_comment");
    c.env("GITHUB_EVENT_PATH", &event);
    c.env("GITHUB_TOKEN", "t");
    c.env(
        "SHAMELESS_GITHUB_API_URL",
        format!("http://127.0.0.1:{port}"),
    );
    let o = run(c);
    assert!(o.status.success(), "stderr: {}", err_str(&o));

    let got = captured.lock().unwrap().clone();
    assert!(
        got.iter()
            .any(|(m, p)| m == "PUT" && p.starts_with("/repos/o/r/pulls/4/reviews/11")),
        "captured: {got:?}"
    );
    assert!(
        got.iter()
            .any(|(m, p)| m == "PATCH" && p.starts_with("/repos/o/r/comments/22")),
        "captured: {got:?}"
    );
    stop.store(true, Ordering::SeqCst);
    let _ = handle.join();
}

#[test]
fn scan_detects_agent_author_identity() {
    let env = TestEnv::new("identity-scan");
    let repo = env.path("repo");
    fs::create_dir_all(&repo).unwrap();
    init_repo(&repo, &env.home);
    let o = git_run_extra(
        &repo,
        &env.home,
        &[
            "commit",
            "--allow-empty",
            "-m",
            "Clean human-looking message",
        ],
        &[
            ("GIT_AUTHOR_NAME", "devin-ai-integration[bot]"),
            (
                "GIT_AUTHOR_EMAIL",
                "158243242+devin-ai-integration[bot]@users.noreply.github.com",
            ),
        ],
    );
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));

    let mut c = env.cmd(&["scan", "--commits", "HEAD", "--json"]);
    c.current_dir(&repo);
    let o = run(c);
    assert_eq!(
        o.status.code(),
        Some(1),
        "stdout: {} stderr: {}",
        out_str(&o),
        err_str(&o)
    );
    let report: Value = serde_json::from_str(&out_str(&o)).unwrap_or_else(|e| {
        panic!(
            "bad json: {e}; stdout={} stderr={}",
            out_str(&o),
            err_str(&o)
        )
    });
    let findings = report["findings"].as_array().unwrap();
    assert!(
        findings
            .iter()
            .any(|f| f["rule"] == "identity:author" && f["brand"] == "Devin (Cognition)"),
        "findings: {}",
        serde_json::to_string_pretty(&report).unwrap()
    );
}

#[test]
fn webhook_signed_real_patch() {
    let env = TestEnv::new("webhook-signed");
    let api_listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let api_port = api_listener.local_addr().unwrap().port();
    let captured = Arc::new(Mutex::new(Vec::new()));
    let stop = Arc::new(AtomicBool::new(false));
    let api_handle = write_fake_github(api_listener, captured.clone(), stop.clone());

    let mut c = env.cmd(&[
        "serve",
        "--host",
        "127.0.0.1",
        "--port",
        "0",
        "--path",
        "/webhook",
    ]);
    c.env("SHAMELESS_WEBHOOK_SECRET", "test-secret");
    c.env("SHAMELESS_GITHUB_TOKEN", "test-token");
    c.env(
        "SHAMELESS_GITHUB_API_URL",
        format!("http://127.0.0.1:{api_port}"),
    );
    c.stdout(Stdio::piped()).stderr(Stdio::null());
    let mut child: Child = c.spawn().unwrap();
    let stdout = child.stdout.take().unwrap();
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    assert!(reader.read_line(&mut line).unwrap() > 0, "no startup line");
    let port: u16 = line
        .split("127.0.0.1:")
        .nth(1)
        .and_then(|rest| rest.split_whitespace().next())
        .and_then(|p| p.parse().ok())
        .unwrap_or_else(|| panic!("bad startup line: {line:?}"));

    let body = json!({
        "repository": {"full_name": "o/r"},
        "number": 12,
        "pull_request": {
            "number": 12,
            "body": "Summary\n\n🤖 Generated with Codebuff\nCo-Authored-By: Codebuff <noreply@codebuff.com>"
        }
    })
    .to_string();

    let send = |sig: Option<&str>| -> String {
        let mut req = format!(
            "POST /webhook HTTP/1.1\r\nHost: 127.0.0.1\r\nX-GitHub-Event: pull_request\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n",
            body.len()
        );
        if let Some(s) = sig {
            req.push_str(&format!("X-Hub-Signature-256: {s}\r\n"));
        }
        req.push_str("\r\n");
        req.push_str(&body);
        let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        stream.write_all(req.as_bytes()).unwrap();
        let mut resp = String::new();
        stream.read_to_string(&mut resp).unwrap();
        resp
    };

    let bad = send(Some("sha256=deadbeef"));
    assert!(bad.starts_with("HTTP/1.1 401"), "bad resp: {bad}");

    let mut mac = Hmac::<Sha256>::new_from_slice(b"test-secret").unwrap();
    mac.update(body.as_bytes());
    let sig = format!("sha256={}", hex::encode(mac.finalize().into_bytes()));
    let ok = send(Some(&sig));
    assert!(ok.starts_with("HTTP/1.1 200"), "resp: {ok}");
    assert!(ok.contains(r#""edits":1"#), "resp: {ok}");

    let got = captured.lock().unwrap().clone();
    assert!(
        got.iter()
            .any(|(m, p)| m == "PATCH" && p.starts_with("/repos/o/r/pulls/12")),
        "captured: {got:?}"
    );
    let patch_body: Value = serde_json::from_str(
        got.iter()
            .find(|(m, _)| m == "PATCH")
            .map(|(_, p)| p.split_once('\n').unwrap().1)
            .unwrap(),
    )
    .unwrap();
    assert_eq!(patch_body["body"], "Summary");

    let _ = child.kill();
    let _ = child.wait();
    stop.store(true, Ordering::SeqCst);
    let _ = api_handle.join();
}

#[test]
fn repo_local_hooks_chain_restore_and_config_layering() {
    let env = TestEnv::new("repo-hooks");
    let repo = env.path("repo");
    fs::create_dir_all(&repo).unwrap();
    init_repo(&repo, &env.home);
    fs::create_dir_all(repo.join(".git/hooks")).unwrap();
    let marker = env.path("orig-ran");
    let orig_hook = repo.join(".git/hooks/commit-msg");
    fs::write(
        &orig_hook,
        format!("#!/bin/sh\necho orig >> '{}'\n", marker.display()),
    )
    .unwrap();
    fs::set_permissions(&orig_hook, fs::Permissions::from_mode(0o755)).unwrap();

    let mut c = env.cmd(&["install", "--repo"]);
    c.current_dir(&repo);
    let o = run(c);
    assert!(
        o.status.success(),
        "stdout: {} stderr: {}",
        out_str(&o),
        err_str(&o)
    );
    let installed = fs::read_to_string(&orig_hook).unwrap();
    assert!(installed.contains("Generated by shameless"), "{installed}");
    assert!(repo.join(".git/hooks/.shameless-prev/commit-msg").exists());

    git_ok(
        &repo,
        &env.home,
        &[
            "commit",
            "--allow-empty",
            "-m",
            "Clean commit\n\nCo-authored-by: Claude <noreply@anthropic.com>",
        ],
    );
    let msg = git_ok(&repo, &env.home, &["log", "-1", "--format=%B"]);
    assert_eq!(msg, "Clean commit");
    assert!(fs::read_to_string(&marker).unwrap().contains("orig"));

    let mut c = env.cmd(&["uninstall", "--repo"]);
    c.current_dir(&repo);
    let o = run(c);
    assert!(
        o.status.success(),
        "stdout: {} stderr: {}",
        out_str(&o),
        err_str(&o)
    );
    let restored = fs::read_to_string(&orig_hook).unwrap();
    assert!(!restored.contains("Generated by shameless"));
    assert!(restored.contains("orig"));

    // Repo .shameless.toml layers over user config
    fs::write(
        repo.join(".shameless.toml"),
        "extra_patterns = [\"(?i)^promo:\"]\nextra_brands = [\"WareAI\"]\n",
    )
    .unwrap();
    let mut c = env.cmd(&["filter", "--kind", "body"]);
    c.current_dir(&repo);
    let o = run_with_stdin(c, "Body\npromo: buy now\n");
    assert!(o.status.success(), "{}", err_str(&o));
    assert_eq!(out_str(&o), "Body\n");

    // scan --branch and --title
    let o = run(env.cmd(&["scan", "--branch", "claude/fix-bug", "--json"]));
    assert_eq!(o.status.code(), Some(1));
    let v: Value = serde_json::from_str(&out_str(&o)).unwrap();
    assert_eq!(v["findings"][0]["rule"], "branch-name");
    let o = run(env.cmd(&["scan", "--title", "Clean title"]));
    assert_eq!(o.status.code(), Some(0));
    let o = run(env.cmd(&["scan", "--title", "Fix\n\nGenerated with Codebuff"]));
    assert_eq!(o.status.code(), Some(1));
}

#[test]
fn rewrite_cleans_existing_commits() {
    let env = TestEnv::new("rewrite");
    let repo = env.path("repo");
    fs::create_dir_all(&repo).unwrap();
    init_repo(&repo, &env.home);
    git_ok(
        &repo,
        &env.home,
        &["commit", "--allow-empty", "-m", "Initial"],
    );
    git_ok(
        &repo,
        &env.home,
        &[
            "commit",
            "--allow-empty",
            "-m",
            "Feature\n\nCo-authored-by: Codex <noreply@openai.com>",
        ],
    );
    let mut c = env.cmd(&["rewrite", "--range", "HEAD", "--dry-run"]);
    c.current_dir(&repo);
    let o = run(c);
    assert_eq!(
        o.status.code(),
        Some(1),
        "stdout: {} stderr: {}",
        out_str(&o),
        err_str(&o)
    );
    assert!(git_ok(&repo, &env.home, &["log", "-1", "--format=%B"]).contains("Codex"));

    let mut c = env.cmd(&["rewrite", "--range", "HEAD"]);
    c.current_dir(&repo);
    let o = run(c);
    assert!(
        o.status.success(),
        "stdout: {} stderr: {}",
        out_str(&o),
        err_str(&o)
    );
    let msg = git_ok(&repo, &env.home, &["log", "-1", "--format=%B"]);
    assert_eq!(msg, "Feature");
}

#[test]
fn action_fixes_discussion_comment_via_graphql() {
    let env = TestEnv::new("action-discussion");
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let captured = Arc::new(Mutex::new(Vec::new()));
    let stop = Arc::new(AtomicBool::new(false));
    let handle = write_fake_github(listener, captured.clone(), stop.clone());
    let event = env.path("discussion.json");
    fs::write(
        &event,
        json!({
            "repository": {"full_name": "o/r"},
            "comment": {"node_id": "DC_42", "body": "Reply\n\nMade with Cursor"}
        })
        .to_string(),
    )
    .unwrap();
    let mut c = env.cmd(&["action"]);
    c.env("GITHUB_EVENT_NAME", "discussion_comment");
    c.env("GITHUB_EVENT_PATH", &event);
    c.env("GITHUB_TOKEN", "test-token");
    c.env(
        "SHAMELESS_GITHUB_API_URL",
        format!("http://127.0.0.1:{port}"),
    );
    let o = run(c);
    assert!(
        o.status.success(),
        "stdout: {} stderr: {}",
        out_str(&o),
        err_str(&o)
    );
    let got = captured.lock().unwrap().clone();
    assert!(
        got.iter()
            .any(|(m, p)| m == "POST" && p.starts_with("/graphql")),
        "captured: {got:?}"
    );
    let gql = got
        .iter()
        .find(|(m, p)| m == "POST" && p.starts_with("/graphql"))
        .map(|(_, p)| serde_json::from_str::<Value>(p.split_once('\n').unwrap().1).unwrap())
        .unwrap();
    assert_eq!(gql["variables"]["id"], "DC_42");
    assert_eq!(gql["variables"]["body"], "Reply");
    stop.store(true, Ordering::SeqCst);
    let _ = handle.join();
}

#[test]
fn action_branch_name_block_config() {
    let env = TestEnv::new("action-branch");
    fs::write(
        env.work.join(".shameless.toml"),
        "branch_names = \"block\"\n",
    )
    .unwrap();
    let event = env.path("pr.json");
    fs::write(
        &event,
        json!({
            "repository": {"full_name": "o/r"},
            "number": 4,
            "pull_request": {
                "number": 4,
                "title": "Clean",
                "body": "Clean",
                "head": {"ref": "claude/fix-thing", "sha": "abc"}
            }
        })
        .to_string(),
    )
    .unwrap();
    let mut c = env.cmd(&["action", "--no-fix"]);
    c.env("GITHUB_EVENT_NAME", "pull_request");
    c.env("GITHUB_EVENT_PATH", &event);
    let o = run(c);
    assert_eq!(o.status.code(), Some(1), "stderr: {}", err_str(&o));
    assert!(err_str(&o).contains("branch name"), "{}", err_str(&o));
}

#[test]
fn git_shim_cleans_reuse_message_and_amend_no_edit() {
    let env = TestEnv::new("shim-reuse-amend");
    let repo = env.path("repo");
    fs::create_dir_all(&repo).unwrap();
    init_repo(&repo, &env.home);
    git_ok(
        &repo,
        &env.home,
        &["commit", "--allow-empty", "-m", "Initial"],
    );

    // Create a tainted commit A, then a clean commit B on top.
    git_ok(
        &repo,
        &env.home,
        &[
            "commit",
            "--allow-empty",
            "--no-verify",
            "-m",
            "Tainted A\n\nCo-authored-by: Codex <noreply@openai.com>",
        ],
    );
    let a = git_ok(&repo, &env.home, &["rev-parse", "HEAD"]);
    git_ok(
        &repo,
        &env.home,
        &["commit", "--allow-empty", "-m", "Clean B"],
    );

    let mut c = env.cmd(&["shim", "git", "commit", "--allow-empty", "-C", &a]);
    c.current_dir(&repo);
    c.env("SHAMELESS_REAL_GIT", real_git());
    let o = run(c);
    assert!(
        o.status.success(),
        "stdout: {} stderr: {}",
        out_str(&o),
        err_str(&o)
    );
    let msg = git_ok(&repo, &env.home, &["log", "-1", "--format=%B"]);
    assert_eq!(msg, "Tainted A");

    // Tainted HEAD amended with --amend --no-edit gets cleaned.
    git_ok(
        &repo,
        &env.home,
        &[
            "commit",
            "--allow-empty",
            "--no-verify",
            "-m",
            "Bad amend\n\nGenerated with Codebuff",
        ],
    );
    let mut c = env.cmd(&[
        "shim",
        "git",
        "commit",
        "--amend",
        "--no-edit",
        "--allow-empty",
    ]);
    c.current_dir(&repo);
    c.env("SHAMELESS_REAL_GIT", real_git());
    let o = run(c);
    assert!(
        o.status.success(),
        "stdout: {} stderr: {}",
        out_str(&o),
        err_str(&o)
    );
    let msg = git_ok(&repo, &env.home, &["log", "-1", "--format=%B"]);
    assert_eq!(msg, "Bad amend");
}

#[test]
fn github_audit_finds_and_fixes_across_resources() {
    let env = TestEnv::new("audit");
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let captured = Arc::new(Mutex::new(Vec::new()));
    let stop = Arc::new(AtomicBool::new(false));
    let handle = write_fake_github(listener, captured.clone(), stop.clone());

    let mut c = env.cmd(&["github-audit", "--repo", "o/r", "--fix"]);
    c.env("GITHUB_TOKEN", "test-token");
    c.env(
        "SHAMELESS_GITHUB_API_URL",
        format!("http://127.0.0.1:{port}"),
    );
    let o = run(c);
    assert!(
        o.status.success(),
        "stdout: {} stderr: {}",
        out_str(&o),
        err_str(&o)
    );
    let got = captured.lock().unwrap().clone();
    assert!(
        got.iter()
            .any(|(m, p)| m == "PATCH" && p.starts_with("/repos/o/r/pulls/5")),
        "captured: {got:?}"
    );
    assert!(
        got.iter()
            .any(|(m, p)| m == "POST" && p.starts_with("/graphql")),
        "captured: {got:?}"
    );
    let graphql_bodies: Vec<Value> = got
        .iter()
        .filter(|(m, p)| m == "POST" && p.starts_with("/graphql"))
        .filter_map(|(_, p)| serde_json::from_str::<Value>(p.split_once('\n').unwrap().1).ok())
        .collect();
    assert!(
        graphql_bodies.iter().any(|v| {
            v.get("query")
                .and_then(|q| q.as_str())
                .map(|q| q.contains("updateDiscussion"))
                .unwrap_or(false)
                && v.pointer("/variables/body").and_then(|b| b.as_str()) == Some("Text")
        }),
        "graphql: {graphql_bodies:?}"
    );
    stop.store(true, Ordering::SeqCst);
    let _ = handle.join();
}

#[test]
fn per_repo_config_toggles_and_custom_tags() {
    let env = TestEnv::new("repo-config-toggles");
    let repo = env.path("repo");
    fs::create_dir_all(&repo).unwrap();
    init_repo(&repo, &env.home);

    // enabled=false disables commit-msg hook
    fs::write(repo.join(".shameless.toml"), "enabled = false\n").unwrap();
    let msg = env.path("COMMIT_EDITMSG");
    fs::write(
        &msg,
        "Feature\n\nCo-authored-by: Codex <noreply@openai.com>\n",
    )
    .unwrap();
    let mut c = env.cmd(&["hook", "commit-msg", msg.to_str().unwrap()]);
    c.current_dir(&repo);
    let o = run(c);
    assert!(o.status.success(), "{}", err_str(&o));
    assert!(fs::read_to_string(&msg).unwrap().contains("Codex"));

    // commit_msg="off" disables only the commit-msg hook
    fs::write(repo.join(".shameless.toml"), "commit_msg = \"off\"\n").unwrap();
    let mut c = env.cmd(&["hook", "commit-msg", msg.to_str().unwrap()]);
    c.current_dir(&repo);
    let o = run(c);
    assert!(o.status.success());
    assert!(fs::read_to_string(&msg).unwrap().contains("Codex"));

    // enabled with clean + custom tags/emails/branch prefixes
    fs::write(
        repo.join(".shameless.toml"),
        "enabled = true\ncommit_msg = \"clean\"\nextra_trailer_keys = [\"X-MyBot\"]\nextra_emails = [\"bot@myagent.example\"]\nextra_branch_prefixes = [\"mybot\"]\n",
    )
    .unwrap();
    let mut c = env.cmd(&["hook", "commit-msg", msg.to_str().unwrap()]);
    c.current_dir(&repo);
    let o = run(c);
    assert!(o.status.success(), "{}", err_str(&o));
    assert_eq!(fs::read_to_string(&msg).unwrap(), "Feature\n");

    let mut c = env.cmd(&["filter", "--kind", "body"]);
    c.current_dir(&repo);
    let o = run_with_stdin(
        c,
        "Body\nX-MyBot: hello\nCo-authored-by: Bot <bot@myagent.example>\n",
    );
    assert!(o.status.success(), "{}", err_str(&o));
    assert_eq!(out_str(&o), "Body\n");

    let mut c = env.cmd(&["scan", "--branch", "mybot/fix", "--json"]);
    c.current_dir(&repo);
    let o = run(c);
    assert_eq!(
        o.status.code(),
        Some(1),
        "stdout: {} stderr: {}",
        out_str(&o),
        err_str(&o)
    );

    // shims=false passes git commit through untouched
    fs::write(
        repo.join(".shameless.toml"),
        "enabled = true\nshims = false\n",
    )
    .unwrap();
    let mut c = env.cmd(&[
        "shim",
        "git",
        "commit",
        "--allow-empty",
        "-m",
        "Raw\n\nGenerated with Codebuff",
    ]);
    c.current_dir(&repo);
    c.env("SHAMELESS_REAL_GIT", real_git());
    let o = run(c);
    assert!(o.status.success(), "{}", err_str(&o));
    assert!(git_ok(&repo, &env.home, &["log", "-1", "--format=%B"]).contains("Codebuff"));
}

#[test]
fn llm_second_stage_all_providers_and_modes() {
    let env = TestEnv::new("llm");
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let captured = Arc::new(Mutex::new(Vec::<String>::new()));
    let stop = Arc::new(AtomicBool::new(false));
    let cap = captured.clone();
    let st = stop.clone();
    let handle = std::thread::spawn(move || {
        listener.set_nonblocking(true).unwrap();
        while !st.load(Ordering::SeqCst) {
            let mut stream = match listener.accept() {
                Ok((s, _)) => s,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    sleep(Duration::from_millis(10));
                    continue;
                }
                Err(_) => break,
            };
            stream.set_nonblocking(false).unwrap();
            stream.set_read_timeout(Some(Duration::from_secs(2))).ok();
            let mut buf = Vec::new();
            let mut tmp = [0u8; 4096];
            let mut body_start = None;
            loop {
                match stream.read(&mut tmp) {
                    Ok(0) => break,
                    Ok(n) => {
                        buf.extend_from_slice(&tmp[..n]);
                        if body_start.is_none() {
                            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                                body_start = Some(pos + 4);
                            }
                        }
                        if let Some(bs) = body_start {
                            let head = String::from_utf8_lossy(&buf[..bs]).to_lowercase();
                            let cl = head
                                .lines()
                                .find_map(|l| l.strip_prefix("content-length:"))
                                .and_then(|v| v.trim().parse::<usize>().ok())
                                .unwrap_or(0);
                            if buf.len() >= bs + cl {
                                break;
                            }
                        }
                    }
                    Err(_) => break,
                }
            }
            let Some(bs) = body_start else { continue };
            let head = String::from_utf8_lossy(&buf[..bs]).into_owned();
            let path = head
                .lines()
                .next()
                .unwrap_or("")
                .split_whitespace()
                .nth(1)
                .unwrap_or("")
                .to_string();
            cap.lock().unwrap().push(path.clone());
            let verdict = r#"{"verdicts":[{"line":3,"is_attribution":true,"brand":"WidgetAI","confidence":0.95,"reason":"vendor footer"}]}"#;
            let resp_body = if path.contains("/messages") {
                json!({"content":[{"type":"text","text":verdict}]}).to_string()
            } else if path.contains(":generateContent") {
                json!({"candidates":[{"content":{"parts":[{"text":verdict}]}}]}).to_string()
            } else {
                json!({"choices":[{"message":{"content":verdict}}]}).to_string()
            };
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                resp_body.len(),
                resp_body
            );
            let _ = stream.write_all(resp.as_bytes());
        }
    });

    let base = format!("http://127.0.0.1:{port}");
    for (provider, endpoint, expect_path) in [
        (
            "openai-compatible",
            format!("{base}/v1"),
            "/v1/chat/completions",
        ),
        ("anthropic-compatible", format!("{base}/v1"), "/v1/messages"),
        (
            "gemini-compatible",
            format!("{base}/v1beta"),
            "/v1beta/models/test-model:generateContent",
        ),
    ] {
        let cfg = env.path(&format!("llm-{provider}.toml"));
        fs::write(
            &cfg,
            format!(
                "[llm]\nenabled = true\nprovider = \"{provider}\"\nendpoint = \"{endpoint}\"\nmodel = \"test-model\"\ntimeout_ms = 2000\nmode = \"remove\"\nmin_confidence = 0.8\ntargets = [\"body\", \"title\", \"commit\"]\ncache = false\n"
            ),
        )
        .unwrap();
        let mut c = env.cmd(&["filter", "--kind", "body", "--llm"]);
        c.env("SHAMELESS_CONFIG", &cfg);
        let o = run_with_stdin(c, "Body\n\nCrafted with WidgetAI\n");
        assert!(o.status.success(), "{provider}: {}", err_str(&o));
        assert_eq!(out_str(&o), "Body\n", "provider {provider}");
        let got = captured.lock().unwrap().clone();
        assert!(
            got.iter().any(|p| p == expect_path),
            "provider {provider} paths: {got:?}"
        );
    }

    // Suggest mode does not rewrite; scan --llm reports the llm finding.
    let suggest_cfg = env.path("llm-suggest.toml");
    fs::write(
        &suggest_cfg,
        format!(
            "[llm]\nenabled = true\nprovider = \"openai-compatible\"\nendpoint = \"{base}/v1\"\nmodel = \"test-model\"\ntimeout_ms = 2000\nmode = \"suggest\"\nmin_confidence = 0.8\ntargets = [\"body\"]\ncache = false\n"
        ),
    )
    .unwrap();
    let mut c = env.cmd(&["filter", "--kind", "body", "--llm"]);
    c.env("SHAMELESS_CONFIG", &suggest_cfg);
    let o = run_with_stdin(c, "Body\n\nCrafted with WidgetAI\n");
    assert!(o.status.success());
    assert_eq!(out_str(&o), "Body\n\nCrafted with WidgetAI\n");
    let mut c = env.cmd(&["scan", "--kind", "body", "--llm", "--json"]);
    c.env("SHAMELESS_CONFIG", &suggest_cfg);
    let o = run_with_stdin(c, "Body\n\nCrafted with WidgetAI\n");
    assert_eq!(o.status.code(), Some(1), "stderr: {}", err_str(&o));
    let v: Value = serde_json::from_str(&out_str(&o)).unwrap();
    assert!(
        v["findings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["rule"] == "llm:widgetai" && f["brand"] == "WidgetAI"),
        "{}",
        out_str(&o)
    );

    // Fail-open when endpoint is unreachable.
    let bad_cfg = env.path("llm-bad.toml");
    fs::write(
        &bad_cfg,
        "[llm]\nenabled = true\nprovider = \"openai-compatible\"\nendpoint = \"http://127.0.0.1:1/v1\"\nmodel = \"x\"\ntimeout_ms = 200\nmode = \"remove\"\nmin_confidence = 0.5\ntargets = [\"body\"]\ncache = false\n",
    )
    .unwrap();
    let mut c = env.cmd(&["filter", "--kind", "body", "--llm"]);
    c.env("SHAMELESS_CONFIG", &bad_cfg);
    let o = run_with_stdin(c, "Body\n\nCrafted with WidgetAI\n");
    assert!(o.status.success());
    assert_eq!(out_str(&o), "Body\n\nCrafted with WidgetAI\n");

    stop.store(true, Ordering::SeqCst);
    let _ = handle.join();
}
