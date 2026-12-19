use anyhow::{anyhow, Context, Result};
use clap::{Args, Parser, Subcommand};
use serde_json::json;
use shameless::action::{self, ActionOptions};
use shameless::agent_hooks;
use shameless::agents;
use shameless::audit::{self, AuditOptions};
use shameless::config::Config;
use shameless::doctor;
use shameless::filter::{clean_text, TextKind};
use shameless::hook;
use shameless::install::{self, InstallOptions, UninstallOptions};
use shameless::llm;
use shameless::mcp;
use shameless::rewrite::{self, RewriteOptions};
use shameless::rules::{branch_agent_with, Matcher};
use shameless::scan::{format_findings_text, scan_commit_range, scan_text, ScanReport};
use shameless::serve::{self, ServeOptions};
use shameless::shim;
use shameless::util;
use std::ffi::OsString;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::exit;

#[derive(Parser)]
#[command(
    name = "shameless",
    version,
    about = "Strip AI-vendor attribution and advertising from commits, PRs, issues, and reviews"
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Scan files, stdin, or git commits for attribution/advertising
    Scan(ScanArgs),
    /// List detected coding agents and Shameless helpers/coverage for each
    Agents {
        /// Include agents that are not installed
        #[arg(long)]
        all: bool,
        #[arg(long)]
        json: bool,
    },
    /// Strip attribution from text (commit message or PR/issue body)
    Filter(FilterArgs),
    /// Hook entrypoints (git commit-msg/pre-push and harness-native pretooluse/session-start)
    Hook {
        #[command(subcommand)]
        kind: HookCmd,
    },
    /// Internal shim entrypoint (`shameless shim git ...`); normally via argv[0] symlink
    Shim {
        #[arg(
            trailing_var_arg = true,
            allow_hyphen_values = true,
            value_name = "ARGS"
        )]
        args: Vec<OsString>,
    },
    /// Inspect harness configs and protection state; --fix repairs attribution toggles
    Doctor(DoctorArgs),
    /// Install git hooks, PATH shims, shell PATH integration, and optional harness-native hooks
    Install(InstallArgs),
    /// Remove hooks, shims, native hook entries, state, and shell PATH integration
    Uninstall(UninstallArgs),
    /// Print a shell snippet that puts the shim dir first on PATH
    Init {
        #[arg(default_value = "sh")]
        shell: String,
    },
    /// List built-in vendor/agent rules
    Rules {
        #[arg(long)]
        json: bool,
    },
    /// Run a GitHub/GitLab webhook server that cleans PR/issue/comment/review/release/discussion text
    Serve(ServeArgs),
    /// Stdio MCP proxy that sanitizes issue/PR/comment/commit tool arguments
    McpProxy {
        #[arg(
            trailing_var_arg = true,
            allow_hyphen_values = true,
            value_name = "COMMAND"
        )]
        command: Vec<OsString>,
    },
    /// GitHub Actions entrypoint: check/clean the triggering event
    Action(ActionArgs),
    /// Audit (and optionally fix) existing GitHub PRs, issues, comments, reviews, releases, discussions
    GithubAudit(AuditArgs),
    /// Rewrite existing local commit messages in a revision range
    Rewrite(RewriteArgs),
}

#[derive(Args)]
struct ScanArgs {
    /// Files to scan; omit to read stdin
    #[arg(value_name = "FILE")]
    files: Vec<PathBuf>,
    /// Scan commit messages in a git revision range (e.g. origin/main..HEAD)
    #[arg(long)]
    commits: Option<String>,
    /// Scan a branch name for an AI-agent prefix (e.g. claude/fix)
    #[arg(long)]
    branch: Option<String>,
    /// Scan a PR/issue title for attribution
    #[arg(long)]
    title: Option<String>,
    /// Text kind: auto, commit, body
    #[arg(long, default_value = "body")]
    kind: String,
    /// Emit JSON
    #[arg(long)]
    json: bool,
    /// Suppress output; use exit code only
    #[arg(long)]
    quiet: bool,
    /// Also flag any line mentioning a known vendor
    #[arg(long)]
    aggressive: bool,
    /// Also run the optional local LLM second-stage classifier (suggest/remove per config)
    #[arg(long)]
    llm: bool,
}

