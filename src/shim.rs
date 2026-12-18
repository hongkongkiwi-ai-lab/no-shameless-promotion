use crate::config::Config;
use crate::filter::{clean_body, clean_commit};
use crate::rules::Matcher;
use crate::util;
use anyhow::{anyhow, Result};
use std::ffi::OsString;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(Default)]
struct StdinCache {
    consumed: bool,
    content: Option<String>,
}

impl StdinCache {
    fn read(&mut self) -> Result<String> {
        if let Some(c) = &self.content {
            return Ok(c.clone());
        }
        self.consumed = true;
        let mut s = String::new();
        std::io::stdin().read_to_string(&mut s)?;
        self.content = Some(s.clone());
        Ok(s)
    }
}

struct ShimExec {
    tool: String,
    args: Vec<OsString>,
    temp_files: Vec<PathBuf>,
    consumed_stdin: bool,
}

fn cleanup(temps: &[PathBuf]) {
    for p in temps {
        let _ = fs::remove_file(p);
    }
}

fn exec_or_spawn(exec: ShimExec) -> i32 {
    let real = match util::find_real_tool(&exec.tool) {
        Some(p) => p,
        None => {
            eprintln!("shameless: cannot find real `{}` in PATH", exec.tool);
            cleanup(&exec.temp_files);
            return 127;
        }
    };

    let needs_spawn = exec.consumed_stdin || !exec.temp_files.is_empty();
    if !needs_spawn {
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            let mut cmd = Command::new(&real);
            cmd.args(&exec.args);
            let err = cmd.exec();
            eprintln!("shameless: exec {} failed: {}", real.display(), err);
            return 127;
        }
    }

    let mut cmd = Command::new(&real);
    cmd.args(&exec.args);
    if exec.consumed_stdin {
        cmd.stdin(Stdio::null());
    }
    match cmd.status() {
        Ok(status) => {
            cleanup(&exec.temp_files);
            status.code().unwrap_or(1)
        }
        Err(e) => {
            cleanup(&exec.temp_files);
            eprintln!("shameless: running {} failed: {}", real.display(), e);
            127
        }
    }
}

pub fn run_tool(tool: &str, args: Vec<OsString>) -> i32 {
    let cfg = Config::load_best_effort();
    if !cfg.enabled || !cfg.shims {
        return exec_or_spawn(ShimExec {
            tool: tool.to_string(),
            args,
            temp_files: Vec::new(),
            consumed_stdin: false,
        });
    }
    let matcher = match Matcher::new(&cfg) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("shameless: matcher error, passing {tool} through: {e}");
            return exec_or_spawn(ShimExec {
                tool: tool.to_string(),
                args,
                temp_files: Vec::new(),
                consumed_stdin: false,
            });
        }
    };

    let original = args.clone();
    let plan = match tool {
        "git" => rewrite_git(args, &cfg, &matcher),
        "gh" => rewrite_gh(args, &cfg, &matcher),
        "glab" => rewrite_glab(args, &cfg, &matcher),
        other => Err(anyhow!("unsupported shim tool: {other}")),
    };

    match plan {
        Ok(p) => exec_or_spawn(p),
        Err(e) => {
            eprintln!("shameless: shim error, passing {tool} through: {e}");
            exec_or_spawn(ShimExec {
                tool: tool.to_string(),
                args: original,
                temp_files: Vec::new(),
                consumed_stdin: false,
            })
        }
    }
}

fn os(s: &OsString) -> String {
    s.to_string_lossy().into_owned()
}

fn git_query(prefix: &[OsString], format: &str, rev: &str) -> Option<String> {
    let mut cmd = util::real_command("git");
    cmd.args(prefix);
    cmd.args(["show", "-s", &format!("--format={format}"), rev]);
    let out = cmd.output().ok()?;
    if !out.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&out.stdout).to_string())
}

fn replace_reuse_message(
    prefix: &[OsString],
    rev: &str,
    matcher: &Matcher,
    out: &mut Vec<OsString>,
    modified: &mut bool,
    keep_author: bool,
) -> bool {
    let Some(msg) = git_query(prefix, "%B", rev) else {
        return false;
    };
    let cleaned = clean_commit(&msg, matcher).text;
    if cleaned.trim_end_matches('\n') == msg.trim_end_matches('\n') {
        return false;
    }
    out.push(OsString::from("-m"));
    out.push(OsString::from(cleaned));
    if keep_author {
        if let Some(meta) = git_query(prefix, "%an%x1f%ae%x1f%aI", rev) {
            let parts: Vec<&str> = meta.trim_end_matches('\n').split('\u{1f}').collect();
            if parts.len() == 3 {
                out.push(OsString::from("--author"));
                out.push(OsString::from(format!("{} <{}>", parts[0], parts[1])));
                out.push(OsString::from("--date"));
                out.push(OsString::from(parts[2]));
            }
        }
    }
    *modified = true;
    true
}

// ---------------------------------------------------------------------------
// git shim
// ---------------------------------------------------------------------------

