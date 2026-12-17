use anyhow::{anyhow, Context, Result};
use std::env;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

pub fn home_dir() -> PathBuf {
    env::var_os("HOME")
        .or_else(|| env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn config_root() -> PathBuf {
    if let Some(dir) = env::var_os("SHAMELESS_CONFIG_DIR") {
        return PathBuf::from(dir);
    }
    if let Some(xdg) = env::var_os("XDG_CONFIG_HOME") {
        if !xdg.is_empty() {
            return PathBuf::from(xdg).join("shameless");
        }
    }
    home_dir().join(".config").join("shameless")
}

pub fn shim_dir() -> PathBuf {
    config_root().join("shims")
}

pub fn hooks_dir() -> PathBuf {
    config_root().join("hooks")
}

pub fn state_path() -> PathBuf {
    config_root().join("state.json")
}

pub fn config_path() -> PathBuf {
    if let Some(p) = env::var_os("SHAMELESS_CONFIG") {
        return PathBuf::from(p);
    }
    config_root().join("config.toml")
}

pub fn temp_path(prefix: &str, suffix: &str) -> PathBuf {
    let n = TEMP_COUNTER.fetch_add(1, Ordering::SeqCst);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    env::temp_dir().join(format!(
        "shameless-{}-{}-{}-{}{}",
        prefix,
        std::process::id(),
        nanos,
        n,
        suffix
    ))
}

pub fn write_atomic(path: &Path, content: &[u8]) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("creating directory {}", parent.display()))?;
    }
    let tmp = temp_path("atomic", ".tmp");
    {
        let mut f = fs::File::create(&tmp)
            .with_context(|| format!("creating temp file {}", tmp.display()))?;
        f.write_all(content)
            .with_context(|| format!("writing temp file {}", tmp.display()))?;
        f.sync_all().ok();
    }
    match fs::rename(&tmp, path) {
        Ok(()) => Ok(()),
        Err(e) => {
            let _ = fs::remove_file(&tmp);
            Err(anyhow!(
                "renaming {} to {}: {}",
                tmp.display(),
                path.display(),
                e
            ))
        }
    }
}

pub fn write_atomic_perms(path: &Path, content: &[u8], mode: u32) -> Result<()> {
    write_atomic(path, content)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = fs::metadata(path)?.permissions();
        perms.set_mode(mode);
        fs::set_permissions(path, perms)?;
    }
    #[cfg(not(unix))]
    let _ = mode;
    Ok(())
}

pub fn backup_file(path: &Path) -> Result<Option<PathBuf>> {
    if !path.exists() {
        return Ok(None);
    }
    let backup = PathBuf::from(format!("{}.shameless.bak", path.display()));
    fs::copy(path, &backup)
        .with_context(|| format!("backing up {} to {}", path.display(), backup.display()))?;
    Ok(Some(backup))
}

pub fn read_to_string(path: &Path) -> Result<String> {
    fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))
}

pub fn read_stdin_to_string() -> Result<String> {
    let mut s = String::new();
    std::io::Read::read_to_string(&mut std::io::stdin(), &mut s)?;
    Ok(s)
}

pub fn is_executable(path: &Path) -> bool {
    match fs::metadata(path) {
        Ok(m) => {
            if !m.is_file() {
                return false;
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                m.permissions().mode() & 0o111 != 0
            }
            #[cfg(not(unix))]
            {
                true
            }
        }
        Err(_) => false,
    }
}

pub fn command_exists_in_path(name: &str) -> bool {
    let exe = format!("{}{}", name, env::consts::EXE_SUFFIX);
    let mut candidates: Vec<PathBuf> = env::split_paths(&env::var_os("PATH").unwrap_or_default())
        .map(|d| d.join(&exe))
        .collect();
    if cfg!(windows) {
        candidates.push(PathBuf::from(format!("{}.cmd", name)));
    }
    candidates.iter().any(|p| is_executable(p))
}

pub fn find_real_tool(tool: &str) -> Option<PathBuf> {
    let env_name = format!(
        "SHAMELESS_REAL_{}",
        tool.chars()
            .map(|c| if c.is_ascii_alphanumeric() {
                c.to_ascii_uppercase()
            } else {
                '_'
            })
            .collect::<String>()
    );
    if let Some(p) = env::var_os(&env_name) {
        let p = PathBuf::from(p);
        if is_executable(&p) {
            return Some(p);
        }
    }
    let own = fs::canonicalize(env::current_exe().ok()?).ok();
    let exe = format!("{}{}", tool, env::consts::EXE_SUFFIX);
    let path = env::var_os("PATH")?;
    for dir in env::split_paths(&path) {
        let cand = dir.join(&exe);
        if !is_executable(&cand) {
            continue;
        }
        if let Some(own) = &own {
            if let Ok(c) = fs::canonicalize(&cand) {
                if &c == own {
                    continue;
                }
            }
        }
        return Some(cand);
    }
    // Windows helpers like git.cmd
    #[cfg(windows)]
    {
        for dir in env::split_paths(&path) {
            for ext in ["cmd", "bat", "exe"] {
                let cand = dir.join(format!("{}.{}", tool, ext));
                if is_executable(&cand) {
                    return Some(cand);
                }
            }
        }
    }
    None
}

