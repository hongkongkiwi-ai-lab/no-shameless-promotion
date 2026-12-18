use crate::config::Config;
use aho_corasick::{AhoCorasick, AhoCorasickBuilder};
use anyhow::{anyhow, Result};
use regex::{Regex, RegexBuilder};
use serde::Serialize;
use std::collections::HashSet;
use std::sync::OnceLock;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Finding {
    pub rule: String,
    pub brand: String,
}

#[derive(Debug, Clone)]
pub struct BrandHit {
    pub id: String,
    pub label: String,
}

#[derive(Clone, Copy)]
struct BrandDef {
    id: &'static str,
    label: &'static str,
    name_re: &'static str,
    domains: &'static [&'static str],
    emails: &'static [&'static str],
    aliases: &'static [&'static str],
}

const BRANDS: &[BrandDef] = &[
    BrandDef {
        id: "anthropic-claude",
        label: "Anthropic / Claude",
        name_re: r"^(?:claude(?: (?:code|agent sdk|opus|sonnet|haiku|instant)(?: [0-9][a-z0-9._-]*)?| [0-9][a-z0-9._-]*(?: (?:opus|sonnet|haiku|instant))?)?(?: \([^)]*\))?|anthropic)$",
        domains: &[
            "anthropic.com",
            "claude.com",
            "claude.ai",
            "claude.com/claude-code",
        ],
        emails: &["noreply@anthropic.com", "noreply@claude.com"],
        aliases: &[
            "claude code",
            "claude opus",
            "claude sonnet",
            "claude haiku",
            "claude",
            "anthropic",
        ],
    },
    BrandDef {
        id: "openai-codex",
        label: "OpenAI / Codex",
        name_re: r"^(?:codex(?: (?:cli|cloud))?(?: \([^)]*\))?|openai codex|openai|chatgpt(?: codex)?)$",
        domains: &["openai.com", "chatgpt.com", "openai.com/codex"],
        emails: &["noreply@openai.com"],
        aliases: &["openai codex", "codex", "openai", "chatgpt"],
    },
    BrandDef {
        id: "github-copilot",
        label: "GitHub Copilot",
        name_re: r"^(?:github copilot(?: cli)?|copilot(?: cli)?|copilot-swe-agent\[bot\])$",
        domains: &[
            "copilot.github.com",
            "githubcopilot.com",
            "github.com/features/copilot",
            "github.com/copilot",
        ],
        emails: &[
            "175728472+copilot@users.noreply.github.com",
            "copilot@users.noreply.github.com",
            "copilot-swe-agent[bot]@users.noreply.github.com",
        ],
        aliases: &["github copilot", "copilot"],
    },
    BrandDef {
        id: "cursor",
        label: "Cursor",
        name_re: r"^(?:cursor(?: agent| ai)?|anysphere)$",
        domains: &["cursor.com", "cursor.sh"],
        emails: &["cursoragent@cursor.com"],
        aliases: &["cursor agent", "cursor ai", "cursor"],
    },
    BrandDef {
        id: "amp",
        label: "Amp (Sourcegraph)",
        name_re: r"^(?:amp(?: agent)?|sourcegraph amp|ampcode)$",
        domains: &["ampcode.com"],
        emails: &["amp@ampcode.com"],
        aliases: &["ampcode", "amp agent", "sourcegraph amp", "amp"],
    },
    BrandDef {
        id: "aider",
        label: "Aider",
        name_re: r"^(?:aider(?: \([^)]*\))?|aider ai)$",
        domains: &["aider.chat"],
        emails: &["aider@aider.chat", "noreply@aider.chat"],
        aliases: &["aider"],
    },
    BrandDef {
        id: "google-gemini",
        label: "Google Gemini / Jules / Antigravity",
        name_re: r"^(?:gemini(?: cli| code assist)?(?: [0-9][a-z0-9._-]*)?(?: \([^)]*\))?|google gemini(?: cli)?|antigravity(?:[- ](?:cli|manager))?|google[- ]labs[- ]jules(?:\[bot\])?|google jules|jules(?: ai)?)$",
        domains: &[
            "gemini.google.com",
            "geminicli.com",
            "jules.google.com",
            "jules.google",
            "antigravity.google",
            "antigravity.google.com",
        ],
        emails: &[],
        aliases: &[
            "gemini cli",
            "gemini code assist",
            "google gemini",
            "gemini",
            "antigravity-manager",
            "antigravity manager",
            "antigravity",
            "google-labs-jules",
            "google labs jules",
            "google jules",
            "jules",
        ],
    },
    BrandDef {
        id: "devin",
        label: "Devin (Cognition)",
        name_re: r"^(?:devin(?: ai)?|cognition devin|devin-ai-integration\[bot\])$",
        domains: &["devin.ai"],
        emails: &["devin-ai-integration[bot]@users.noreply.github.com"],
        aliases: &["devin ai", "devin"],
    },
    BrandDef {
        id: "windsurf-codeium",
        label: "Windsurf / Codeium",
        name_re: r"^(?:windsurf(?: ai| cascade)?|codeium(?: ai)?)$",
        domains: &["windsurf.com", "codeium.com"],
        emails: &["noreply@windsurf.com"],
        aliases: &["windsurf", "codeium"],
    },
    BrandDef {
        id: "cline-roo-kilo",
        label: "Cline / Roo Code / Kilo Code",
        name_re: r"^(?:cline(?: ai)?|roo code|kilocode|kilo code(?: ai)?)$",
        domains: &["cline.bot", "roocode.com", "kilocode.ai"],
        emails: &[],
        aliases: &["cline", "roo code", "kilo code", "kilocode"],
    },
    BrandDef {
        id: "opencode",
        label: "OpenCode",
        name_re: r"^(?:opencode|open code|opencode ai)$",
        domains: &["opencode.ai", "opencode.dev"],
        emails: &[],
        aliases: &["opencode", "open code"],
    },
    BrandDef {
        id: "replit",
        label: "Replit",
        name_re: r"^(?:replit(?: agent)?|replit ai)$",
        domains: &["replit.com", "replit.dev"],
        emails: &[],
        aliases: &["replit agent", "replit"],
    },
    BrandDef {
        id: "lovable",
        label: "Lovable",
        name_re: r"^(?:lovable|lovable ai)$",
        domains: &["lovable.dev", "lovable.app"],
        emails: &[],
        aliases: &["lovable"],
    },
    BrandDef {
        id: "bolt",
        label: "Bolt",
        name_re: r"^(?:bolt(?:\.new)?|bolt ai|stackblitz bolt)$",
        domains: &["bolt.new"],
        emails: &[],
        aliases: &["bolt.new", "stackblitz bolt", "bolt ai", "bolt"],
    },
    BrandDef {
        id: "v0",
        label: "v0 (Vercel)",
        name_re: r"^(?:v0|v0 dev|vercel v0)$",
        domains: &["v0.dev", "v0.app"],
        emails: &[],
        aliases: &["v0.dev", "v0"],
    },
    BrandDef {
        id: "zed",
        label: "Zed",
        name_re: r"^(?:zed(?: agent| ai)?)$",
        domains: &["zed.dev"],
        emails: &[],
        aliases: &["zed agent", "zed ai", "zed"],
    },
    BrandDef {
        id: "warp",
        label: "Warp",
        name_re: r"^(?:warp(?: ai| agent)?)$",
        domains: &["warp.dev"],
        emails: &[],
        aliases: &["warp ai", "warp agent", "warp"],
    },
    BrandDef {
        id: "continue",
        label: "Continue",
        name_re: r"^(?:continue(?:\.dev)?|continue (?:cli|ai)|continue(?:\[bot\])?)$",
        domains: &["continue.dev"],
        emails: &["noreply@continue.dev"],
        aliases: &["continue.dev", "continue cli", "continue ai"],
    },
    BrandDef {
        id: "tabnine",
        label: "Tabnine",
        name_re: r"^(?:tabnine(?: ai)?)$",
        domains: &["tabnine.com"],
        emails: &[],
        aliases: &["tabnine"],
    },
    BrandDef {
        id: "junie",
        label: "JetBrains AI / Junie",
        name_re: r"^(?:junie|jetbrains(?:[- ]ai)?(?: junie)?)$",
        domains: &[
            "jetbrains.com/junie",
            "junie.jetbrains.com",
            "jetbrains.com/ai",
        ],
        emails: &[],
        aliases: &["jetbrains ai", "jetbrains-ai", "jetbrains junie", "junie"],
    },
    BrandDef {
        id: "qodo",
        label: "Qodo / Codium",
        name_re: r"^(?:qodo(?: ai)?|codium(?: ai)?)$",
        domains: &["qodo.ai", "codium.ai"],
        emails: &[],
        aliases: &["qodo", "codium"],
    },
    BrandDef {
        id: "cody",
        label: "Sourcegraph Cody",
        name_re: r"^(?:sourcegraph cody|cody(?: ai)?)$",
        domains: &["sourcegraph.com/cody"],
        emails: &[],
        aliases: &["sourcegraph cody", "cody ai", "cody"],
    },
    BrandDef {
        id: "droid",
        label: "Factory Droid",
        name_re: r"^(?:factory droid|droid(?: ai)?)$",
        domains: &["factory.ai"],
        emails: &[],
        aliases: &["factory droid", "droid ai", "droid"],
    },
    BrandDef {
        id: "augment",
        label: "Augment Code",
        name_re: r"^(?:augment code|augmentcode|augment ai)$",
        domains: &["augmentcode.com"],
        emails: &[],
        aliases: &["augment code", "augmentcode"],
    },
    BrandDef {
        id: "amazon-q",
        label: "Amazon Q Developer",
        name_re: r"^(?:amazon q(?: developer)?|aws q(?: developer)?|codewhisperer(?: ai)?)$",
        domains: &[
            "aws.amazon.com/q",
            "amazonq.aws",
            "aws.amazon.com/codewhisperer",
        ],
        emails: &[],
        aliases: &["amazon q", "aws q", "codewhisperer"],
    },
    BrandDef {
        id: "qoder",
        label: "Qoder",
        name_re: r"^(?:qoder)$",
        domains: &["qoder.com"],
        emails: &[],
        aliases: &["qoder"],
    },
    BrandDef {
        id: "codebuddy",
        label: "CodeBuddy",
        name_re: r"^(?:codebuddy)$",
        domains: &["codebuddy.ai", "codebuddy.com"],
        emails: &[],
        aliases: &["codebuddy"],
    },
    BrandDef {
        id: "qwen",
        label: "Qwen Code",
        name_re: r"^(?:qwen code|qwen-code|qwen)$",
        domains: &["qwenlm.github.io", "qwen.ai"],
        emails: &[],
        aliases: &["qwen code", "qwen-code", "qwen"],
    },
    BrandDef {
        id: "codebuff-freebuff",
        label: "Codebuff / Freebuff",
        name_re: r"^(?:codebuff(?:[- ]team)?|freebuff(?:[- ]team| ai)?)$",
        domains: &["codebuff.com", "freebuff.com", "codebuff.ai", "freebuff.ai"],
        emails: &["noreply@codebuff.com", "noreply@freebuff.com"],
        aliases: &["codebuff-team", "codebuff", "freebuff-team", "freebuff"],
    },
    BrandDef {
        id: "xai-grok",
        label: "xAI / Grok",
        name_re: r"^(?:grok(?: code| cli)?|xai|xai grok)$",
        domains: &["x.ai", "grok.com", "grok.x.ai"],
        emails: &[],
        aliases: &["grok code", "grok cli", "grok", "xai"],
    },
    BrandDef {
        id: "moonshot-kimi",
        label: "Moonshot Kimi",
        name_re: r"^(?:kimi(?: code| cli| k[0-9][a-z0-9._-]*)?|moonshot ai|moonshot)$",
        domains: &["moonshot.cn", "kimi.moonshot.cn", "kimi.ai"],
        emails: &[],
        aliases: &["kimi cli", "kimi code", "kimi", "moonshot ai"],
    },
    BrandDef {
        id: "openhands",
        label: "OpenHands",
        name_re: r"^(?:openhands|open devin|opendevin)$",
        domains: &["all-hands.dev", "openhands.dev"],
        emails: &["openhands@all-hands.dev"],
        aliases: &["openhands", "open devin", "opendevin"],
    },
    BrandDef {
        id: "zhipu-zcode",
        label: "Z.ai / ZCode / Zhipu AI",
        name_re: r"^(?:z\.?ai|zhipu(?: ai)?|zcode|glm-\d+(?:\.\d+)*|chatglm)$",
        domains: &["z.ai", "zhipuai.cn", "bigmodel.cn", "zcode.ai"],
        emails: &[],
        aliases: &["zcode", "z.ai", "zhipu ai", "chatglm", "glm-4"],
    },
    BrandDef {
        id: "trae",
        label: "Trae",
        name_re: r"^(?:trae(?: ai| ide)?)$",
        domains: &["trae.ai", "trae.cn"],
        emails: &[],
        aliases: &["trae ai", "trae ide", "trae"],
    },
    BrandDef {
        id: "sweep",
        label: "Sweep AI",
        name_re: r"^(?:sweep(?: ai)?)$",
        domains: &["sweep.dev", "sweepai.com"],
        emails: &[],
        aliases: &["sweep ai", "sweep"],
    },
    BrandDef {
        id: "codegeex",
        label: "CodeGeeX",
        name_re: r"^(?:codegeex)$",
        domains: &["codegeex.cn", "codegeex.ai"],
        emails: &[],
        aliases: &["codegeex"],
    },
    BrandDef {
        id: "supermaven",
        label: "Supermaven",
        name_re: r"^(?:supermaven)$",
        domains: &["supermaven.com"],
        emails: &[],
        aliases: &["supermaven"],
    },
    BrandDef {
        id: "pearai",
        label: "PearAI",
        name_re: r"^(?:pearai|pear ai)$",
        domains: &["pearai.app", "trypear.ai"],
        emails: &[],
        aliases: &["pearai", "pear ai"],
    },
    BrandDef {
        id: "openclaw",
        label: "OpenClaw",
        name_re: r"^(?:openclaw|clawwork)$",
        domains: &["openclaw.ai"],
        emails: &[],
        aliases: &["openclaw", "clawwork"],
    },
    BrandDef {
        id: "bito",
        label: "Bito",
        name_re: r"^(?:bito(?: ai)?)$",
        domains: &["bito.ai"],
        emails: &[],
        aliases: &["bito ai", "bito"],
    },
    BrandDef {
        id: "phind",
        label: "Phind",
        name_re: r"^(?:phind)$",
        domains: &["phind.com"],
        emails: &[],
        aliases: &["phind"],
    },
    BrandDef {
        id: "gitkraken-ai",
        label: "GitKraken AI",
        name_re: r"^(?:gitkraken(?: ai)?)$",
        domains: &["gitkraken.com"],
        emails: &[],
        aliases: &["gitkraken ai", "gitkraken"],
    },
    BrandDef {
        id: "coderabbit",
        label: "CodeRabbit",
        name_re: r"^(?:coderabbit(?: ai)?)$",
        domains: &["coderabbit.ai"],
        emails: &[],
        aliases: &["coderabbit"],
    },
    BrandDef {
        id: "greptile",
        label: "Greptile",
        name_re: r"^(?:greptile(?: ai)?)$",
        domains: &["greptile.com"],
        emails: &[],
        aliases: &["greptile"],
    },
    BrandDef {
        id: "ellipsis",
        label: "Ellipsis",
        name_re: r"^(?:ellipsis(?: ai)?)$",
        domains: &["ellipsis.dev"],
        emails: &[],
        aliases: &["ellipsis"],
    },
    BrandDef {
        id: "sourcery",
        label: "Sourcery",
        name_re: r"^(?:sourcery(?: ai)?)$",
        domains: &["sourcery.ai"],
        emails: &[],
        aliases: &["sourcery"],
    },
    BrandDef {
        id: "goose",
        label: "Block Goose",
        name_re: r"^(?:block goose|goose(?: ai)?)$",
        domains: &["block.github.io/goose"],
        emails: &[],
        aliases: &["block goose", "goose ai", "goose"],
    },
];