fn rewrite_git(args: Vec<OsString>, cfg: &Config, matcher: &Matcher) -> Result<ShimExec> {
    let mut idx = 0usize;
    let mut cwd_base: Option<PathBuf> = None;
    while idx < args.len() {
        let s = os(&args[idx]);
        if s == "--" {
            idx += 1;
            break;
        }
        // Track `-C <path>` so relative `-F`/`--file` message paths resolve
        // relative to the directory Git will use.
        if s == "-C" && idx + 1 < args.len() {
            let p = PathBuf::from(&args[idx + 1]);
            cwd_base = Some(match cwd_base {
                Some(b) if p.is_relative() => b.join(p),
                _ => p,
            });
            idx += 2;
            continue;
        }
        if s.starts_with("-C") && s.len() > 2 {
            let p = PathBuf::from(&s[2..]);
            cwd_base = Some(match cwd_base {
                Some(b) if p.is_relative() => b.join(p),
                _ => p,
            });
            idx += 1;
            continue;
        }
        if matches!(
            s.as_str(),
            "-c" | "--git-dir"
                | "--work-tree"
                | "--namespace"
                | "--super-prefix"
                | "--config-env"
                | "--attr-source"
        ) {
            idx += 2;
            continue;
        }
        if s == "--no-pager"
            || s == "-p"
            || s == "--paginate"
            || s == "--bare"
            || s.starts_with("--git-dir=")
            || s.starts_with("--work-tree=")
            || s.starts_with("--namespace=")
            || s.starts_with("--super-prefix=")
            || s.starts_with("--config-env=")
            || s.starts_with("--attr-source=")
            || s.starts_with("--exec-path")
            || s.starts_with("--list-cmds")
            || (s.starts_with("-c") && s.len() > 2)
        {
            idx += 1;
            continue;
        }
        if s.starts_with('-') {
            idx += 1;
            continue;
        }
        break;
    }

    let unchanged = |args: Vec<OsString>| ShimExec {
        tool: "git".to_string(),
        args,
        temp_files: Vec::new(),
        consumed_stdin: false,
    };

    if idx >= args.len() {
        return Ok(unchanged(args));
    }
    let sub = os(&args[idx]).to_ascii_lowercase();
    if !matches!(sub.as_str(), "commit" | "commit-tree" | "merge" | "tag") {
        return Ok(unchanged(args));
    }

    let prefix_args: Vec<OsString> = args[..idx].to_vec();
    let mut out: Vec<OsString> = args[..=idx].to_vec();
    let mut temps: Vec<PathBuf> = Vec::new();
    let mut stdin_cache = StdinCache::default();
    let mut j = idx + 1;
    let mut modified = false;
    let mut saw_amend = false;
    let mut saw_no_edit = false;
    let mut saw_message = false;
    let mut reuse_replaced = false;
    let reset_author = args.iter().any(|x| os(x) == "--reset-author");

    while j < args.len() {
        let a = os(&args[j]);
        if a == "--" {
            out.extend_from_slice(&args[j..]);
            break;
        }
        if sub == "commit" && a == "--amend" {
            saw_amend = true;
            out.push(args[j].clone());
            j += 1;
            continue;
        }
        if sub == "commit" && a == "--no-edit" {
            saw_no_edit = true;
            out.push(args[j].clone());
            j += 1;
            continue;
        }
        if sub == "commit" {
            let reuse = if a == "-C" || a == "--reuse-message" {
                if j + 1 < args.len() {
                    Some((
                        os(&args[j + 1]),
                        2usize,
                        args[j].clone(),
                        Some(args[j + 1].clone()),
                    ))
                } else {
                    None
                }
            } else if let Some(rev) = a.strip_prefix("--reuse-message=") {
                Some((rev.to_string(), 1usize, args[j].clone(), None))
            } else if a.starts_with("-C") && a.len() > 2 && !a.starts_with("--") {
                Some((a[2..].to_string(), 1usize, args[j].clone(), None))
            } else {
                None
            };
            if let Some((rev, consume, orig_flag, orig_val)) = reuse {
                saw_message = true;
                let mut candidate: Vec<OsString> = Vec::new();
                if replace_reuse_message(
                    &prefix_args,
                    &rev,
                    matcher,
                    &mut candidate,
                    &mut modified,
                    !reset_author,
                ) {
                    out.extend(candidate);
                    reuse_replaced = true;
                } else {
                    out.push(orig_flag);
                    if let Some(v) = orig_val {
                        out.push(v);
                    }
                }
                j += consume;
                continue;
            }
        }

        // Long flags with optional `=value`
        if a == "--no-verify" {
            if sub == "commit" && cfg.strip_no_verify {
                modified = true;
                j += 1;
                continue;
            }
            out.push(args[j].clone());
            j += 1;
            continue;
        }
        if let Some(rest) = a.strip_prefix("--message=") {
            saw_message = true;
            let cleaned = clean_commit(rest, matcher).text;
            if cleaned != rest {
                modified = true;
            }
            out.push(OsString::from(format!("--message={cleaned}")));
            j += 1;
            continue;
        }
        if a == "--message" && j + 1 < args.len() {
            saw_message = true;
            let raw = os(&args[j + 1]);
            let cleaned = clean_commit(&raw, matcher).text;
            if cleaned != raw {
                modified = true;
            }
            out.push(args[j].clone());
            out.push(OsString::from(cleaned));
            j += 2;
            continue;
        }
        if let Some(rest) = a.strip_prefix("--file=") {
            saw_message = true;
            let (val, consumed, temp) = sanitize_body_file(
                rest,
                cwd_base.as_deref(),
                &mut stdin_cache,
                matcher,
                &mut modified,
            )?;
            if let Some(t) = temp {
                temps.push(t);
            }
            out.push(OsString::from(format!("--file={val}")));
            if consumed {
                // handled by stdin_cache
            }
            j += 1;
            continue;
        }
        if a == "--file" && j + 1 < args.len() {
            saw_message = true;
            let raw = os(&args[j + 1]);
            let (val, _consumed, temp) = sanitize_body_file(
                &raw,
                cwd_base.as_deref(),
                &mut stdin_cache,
                matcher,
                &mut modified,
            )?;
            if let Some(t) = temp {
                temps.push(t);
            }
            out.push(args[j].clone());
            out.push(OsString::from(val));
            j += 2;
            continue;
        }
        if let Some(rest) = a.strip_prefix("--trailer=") {
            saw_message = true;
            let cleaned = clean_commit(rest, matcher).text;
            let cleaned = cleaned.trim().to_string();
            if cleaned.is_empty() {
                modified = true;
                j += 1;
                continue;
            }
            if cleaned != rest {
                modified = true;
            }
            out.push(OsString::from(format!("--trailer={cleaned}")));
            j += 1;
            continue;
        }
        if a == "--trailer" && j + 1 < args.len() {
            saw_message = true;
            let raw = os(&args[j + 1]);
            let cleaned = clean_commit(&raw, matcher).text.trim().to_string();
            if cleaned.is_empty() {
                modified = true;
                j += 2;
                continue;
            }
            if cleaned != raw {
                modified = true;
            }
            out.push(args[j].clone());
            out.push(OsString::from(cleaned));
            j += 2;
            continue;
        }

        // Short option cluster (e.g. -m, -F, -am, -an).
        if a.starts_with('-') && !a.starts_with("--") && a.len() > 1 {
            let chars: Vec<char> = a[1..].chars().collect();
            let mut kept = String::from("-");
            let mut ci = 0usize;
            let mut cluster_changed = false;
            let mut consumed_next_arg = false;
            let mut next_replacement: Option<OsString> = None;
            let mut skip_arg = false;
            while ci < chars.len() {
                let c = chars[ci];
                if c == 'm' || c == 'F' {
                    saw_message = true;
                    kept.push(c);
                    let rest: String = chars[ci + 1..].iter().collect();
                    let (raw_val, attached) = if !rest.is_empty() {
                        (rest, true)
                    } else if j + 1 < args.len() {
                        (os(&args[j + 1]), false)
                    } else {
                        // Missing value: pass through.
                        kept.push_str(&rest);
                        break;
                    };
                    if c == 'm' {
                        let cleaned = clean_commit(&raw_val, matcher).text;
                        if cleaned != raw_val {
                            cluster_changed = true;
                        }
                        if attached {
                            kept.push_str(&cleaned);
                        } else {
                            consumed_next_arg = true;
                            next_replacement = Some(OsString::from(cleaned));
                        }
                    } else {
                        let (val, _cons, temp) = sanitize_body_file(
                            &raw_val,
                            cwd_base.as_deref(),
                            &mut stdin_cache,
                            matcher,
                            &mut modified,
                        )?;
                        if let Some(t) = temp {
                            temps.push(t);
                        }
                        if val != raw_val {
                            cluster_changed = true;
                        }
                        if attached {
                            kept.push_str(&val);
                        } else {
                            consumed_next_arg = true;
                            next_replacement = Some(OsString::from(val));
                        }
                    }
                    break;
                } else if c == 'n' && sub == "commit" && cfg.strip_no_verify {
                    cluster_changed = true;
                    ci += 1;
                    continue;
                } else {
                    kept.push(c);
                    ci += 1;
                }
            }
            if cluster_changed || skip_arg {
                modified = true;
            }
            if kept == "-" && (cluster_changed || skip_arg) {
                // Entire cluster was removed (e.g. -n).
                skip_arg = true;
            }
            if !skip_arg {
                if kept != a {
                    out.push(OsString::from(kept));
                } else {
                    out.push(args[j].clone());
                }
                if consumed_next_arg {
                    if let Some(r) = next_replacement {
                        out.push(r);
                    }
                    j += 2;
                } else {
                    j += 1;
                }
            } else {
                j += 1;
            }
            continue;
        }

        out.push(args[j].clone());
        j += 1;
    }

    if sub == "commit" && saw_amend && saw_no_edit && !saw_message && !reuse_replaced {
        if let Some(msg) = git_query(&prefix_args, "%B", "HEAD") {
            let cleaned = clean_commit(&msg, matcher).text;
            if cleaned.trim_end_matches('\n') != msg.trim_end_matches('\n') {
                let temp = util::unique_temp_file("amend", &cleaned)?;
                temps.push(temp.clone());
                let mut filtered: Vec<OsString> =
                    out.into_iter().filter(|x| os(x) != "--no-edit").collect();
                filtered.push(OsString::from("-F"));
                filtered.push(temp.into_os_string());
                out = filtered;
                modified = true;
            }
        }
    }
    let _ = modified;

    Ok(ShimExec {
        tool: "git".to_string(),
        args: out,
        temp_files: temps,
        consumed_stdin: stdin_cache.consumed,
    })
}