#[derive(Args)]
struct FilterArgs {
    /// File to filter; omit to read stdin
    #[arg(value_name = "FILE")]
    file: Option<PathBuf>,
    /// Text kind: auto, commit, body
    #[arg(long, default_value = "auto")]
    kind: String,
    /// Also strip lines mentioning known vendors, not only attribution
    #[arg(long)]
    aggressive: bool,
    /// Print removed lines to stderr
    #[arg(long)]
    report: bool,
    /// Also run the optional local LLM second-stage classifier (suggest/remove per config)
    #[arg(long)]
    llm: bool,
}

#[derive(Subcommand)]
enum HookCmd {
    /// Sanitize a commit message file (git commit-msg hook)
    CommitMsg {
        #[arg(value_name = "FILE")]
        file: PathBuf,
    },
    /// Check pushed commits for residual attribution (git pre-push hook)
    PrePush { remote: String, url: String },
    /// Native agent PreToolUse hook adapter (reads harness JSON on stdin)
    #[command(name = "pretooluse")]
    PreToolUse {
        #[arg(long, default_value = "claude")]
        protocol: String,
    },
    /// Native agent SessionStart prompt-policy hook adapter
    #[command(name = "session-start")]
    SessionStart {
        #[arg(long, default_value = "claude")]
        protocol: String,
    },
}

#[derive(Args)]
struct DoctorArgs {
    /// Apply safe config fixes (with backups)
    #[arg(long)]
    fix: bool,
    /// Show what --fix would change without writing
    #[arg(long)]
    dry_run: bool,
    /// Emit JSON
    #[arg(long)]
    json: bool,
}

#[derive(Args)]
struct InstallArgs {
    #[arg(long)]
    dry_run: bool,
    #[arg(long)]
    no_hooks: bool,
    #[arg(long)]
    no_shims: bool,
    #[arg(long)]
    no_shell: bool,
    /// Install harness-native lifecycle hooks for detected agents (Claude, Codex, Gemini, Antigravity, Cursor, Copilot, Qoder, CodeBuddy, Devin, Droid)
    #[arg(long)]
    native_hooks: bool,
    /// Install commit-msg and pre-push hooks into the current repository only
    #[arg(long)]
    repo: bool,
}

#[derive(Args)]
struct UninstallArgs {
    #[arg(long)]
    dry_run: bool,
    /// Remove repo-local hooks from the current repository only
    #[arg(long)]
    repo: bool,
}

#[derive(Args)]
struct ServeArgs {
    #[arg(long, default_value = "127.0.0.1")]
    host: String,
    #[arg(long, default_value_t = 8787)]
    port: u16,
    #[arg(long, default_value = "/webhook")]
    path: String,
    #[arg(long, default_value = "SHAMELESS_WEBHOOK_SECRET")]
    secret_env: String,
    #[arg(long, default_value = "SHAMELESS_GITHUB_TOKEN")]
    token_env: String,
    #[arg(long)]
    dry_run: bool,
    /// Accept unsigned requests (local testing only)
    #[arg(long)]
    allow_unsigned: bool,
}

#[derive(Args)]
struct ActionArgs {
    #[arg(long)]
    dry_run: bool,
    #[arg(long)]
    no_fix: bool,
}

#[derive(Args)]
struct RewriteArgs {
    /// Git revision range (e.g. origin/main..HEAD) or rev-list option like --all; defaults to @{upstream}..HEAD
    #[arg(long)]
    range: Option<String>,
    /// Show what would change without rewriting
    #[arg(long)]
    dry_run: bool,
}