struct CompiledBrand {
    def: &'static BrandDef,
    name_re: Regex,
}

const ALWAYS_TRAILER_KEYS: &[&str] = &[
    "amp-thread-id",
    "amp-thread",
    "amp-thread-url",
    "agent-logs-url",
    "replit-commit-author",
    "replit-commit-session-id",
    "entire-metadata",
    "entire-metadata-task",
    "entire-strategy",
    "entire-session",
    "entire-condensation",
    "entire-source-ref",
    "entire-checkpoint",
    "entire-agent",
];

const KNOWN_TRAILER_KEYS: &[&str] = &[
    "co-authored-by",
    "co-authored",
    "coauthored-by",
    "made-with",
    "generated-by",
    "generated-with",
    "assisted-by",
    "authored-by",
    "written-by",
    "created-with",
    "created-by",
    "powered-by",
    "built-with",
    "built-by",
    "made-by",
    "generated-using",
    "developed-by",
    "co-author",
    "coauthor",
    "assisted-with",
    "x-agent",
    "ai-agent",
    "ai-assisted",
    "agent",
    "tool",
];

const IDENTITY_ONLY_TRAILER_KEYS: &[&str] = &[
    "co-authored-by",
    "co-authored",
    "coauthored-by",
    "co-author",
    "coauthor",
];