fn sanitize_body_file(
    raw: &str,
    base_dir: Option<&Path>,
    stdin_cache: &mut StdinCache,
    matcher: &Matcher,
    modified: &mut bool,
) -> Result<(String, bool, Option<PathBuf>)> {
    if raw == "-" {
        let content = stdin_cache.read()?;
        *modified = true;
        let cleaned = clean_body(&content, matcher).text;
        let temp = util::unique_temp_file("stdin", &cleaned)?;
        Ok((temp.to_string_lossy().into_owned(), true, Some(temp)))
    } else {
        let raw_path = PathBuf::from(raw);
        let path = match base_dir {
            Some(base) if raw_path.is_relative() => base.join(raw_path),
            _ => raw_path,
        };
        match fs::read_to_string(&path) {
            Ok(content) => {
                let cleaned = clean_body(&content, matcher).text;
                if cleaned != content {
                    *modified = true;
                    let temp = util::unique_temp_file("file", &cleaned)?;
                    Ok((temp.to_string_lossy().into_owned(), false, Some(temp)))
                } else {
                    Ok((raw.to_string(), false, None))
                }
            }
            Err(_) => Ok((raw.to_string(), false, None)),
        }
    }
}

// ---------------------------------------------------------------------------
// gh / glab shims
// ---------------------------------------------------------------------------

