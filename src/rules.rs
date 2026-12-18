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
        name_re: r"^(?:claude(?: code| agent sdk)?(?: (?:opus|sonnet|haiku|instant|fable|mythos)(?:[ -]?[0-9][a-z0-9._-]*)?)?(?: [0-9][a-z0-9._-]*(?: (?:opus|sonnet|haiku|instant|fable|mythos))?)?(?: \([^)]*\))?|(?:opus|sonnet|haiku|fable|mythos)(?:[ -]?[0-9][a-z0-9._-]*)?|anthropic(?:[- ]code[- ]agent)?(?:\[bot\])?|claude(?:\[bot\])?)$",
        domains: &[
            "anthropic.com",
            "claude.com",
            "claude.ai",
            "claude.com/claude-code",
            "claude.ai/code",
        ],
        emails: &[
            "noreply@anthropic.com",
            "claude@anthropic.com",
            "noreply@claude.com",
            "claude-bot@bun.sh",
            "claude[bot]@users.noreply.github.com",
            "anthropic-code-agent[bot]@users.noreply.github.com",
        ],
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
        name_re: r"^(?:codex(?: (?:cli|cloud))?(?:\[bot\])?(?: \([^)]*\))?|openai codex|openai(?: code(?: agent)?)?|openai-code-agent\[bot\]|chatgpt(?: codex)?|chatgpt-codex-connector\[bot\]|gpt[- .]?[0-9][a-z0-9._-]*(?: codex)?|codex\[bot\])$",
        domains: &["openai.com", "chatgpt.com", "openai.com/codex"],
        emails: &[
            "noreply@openai.com",
            "codex@openai.com",
            "chatgpt-codex-connector[bot]@users.noreply.github.com",
            "openai-code-agent[bot]@users.noreply.github.com",
            "242516109+codex@users.noreply.github.com",
        ],
        aliases: &[
            "openai codex",
            "codex",
            "openai",
            "chatgpt",
            "gpt-4",
            "gpt-4o",
            "gpt-5",
        ],
    },
    BrandDef {
        id: "github-copilot",
        label: "GitHub Copilot",
        name_re: r"^(?:github copilot(?: cli)?|copilot(?: cli| autofix| rework)?(?:\[bot\])?|copilot-swe-agent\[bot\]|copilot-pull-request-reviewer\[bot\])$",
        domains: &[
            "copilot.github.com",
            "githubcopilot.com",
            "github.com/features/copilot",
            "github.com/copilot",
        ],
        emails: &[
            "175728472+copilot@users.noreply.github.com",
            "copilot@users.noreply.github.com",
            "copilot@github.com",
            "copilot-rework@github.com",
            "copilot-swe-agent[bot]@users.noreply.github.com",
            "198982749+copilot@users.noreply.github.com",
            "223556219+copilot@users.noreply.github.com",
        ],
        aliases: &["github copilot", "copilot", "copilot autofix"],
    },
    BrandDef {
        id: "cursor",
        label: "Cursor",
        name_re: r"^(?:cursor(?: agent| ai)?|anysphere)$",
        domains: &["cursor.com", "cursor.sh"],
        emails: &[
            "cursoragent@cursor.com",
            "ai@cursor.sh",
            "cursor@cursor.sh",
            "sos@cursor.sh",
        ],
        aliases: &[
            "cursor agent",
            "cursor ai",
            "cursor",
            "cursor bugbot",
            "bugbot",
        ],
    },
    BrandDef {
        id: "amp",
        label: "Amp (Sourcegraph)",
        name_re: r"^(?:amp(?: agent)?|sourcegraph amp|ampcode)$",
        domains: &["ampcode.com", "sourcegraph.com/amp"],
        emails: &["amp@ampcode.com", "amp@sourcegraph.com"],
        aliases: &["ampcode", "amp agent", "sourcegraph amp", "amp"],
    },
    BrandDef {
        id: "aider",
        label: "Aider",
        name_re: r"^(?:aider(?: \([^)]*\))?|aider ai)$",
        domains: &["aider.chat", "aider.dev"],
        emails: &[
            "aider@aider.chat",
            "noreply@aider.chat",
            "aider@aider.dev",
            "noreply@aider.dev",
        ],
        aliases: &["aider"],
    },
    BrandDef {
        id: "google-gemini",
        label: "Google Gemini / Jules / Antigravity",
        name_re: r"^(?:gemini(?: cli| code assist)?(?: [0-9][a-z0-9._-]*)?(?: \([^)]*\))?|google gemini(?: cli)?|antigravity(?:[- ](?:cli|manager))?|google antigravity|(?:google[- ]labs[- ]jules|labs-code-app|jules-agent|jules)(?:\[bot\])?|google jules|jules(?: ai)?)$",
        domains: &[
            "gemini.google.com",
            "geminicli.com",
            "jules.google.com",
            "jules.google",
            "antigravity.google",
            "antigravity.google.com",
        ],
        emails: &[
            "gemini@google.com",
            "gemini-code-assist@google.com",
            "gemini-cli-agent@google.com",
            "jules@google.com",
            "176961590+gemini-code-assist[bot]@users.noreply.github.com",
            "161369871+labs-code-app[bot]@users.noreply.github.com",
        ],
        aliases: &[
            "gemini cli",
            "gemini code assist",
            "google gemini",
            "gemini",
            "antigravity-manager",
            "antigravity manager",
            "antigravity",
            "google-labs-jules",
            "labs-code-app",
            "jules agent",
            "google labs jules",
            "google jules",
            "jules",
        ],
    },
    BrandDef {
        id: "devin",
        label: "Devin (Cognition)",
        name_re: r"^(?:devin(?: ai)?(?:\[bot\])?|cognition devin|devin-ai(?:-integration)?\[bot\])$",
        domains: &["devin.ai", "devin.com"],
        emails: &[
            "devin-ai-integration[bot]@users.noreply.github.com",
            "devin@cognition.ai",
            "devin@cognition-labs.com",
        ],
        aliases: &["devin ai", "devin"],
    },
    BrandDef {
        id: "windsurf-codeium",
        label: "Windsurf / Codeium",
        name_re: r"^(?:windsurf(?: ai| cascade)?|codeium(?: ai)?)$",
        domains: &["windsurf.com", "codeium.com", "windsurf.ai"],
        emails: &["noreply@windsurf.com", "windsurf@codeium.com"],
        aliases: &["windsurf", "codeium"],
    },
    BrandDef {
        id: "cline-roo-kilo",
        label: "Cline / Roo Code / Kilo Code",
        name_re: r"^(?:cline(?: ai)?(?:\[bot\])?|roo(?:-?code)?(?:\[bot\])?|kiloconnect\[bot\]|kilocode\[bot\]|kilo(?:-?code)?(?: ai)?(?:\[bot\])?|roomote\[bot\])$",
        domains: &[
            "cline.bot",
            "cline.ai",
            "roocode.com",
            "roomote.dev",
            "kilocode.ai",
            "kilo.ai",
        ],
        emails: &[
            "cline@cline.bot",
            "cline@cline.ai",
            "roomote@roocode.com",
            "roomote@roomote.dev",
        ],
        aliases: &[
            "cline",
            "roo code",
            "roo-code",
            "kilo code",
            "kilocode",
            "kiloconnect",
            "roomote",
        ],
    },
    BrandDef {
        id: "opencode",
        label: "OpenCode",
        name_re: r"^(?:opencode(?: agent)?(?:\[bot\])?|open code|opencode ai)$",
        domains: &["opencode.ai", "opencode.dev"],
        emails: &["noreply@opencode.ai"],
        aliases: &["opencode", "open code"],
    },
    BrandDef {
        id: "replit",
        label: "Replit",
        name_re: r"^(?:replit(?: agent)?|replit ai)$",
        domains: &["replit.com", "replit.dev"],
        emails: &["agent@replit.com"],
        aliases: &["replit agent", "replit"],
    },
    BrandDef {
        id: "lovable",
        label: "Lovable",
        name_re: r"^(?:lovable(?: dev| ai)?(?:\[bot\])?|gpt-engineer-app\[bot\]|gpt[- ]engineer(?: app)?)$",
        domains: &["lovable.dev", "lovable.app"],
        emails: &[],
        aliases: &["lovable", "gpt engineer", "gpt-engineer-app"],
    },
    BrandDef {
        id: "bolt",
        label: "Bolt",
        name_re: r"^(?:bolt(?:\.new)?|bolt ai|stackblitz bolt)$",
        domains: &["bolt.new"],
        emails: &["bolt@stackblitz.com"],
        aliases: &["bolt.new", "stackblitz bolt", "bolt ai", "bolt"],
    },
    BrandDef {
        id: "v0",
        label: "v0 (Vercel)",
        name_re: r"^(?:v0|v0 dev|vercel v0)$",
        domains: &["v0.dev", "v0.app"],
        emails: &["v0@vercel.com"],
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
        name_re: r"^(?:warp(?: ai| agent)?(?:\[bot\])?|oz(?: agent)?|oz-by-warp\[bot\])$",
        domains: &["warp.dev"],
        emails: &[
            "agent@warp.dev",
            "oz-agent@warp.dev",
            "243557089+oz-by-warp[bot]@users.noreply.github.com",
        ],
        aliases: &["warp ai", "warp agent", "warp", "oz agent", "oz-by-warp"],
    },
    BrandDef {
        id: "continue",
        label: "Continue",
        name_re: r"^(?:continue(?:\.dev)?|continue (?:cli|ai)|continue(?:\[bot\])?)$",
        domains: &["continue.dev"],
        emails: &["noreply@continue.dev", "continue@continue.dev"],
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
        emails: &["junie@jetbrains.com"],
        aliases: &[
            "jetbrains ai",
            "jetbrains-ai",
            "jetbrains junie",
            "junie",
            "junie-agent",
            "jetbrains-junie",
        ],
    },
    BrandDef {
        id: "qodo",
        label: "Qodo / Codium",
        name_re: r"^(?:qodo(?: ai)?|codium(?: ai)?)$",
        domains: &["qodo.ai", "codium.ai"],
        emails: &["qodo@qodo.ai"],
        aliases: &["qodo", "codium", "codiumai", "pr-agent", "pr agent"],
    },
    BrandDef {
        id: "cody",
        label: "Sourcegraph Cody",
        name_re: r"^(?:sourcegraph cody|cody(?: ai)?)$",
        domains: &["sourcegraph.com/cody", "sourcegraph.com"],
        emails: &["cody@sourcegraph.com", "cody-agent@sourcegraph.com"],
        aliases: &["sourcegraph cody", "cody ai", "cody"],
    },
    BrandDef {
        id: "droid",
        label: "Factory Droid",
        name_re: r"^(?:factory droid(?:\[bot\])?|factory-droid\[bot\]|droid(?: ai)?)$",
        domains: &["factory.ai"],
        emails: &[],
        aliases: &["factory droid", "factory-droid", "droid ai", "droid"],
    },
    BrandDef {
        id: "augment",
        label: "Augment Code",
        name_re: r"^(?:augment code|augmentcode|augment ai)$",
        domains: &["augmentcode.com"],
        emails: &[
            "augment-code[bot]@users.noreply.github.com",
            "augment[bot]@users.noreply.github.com",
        ],
        aliases: &["augment code", "augmentcode", "augment"],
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
        aliases: &["amazon q", "aws q", "codewhisperer", "amazonq"],
    },
    BrandDef {
        id: "qoder",
        label: "Qoder",
        name_re: r"^(?:qoder(?: ai)?(?:\[bot\])?|qoderai\[bot\])$",
        domains: &["qoder.com"],
        emails: &[
            "qoder_ai@qoder.com",
            "qoderai[bot]@users.noreply.github.com",
        ],
        aliases: &["qoder", "qoderai"],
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
        name_re: r"^(?:qwen(?: code)?(?:\[bot\])?|qwen-code|qwen-coder)$",
        domains: &[
            "qwenlm.github.io",
            "qwen.ai",
            "alibabacloud.com",
            "craft.do",
        ],
        emails: &["qwen-coder@alibabacloud.com", "agents-noreply@craft.do"],
        aliases: &["qwen code", "qwen-code", "qwen-coder", "qwen"],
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
        name_re: r"^(?:grok(?: code(?: fast)?| cli| build)?(?:\[bot\])?|xai|xai grok)$",
        domains: &["x.ai", "grok.com", "grok.x.ai"],
        emails: &["grok@x.ai"],
        aliases: &[
            "grok code",
            "grok code fast",
            "grok cli",
            "grok build",
            "grok",
            "xai",
        ],
    },
    BrandDef {
        id: "moonshot-kimi",
        label: "Moonshot Kimi",
        name_re: r"^(?:kimi(?: code| cli| k[0-9][a-z0-9._-]*)?|moonshot ai|moonshot)$",
        domains: &["moonshot.cn", "moonshot.ai", "kimi.moonshot.cn", "kimi.ai"],
        emails: &[],
        aliases: &["kimi cli", "kimi code", "kimi", "moonshot ai"],
    },
    BrandDef {
        id: "openhands",
        label: "OpenHands",
        name_re: r"^(?:openhands(?: ai|-agent)?(?:\[bot\])?|open devin|opendevin(?:\[bot\])?)$",
        domains: &["all-hands.dev", "openhands.dev"],
        emails: &["openhands@all-hands.dev"],
        aliases: &[
            "openhands",
            "openhands-ai",
            "openhands-agent",
            "open devin",
            "opendevin",
        ],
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
        name_re: r"^(?:trae(?: ai| ide|-agent)?(?:\[bot\])?|trae-ai\[bot\])$",
        domains: &["trae.ai", "trae.cn"],
        emails: &[],
        aliases: &["trae ai", "trae ide", "trae agent", "trae"],
    },
    BrandDef {
        id: "sweep",
        label: "Sweep AI",
        name_re: r"^(?:sweep(?: ai)?)$",
        domains: &["sweep.dev", "sweepai.com"],
        emails: &["sweep@sweep.dev"],
        aliases: &["sweep ai", "sweep", "sweepai"],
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
        emails: &[
            "noreply@coderabbit.ai",
            "coderabbitai[bot]@users.noreply.github.com",
        ],
        aliases: &["coderabbit", "coderabbitai"],
    },
    BrandDef {
        id: "greptile",
        label: "Greptile",
        name_re: r"^(?:greptile(?: ai)?)$",
        domains: &["greptile.com"],
        emails: &["greptile-apps[bot]@users.noreply.github.com"],
        aliases: &["greptile", "greptile-apps"],
    },
    BrandDef {
        id: "ellipsis",
        label: "Ellipsis",
        name_re: r"^(?:ellipsis(?: ai)?)$",
        domains: &["ellipsis.dev"],
        emails: &["ellipsis-dev[bot]@users.noreply.github.com"],
        aliases: &["ellipsis", "ellipsis-dev"],
    },
    BrandDef {
        id: "sourcery",
        label: "Sourcery",
        name_re: r"^(?:sourcery(?: ai)?)$",
        domains: &["sourcery.ai"],
        emails: &["sourcery-ai[bot]@users.noreply.github.com"],
        aliases: &["sourcery", "sourcery-ai"],
    },
    BrandDef {
        id: "goose",
        label: "Block Goose",
        name_re: r"^(?:block goose|goose(?: ai)?(?:\[bot\])?)$",
        domains: &["block.github.io/goose"],
        emails: &["goose[bot]@users.noreply.github.com"],
        aliases: &["block goose", "goose ai", "goose"],
    },
    BrandDef {
        id: "mistral-vibe",
        label: "Mistral Vibe",
        name_re: r"^(?:mistral vibe|vibe|mistral codestral|codestral)$",
        domains: &["mistral.ai"],
        emails: &["vibe@mistral.ai"],
        aliases: &["mistral vibe", "vibe"],
    },
    BrandDef {
        id: "ibm-bob",
        label: "IBM Bob",
        name_re: r"^(?:ibm bob|bob ai)$",
        domains: &["ibm.com/bob"],
        emails: &[],
        aliases: &["ibm bob"],
    },
    BrandDef {
        id: "pi",
        label: "Pi Coding Agent",
        name_re: r"^(?:pi(?: coding agent)?(?: v?[0-9]+\.[0-9]+\.[0-9]+)?)$",
        domains: &[],
        emails: &[],
        aliases: &["pi coding agent"],
    },
    BrandDef {
        id: "openwork",
        label: "OpenWork",
        name_re: r"^(?:openwork)$",
        domains: &[],
        emails: &[],
        aliases: &["openwork"],
    },
    BrandDef {
        id: "blackbox-ai",
        label: "Blackbox AI",
        name_re: r"^(?:blackbox(?: ai)?(?:\[bot\])?)$",
        domains: &["blackbox.ai"],
        emails: &[],
        aliases: &["blackbox ai", "blackbox"],
    },
    BrandDef {
        id: "codegpt",
        label: "CodeGPT",
        name_re: r"^(?:codegpt(?:\[bot\])?)$",
        domains: &["codegpt.co"],
        emails: &[],
        aliases: &["codegpt"],
    },
    BrandDef {
        id: "gitlab-duo",
        label: "GitLab Duo",
        name_re: r"^(?:gitlab duo(?:\[bot\])?|gitlab-duo\[bot\])$",
        domains: &["about.gitlab.com/duo"],
        emails: &[],
        aliases: &["gitlab duo", "gitlab-duo"],
    },
    BrandDef {
        id: "atlassian-rovo",
        label: "Atlassian Rovo Dev",
        name_re: r"^(?:atlassian rovo(?: dev)?|rovo dev|atlassian-rovo(?:-dev)?)$",
        domains: &[],
        emails: &[],
        aliases: &["atlassian rovo", "rovo dev"],
    },
    BrandDef {
        id: "cosine-genie",
        label: "Cosine Genie",
        name_re: r"^(?:cosine genie|genie(?:\[bot\])?)$",
        domains: &["cosine.sh"],
        emails: &[],
        aliases: &["cosine genie"],
    },
    BrandDef {
        id: "aether",
        label: "Aether AI",
        name_re: r"^(?:aether(?:[_-]ai)?(?:[_-]agent)?)$",
        domains: &["tryaether.ai"],
        emails: &[],
        aliases: &["aether ai"],
    },
    BrandDef {
        id: "abacus-ai",
        label: "Abacus AI",
        name_re: r"^(?:abacus(?: ai)?(?:\[bot\])?|deep-agent\[bot\])$",
        domains: &["abacus.ai"],
        emails: &[],
        aliases: &["abacus ai", "deep-agent"],
    },
    BrandDef {
        id: "same-dev",
        label: "Same.dev",
        name_re: r"^(?:same(?:\.dev)?(?:-dev)?(?:\[bot\])?)$",
        domains: &["same.dev"],
        emails: &[],
        aliases: &["same.dev", "same-dev"],
    },
    BrandDef {
        id: "traycer",
        label: "Traycer AI",
        name_re: r"^(?:traycer(?: ai)?(?:\[bot\])?|traycer-ai\[bot\])$",
        domains: &["traycer.ai"],
        emails: &[],
        aliases: &["traycer", "traycer ai"],
    },
    BrandDef {
        id: "zencoder",
        label: "Zencoder",
        name_re: r"^(?:zencoder(?:\[bot\])?)$",
        domains: &["zencoder.ai"],
        emails: &[],
        aliases: &["zencoder"],
    },
    BrandDef {
        id: "forgecode",
        label: "ForgeCode",
        name_re: r"^(?:forgecode(?:\[bot\])?)$",
        domains: &["forgecode.dev"],
        emails: &[],
        aliases: &["forgecode"],
    },
    BrandDef {
        id: "fine-dev",
        label: "Fine.dev",
        name_re: r"^(?:fine(?:-dev)?(?:\[bot\])?)$",
        domains: &["fine.dev"],
        emails: &[],
        aliases: &["fine.dev", "fine-dev"],
    },
    BrandDef {
        id: "leap-new",
        label: "Leap.new",
        name_re: r"^(?:leap(?:\.new)?(?:\[bot\])?)$",
        domains: &["leap.new"],
        emails: &[],
        aliases: &["leap.new", "leap new"],
    },
    BrandDef {
        id: "letta-code",
        label: "Letta Code",
        name_re: r"^(?:letta(?: code|\[bot\])?|letta-code\[bot\])$",
        domains: &["letta.com"],
        emails: &[],
        aliases: &["letta code", "letta"],
    },
    BrandDef {
        id: "mentat",
        label: "Mentat",
        name_re: r"^(?:mentat(?: ai)?(?:\[bot\])?)$",
        domains: &["mentat.ai"],
        emails: &[],
        aliases: &["mentat"],
    },
    BrandDef {
        id: "plandex",
        label: "Plandex",
        name_re: r"^(?:plandex(?:\[bot\])?)$",
        domains: &["plandex.ai"],
        emails: &[],
        aliases: &["plandex"],
    },
    BrandDef {
        id: "mux",
        label: "Mux (Coder)",
        name_re: r"^(?:mux(?:\[bot\])?)$",
        domains: &["coder.com"],
        emails: &["mux@coder.com"],
        aliases: &["mux"],
    },
    BrandDef {
        id: "tink",
        label: "Tink",
        name_re: r"^(?:tink(?:\[bot\])?)$",
        domains: &[],
        emails: &["tink-bot@kolaente.de"],
        aliases: &["tink"],
    },
    BrandDef {
        id: "kiro",
        label: "Kiro",
        name_re: r"^(?:kiro(?:\[bot\])?)$",
        domains: &["kiro.dev"],
        emails: &[],
        aliases: &["kiro"],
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
    "claude-session",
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
    "commit",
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
    "commit",
];