fn re_trailer() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"(?i)^\s*[*_`]*\s*(?P<key>co-authored-by|co-authored|coauthored-by|co-author|coauthor|made-with|generated-by|generated-with|generated-using|assisted-by|assisted-with|authored-by|written-by|created-with|created-by|powered-by|built-with|built-by|made-by|developed-by|x-agent|ai-agent|ai-assisted|agent|tool|amp-thread-id|amp-thread|amp-thread-url|agent-logs-url|replit-commit-author|replit-commit-session-id|entire-metadata|entire-metadata-task|entire-strategy|entire-session|entire-condensation|entire-source-ref|entire-checkpoint|entire-agent)\s*[*_`]*\s*:\s*[*_`]*\s*(?P<value>.*)$",
        )
        .expect("valid trailer regex")
    })
}

fn re_footer() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"(?i)^(?:(?:this|the)\s+)?(?:(?:pull request|pr|commit|issue|patch|change|changes|message|content|code|docs?|output|work|agent|review|comment)\s+)?(?:was\s+|were\s+)?(?:generated|written|created|made|authored|built|powered|crafted|produced|assisted|co-authored|suggested|maintained|reviewed|developed|coded|edited|refactored|automated|optimized|scaffolded|drafted|prepared)\s+(?:with|by|using|via)\b",
        )
        .expect("valid footer regex")
    })
}