#[derive(Args)]
struct AuditArgs {
    /// Repository in owner/name form
    #[arg(long)]
    repo: String,
    /// Apply fixes through the GitHub API
    #[arg(long)]
    fix: bool,
    /// With --fix, show what would change without writing
    #[arg(long)]
    dry_run: bool,
    /// Maximum items per resource (0 = default 1000)
    #[arg(long, default_value_t = 1000)]
    limit: usize,
}

fn main() {
    let argv: Vec<OsString> = std::env::args_os().collect();

    // Transparent argv[0] dispatch for git/gh/glab shim symlinks.
    let reporter = friendly_crash::builder!();
    if let Some(name) = argv
        .first()
        .and_then(|arg| Path::new(arg).file_name())
        .and_then(|s| s.to_str())
    {
        let stem = name
            .strip_suffix(std::env::consts::EXE_SUFFIX)
            .unwrap_or(name);
        if matches!(stem, "git" | "gh" | "glab") {
            let code = reporter
                .interactive(false)
                .run(|| shim::run_tool(stem, argv[1..].to_vec()));
            exit(code);
        }
    }

    let cli = Cli::parse_from(&argv);
    let interactive = !matches!(
        cli.command,
        Commands::Hook { .. }
            | Commands::Shim { .. }
            | Commands::Serve(_)
            | Commands::McpProxy { .. }
            | Commands::Action(_)
    );
    reporter.interactive(interactive).run(|| run_cli(cli));
}

fn run_cli(cli: Cli) {
    match run(cli) {
        Ok(code) => exit(code),
        Err(e) => {
            eprintln!("shameless: error: {e:#}");
            exit(1);
        }
    }
}

fn run(cli: Cli) -> Result<i32> {
    match cli.command {
        Commands::Scan(args) => run_scan(args),
        Commands::Agents { all, json } => run_agents(all, json),
        Commands::Filter(args) => run_filter(args),
        Commands::Hook { kind } => match kind {
            HookCmd::CommitMsg { file } => hook::commit_msg(&file),
            HookCmd::PrePush { remote, url } => hook::pre_push(&remote, &url),
            HookCmd::PreToolUse { protocol } => agent_hooks::run_pretooluse(&protocol),
            HookCmd::SessionStart { protocol } => agent_hooks::run_session_start(&protocol),
        },
        Commands::Shim { args } => {
            if args.is_empty() {
                return Err(anyhow!("usage: shameless shim <git|gh|glab> [args...]"));
            }
            let tool = args[0].to_string_lossy().into_owned();
            if !matches!(tool.as_str(), "git" | "gh" | "glab") {
                return Err(anyhow!("unsupported shim tool: {tool}"));
            }
            Ok(shim::run_tool(&tool, args[1..].to_vec()))
        }
        Commands::Doctor(args) => run_doctor(args),
        Commands::Install(args) => {
            let summary = install::run_install(&InstallOptions {
                dry_run: args.dry_run,
                no_hooks: args.no_hooks,
                no_shims: args.no_shims,
                no_shell: args.no_shell,
                native_hooks: args.native_hooks,
                repo: args.repo,
            })?;
            for a in &summary.actions {
                println!("{a}");
            }
            for e in &summary.errors {
                eprintln!("error: {e}");
            }
            if summary.errors.is_empty() {
                println!(
                    "\nOpen a new shell (or `eval \"$(shameless init {})\"`) so the PATH shims take effect.",
                    std::env::var("SHELL")
                        .ok()
                        .and_then(|s| {
                            Path::new(&s)
                                .file_name()
                                .map(|x| x.to_string_lossy().into_owned())
                        })
                        .unwrap_or_else(|| "sh".to_string())
                );
                Ok(0)
            } else {
                Ok(1)
            }
        }
        Commands::Uninstall(args) => {
            let summary = install::run_uninstall(&UninstallOptions {
                dry_run: args.dry_run,
                repo: args.repo,
            })?;
            for a in &summary.actions {
                println!("{a}");
            }
            for e in &summary.errors {
                eprintln!("error: {e}");
            }
            Ok(if summary.errors.is_empty() { 0 } else { 1 })
        }
        Commands::Init { shell } => {
            print!("{}", install::init_snippet(&shell));
            Ok(0)
        }
        Commands::Rules { json } => run_rules(json),
        Commands::Serve(args) => serve::run(&ServeOptions {
            host: args.host,
            port: args.port,
            path: args.path,
            secret_env: args.secret_env,
            token_env: args.token_env,
            dry_run: args.dry_run,
            allow_unsigned: args.allow_unsigned,
        }),
        Commands::McpProxy { command } => mcp::run_proxy(command),
        Commands::Action(args) => action::run(&ActionOptions {
            dry_run: args.dry_run,
            no_fix: args.no_fix,
        }),
        Commands::GithubAudit(args) => audit::run(&AuditOptions {
            repo: args.repo,
            fix: args.fix,
            dry_run: args.dry_run,
            limit: args.limit,
        }),
        Commands::Rewrite(args) => rewrite::run(&RewriteOptions {
            range: args.range,
            dry_run: args.dry_run,
        }),
    }
}