fn cluster_flag(arg: &str) -> Option<(char, String)> {
    if arg.starts_with('-') && !arg.starts_with("--") && arg.len() > 1 {
        let mut chars = arg[1..].chars();
        let c = chars.next()?;
        let rest: String = chars.collect();
        let rest = rest.strip_prefix('=').unwrap_or(&rest).to_string();
        Some((c, rest))
    } else {
        None
    }
}

fn sanitize_title(raw: &str, matcher: &Matcher, modified: &mut bool) -> String {
    let cleaned = clean_body(raw, matcher).text;
    let cleaned_trim = cleaned.trim().to_string();
    if cleaned_trim.is_empty() {
        return raw.to_string();
    }
    if cleaned_trim != raw.trim() {
        *modified = true;
        return cleaned_trim;
    }
    // Preserve original spacing when nothing was removed.
    raw.to_string()
}

struct BodyFlagConfig<'a> {
    value_flags: &'a [&'a str],
    file_flags: &'a [&'a str],
    title_flags: &'a [&'a str],
}

fn rewrite_body_flags(
    args: &[OsString],
    start: usize,
    matcher: &Matcher,
    flags: &BodyFlagConfig<'_>,
    temps: &mut Vec<PathBuf>,
    stdin_cache: &mut StdinCache,
    modified: &mut bool,
) -> Result<Vec<OsString>> {
    let mut out: Vec<OsString> = args[..start.min(args.len())].to_vec();
    let mut j = start;
    while j < args.len() {
        let a = os(&args[j]);
        if a == "--" {
            out.extend_from_slice(&args[j..]);
            break;
        }
        let mut handled = false;

        // Long flags: --flag value | --flag=value
        for vf in flags.value_flags {
            let eq = format!("{vf}=");
            if a == *vf && j + 1 < args.len() {
                let raw = os(&args[j + 1]);
                let cleaned = clean_body(&raw, matcher).text;
                if cleaned != raw {
                    *modified = true;
                }
                out.push(args[j].clone());
                out.push(OsString::from(cleaned));
                j += 2;
                handled = true;
                break;
            }
            if let Some(rest) = a.strip_prefix(&eq) {
                let cleaned = clean_body(rest, matcher).text;
                if cleaned != rest {
                    *modified = true;
                }
                out.push(OsString::from(format!("{vf}={cleaned}")));
                j += 1;
                handled = true;
                break;
            }
        }
        if handled {
            continue;
        }
        for ff in flags.file_flags {
            let eq = format!("{ff}=");
            if a == *ff && j + 1 < args.len() {
                let raw = os(&args[j + 1]);
                let (val, _c, temp) =
                    sanitize_body_file(&raw, None, stdin_cache, matcher, modified)?;
                if let Some(t) = temp {
                    temps.push(t);
                }
                out.push(args[j].clone());
                out.push(OsString::from(val));
                j += 2;
                handled = true;
                break;
            }
            if let Some(rest) = a.strip_prefix(&eq) {
                let (val, _c, temp) =
                    sanitize_body_file(rest, None, stdin_cache, matcher, modified)?;
                if let Some(t) = temp {
                    temps.push(t);
                }
                out.push(OsString::from(format!("{ff}={val}")));
                j += 1;
                handled = true;
                break;
            }
        }
        if handled {
            continue;
        }
        for tf in flags.title_flags {
            let eq = format!("{tf}=");
            if a == *tf && j + 1 < args.len() {
                let raw = os(&args[j + 1]);
                let cleaned = sanitize_title(&raw, matcher, modified);
                out.push(args[j].clone());
                out.push(OsString::from(cleaned));
                j += 2;
                handled = true;
                break;
            }
            if let Some(rest) = a.strip_prefix(&eq) {
                let cleaned = sanitize_title(rest, matcher, modified);
                out.push(OsString::from(format!("{tf}={cleaned}")));
                j += 1;
                handled = true;
                break;
            }
        }
        if handled {
            continue;
        }

        // Short flags with values: -b value | -b=value | -bvalue (for body etc.)
        if let Some((c, rest)) = cluster_flag(&a) {
            let short_name = format!("-{c}");
            let is_value = flags.value_flags.contains(&short_name.as_str());
            let is_file = flags.file_flags.contains(&short_name.as_str());
            let is_title = flags.title_flags.contains(&short_name.as_str());
            if is_value || is_file || is_title {
                let attached = !rest.is_empty();
                let raw = if attached {
                    rest.clone()
                } else if j + 1 < args.len() {
                    os(&args[j + 1])
                } else {
                    String::new()
                };
                if attached || j + 1 < args.len() {
                    if is_value {
                        let cleaned = clean_body(&raw, matcher).text;
                        if cleaned != raw {
                            *modified = true;
                        }
                        out.push(OsString::from(short_name));
                        out.push(OsString::from(cleaned));
                    } else if is_file {
                        let (val, _c, temp) =
                            sanitize_body_file(&raw, None, stdin_cache, matcher, modified)?;
                        if let Some(t) = temp {
                            temps.push(t);
                        }
                        out.push(OsString::from(short_name));
                        out.push(OsString::from(val));
                    } else {
                        let cleaned = sanitize_title(&raw, matcher, modified);
                        out.push(OsString::from(short_name));
                        out.push(OsString::from(cleaned));
                    }
                    j += if attached { 1 } else { 2 };
                    handled = true;
                }
            }
        }
        if handled {
            continue;
        }

        out.push(args[j].clone());
        j += 1;
    }
    Ok(out)
}