fn re_email_angle() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"<\s*([^<>\s]+@[^<>\s]+)\s*>").expect("valid email regex"))
}

fn re_special_orbis() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"(?i)^[ \t>*_-]*automated security fix(?:[ \t]+generated)?[ \t]+by[ \t]+orbis(?:[ \t]*ai)?[ \t]*security(?:[ \t]*ai)?\b",
        )
        .expect("valid orbis regex")
    })
}

fn re_special_freebuff_repo() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"(?i)generated with:\s+github\.com/[^/\s]+/[^@\s]*(?:codebuff|freebuff)[^@\s]*@[0-9a-f]+",
        )
        .expect("valid freebuff repo regex")
    })
}

fn re_ai_disclosure() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)^\s*AI[\s-]*(?:disclosure|assistance|usage|use)\s*:")
            .expect("valid disclosure regex")
    })
}

fn re_aider_prefix() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)^(\s*)aider:\s+(.+)$").expect("valid aider prefix regex"))
}

/// Maps a branch name with a known AI-agent prefix (`claude/fix`, `codex/...`) to its brand.
pub fn branch_agent(branch: &str) -> Option<BrandHit> {
    let b = branch.trim();
    let b = b.strip_prefix("refs/heads/").unwrap_or(b);
    let (first, _) = b.split_once('/')?;
    let first = first.to_ascii_lowercase();
    let (id, label) = match first.as_str() {
        "claude" => ("anthropic-claude", "Claude Code"),
        "codex" => ("openai-codex", "OpenAI Codex CLI"),
        "copilot" => ("github-copilot", "GitHub Copilot"),
        "cursor" => ("cursor", "Cursor"),
        "devin" => ("devin", "Devin (Cognition)"),
        "cline" => ("cline-roo-kilo", "Cline / Roo Code / Kilo Code"),
        "roo" | "roo-code" => ("cline-roo-kilo", "Cline / Roo Code / Kilo Code"),
        "aider" => ("aider", "Aider"),
        "gemini" => ("google-gemini", "Google Gemini / Jules / Antigravity"),
        "jules" => ("google-gemini", "Google Gemini / Jules / Antigravity"),
        "windsurf" => ("windsurf", "Windsurf / Codeium"),
        "openhands" => ("openhands", "OpenHands"),
        "swe-agent" | "swe" => ("swe-agent", "SWE-Agent"),
        "qoder" => ("qoder", "Qoder"),
        "codebuddy" => ("codebuddy", "CodeBuddy"),
        "droid" => ("droid", "Factory Droid"),
        "goose" => ("goose", "Goose"),
        "grok" => ("xai-grok", "xAI / Grok"),
        "opencode" => ("opencode", "OpenCode"),
        "replit" => ("replit", "Replit"),
        "kiro" => ("kiro", "Kiro"),
        _ => return None,
    };
    Some(BrandHit {
        id: id.to_string(),
        label: label.to_string(),
    })
}

pub fn is_horizontal_rule(line: &str) -> bool {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"^(?:-{3,}|\*{3,}|_{3,})$").expect("valid hr regex"));
    re.is_match(line.trim())
}

pub fn strip_decoration(line: &str) -> String {
    let mut s = line.trim().to_string();
    loop {
        let before = s.clone();
        s = s.trim().to_string();
        for p in [
            ">",
            "**",
            "__",
            "*",
            "_",
            "~~",
            "`",
            "<sub>",
            "<sup>",
            "<p>",
            "<div>",
            "<em>",
            "<strong>",
            "<details>",
            "<summary>",
            "<span>",
            "<small>",
            "<i>",
            "<b>",
        ] {
            if let Some(r) = s.strip_prefix(p) {
                s = r.trim_start().to_string();
            }
        }
        for p in [
            "**",
            "__",
            "*",
            "_",
            "~~",
            "`",
            "</sub>",
            "</sup>",
            "</p>",
            "</div>",
            "</em>",
            "</strong>",
            "</details>",
            "</summary>",
            "</span>",
            "</small>",
            "</i>",
            "</b>",
        ] {
            if let Some(r) = s.strip_suffix(p) {
                s = r.trim_end().to_string();
            }
        }
        s = s
            .trim_start_matches(|c: char| !c.is_alphanumeric() && c != '[' && c != '(')
            .to_string();
        s = s
            .trim_end_matches(|c: char| !c.is_alphanumeric() && c != ')' && c != ']')
            .to_string();
        if s == before {
            break;
        }
    }
    s
}