fn re_trailer() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"(?i)^\s*[*_`]*\s*(?P<key>co-authored-by|co-authored|coauthored-by|co-author|coauthor|made-with|generated-by|generated-with|generated-using|assisted-by|assisted-with|authored-by|written-by|created-with|created-by|powered-by|built-with|built-by|made-by|developed-by|x-agent|ai-agent|ai-assisted|agent|tool|amp-thread-id|amp-thread|amp-thread-url|agent-logs-url|claude-session|commit|replit-commit-author|replit-commit-session-id|entire-metadata|entire-metadata-task|entire-strategy|entire-session|entire-condensation|entire-source-ref|entire-checkpoint|entire-agent)\s*[*_`]*\s*:\s*[*_`]*\s*(?P<value>.*)$",
        )
        .expect("valid trailer regex")
    })
}

fn re_footer() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"(?i)^\s*(?:[*_>`-]+\s*)*(?:(?:this|the)\s+)?(?:(?:pull request|pr|commit|issue|patch|change|changes|message|content|code|docs?|output|work|agent|review|comment|branch|release|task)\s+)?(?:was\s+|were\s+)?(?:automatically\s+|auto-\s*)?(?:generated|written|created|made|authored|built|powered|crafted|produced|assisted|co-authored|suggested|maintained|reviewed|developed|coded|edited|refactored|automated|optimized|scaffolded|drafted|prepared|vibed|wrote)\b(?:\s+(?:this|the)(?:\s+(?:change|changes|code|file|files|commit|pr|pull request|issue|patch|feature|tests?|docs?|script|release|branch|comment|review))?)?\s+(?:automatically\s+|partially\s+|entirely\s+)?(?:with|by|using|via)\b",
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