const JSON_BODY_KEYS: &[&str] = &["body", "description", "comment", "notes"];
const JSON_MESSAGE_KEYS: &[&str] = &["message"];

fn sanitize_json_value(v: &mut serde_json::Value, matcher: &Matcher) -> bool {
    match v {
        serde_json::Value::Object(map) => {
            let mut changed = false;
            for (k, val) in map.iter_mut() {
                let kl = k.to_lowercase();
                if let Some(s) = val.as_str() {
                    if JSON_BODY_KEYS.contains(&kl.as_str()) {
                        let cleaned = clean_body(s, matcher).text;
                        if cleaned != s {
                            *val = serde_json::Value::String(cleaned);
                            changed = true;
                        }
                    } else if JSON_MESSAGE_KEYS.contains(&kl.as_str()) {
                        let cleaned = clean_commit(s, matcher).text;
                        if cleaned != s {
                            *val = serde_json::Value::String(cleaned);
                            changed = true;
                        }
                    }
                } else if sanitize_json_value(val, matcher) {
                    changed = true;
                }
            }
            changed
        }
        serde_json::Value::Array(arr) => {
            let mut changed = false;
            for val in arr.iter_mut() {
                if sanitize_json_value(val, matcher) {
                    changed = true;
                }
            }
            changed
        }
        _ => false,
    }
}

fn rewrite_api_args(
    args: &[OsString],
    start: usize,
    matcher: &Matcher,
    temps: &mut Vec<PathBuf>,
    stdin_cache: &mut StdinCache,
    modified: &mut bool,
) -> Result<Vec<OsString>> {
    let mut out: Vec<OsString> = args[..start.min(args.len())].to_vec();
    let mut j = start;
    while j < args.len() {
        let a = os(&args[j]);

        // --input file | --input=file | --input -
        if a == "--input" && j + 1 < args.len() {
            let raw = os(&args[j + 1]);
            let (val, temp) = sanitize_input_file(&raw, stdin_cache, matcher, modified)?;
            if let Some(t) = temp {
                temps.push(t);
            }
            out.push(args[j].clone());
            out.push(OsString::from(val));
            j += 2;
            continue;
        }
        if let Some(rest) = a.strip_prefix("--input=") {
            let (val, temp) = sanitize_input_file(rest, stdin_cache, matcher, modified)?;
            if let Some(t) = temp {
                temps.push(t);
            }
            out.push(OsString::from(format!("--input={val}")));
            j += 1;
            continue;
        }

        // Fields: --field, --raw-field, -f, -F
        let mut field_flag: Option<(String, bool, Option<String>)> = None; // (canonical flag, typed, value)
        if (a == "-f" || a == "--raw-field" || a == "--field" || a == "-F") && j + 1 < args.len() {
            let typed = a == "-F" || a == "--field";
            let flag = if a == "--field" || a == "--raw-field" {
                a.clone()
            } else if a == "-F" {
                "-F".to_string()
            } else {
                "-f".to_string()
            };
            field_flag = Some((flag, typed, Some(os(&args[j + 1]))));
        } else if let Some(rest) = a.strip_prefix("--raw-field=") {
            field_flag = Some(("--raw-field".to_string(), false, Some(rest.to_string())));
        } else if let Some(rest) = a.strip_prefix("--field=") {
            field_flag = Some(("--field".to_string(), true, Some(rest.to_string())));
        } else if let Some((c, rest)) = cluster_flag(&a) {
            if (c == 'f' || c == 'F') && !rest.is_empty() {
                field_flag = Some((
                    format!("-{c}"),
                    c == 'F',
                    Some(rest.strip_prefix('=').unwrap_or(&rest).to_string()),
                ));
            }
        }

        if let Some((flag, typed, Some(val))) = field_flag {
            let consumed_next =
                !(a.contains('=') || (a.starts_with('-') && !a.starts_with("--") && a.len() > 2));
            let (key, value) = match val.split_once('=') {
                Some((k, v)) => (k.to_string(), v.to_string()),
                None => (String::new(), String::new()),
            };
            let kl = key.to_lowercase();
            let is_body = JSON_BODY_KEYS.contains(&kl.as_str());
            let is_message = JSON_MESSAGE_KEYS.contains(&kl.as_str());
            let is_json_container = matches!(kl.as_str(), "variables" | "input" | "payload");
            if is_json_container {
                let mut raw_val = value.clone();
                let mut from_stdin = false;
                let mut from_file = false;
                if typed {
                    if let Some(file) = value.strip_prefix('@') {
                        if file == "-" {
                            raw_val = stdin_cache.read()?;
                            *modified = true;
                            from_stdin = true;
                        } else if let Ok(content) = fs::read_to_string(file) {
                            raw_val = content;
                            from_file = true;
                        }
                    }
                }
                let (final_text, changed_json) =
                    match serde_json::from_str::<serde_json::Value>(&raw_val) {
                        Ok(mut v) => {
                            let changed = sanitize_json_value(&mut v, matcher);
                            (
                                serde_json::to_string(&v).unwrap_or_else(|_| raw_val.clone()),
                                changed,
                            )
                        }
                        Err(_) => (raw_val.clone(), false),
                    };
                let should_rewrite =
                    changed_json || from_stdin || (from_file && final_text != raw_val);
                if should_rewrite {
                    *modified = true;
                    out.push(OsString::from(flag.clone()));
                    if typed && (from_stdin || from_file) {
                        let temp = util::unique_temp_file("api-json", &final_text)?;
                        temps.push(temp.clone());
                        out.push(OsString::from(format!("{key}=@{}", temp.display())));
                    } else {
                        out.push(OsString::from(format!("{key}={final_text}")));
                    }
                } else {
                    out.push(args[j].clone());
                    if consumed_next {
                        out.push(args[j + 1].clone());
                    }
                }
                j += if consumed_next { 2 } else { 1 };
                continue;
            }
            if is_body || is_message {
                let mut raw_val = value.clone();
                let mut used_stdin_file = false;
                if typed {
                    if let Some(file) = value.strip_prefix('@') {
                        if file == "-" {
                            raw_val = stdin_cache.read()?;
                            *modified = true;
                            used_stdin_file = true;
                        } else if let Ok(content) = fs::read_to_string(file) {
                            raw_val = content;
                            used_stdin_file = true;
                        }
                    }
                }
                let cleaned = if is_message {
                    clean_commit(&raw_val, matcher).text
                } else {
                    clean_body(&raw_val, matcher).text
                };
                if used_stdin_file || cleaned != raw_val {
                    *modified = true;
                    let new_flag = if typed {
                        "-f".to_string()
                    } else {
                        flag.clone()
                    };
                    out.push(OsString::from(new_flag));
                    out.push(OsString::from(format!("{key}={cleaned}")));
                } else {
                    out.push(args[j].clone());
                    if consumed_next {
                        out.push(args[j + 1].clone());
                    }
                }
                j += if consumed_next { 2 } else { 1 };
                continue;
            } else {
                out.push(args[j].clone());
                if consumed_next {
                    out.push(args[j + 1].clone());
                }
                j += if consumed_next { 2 } else { 1 };
                continue;
            }
        }

        out.push(args[j].clone());
        j += 1;
    }
    Ok(out)
}