fn run_agents(all: bool, json: bool) -> Result<i32> {
    let list = if all {
        agents::all_statuses()
    } else {
        agents::detected_statuses()
    };
    if json {
        println!("{}", serde_json::to_string_pretty(&list)?);
    } else {
        let total_known = agents::known_ids().len();
        if list.is_empty() {
            println!(
                "No coding agents detected ({} known; use --all to list all).",
                total_known
            );
        } else {
            println!(
                "{} detected of {} known coding agents:\n",
                list.iter().filter(|a| a.detected).count(),
                total_known
            );
            for a in &list {
                let mark = if a.detected { "x" } else { " " };
                println!("[{}] {} ({})", mark, a.name, a.id);
                if !a.binaries.is_empty() {
                    println!("    binaries: {}", a.binaries.join(", "));
                }
                if !a.paths.is_empty() {
                    println!("    paths: {}", a.paths.join(", "));
                }
                println!("    config switch: {}", a.config_switch);
                println!(
                    "    native hooks: {}",
                    a.native_hooks.as_deref().unwrap_or("none")
                );
                println!("    coverage: {}", a.coverage);
                if !a.notes.is_empty() {
                    println!("    notes: {}", a.notes);
                }
            }
        }
    }
    Ok(0)
}

fn run_scan(args: ScanArgs) -> Result<i32> {
    let cfg = Config::load_best_effort();
    let matcher = Matcher::new(&cfg)?;
    let aggressive = args.aggressive || cfg.is_aggressive();
    let kind = TextKind::parse(&args.kind);
    let mut findings = Vec::new();

    if let Some(branch) = &args.branch {
        if !args.files.is_empty() || args.commits.is_some() || args.title.is_some() {
            return Err(anyhow!(
                "--branch cannot be combined with files, --commits, or --title"
            ));
        }
        if let Some(hit) = branch_agent_with(branch, &cfg.extra_branch_prefixes) {
            findings.push(shameless::scan::ScanFinding {
                source: "branch".to_string(),
                commit: None,
                line: None,
                rule: "branch-name".to_string(),
                brand: hit.label,
                text: branch.clone(),
            });
        }
    } else if let Some(title) = &args.title {
        if !args.files.is_empty() || args.commits.is_some() {
            return Err(anyhow!(
                "--title cannot be combined with files or --commits"
            ));
        }
        findings.extend(scan_text(
            &matcher,
            title,
            TextKind::Body,
            "title",
            aggressive,
        ));
        if args.llm {
            findings.extend(llm::scan_findings(
                title, &matcher, &cfg, "title", true, "title",
            ));
        }
    } else if let Some(range) = &args.commits {
        if !args.files.is_empty() {
            return Err(anyhow!("--commits cannot be combined with files"));
        }
        findings.extend(scan_commit_range(&matcher, range, aggressive)?);
    } else if args.files.is_empty() {
        let input = util::read_stdin_to_string()?;
        findings.extend(scan_text(&matcher, &input, kind, "stdin", aggressive));
        if args.llm {
            findings.extend(llm::scan_findings(
                &input, &matcher, &cfg, "body", true, "stdin",
            ));
        }
    } else {
        for file in &args.files {
            let input = std::fs::read_to_string(file)
                .with_context(|| format!("reading {}", file.display()))?;
            let source = file.display().to_string();
            findings.extend(scan_text(&matcher, &input, kind, &source, aggressive));
            if args.llm {
                findings.extend(llm::scan_findings(
                    &input, &matcher, &cfg, "body", true, &source,
                ));
            }
        }
    }

    let report = ScanReport { findings };
    if !args.quiet {
        if args.json {
            println!("{}", serde_json::to_string_pretty(&report)?);
        } else {
            print!("{}", format_findings_text(&report));
        }
    }
    Ok(if report.is_clean() { 0 } else { 1 })
}