fn contains_bounded(haystack_lower: &str, needle_lower: &str) -> bool {
    if needle_lower.is_empty() {
        return false;
    }
    let hb = haystack_lower.as_bytes();
    let nb = needle_lower.as_bytes();
    let mut start = 0usize;
    while start < haystack_lower.len() {
        let Some(pos) = haystack_lower[start..].find(needle_lower) else {
            return false;
        };
        let idx = start + pos;
        let before_ok = if idx == 0 {
            true
        } else {
            let c = hb[idx - 1] as char;
            !(c.is_ascii_alphanumeric() || c == '_' || c == '-')
        };
        let end = idx + nb.len();
        let after_ok = if end >= hb.len() {
            true
        } else {
            let c = hb[end] as char;
            !(c.is_ascii_alphanumeric() || c == '_' || c == '-')
        };
        if before_ok && after_ok {
            return true;
        }
        let step = haystack_lower[idx..]
            .chars()
            .next()
            .map(|c| c.len_utf8())
            .unwrap_or(1);
        start = idx + step.max(1);
    }
    false
}

fn noreply_local_brand(local: &str) -> Option<&'static str> {
    for (token, id) in [
        ("copilot", "github-copilot"),
        ("claude", "anthropic-claude"),
        ("codex", "openai-codex"),
        ("cursor", "cursor"),
        ("devin", "devin"),
        ("aider", "aider"),
        ("gemini", "google-gemini"),
        ("jules", "google-gemini"),
        ("opencode", "opencode"),
        ("cline", "cline-roo-kilo"),
        ("windsurf", "windsurf-codeium"),
        ("coderabbit", "coderabbit"),
        ("greptile", "greptile"),
        ("ellipsis", "ellipsis"),
        ("sourcery", "sourcery"),
        ("amazon-q", "amazon-q"),
        ("continue", "continue"),
        ("jetbrains-ai", "junie"),
        ("codium", "qodo"),
        ("cody", "cody"),
        ("codebuff", "codebuff-freebuff"),
        ("freebuff", "codebuff-freebuff"),
        ("kimi", "moonshot-kimi"),
        ("grok", "xai-grok"),
    ] {
        if local.contains(token) {
            return Some(id);
        }
    }
    if local == "amp" || local.starts_with("amp-") || local.starts_with("amp+") {
        return Some("amp");
    }
    None
}

fn email_matches_brand(email_lower: &str, brand: &BrandDef) -> bool {
    if brand
        .emails
        .iter()
        .any(|e| e.eq_ignore_ascii_case(email_lower))
    {
        return true;
    }
    let Some((local, domain)) = email_lower.split_once('@') else {
        return false;
    };
    for d in brand.domains {
        if d.contains('/') {
            continue;
        }
        if domain == *d || domain.ends_with(&format!(".{}", d)) {
            return true;
        }
    }
    if domain == "users.noreply.github.com" || domain.ends_with(".users.noreply.github.com") {
        if let Some(id) = noreply_local_brand(local) {
            return id == brand.id;
        }
    }
    false
}

fn clean_identity_name(name: &str) -> String {
    let mut s = name.trim().to_string();
    // `[Name](url)` markdown link -> take link text
    if s.starts_with('[') {
        if let Some(end) = s.find(']') {
            s = s[1..end].trim().to_string();
        }
    }
    s = strip_decoration(&s);
    s = s.trim_matches('"').trim_matches('\'').to_string();
    s
}

pub struct Matcher {
    brands: Vec<CompiledBrand>,
    extra_brands: Vec<(String, String)>, // lower, original
    extra_domains: Vec<(String, String)>,
    extra_patterns: Vec<Regex>,
    ignore_patterns: Vec<Regex>,
    ac: Option<AhoCorasick>,
    aggressive: bool,
}

impl Matcher {
    pub fn new(cfg: &Config) -> Result<Self> {
        let mut brands = Vec::with_capacity(BRANDS.len());
        for def in BRANDS {
            let name_re = RegexBuilder::new(def.name_re)
                .case_insensitive(true)
                .build()
                .map_err(|e| anyhow!("bad builtin brand regex for {}: {}", def.id, e))?;
            brands.push(CompiledBrand { def, name_re });
        }

        let extra_brands: Vec<(String, String)> = cfg
            .extra_brands
            .iter()
            .filter(|s| !s.trim().is_empty())
            .map(|s| (s.trim().to_lowercase(), s.trim().to_string()))
            .collect();
        let extra_domains: Vec<(String, String)> = cfg
            .extra_domains
            .iter()
            .filter(|s| !s.trim().is_empty())
            .map(|s| (s.trim().to_lowercase(), s.trim().to_string()))
            .collect();

        let mut extra_patterns = Vec::new();
        for (i, p) in cfg.extra_patterns.iter().enumerate() {
            extra_patterns.push(
                Regex::new(p).map_err(|e| anyhow!("bad extra_patterns[{}] regex: {}", i, e))?,
            );
        }
        let mut ignore_patterns = Vec::new();
        for (i, p) in cfg.ignore_patterns.iter().enumerate() {
            ignore_patterns.push(
                Regex::new(p).map_err(|e| anyhow!("bad ignore_patterns[{}] regex: {}", i, e))?,
            );
        }

        let mut needles: Vec<String> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        let mut add = |s: &str| {
            let l = s.to_lowercase();
            if !l.trim().is_empty() && seen.insert(l.clone()) {
                needles.push(l);
            }
        };
        for def in BRANDS {
            for a in def.aliases {
                add(a);
            }
            for d in def.domains {
                add(d);
            }
            for e in def.emails {
                add(e);
            }
        }
        for k in ALWAYS_TRAILER_KEYS {
            add(k);
        }
        for k in [
            "orbis",
            "automated security fix",
            "ai disclosure",
            "ai-disclosure",
        ] {
            add(k);
        }
        for (l, _) in &extra_brands {
            add(l);
        }
        for (l, _) in &extra_domains {
            add(l);
        }
        let ac = AhoCorasickBuilder::new()
            .ascii_case_insensitive(true)
            .build(&needles)
            .ok();

        Ok(Self {
            brands,
            extra_brands,
            extra_domains,
            extra_patterns,
            ignore_patterns,
            ac,
            aggressive: cfg.is_aggressive(),
        })
    }