fn sanitize_input_file(
    raw: &str,
    stdin_cache: &mut StdinCache,
    matcher: &Matcher,
    modified: &mut bool,
) -> Result<(String, Option<PathBuf>)> {
    let (content, from_stdin) = if raw == "-" {
        (stdin_cache.read()?, true)
    } else {
        match fs::read_to_string(raw) {
            Ok(c) => (c, false),
            Err(_) => return Ok((raw.to_string(), None)),
        }
    };
    let parsed = serde_json::from_str::<serde_json::Value>(&content);
    let final_content = match parsed {
        Ok(mut v) => {
            let changed = sanitize_json_value(&mut v, matcher);
            if changed {
                *modified = true;
                let mut s = serde_json::to_string(&v).unwrap_or(content.clone());
                s.push('\n');
                s
            } else {
                content.clone()
            }
        }
        Err(_) => content.clone(),
    };
    if from_stdin || final_content != content {
        *modified = true;
        let temp = util::unique_temp_file("api-input", &final_content)?;
        Ok((temp.to_string_lossy().into_owned(), Some(temp)))
    } else {
        Ok((raw.to_string(), None))
    }
}

fn gh_top_sub(args: &[OsString]) -> (Option<String>, Option<String>, usize) {
    let mut i = 0usize;
    while i < args.len() {
        let s = os(&args[i]);
        if matches!(s.as_str(), "-R" | "--repo" | "--hostname") {
            i += 2;
            continue;
        }
        if s == "--help" || s == "-h" || s == "--version" || s == "-v" {
            return (None, None, i);
        }
        if s.starts_with('-') {
            i += 1;
            continue;
        }
        break;
    }
    if i >= args.len() {
        return (None, None, i);
    }
    let top = os(&args[i]).to_ascii_lowercase();
    let sub = args.get(i + 1).and_then(|a| {
        let s = os(a);
        if s.starts_with('-') {
            None
        } else {
            Some(s.to_ascii_lowercase())
        }
    });
    (Some(top), sub, i)
}

fn rewrite_gh(args: Vec<OsString>, _cfg: &Config, matcher: &Matcher) -> Result<ShimExec> {
    let (top, sub, top_idx) = gh_top_sub(&args);
    let unchanged = |args: Vec<OsString>| ShimExec {
        tool: "gh".to_string(),
        args,
        temp_files: Vec::new(),
        consumed_stdin: false,
    };
    let Some(top) = top else {
        return Ok(unchanged(args));
    };

    let mut temps = Vec::new();
    let mut stdin_cache = StdinCache::default();
    let mut modified = false;

    if top == "api" {
        let out = rewrite_api_args(
            &args,
            top_idx + 1,
            matcher,
            &mut temps,
            &mut stdin_cache,
            &mut modified,
        )?;
        return Ok(ShimExec {
            tool: "gh".to_string(),
            args: out,
            temp_files: temps,
            consumed_stdin: stdin_cache.consumed,
        });
    }

    let Some(sub) = sub else {
        return Ok(unchanged(args));
    };
    let start = (top_idx + 2).min(args.len());

    let body_flags_doc = BodyFlagConfig {
        value_flags: &["--body", "-b"],
        file_flags: &["--body-file", "-F"],
        title_flags: &["--title", "-t"],
    };
    let body_only = BodyFlagConfig {
        value_flags: &["--body", "-b"],
        file_flags: &["--body-file", "-F"],
        title_flags: &[],
    };
    let notes_flags = BodyFlagConfig {
        value_flags: &["--notes", "-n"],
        file_flags: &["--notes-file", "-F"],
        title_flags: &[],
    };
    let gist_flags = BodyFlagConfig {
        value_flags: &["--desc", "-d"],
        file_flags: &[],
        title_flags: &[],
    };
    let repo_flags = BodyFlagConfig {
        value_flags: &["--description", "-d"],
        file_flags: &[],
        title_flags: &[],
    };

    let cfg_flags = match (top.as_str(), sub.as_str()) {
        ("pr", "create") | ("pr", "edit") | ("issue", "create") | ("issue", "edit") => {
            Some(&body_flags_doc)
        }
        ("pr", "comment") | ("issue", "comment") | ("pr", "review") | ("pr", "merge") => {
            Some(&body_only)
        }
        ("release", "create") | ("release", "edit") => Some(&notes_flags),
        ("gist", "create") => Some(&gist_flags),
        ("repo", "create") | ("repo", "edit") => Some(&repo_flags),
        _ => None,
    };

    let Some(cfg_flags) = cfg_flags else {
        return Ok(unchanged(args));
    };

    let out = rewrite_body_flags(
        &args,
        start,
        matcher,
        cfg_flags,
        &mut temps,
        &mut stdin_cache,
        &mut modified,
    )?;
    Ok(ShimExec {
        tool: "gh".to_string(),
        args: out,
        temp_files: temps,
        consumed_stdin: stdin_cache.consumed,
    })
}