pub fn real_command(tool: &str) -> Command {
    match find_real_tool(tool) {
        Some(p) => Command::new(p),
        None => Command::new(tool),
    }
}

pub fn run_real(tool: &str, args: &[&str]) -> Result<Output> {
    let out = real_command(tool)
        .args(args)
        .output()
        .with_context(|| format!("running {} {:?}", tool, args))?;
    Ok(out)
}

pub fn run_real_checked(tool: &str, args: &[&str]) -> Result<String> {
    let out = run_real(tool, args)?;
    if !out.status.success() {
        return Err(anyhow!(
            "{} {:?} failed ({}): {}",
            tool,
            args,
            out.status,
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Removes // and /* */ comments and trailing commas from JSONC so it can be
/// parsed with serde_json. String contents are preserved.
pub fn strip_jsonc(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    let mut in_string = false;
    let mut escaped = false;
    while i < bytes.len() {
        let b = bytes[i];
        if in_string {
            out.push(b);
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_string = false;
            }
            i += 1;
            continue;
        }
        if b == b'"' {
            in_string = true;
            out.push(b);
            i += 1;
            continue;
        }
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
            i += 2;
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                if bytes[i] == b'\n' {
                    out.push(b'\n');
                }
                i += 1;
            }
            i = (i + 2).min(bytes.len());
            continue;
        }
        out.push(b);
        i += 1;
    }

    // Second pass: drop trailing commas before } or ].
    let b = &out;
    let mut res: Vec<u8> = Vec::with_capacity(b.len());
    let mut i = 0usize;
    let mut in_string = false;
    let mut escaped = false;
    while i < b.len() {
        let c = b[i];
        if in_string {
            res.push(c);
            if escaped {
                escaped = false;
            } else if c == b'\\' {
                escaped = true;
            } else if c == b'"' {
                in_string = false;
            }
            i += 1;
            continue;
        }
        if c == b'"' {
            in_string = true;
            res.push(c);
            i += 1;
            continue;
        }
        if c == b',' {
            let mut j = i + 1;
            while j < b.len() && (b[j] as char).is_whitespace() {
                j += 1;
            }
            if j < b.len() && (b[j] == b'}' || b[j] == b']') {
                i += 1;
                continue;
            }
        }
        res.push(c);
        i += 1;
    }
    String::from_utf8(res).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
}

pub fn parse_json_or_jsonc(text: &str) -> Result<serde_json::Value> {
    match serde_json::from_str::<serde_json::Value>(text) {
        Ok(v) => Ok(v),
        Err(first_err) => {
            let stripped = strip_jsonc(text);
            serde_json::from_str::<serde_json::Value>(&stripped)
                .map_err(|e| anyhow!("invalid JSON: {} (JSONC fallback: {})", first_err, e))
        }
    }
}

pub fn read_json_file(path: &Path) -> Result<serde_json::Value> {
    let text = read_to_string(path)?;
    parse_json_or_jsonc(&text).with_context(|| format!("parsing {}", path.display()))
}

pub fn write_json_file(path: &Path, value: &serde_json::Value) -> Result<()> {
    let mut s = serde_json::to_string_pretty(value)?;
    s.push('\n');
    write_atomic(path, s.as_bytes())
}

pub fn shell_single_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// Quotes a CLI path for embedding in a hook `command` string.
pub fn cli_quote(s: &str) -> String {
    #[cfg(windows)]
    {
        format!("\"{}\"", s.replace('"', "\\\""))
    }
    #[cfg(not(windows))]
    {
        shell_single_quote(s)
    }
}

pub fn unique_temp_file(prefix: &str, content: &str) -> Result<PathBuf> {
    let p = temp_path(prefix, ".tmp");
    fs::write(&p, content).with_context(|| format!("writing {}", p.display()))?;
    Ok(p)
}

pub fn remove_file_quiet(p: &Path) {
    let _ = fs::remove_file(p);
}

pub fn short_sha(sha: &str) -> String {
    sha.chars().take(7).collect()
}

pub fn is_zero_sha(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c == '0')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_jsonc_preserves_unicode_and_trailing_commas() {
        let input = "{\n  // comment\n  \"theme\": \"ダーク\",\n  \"emoji\": \"🤖\",\n}";
        let cleaned = strip_jsonc(input);
        assert!(cleaned.contains("ダーク"));
        assert!(cleaned.contains("🤖"));
        assert!(!cleaned.contains("//"));
        let v: serde_json::Value = serde_json::from_str(&cleaned).unwrap();
        assert_eq!(v["theme"], "ダーク");
    }
}