    pub fn is_aggressive(&self) -> bool {
        self.aggressive
    }

    pub fn might_match(&self, text: &str) -> bool {
        if !self.extra_patterns.is_empty() {
            return true;
        }
        match &self.ac {
            Some(ac) => ac.is_match(text),
            None => true,
        }
    }

    fn brand_hit(&self, def: &BrandDef) -> BrandHit {
        BrandHit {
            id: def.id.to_string(),
            label: def.label.to_string(),
        }
    }

    fn extra_brand_hit(&self, original: &str) -> BrandHit {
        BrandHit {
            id: "custom".to_string(),
            label: original.to_string(),
        }
    }

    fn email_brand(&self, email_lower: &str) -> Option<BrandHit> {
        for b in &self.brands {
            if email_matches_brand(email_lower, b.def) {
                return Some(self.brand_hit(b.def));
            }
        }
        for (d, orig) in &self.extra_domains {
            if email_lower.ends_with(&format!("@{}", d))
                || email_lower
                    .split_once('@')
                    .map(|(_, dom)| dom == d || dom.ends_with(&format!(".{}", d)))
                    .unwrap_or(false)
            {
                return Some(self.extra_brand_hit(orig));
            }
        }
        None
    }

    fn name_brand(&self, candidate: &str) -> Option<BrandHit> {
        let c = candidate.trim();
        if c.is_empty() {
            return None;
        }
        for b in &self.brands {
            if b.name_re.is_match(c) {
                return Some(self.brand_hit(b.def));
            }
        }
        let lower = c.to_lowercase();
        for (eb, orig) in &self.extra_brands {
            if lower == *eb || contains_bounded(&lower, eb) {
                return Some(self.extra_brand_hit(orig));
            }
        }
        None
    }

    /// Domain/email/URL mentions only. Does not match bare vendor words in prose.
    fn domain_or_email_mention(&self, text: &str) -> Option<BrandHit> {
        let lower = text.to_lowercase();
        for b in &self.brands {
            for e in b.def.emails {
                if contains_bounded(&lower, &e.to_lowercase()) {
                    return Some(self.brand_hit(b.def));
                }
            }
        }
        for b in &self.brands {
            for d in b.def.domains {
                if contains_bounded(&lower, d) {
                    return Some(self.brand_hit(b.def));
                }
            }
        }
        for (d, orig) in &self.extra_domains {
            if contains_bounded(&lower, d) {
                return Some(self.extra_brand_hit(orig));
            }
        }
        None
    }

    pub fn brand_mentioned_in_text(&self, text: &str) -> Option<BrandHit> {
        let lower = text.to_lowercase();
        // Exact emails first
        for b in &self.brands {
            for e in b.def.emails {
                if contains_bounded(&lower, &e.to_lowercase()) {
                    return Some(self.brand_hit(b.def));
                }
            }
        }
        for b in &self.brands {
            for d in b.def.domains {
                if contains_bounded(&lower, d) {
                    return Some(self.brand_hit(b.def));
                }
            }
        }
        for b in &self.brands {
            for a in b.def.aliases {
                if contains_bounded(&lower, &a.to_lowercase()) {
                    return Some(self.brand_hit(b.def));
                }
            }
        }
        for (d, orig) in &self.extra_domains {
            if contains_bounded(&lower, d) {
                return Some(self.extra_brand_hit(orig));
            }
        }
        for (eb, orig) in &self.extra_brands {
            if contains_bounded(&lower, eb) {
                return Some(self.extra_brand_hit(orig));
            }
        }
        None
    }

    pub fn identify_agent_in_value(&self, value: &str) -> Option<BrandHit> {
        let raw = value.trim();
        if raw.is_empty() {
            return None;
        }
        let lower = raw.to_lowercase();

        let (name_part, email_opt) = if let Some(cap) = re_email_angle().captures(raw) {
            let email = cap.get(1).map(|m| m.as_str().to_lowercase());
            let idx = cap.get(0).map(|m| m.start()).unwrap_or(0);
            (raw[..idx].trim().to_string(), email)
        } else if raw.contains('@') && !raw.contains(char::is_whitespace) {
            (String::new(), Some(lower.clone()))
        } else {
            (raw.to_string(), None)
        };

        if let Some(email) = &email_opt {
            if let Some(hit) = self.email_brand(email) {
                return Some(hit);
            }
        }

        // Any known vendor URL/domain or email in the value.
        if let Some(hit) = self.domain_or_email_mention(raw) {
            return Some(hit);
        }

        let candidate = clean_identity_name(&name_part);
        if let Some(hit) = self.name_brand(&candidate) {
            return Some(hit);
        }
        // Some trailers put a full phrase such as "Generated with Cursor" in the value.
        let stripped = strip_decoration(raw);
        if let Some(hit) = self.name_brand(&stripped) {
            return Some(hit);
        }
        None
    }

    pub fn classify_line(&self, line: &str, aggressive_override: bool) -> Option<Finding> {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            return None;
        }
        for re in &self.ignore_patterns {
            if re.is_match(trimmed) {
                return None;
            }
        }

        // Single-line HTML comment: inspect its interior.
        if trimmed.starts_with("<!--") && trimmed.ends_with("-->") && trimmed.len() >= 7 {
            let inner = trimmed[4..trimmed.len() - 4].trim();
            if !inner.is_empty() {
                if let Some(mut f) = self.classify_inner(inner, aggressive_override) {
                    f.rule = format!("html-comment:{}", f.rule);
                    return Some(f);
                }
            }
        }