fn re_custom_trailer() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)^\s*[*_`]*\s*(?P<key>[A-Za-z][A-Za-z0-9 _-]{1,60})\s*[*_`]*\s*:\s*[*_`]*\s*(?P<value>.*)$")
            .expect("valid custom trailer regex")
    })
}

fn re_anonymous_ai() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)(?:^|\b)(?:an?\s+)?(?:ai|a\.i\.|llm|genai|artificial intelligence|coding agent|coding assistant|reasoning model|language model)(?:\b|$)").expect("valid anonymous ai regex")
    })
}

fn re_claude_session() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)(?:claude-session\s*:|claude\.ai/code/session_)")
            .expect("valid claude session regex")
    })
}

fn re_agent_run_links() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)^\s*(?:\*\*)?(?:link to\s+\w+\s+run\s*:|requested by\s*:)?.*https?://(?:app\.devin\.ai/sessions/[0-9a-f]{8,}|chatgpt\.com/codex/tasks/task_[\w-]+|cursor\.com/background-agent\?bcId=bc-[\w-]+|jules\.google\.com/task/\d+|claude\.ai/code/session_[\w-]+)").expect("valid run links regex")
    })
}

fn re_auto_pr_line() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)^\s*(?:[*_>]+\s*)?PR created automatically by\b")
            .expect("valid auto PR regex")
    })
}

fn re_disclosure_line() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)^\s*(?:[-*]\s*)?(?:\[[xX]\]\s*)?(?:AI[- ]assisted:\s*yes\b|AI\s+assistance:\s*(?:yes|true|used|enabled|claude|copilot|cursor|codex|gemini|openai|anthropic|ai|llm|gpt)\b|Model:\s*(?:GPT[- .]?\d|Claude|OpenAI|Codex|Gemini|Opus|Sonnet|Haiku|DeepSeek|Qwen|Mistral|Grok|o[134](?:[- .]|$))\S*|LLM[- ]assisted\b|AI\s+generated\b)").expect("valid disclosure regex")
    })
}

fn re_agent_prompt_line() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)^\s*(?:Ask|Have)\s+Claude\s+(?:to\s+)?(?:implement|write|create|build|generate|add|refactor)\b|^\s*Changes auto-committed by Conductor\b").expect("valid prompt line regex")
    })
}

pub fn normalize_obfuscated(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\u{200b}'..='\u{200f}'
            | '\u{2060}'
            | '\u{feff}'
            | '\u{00ad}'
            | '\u{180e}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2066}'..='\u{2069}'
            | '\u{e0001}'
            | '\u{e0020}'..='\u{e007f}' => {}
            '\u{2010}'..='\u{2015}'
            | '\u{2212}'
            | '\u{2043}'
            | '\u{fe58}'
            | '\u{fe63}'
            | '\u{ff0d}' => out.push('-'),
            _ => out.push(ch),
        }
    }
    out
}

fn generic_bot_login(local: &str) -> Option<(&'static str, &'static str)> {
    let lower = local.to_lowercase();
    let core = lower.strip_suffix("[bot]").unwrap_or(&lower);
    let non_ai = [
        "dependabot",
        "renovate",
        "github-actions",
        "pre-commit-ci",
        "release-please",
        "codecov",
        "snyk",
        "allcontributors",
        "mergify",
        "sonarcloud",
        "deepsource",
        "imgbot",
        "stale",
        "greenkeeper",
        "kotlin",
        "rustbot",
        "bors",
        "kodiak",
        "web-flow",
        "copilot",
        "claude",
        "codex",
        "cursor",
        "gemini",
        "jules",
        "coderabbit",
        "ellipsis",
        "sourcery",
        "coder",
        "cubic-dev-ai",
        "autofix-nonai",
    ];
    if non_ai.iter().any(|n| lower.contains(n)) {
        return None;
    }
    if core.contains("-coding-agent")
        || core.contains("-code-agent")
        || core.contains("-swe-agent")
        || core.contains("-triage-agent")
        || core.contains("-builder-agent")
        || core.ends_with("-ai")
        || core.starts_with("ai-")
        || (lower.contains("[bot]") && core.ends_with("-agent"))
    {
        return Some(("ai-agent", "AI agent"));
    }
    None
}

fn model_brand_terms(lower: &str) -> Option<BrandHit> {
    let groups: &[(&[&str], &str, &str)] = &[
        (
            &[
                "claude",
                "anthropic",
                "opus",
                "sonnet",
                "haiku",
                "fable",
                "mythos",
            ],
            "anthropic-claude",
            "Anthropic / Claude",
        ),
        (
            &[
                "codex", "openai", "chatgpt", "gpt-4", "gpt-5", "gpt-4o", "gpt",
            ],
            "openai-codex",
            "OpenAI / Codex",
        ),
        (
            &["gemini", "antigravity", "jules"],
            "google-gemini",
            "Google Gemini / Jules / Antigravity",
        ),
        (&["qwen"], "qwen", "Qwen Code"),
        (&["kimi", "moonshot"], "moonshot-kimi", "Moonshot Kimi"),
        (
            &["glm", "zhipu", "zcode"],
            "zhipu-zcode",
            "Z.ai / ZCode / Zhipu AI",
        ),
        (&["grok", "xai"], "xai-grok", "xAI / Grok"),
        (&["mistral", "codestral"], "mistral-vibe", "Mistral Vibe"),
    ];
    for (terms, id, label) in groups {
        for t in *terms {
            if contains_bounded(lower, t) {
                return Some(BrandHit {
                    id: id.to_string(),
                    label: label.to_string(),
                });
            }
        }
    }
    None
}

fn re_hidden_comment_marker() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)(?:start|end)\s+copilot\s+coding\s+agent|this\s+is\s+an\s+auto[- ]generated\s+comment|auto[- ]generated\s+comment|greptile_comment|greptile_other|walkthrough_start|tips_start|issue_comment|graphite|review\s+notes\s+by\s+coderabbit|coderabbitai|llm[- ]generated\s+comment").expect("valid hidden comment regex")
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

/// Like `branch_agent`, plus user-configured extra prefixes from `.shameless.toml`.
pub fn branch_agent_with(branch: &str, extras: &[String]) -> Option<BrandHit> {
    if let Some(hit) = branch_agent(branch) {
        return Some(hit);
    }
    let b = branch.trim();
    let b = b.strip_prefix("refs/heads/").unwrap_or(b);
    let (first, _) = b.split_once('/')?;
    let first_l = first.to_ascii_lowercase();
    for ex in extras {
        let ex_t = ex.trim();
        if !ex_t.is_empty() && ex_t.to_ascii_lowercase() == first_l {
            return Some(BrandHit {
                id: "custom-branch".to_string(),
                label: ex_t.to_string(),
            });
        }
    }
    None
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
        ("qoder", "qoder"),
        ("qoderai", "qoder"),
        ("kilo", "cline-roo-kilo"),
        ("kiloconnect", "cline-roo-kilo"),
        ("roo", "cline-roo-kilo"),
        ("roomote", "cline-roo-kilo"),
        ("warp", "warp"),
        ("oz-by-warp", "warp"),
        ("lovable", "lovable"),
        ("gpt-engineer", "lovable"),
        ("sweep", "sweep"),
        ("tabnine", "tabnine"),
        ("trae", "trae"),
        ("kiro", "kiro"),
        ("factory-droid", "droid"),
        ("augment", "augment"),
        ("openhands", "openhands"),
        ("opendevin", "openhands"),
        ("qwen", "qwen"),
        ("zhipu", "zhipu-zcode"),
        ("zcode", "zhipu-zcode"),
        ("blackbox", "blackbox-ai"),
        ("codegpt", "codegpt"),
        ("zencoder", "zencoder"),
        ("mentat", "mentat"),
        ("plandex", "plandex"),
        ("letta", "letta-code"),
        ("forgecode", "forgecode"),
        ("same-dev", "same-dev"),
        ("traycer", "traycer"),
        ("aether", "aether"),
        ("abacus", "abacus-ai"),
        ("bugbot", "cursor"),
        ("cubic", "ai-agent"),
        ("anthropic", "anthropic-claude"),
        ("amazonq", "amazon-q"),
        ("openai-code-agent", "openai-codex"),
        ("codex", "openai-codex"),
    ] {
        if local.contains(token) {
            return Some(id);
        }
    }
    if local == "amp" || local.starts_with("amp-") || local.starts_with("amp+") {
        return Some("amp");
    }
    if let Some((id, _)) = generic_bot_login(local) {
        return Some(id);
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
    extra_emails: Vec<(String, String)>,
    extra_trailer_keys: Vec<String>,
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
        let extra_emails: Vec<(String, String)> = cfg
            .extra_emails
            .iter()
            .filter(|s| !s.trim().is_empty())
            .map(|s| (s.trim().to_lowercase(), s.trim().to_string()))
            .collect();
        let extra_trailer_keys: Vec<String> = cfg
            .extra_trailer_keys
            .iter()
            .map(|s| s.trim().to_lowercase())
            .filter(|s| !s.is_empty())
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
            "claude-session",
            "claude.ai/code/session_",
            "app.devin.ai/sessions",
            "chatgpt.com/codex/tasks",
            "cursor.com/background-agent",
            "jules.google.com/task/",
            "pr created automatically by",
            "copilot coding agent",
            "auto-generated comment",
            "greptile_comment",
            "ai-assisted",
            "llm-assisted",
            "model:",
            "[ai]",
            "conductor",
        ] {
            add(k);
        }
        for (l, _) in &extra_brands {
            add(l);
        }
        for (l, _) in &extra_domains {
            add(l);
        }
        for (l, _) in &extra_emails {
            add(l);
        }
        for k in &extra_trailer_keys {
            add(k);
        }
        let ac = AhoCorasickBuilder::new()
            .ascii_case_insensitive(true)
            .build(&needles)
            .ok();

        Ok(Self {
            brands,
            extra_brands,
            extra_domains,
            extra_emails,
            extra_trailer_keys,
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
        let normalized = normalize_obfuscated(text);
        match &self.ac {
            Some(ac) => ac.is_match(text) || (normalized != text && ac.is_match(&normalized)),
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
        for (e, orig) in &self.extra_emails {
            if email_lower == e {
                return Some(self.extra_brand_hit(orig));
            }
        }
        if let Some((local, domain)) = email_lower.split_once('@') {
            if domain == "users.noreply.github.com" || domain.ends_with(".users.noreply.github.com")
            {
                if let Some((id, label)) = generic_bot_login(local) {
                    return Some(BrandHit {
                        id: id.to_string(),
                        label: label.to_string(),
                    });
                }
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
        if lower.contains("[bot]") || lower.ends_with("-agent") || lower.ends_with(" agent") {
            if let Some((id, label)) = generic_bot_login(&lower) {
                return Some(BrandHit {
                    id: id.to_string(),
                    label: label.to_string(),
                });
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
        for (e, orig) in &self.extra_emails {
            if contains_bounded(&lower, e) {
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
        for (e, orig) in &self.extra_emails {
            if contains_bounded(&lower, e) {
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

    fn hidden_comment_hit(&self, inner: &str) -> Option<BrandHit> {
        let l = inner.to_lowercase();
        let explicit = if l.contains("copilot coding agent") {
            Some(BrandHit {
                id: "github-copilot".into(),
                label: "GitHub Copilot".into(),
            })
        } else if l.contains("greptile") {
            Some(BrandHit {
                id: "greptile".into(),
                label: "Greptile".into(),
            })
        } else if l.contains("coderabbit") {
            Some(BrandHit {
                id: "coderabbit".into(),
                label: "CodeRabbit".into(),
            })
        } else if l.contains("ellipsis") {
            Some(BrandHit {
                id: "ellipsis".into(),
                label: "Ellipsis".into(),
            })
        } else if l.contains("sourcery") {
            Some(BrandHit {
                id: "sourcery".into(),
                label: "Sourcery".into(),
            })
        } else if l.contains("qodo") || l.contains("codium") {
            Some(BrandHit {
                id: "qodo".into(),
                label: "Qodo / Codium".into(),
            })
        } else if l.contains("graphite") {
            Some(BrandHit {
                id: "graphite".into(),
                label: "Graphite".into(),
            })
        } else {
            None
        };
        if let Some(h) = explicit {
            return Some(h);
        }
        if re_hidden_comment_marker().is_match(inner) {
            if let Some(h) = self.brand_mentioned_in_text(inner) {
                return Some(h);
            }
            return Some(BrandHit {
                id: "ai-agent".into(),
                label: "AI agent".into(),
            });
        }
        let marker_words = [
            "auto-generated",
            "auto generated",
            "generated by",
            "created by",
            "reviewed",
            "posted",
            "comment",
            "agent",
            "walkthrough",
            "summary",
            "tips",
        ];
        if marker_words.iter().any(|w| l.contains(w)) {
            if let Some(h) = self.brand_mentioned_in_text(inner) {
                return Some(h);
            }
        }
        None
    }

    pub fn classify_line(&self, line: &str, aggressive_override: bool) -> Option<Finding> {
        let normalized = normalize_obfuscated(line);
        let trimmed = normalized.trim();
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
                if let Some(hit) = self.hidden_comment_hit(inner) {
                    return Some(Finding {
                        rule: "html-comment:hidden-marker".to_string(),
                        brand: hit.label,
                    });
                }
            }
        }

        self.classify_inner(trimmed, aggressive_override)
    }

    fn classify_inner(&self, trimmed: &str, aggressive_override: bool) -> Option<Finding> {
        let decorated = strip_decoration(trimmed);
        let lowered = trimmed.to_lowercase();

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
                    } else if key.starts_with("claude") {
                        "Anthropic / Claude"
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
                    let disclosure_key = matches!(
                        key.as_str(),
                        "assisted-by"
                            | "generated-by"
                            | "generated-with"
                            | "made-with"
                            | "created-with"
                            | "powered-by"
                            | "written-by"
                            | "built-with"
                            | "authored-by"
                            | "ai-assisted"
                            | "ai-agent"
                            | "agent"
                            | "tool"
                    );
                    if disclosure_key && re_anonymous_ai().is_match(&value_clean) {
                        return Some(Finding {
                            rule: format!("trailer:{key}"),
                            brand: "Unnamed AI assistant".to_string(),
                        });
                    }
                }
            }
        }

        if !self.extra_trailer_keys.is_empty() {
            for candidate in [trimmed, decorated.as_str()] {
                if let Some(cap) = re_custom_trailer().captures(candidate) {
                    let key = cap
                        .name("key")
                        .map(|m| m.as_str().trim().to_lowercase())
                        .unwrap_or_default();
                    if self.extra_trailer_keys.iter().any(|k| k == &key) {
                        let value = cap.name("value").map(|m| m.as_str()).unwrap_or("");
                        let hit = self
                            .identify_agent_in_value(value.trim())
                            .or_else(|| self.brand_mentioned_in_text(value));
                        return Some(Finding {
                            rule: format!("trailer:{key}"),
                            brand: hit
                                .map(|h| h.label)
                                .unwrap_or_else(|| "custom attribution".to_string()),
                        });
                    }
                }
            }
        }

        if !decorated.is_empty() && re_footer().is_match(&decorated) {
            if let Some(hit) = self
                .brand_mentioned_in_text(trimmed)
                .or_else(|| model_brand_terms(&lowered))
            {
                return Some(Finding {
                    rule: "footer".to_string(),
                    brand: hit.label,
                });
            }
            if re_anonymous_ai().is_match(trimmed) {
                return Some(Finding {
                    rule: "footer".to_string(),
                    brand: "Unnamed AI assistant".to_string(),
                });
            }
        }
        if re_hidden_comment_marker().is_match(trimmed) {
            if let Some(hit) = self.hidden_comment_hit(trimmed) {
                return Some(Finding {
                    rule: "hidden-marker".to_string(),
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
        if re_claude_session().is_match(trimmed) {
            return Some(Finding {
                rule: "footer:claude-session".to_string(),
                brand: "Anthropic / Claude".to_string(),
            });
        }
        if re_agent_run_links().is_match(&decorated) {
            let l = lowered.as_str();
            let brand = if l.contains("devin.ai") {
                "Devin (Cognition)"
            } else if l.contains("chatgpt.com/codex") {
                "OpenAI / Codex"
            } else if l.contains("cursor.com") {
                "Cursor"
            } else if l.contains("jules.google.com") {
                "Google Gemini / Jules / Antigravity"
            } else if l.contains("claude.ai") {
                "Anthropic / Claude"
            } else {
                "AI agent"
            };
            return Some(Finding {
                rule: "footer:agent-run-link".to_string(),
                brand: brand.to_string(),
            });
        }
        if re_auto_pr_line().is_match(&decorated) {
            let hit = self
                .brand_mentioned_in_text(trimmed)
                .unwrap_or_else(|| BrandHit {
                    id: "ai-agent".into(),
                    label: "AI agent".into(),
                });
            return Some(Finding {
                rule: "footer:auto-pr".to_string(),
                brand: hit.label,
            });
        }
        if re_agent_prompt_line().is_match(&decorated) {
            let brand = if lowered.contains("conductor") {
                "Conductor / Claude Code"
            } else {
                "Anthropic / Claude"
            };
            return Some(Finding {
                rule: "footer:agent-prompt".to_string(),
                brand: brand.to_string(),
            });
        }
        if re_ai_disclosure().is_match(trimmed) || re_disclosure_line().is_match(&decorated) {
            let value_part = trimmed
                .split_once(':')
                .map(|(_, v)| v.trim().to_lowercase())
                .unwrap_or_default();
            let negative = matches!(value_part.as_str(), "none" | "no" | "n/a" | "false" | "0");
            if !negative {
                if let Some(hit) = self
                    .brand_mentioned_in_text(trimmed)
                    .or_else(|| model_brand_terms(&lowered))
                {
                    return Some(Finding {
                        rule: "ai-disclosure".to_string(),
                        brand: hit.label,
                    });
                }
                if re_anonymous_ai().is_match(&value_part)
                    || re_disclosure_line().is_match(&decorated)
                {
                    return Some(Finding {
                        rule: "ai-disclosure".to_string(),
                        brand: "Unnamed AI assistant".to_string(),
                    });
                }
            }
        }
        if lowered.contains("[ai]") {
            return Some(Finding {
                rule: "ai-disclosure".to_string(),
                brand: "AI disclosure".to_string(),
            });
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
        let normalized = normalize_obfuscated(line);
        let cap = re_aider_prefix().captures(&normalized)?;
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
            ("Claude-Session: https://claude.ai/code/session_abc", "Anthropic / Claude"),
            ("Co-authored-by: GitHub Copilot <223556219+Copilot@users.noreply.github.com>", "GitHub Copilot"),
            ("Co-authored-by: Copilot <198982749+Copilot[bot]@users.noreply.github.com>", "GitHub Copilot"),
            ("Assisted-by: GPT-5", "OpenAI / Codex"),
            ("Assisted-by: AI", "Unnamed AI assistant"),
            ("Assisted-by: Coding agent", "Unnamed AI assistant"),
            ("Assisted-by: Opus 5.5", "Anthropic / Claude"),
            ("Model: GPT-5", "OpenAI / Codex"),
            ("AI-assisted: yes", "Unnamed AI assistant"),
            ("Co-authored-by: QoderAI <qoder_ai@qoder.com>", "Qoder"),
            ("Co-authored-by: Mistral Vibe <vibe@mistral.ai>", "Mistral Vibe"),
            ("Co-authored-by: Kimi K2 <bot@moonshot.ai>", "Moonshot Kimi"),
            ("Co-authored-by: Grok Code <bot@x.ai>", "xAI / Grok"),
            ("Co-authored-by: Windsurf <windsurf@codeium.com>", "Windsurf / Codeium"),
            ("Co-authored-by: Lovable <noreply@lovable.dev>", "Lovable"),
            ("Co-authored-by: Warp <agent@warp.dev>", "Warp"),
            ("Co-authored-by: Oz Agent <oz-agent@warp.dev>", "Warp"),
            ("Co-authored-by: Cline <cline@cline.ai>", "Cline / Roo Code / Kilo Code"),
            ("Co-authored-by: Kilo Code <kiloconnect[bot]@users.noreply.github.com>", "Cline / Roo Code / Kilo Code"),
            ("Co-authored-by: OpenCode <noreply@opencode.ai>", "OpenCode"),
            ("Co-authored-by: Devin AI <devin@cognition.ai>", "Devin (Cognition)"),
            ("Co-authored-by: Gemini CLI <gemini-cli-agent@google.com>", "Google Gemini / Jules / Antigravity"),
            ("Co-authored-by: Jules <jules@google.com>", "Google Gemini / Jules / Antigravity"),
            ("Co-authored-by: Roo Code <roomote@roomote.dev>", "Cline / Roo Code / Kilo Code"),
            ("Co-authored-by: Sourcegraph Cody <cody-agent@sourcegraph.com>", "Sourcegraph Cody"),
            ("Co-authored-by: Replit Agent <agent@replit.com>", "Replit"),
            ("Co-authored-by: Bolt <bolt@stackblitz.com>", "Bolt"),
            ("Co-authored-by: v0 <v0@vercel.com>", "v0 (Vercel)"),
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
            "Co-authored-by: Cursor Smith <cursor.smith@acme.com>",
            "AI disclosure: none",
            "AI assistance: none",
            "<!-- Note: fix the Claude API client -->",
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
            "Generated with [opencode](https://opencode.ai)",
            "Made with Cursor",
            "🤖 Generated with Cursor",
            "PR created automatically by Jules for task [123](https://jules.google.com/task/123) started by @sam",
            "Link to Devin run: https://app.devin.ai/sessions/abcdef1234",
            "Created by ChatGPT task: https://chatgpt.com/codex/tasks/task_abc",
            "<!-- START COPILOT CODING AGENT SUFFIX -->",
            "<!-- This is an auto-generated comment: release notes by coderabbit.ai -->",
            "<!-- greptile_comment -->",
            "Changes auto-committed by Conductor",
            "Ask Claude to implement the parser",
            "Generated with GPT-5",
            "Generated with Sonnet 4",
            "Generated by AI",
            "Generated with an AI assistant",
            "Co-authored-by: Cla\u{200b}ude <noreply@anthropic.com>",
            "Generated with Cla\u{200b}ude Code",
            "Claude-Session: https://claude.ai/code/session_xyz",
            "AI disclosure: AI",
            "LLM-assisted",
            "[AI] generated change",
            "Model: Claude Opus",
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
    fn custom_tags_emails_and_branch_prefixes() {
        let cfg = Config {
            extra_trailer_keys: vec!["X-MyBot-Trailer".to_string()],
            extra_emails: vec!["bot@myagent.example".to_string()],
            extra_branch_prefixes: vec!["mybot".to_string()],
            ..Config::default()
        };
        let m = Matcher::new(&cfg).unwrap();
        let f = m
            .classify_line("X-MyBot-Trailer: anything", false)
            .expect("custom trailer");
        assert_eq!(f.rule, "trailer:x-mybot-trailer");
        assert!(m
            .classify_line("Co-authored-by: Bot <bot@myagent.example>", false)
            .is_some());
        assert!(branch_agent_with("mybot/fix", &cfg.extra_branch_prefixes).is_some());
        assert!(branch_agent_with("other/fix", &cfg.extra_branch_prefixes).is_none());
    }

    #[test]
    fn custom_email_identity() {
        let cfg = Config {
            extra_emails: vec!["bot@myagent.example".to_string()],
            ..Config::default()
        };
        let m = Matcher::new(&cfg).unwrap();
        assert!(m.identity_agent("MyBot", "bot@myagent.example").is_some());
    }

    #[test]
    fn aggressive_mode_matches_brand_words() {
        let m = matcher();
        assert!(m.classify_line("Mention Claude in docs", false).is_none());
        assert!(m.classify_line("Mention Claude in docs", true).is_some());
    }
}