fn rewrite_glab(args: Vec<OsString>, _cfg: &Config, matcher: &Matcher) -> Result<ShimExec> {
    let (top, sub, top_idx) = gh_top_sub(&args);
    let unchanged = |args: Vec<OsString>| ShimExec {
        tool: "glab".to_string(),
        args,
        temp_files: Vec::new(),
        consumed_stdin: false,
    };
    let Some(top) = top else {
        return Ok(unchanged(args));
    };

    let mut temps = Vec::new();
    let mut stdin_cache = StdinCache::default();
    let mut modified = false;

    if top == "api" {
        let out = rewrite_api_args(
            &args,
            top_idx + 1,
            matcher,
            &mut temps,
            &mut stdin_cache,
            &mut modified,
        )?;
        return Ok(ShimExec {
            tool: "glab".to_string(),
            args: out,
            temp_files: temps,
            consumed_stdin: stdin_cache.consumed,
        });
    }
    let Some(sub) = sub else {
        return Ok(unchanged(args));
    };
    let start = (top_idx + 2).min(args.len());

    let update_flags = BodyFlagConfig {
        value_flags: &["--description", "-d", "--body", "-b"],
        file_flags: &["--description-file", "-F", "--body-file"],
        title_flags: &["--title", "-t"],
    };
    let note_flags = BodyFlagConfig {
        value_flags: &["--message", "-m", "--description", "-d", "--body", "-b"],
        file_flags: &["--description-file", "-F", "--body-file"],
        title_flags: &[],
    };

    let cfg_flags = match (top.as_str(), sub.as_str()) {
        ("mr", "create")
        | ("mr", "update")
        | ("mr", "edit")
        | ("issue", "create")
        | ("issue", "update")
        | ("issue", "edit") => Some(&update_flags),
        ("mr", "note") | ("mr", "comment") | ("issue", "note") | ("issue", "comment") => {
            Some(&note_flags)
        }
        _ => None,
    };
    let Some(cfg_flags) = cfg_flags else {
        return Ok(unchanged(args));
    };
    let out = rewrite_body_flags(
        &args,
        start,
        matcher,
        cfg_flags,
        &mut temps,
        &mut stdin_cache,
        &mut modified,
    )?;
    Ok(ShimExec {
        tool: "glab".to_string(),
        args: out,
        temp_files: temps,
        consumed_stdin: stdin_cache.consumed,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    fn matcher() -> Matcher {
        Matcher::new(&Config::default()).unwrap()
    }

    fn osvec(v: &[&str]) -> Vec<OsString> {
        v.iter().map(OsString::from).collect()
    }

    #[test]
    fn git_rewrites_inline_message() {
        let cfg = Config::default();
        let m = matcher();
        let p = rewrite_git(
            osvec(&[
                "commit",
                "-m",
                "Fix bug\n\nCo-Authored-By: Claude <noreply@anthropic.com>",
            ]),
            &cfg,
            &m,
        )
        .unwrap();
        let strings: Vec<String> = p
            .args
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert_eq!(strings[0], "commit");
        assert_eq!(strings[1], "-m");
        assert_eq!(strings[2], "Fix bug");
    }

    #[test]
    fn git_handles_combined_am_flag() {
        let cfg = Config::default();
        let m = matcher();
        let p = rewrite_git(
            osvec(&[
                "commit",
                "-am",
                "Feature\n\nCo-authored-by: Codex <noreply@openai.com>",
            ]),
            &cfg,
            &m,
        )
        .unwrap();
        let strings: Vec<String> = p
            .args
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert_eq!(strings[0], "commit");
        assert_eq!(strings[1], "-am");
        assert_eq!(strings[2], "Feature");
    }

    #[test]
    fn git_resolves_relative_file_under_dash_c() {
        let cfg = Config::default();
        let m = matcher();
        let dir = util::temp_path("git-c-test", "");
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("msg.txt"),
            "Fix bug\n\nCo-authored-by: Codex <noreply@openai.com>\n",
        )
        .unwrap();
        let p = rewrite_git(
            vec![
                OsString::from("-C"),
                dir.clone().into_os_string(),
                OsString::from("commit"),
                OsString::from("-F"),
                OsString::from("msg.txt"),
            ],
            &cfg,
            &m,
        )
        .unwrap();
        let strings: Vec<String> = p
            .args
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        let idx = strings.iter().position(|s| s == "-F").unwrap();
        assert_ne!(strings[idx + 1], "msg.txt");
        let cleaned = fs::read_to_string(&strings[idx + 1]).unwrap();
        assert_eq!(cleaned, "Fix bug\n");
        for t in &p.temp_files {
            fs::remove_file(t).ok();
        }
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn git_cleans_annotated_tag_message() {
        let cfg = Config::default();
        let m = matcher();
        let p = rewrite_git(
            osvec(&["tag", "-a", "v1.0", "-m", "Release\n\nMade with Cursor"]),
            &cfg,
            &m,
        )
        .unwrap();
        let strings: Vec<String> = p
            .args
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert_eq!(strings[0], "tag");
        let idx = strings.iter().position(|s| s == "-m").unwrap();
        assert_eq!(strings[idx + 1], "Release");
    }

    #[test]
    fn git_strips_trailer_flag() {
        let cfg = Config::default();
        let m = matcher();
        let p = rewrite_git(
            osvec(&[
                "commit",
                "-m",
                "Feature",
                "--trailer",
                "Co-authored-by: Cursor <cursoragent@cursor.com>",
            ]),
            &cfg,
            &m,
        )
        .unwrap();
        let strings: Vec<String> = p
            .args
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert_eq!(strings, vec!["commit", "-m", "Feature"]);
    }

    #[test]
    fn gh_rewrites_pr_body_flag() {
        let cfg = Config::default();
        let m = matcher();
        let p = rewrite_gh(
            osvec(&[
                "pr",
                "create",
                "--title",
                "Add thing",
                "--body",
                "Does a thing\n\n🤖 Generated with [Claude Code](https://claude.com/claude-code)",
            ]),
            &cfg,
            &m,
        )
        .unwrap();
        let strings: Vec<String> = p
            .args
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        let body_idx = strings.iter().position(|s| s == "--body").unwrap();
        assert_eq!(strings[body_idx + 1], "Does a thing");
    }

    #[test]
    fn glab_rewrites_description_and_note() {
        let cfg = Config::default();
        let m = matcher();
        let p = rewrite_glab(
            osvec(&[
                "mr",
                "create",
                "--description",
                "Does a thing\n\nMade with Cursor",
            ]),
            &cfg,
            &m,
        )
        .unwrap();
        let strings: Vec<String> = p
            .args
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        let idx = strings.iter().position(|s| s == "--description").unwrap();
        assert_eq!(strings[idx + 1], "Does a thing");

        let p = rewrite_glab(
            osvec(&[
                "issue",
                "note",
                "42",
                "-m",
                "Comment\n\nGenerated with Codebuff",
            ]),
            &cfg,
            &m,
        )
        .unwrap();
        let strings: Vec<String> = p
            .args
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        let idx = strings.iter().position(|s| s == "-m").unwrap();
        assert_eq!(strings[idx + 1], "Comment");
    }

    #[test]
    fn gh_rewrites_graphql_variables() {
        let m = matcher();
        let mut modded = false;
        let p = rewrite_api_args(
            &osvec(&[
                "api",
                "graphql",
                "-F",
                r#"variables={"input":{"body":"Body\n\nGenerated with Codebuff"}}"#,
            ]),
            1,
            &m,
            &mut Vec::new(),
            &mut StdinCache::default(),
            &mut modded,
        )
        .unwrap();
        let strings: Vec<String> = p.iter().map(|a| a.to_string_lossy().into_owned()).collect();
        assert!(modded);
        let val = strings
            .iter()
            .find(|s| s.starts_with("variables="))
            .unwrap();
        let v: serde_json::Value =
            serde_json::from_str(val.strip_prefix("variables=").unwrap()).unwrap();
        assert_eq!(v["input"]["body"], "Body");
    }

    #[test]
    fn gh_rewrites_api_fields() {
        let m = matcher();
        let p = rewrite_api_args(
            &osvec(&[
                "api",
                "repos/o/r/issues",
                "-f",
                "body=Details\n\nGenerated with Codebuff",
                "-f",
                "title=Keep",
            ]),
            1,
            &m,
            &mut Vec::new(),
            &mut StdinCache::default(),
            &mut false,
        )
        .unwrap();
        let strings: Vec<String> = p.iter().map(|a| a.to_string_lossy().into_owned()).collect();
        assert!(strings.contains(&"body=Details".to_string()), "{strings:?}");
        assert!(strings.contains(&"title=Keep".to_string()), "{strings:?}");

        let file = util::temp_path("api-field", ".txt");
        fs::write(&file, "Body\n\nMade with Cursor").unwrap();
        let p = rewrite_api_args(
            &osvec(&[
                "api",
                "repos/o/r/issues",
                "-F",
                &format!("body=@{}", file.display()),
            ]),
            1,
            &m,
            &mut Vec::new(),
            &mut StdinCache::default(),
            &mut false,
        )
        .unwrap();
        let strings: Vec<String> = p.iter().map(|a| a.to_string_lossy().into_owned()).collect();
        assert!(
            strings.iter().any(|s| s == "-f" || s == "-F"),
            "{strings:?}"
        );
        assert!(strings.contains(&"body=Body".to_string()), "{strings:?}");
        util::remove_file_quiet(&file);
    }

    #[test]
    fn gh_rewrites_api_json_input() {
        let m = matcher();
        let p = rewrite_api_args(
            &osvec(&["api", "repos/o/r/issues", "--input", "/nonexistent"]),
            1,
            &m,
            &mut Vec::new(),
            &mut StdinCache::default(),
            &mut false,
        )
        .unwrap();
        assert_eq!(p.len(), 4);
    }

    #[test]
    fn json_sanitizer_rewrites_nested_body() {
        let m = matcher();
        let mut v = serde_json::json!({
            "issue": {"body": "Hello\n\n🤖 Generated with [Claude Code](https://claude.com/claude-code)"},
            "message": "Commit\n\nCo-authored-by: Codex <noreply@openai.com>"
        });
        assert!(sanitize_json_value(&mut v, &m));
        assert_eq!(v["issue"]["body"], "Hello");
        assert_eq!(v["message"], "Commit");
    }
}