        self.classify_inner(trimmed, aggressive_override)
    }

    fn classify_inner(&self, trimmed: &str, aggressive_override: bool) -> Option<Finding> {
        let decorated = strip_decoration(trimmed);

        for candidate in [trimmed, decorated.as_str()] {
            if let Some(cap) = re_trailer().captures(candidate) {
                let key = cap
                    .name("key")
                    .map(|m| m.as_str().to_lowercase())
                    .unwrap_or_default();
                let value = cap.name("value").map(|m| m.as_str()).unwrap_or("");
                let value_trim = value.trim();
                let value_clean = strip_decoration(value);

                if ALWAYS_TRAILER_KEYS.contains(&key.as_str()) {
                    let hit = self
                        .identify_agent_in_value(value_trim)
                        .or_else(|| self.domain_or_email_mention(value_trim));
                    let fallback = if key.starts_with("replit") {
                        "Replit"
                    } else if key.starts_with("entire") {
                        "Entire"
                    } else {
                        "AI agent"
                    };
                    return Some(Finding {
                        rule: format!("trailer:{key}"),
                        brand: hit.map(|h| h.label).unwrap_or_else(|| fallback.to_string()),
                    });
                }
                if KNOWN_TRAILER_KEYS.contains(&key.as_str()) {
                    let hit = if IDENTITY_ONLY_TRAILER_KEYS.contains(&key.as_str()) {
                        self.identify_agent_in_value(value_trim)
                    } else {
                        self.identify_agent_in_value(value_trim)
                            .or_else(|| self.brand_mentioned_in_text(&value_clean))
                    };
                    if let Some(hit) = hit {
                        return Some(Finding {
                            rule: format!("trailer:{key}"),
                            brand: hit.label,
                        });
                    }
                }
            }
        }

        if !decorated.is_empty() && re_footer().is_match(&decorated) {
            if let Some(hit) = self.brand_mentioned_in_text(trimmed) {
                return Some(Finding {
                    rule: "footer".to_string(),
                    brand: hit.label,
                });
            }
        }
        if re_special_orbis().is_match(trimmed) {
            return Some(Finding {
                rule: "footer:orbisai".to_string(),
                brand: "OrbisAI Security".to_string(),
            });
        }
        if re_special_freebuff_repo().is_match(trimmed) {
            return Some(Finding {
                rule: "footer:freebuff-repo".to_string(),
                brand: "Codebuff / Freebuff".to_string(),
            });
        }
        if re_ai_disclosure().is_match(trimmed) {
            if let Some(hit) = self.brand_mentioned_in_text(trimmed) {
                return Some(Finding {
                    rule: "ai-disclosure".to_string(),
                    brand: hit.label,
                });
            }
        }

        for (i, re) in self.extra_patterns.iter().enumerate() {
            if re.is_match(trimmed) || re.is_match(&decorated) {
                let hit = self.brand_mentioned_in_text(trimmed);
                return Some(Finding {
                    rule: format!("custom:{}", i),
                    brand: hit.map(|h| h.label).unwrap_or_else(|| "custom".to_string()),
                });
            }
        }

        if aggressive_override || self.aggressive {
            if let Some(hit) = self.brand_mentioned_in_text(trimmed) {
                return Some(Finding {
                    rule: "brand".to_string(),
                    brand: hit.label,
                });
            }
        }
        None
    }

    /// Matches a commit author/committer identity without flagging ordinary humans.
    /// Requires known agent email evidence, or a `[bot]` name that matches an agent.
    pub fn identity_agent(&self, name: &str, email: &str) -> Option<BrandHit> {
        let email_l = email.trim().to_lowercase();
        if !email_l.is_empty() {
            if let Some(hit) = self.email_brand(&email_l) {
                return Some(hit);
            }
        }
        if name.to_lowercase().contains("[bot]") {
            if let Some(hit) = self.name_brand(name.trim()) {
                return Some(hit);
            }
        }
        None
    }

    /// Rewrites known commit-message prefixes (currently Aider's `aider: `).
    pub fn rewrite_line_prefix(&self, line: &str) -> Option<(String, Finding)> {
        let cap = re_aider_prefix().captures(line)?;
        let indent = cap.get(1).map(|m| m.as_str()).unwrap_or("");
        let rest = cap.get(2).map(|m| m.as_str()).unwrap_or("");
        Some((
            format!("{indent}{rest}"),
            Finding {
                rule: "prefix:aider".to_string(),
                brand: "Aider".to_string(),
            },
        ))
    }

    pub fn brand_names(&self) -> Vec<&'static str> {
        self.brands.iter().map(|b| b.def.label).collect()
    }

    pub fn rule_summary(&self) -> Vec<(&'static str, &'static str)> {
        self.brands
            .iter()
            .map(|b| (b.def.id, b.def.label))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn matcher() -> Matcher {
        Matcher::new(&Config::default()).unwrap()
    }

    #[test]
    fn matches_known_trailers() {
        let m = matcher();
        for (line, brand) in [
            ("Co-Authored-By: Claude Opus 4.5 <noreply@anthropic.com>", "Anthropic / Claude"),
            ("Co-authored-by: Claude <noreply@anthropic.com>", "Anthropic / Claude"),
            ("Co-authored-by: Codex <noreply@openai.com>", "OpenAI / Codex"),
            ("Co-authored-by: Copilot <175728472+Copilot@users.noreply.github.com>", "GitHub Copilot"),
            ("Co-authored-by: Cursor Agent <cursoragent@cursor.com>", "Cursor"),
            ("Made-with: Cursor", "Cursor"),
            ("Co-authored-by: Amp <amp@ampcode.com>", "Amp (Sourcegraph)"),
            ("Amp-Thread-ID: https://ampcode.com/threads/T-abc", "Amp (Sourcegraph)"),
            ("Agent-Logs-Url: https://github.com/o/r/actions/runs/1", "AI agent"),
            ("Co-authored-by: aider (claude-opus-4-5) <aider@aider.chat>", "Aider"),
            ("Co-authored-by: Devin AI <devin-ai-integration[bot]@users.noreply.github.com>", "Devin (Cognition)"),
            ("Co-Authored-By: Codebuff <noreply@codebuff.com>", "Codebuff / Freebuff"),
            ("Co-authored-by: Codebuff <noreply@codebuff.com>", "Codebuff / Freebuff"),
            ("Co-authored-by: google-labs-jules[bot] <google-labs-jules[bot]@users.noreply.github.com>", "Google Gemini / Jules / Antigravity"),
            ("Co-Authored-By: Cline <noreply@cline.bot>", "Cline / Roo Code / Kilo Code"),
            ("Co-authored-by: Grok <noreply@grok.com>", "xAI / Grok"),
            ("Co-authored-by: Copilot <copilot@github.com>", "GitHub Copilot"),
            ("Co-authored-by: google-labs-jules[bot] <google-labs-jules[bot]@users.noreply.github.com>", "Google Gemini / Jules / Antigravity"),
            ("Co-authored-by: Cline <noreply@cline.bot>", "Cline / Roo Code / Kilo Code"),
            ("Co-authored-by: Continue <noreply@continue.dev>", "Continue"),
            ("Replit-Commit-Author: Agent", "Replit"),
            ("Entire-Metadata: abc", "Entire"),
            ("Co-authored-by: JetBrains AI <jetbrains-ai[bot]@users.noreply.github.com>", "JetBrains AI / Junie"),
        ] {
            let f = m.classify_line(line, false).unwrap_or_else(|| panic!("not matched: {line}"));
            assert_eq!(f.brand, brand, "line: {line}");
        }
    }

    #[test]
    fn preserves_human_trailers() {
        let m = matcher();
        for line in [
            "Co-authored-by: Jane Doe <jane@example.com>",
            "Signed-off-by: Jane Doe <jane@example.com>",
            "Co-authored-by: Claude Dupont <claude.dupont@gmail.com>",
            "Co-authored-by: Alice <alice@google.com>",
            "Reviewed-by: Bob <bob@example.com>",
            "Fix Claude API client retry",
            "Update cursor position handling",
        ] {
            assert!(
                m.classify_line(line, false).is_none(),
                "should preserve: {line}"
            );
        }
    }

    #[test]
    fn matches_footer_lines() {
        let m = matcher();
        for line in [
            "🤖 Generated with [Claude Code](https://claude.com/claude-code)",
            "Generated with [Codex](https://openai.com/codex/).",
            "Generated with Codex.",
            "Made with Cursor",
            "*Made with [Cursor](https://cursor.com)*",
            "This PR was generated with [Claude Code](https://claude.com/claude-code)",
            "Built with ❤️ using Claude Code",
            "<sub>Generated by Devin</sub>",
            "> 🤖 Generated with Claude Code",
            "🤖 Generated with Codebuff",
            "Generated with Freebuff",
            "Generated with [Jules](https://jules.google.com)",
            "Generated by Antigravity-Manager",
            "Generated with Devin",
            "Automated security fix generated by OrbisAI Security",
            "Generated with: github.com/o/some-codebuff-repo@abc1234",
            "AI disclosure: Claude",
        ] {
            assert!(
                m.classify_line(line, false).is_some(),
                "should match: {line}"
            );
        }
    }

    #[test]
    fn detects_known_bot_identities() {
        let m = matcher();
        assert_eq!(
            m.identity_agent(
                "devin-ai-integration[bot]",
                "158243242+devin-ai-integration[bot]@users.noreply.github.com"
            )
            .unwrap()
            .label,
            "Devin (Cognition)"
        );
        assert_eq!(
            m.identity_agent(
                "copilot-swe-agent[bot]",
                "copilot-swe-agent[bot]@users.noreply.github.com"
            )
            .unwrap()
            .label,
            "GitHub Copilot"
        );
        assert!(m
            .identity_agent("Devin Smith", "devin@example.com")
            .is_none());
        assert!(m
            .identity_agent("Claude Dupont", "claude.dupont@gmail.com")
            .is_none());
        assert!(m.identity_agent("Test", "test@example.com").is_none());
    }

    #[test]
    fn detects_branch_agent_prefixes() {
        assert_eq!(branch_agent("claude/fix-bug").unwrap().label, "Claude Code");
        assert_eq!(
            branch_agent("refs/heads/codex/feature").unwrap().label,
            "OpenAI Codex CLI"
        );
        assert!(branch_agent("feature/fix-parser").is_none());
        assert!(branch_agent("claude").is_none());
    }

    #[test]
    fn rewrites_aider_prefix() {
        let m = matcher();
        let (line, f) = m.rewrite_line_prefix("aider: fix parser").unwrap();
        assert_eq!(line, "fix parser");
        assert_eq!(f.brand, "Aider");
        assert!(m.rewrite_line_prefix("Fix parser").is_none());
    }

    #[test]
    fn preserves_prose_mentioning_footer_words() {
        let m = matcher();
        for line in [
            "Add support for Generated with Claude Code patterns",
            "Document how Made with Cursor footers are stripped",
            "Fix Claude API client retry",
        ] {
            assert!(
                m.classify_line(line, false).is_none(),
                "should preserve: {line}"
            );
        }
    }

    #[test]
    fn aggressive_mode_matches_brand_words() {
        let m = matcher();
        assert!(m.classify_line("Mention Claude in docs", false).is_none());
        assert!(m.classify_line("Mention Claude in docs", true).is_some());
    }
}