fn run_filter(args: FilterArgs) -> Result<i32> {
    let cfg = Config::load_best_effort();
    let matcher = Matcher::new(&cfg)?;
    let input = match &args.file {
        Some(p) => {
            std::fs::read_to_string(p).with_context(|| format!("reading {}", p.display()))?
        }
        None => util::read_stdin_to_string()?,
    };
    let kind = TextKind::parse(&args.kind);
    let aggressive = args.aggressive || cfg.is_aggressive();
    let target = if kind == TextKind::Commit {
        "commit"
    } else {
        "body"
    };
    let (result, llm_findings) = if args.llm {
        llm::clean_text_with_llm(&input, kind, &matcher, aggressive, &cfg, target, true)
    } else {
        (clean_text(&input, kind, &matcher, aggressive), Vec::new())
    };
    if args.report {
        for r in &result.removed {
            eprintln!(
                "line {}: removed [{}] {} — {}",
                r.line, r.finding.brand, r.finding.rule, r.text
            );
        }
        for f in &llm_findings {
            let already_removed = result
                .removed
                .iter()
                .any(|r| r.line == f.line && r.finding.rule == f.rule);
            if !already_removed {
                eprintln!(
                    "line {}: llm suggestion [{}] {} ({:.2}) — {}",
                    f.line, f.brand, f.rule, f.confidence, f.text
                );
            }
        }
    }
    let stdout = std::io::stdout();
    let mut lock = stdout.lock();
    lock.write_all(result.text.as_bytes())?;
    lock.flush()?;
    Ok(0)
}

fn run_doctor(args: DoctorArgs) -> Result<i32> {
    let cwd = std::env::current_dir().context("getting current directory")?;
    let cfg = Config::load_best_effort();
    let fixes = if args.fix {
        Some(doctor::fix_all(&cwd, args.dry_run))
    } else {
        None
    };
    let report = doctor::collect_report(&cwd, &cfg);
    if args.json {
        if let Some(fixes) = &fixes {
            println!(
                "{}",
                serde_json::to_string_pretty(&json!({"fixes": fixes, "report": report}))?
            );
        } else {
            println!("{}", serde_json::to_string_pretty(&report)?);
        }
    } else {
        if let Some(fixes) = &fixes {
            println!("Fixes:");
            for f in fixes {
                if f.actions.is_empty() && f.errors.is_empty() {
                    continue;
                }
                println!("  {}:", f.harness);
                for a in &f.actions {
                    println!("    - {a}");
                }
                for e in &f.errors {
                    println!("    ! {e}");
                }
            }
            println!();
        }
        print!("{}", doctor::format_report_text(&report));
    }
    Ok(0)
}

fn run_rules(json: bool) -> Result<i32> {
    let cfg = Config::load_best_effort();
    let matcher = Matcher::new(&cfg)?;
    let rules = matcher.rule_summary();
    if json {
        let arr: Vec<_> = rules
            .iter()
            .map(|(id, label)| json!({"id": id, "brand": label}))
            .collect();
        println!("{}", serde_json::to_string_pretty(&json!({"brands": arr}))?);
    } else {
        for (id, label) in rules {
            println!("{id}\t{label}");
        }
    }
    Ok(0)
}
