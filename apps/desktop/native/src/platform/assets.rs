//! Bundled brand and provider SVG assets.
//!
//! Only local, audited SVGs compiled into the binary are served; remote URLs or
//! user-controlled provider display aliases never determine an image source.

use std::borrow::Cow;

use gpui_kit::assets::Assets as KitAssets;
use gpui_kit::{AssetSource, Result, SharedString};

// These GPUI Kit Lucide icons are outside the default embedded subset.
const CHAT_ICONS: &[(&str, &[u8])] = &[
    (
        "icons/paperclip.svg",
        include_bytes!("../../assets/icons/paperclip.svg"),
    ),
    ("icons/x.svg", include_bytes!("../../assets/icons/x.svg")),
    (
        "icons/square-pen.svg",
        include_bytes!("../../assets/icons/square-pen.svg"),
    ),
    (
        "icons/keyboard.svg",
        include_bytes!("../../assets/icons/keyboard.svg"),
    ),
    (
        "icons/message-square.svg",
        include_bytes!("../../assets/icons/message-square.svg"),
    ),
    (
        "icons/sparkles.svg",
        include_bytes!("../../assets/icons/sparkles.svg"),
    ),
];

const BRAND_PREFIX: &str = "brand/";
const OPENAGENT_MARK_PATH: &str = "brand/openagent-mark.svg";

const PROVIDER_SVGS: &[(&str, &str, &[u8])] = &[
    (
        "anthropic",
        "brand/providers/anthropic.svg",
        include_bytes!("../../assets/providers/anthropic.svg"),
    ),
    (
        "azure",
        "brand/providers/azure.svg",
        include_bytes!("../../assets/providers/azure.svg"),
    ),
    (
        "cerebras",
        "brand/providers/cerebras.svg",
        include_bytes!("../../assets/providers/cerebras.svg"),
    ),
    (
        "cloudflare",
        "brand/providers/cloudflare.svg",
        include_bytes!("../../assets/providers/cloudflare.svg"),
    ),
    (
        "cohere",
        "brand/providers/cohere.svg",
        include_bytes!("../../assets/providers/cohere.svg"),
    ),
    (
        "deepseek",
        "brand/providers/deepseek.svg",
        include_bytes!("../../assets/providers/deepseek.svg"),
    ),
    (
        "elevenlabs",
        "brand/providers/elevenlabs.svg",
        include_bytes!("../../assets/providers/elevenlabs.svg"),
    ),
    (
        "fireworks",
        "brand/providers/fireworks.svg",
        include_bytes!("../../assets/providers/fireworks.svg"),
    ),
    (
        "gemini",
        "brand/providers/gemini.svg",
        include_bytes!("../../assets/providers/gemini.svg"),
    ),
    (
        "github-copilot",
        "brand/providers/github-copilot.svg",
        include_bytes!("../../assets/providers/github-copilot.svg"),
    ),
    (
        "groq",
        "brand/providers/groq.svg",
        include_bytes!("../../assets/providers/groq.svg"),
    ),
    (
        "huggingface",
        "brand/providers/huggingface.svg",
        include_bytes!("../../assets/providers/huggingface.svg"),
    ),
    (
        "minimax",
        "brand/providers/minimax.svg",
        include_bytes!("../../assets/providers/minimax.svg"),
    ),
    (
        "mistral",
        "brand/providers/mistral.svg",
        include_bytes!("../../assets/providers/mistral.svg"),
    ),
    (
        "nebius",
        "brand/providers/nebius.svg",
        include_bytes!("../../assets/providers/nebius.svg"),
    ),
    (
        "ollama",
        "brand/providers/ollama.svg",
        include_bytes!("../../assets/providers/ollama.svg"),
    ),
    (
        "openai",
        "brand/providers/openai.svg",
        include_bytes!("../../assets/providers/openai.svg"),
    ),
    (
        "opencode-go",
        "brand/providers/opencode.svg",
        include_bytes!("../../assets/providers/opencode.svg"),
    ),
    (
        "opencode-zen",
        "brand/providers/opencode.svg",
        include_bytes!("../../assets/providers/opencode.svg"),
    ),
    (
        "openrouter",
        "brand/providers/openrouter.svg",
        include_bytes!("../../assets/providers/openrouter.svg"),
    ),
    (
        "perplexity",
        "brand/providers/perplexity.svg",
        include_bytes!("../../assets/providers/perplexity.svg"),
    ),
    (
        "replicate",
        "brand/providers/replicate.svg",
        include_bytes!("../../assets/providers/replicate.svg"),
    ),
    (
        "vllm",
        "brand/providers/vllm.svg",
        include_bytes!("../../assets/providers/vllm.svg"),
    ),
    (
        "xai",
        "brand/providers/xai.svg",
        include_bytes!("../../assets/providers/xai.svg"),
    ),
];

const OPENAGENT_MARK_BYTES: &[u8] = include_bytes!("../../assets/brand/openagent-mark.svg");

/// Resolves bundled SVG bytes for a canonical catalog provider ID.
///
/// Keyed strictly by `provider_id` (never display name or alias), returning
/// `None` for custom or unknown IDs so initials render instead.
pub fn provider_svg_bytes(provider_id: &str) -> Option<&'static [u8]> {
    PROVIDER_SVGS
        .iter()
        .find(|(id, _, _)| *id == provider_id)
        .map(|(_, _, bytes)| *bytes)
}

/// Resolves the bundled SVG path for a canonical catalog provider ID.
pub fn provider_svg_path(provider_id: &str) -> Option<&'static str> {
    PROVIDER_SVGS
        .iter()
        .find(|(id, _, _)| *id == provider_id)
        .map(|(_, path, _)| *path)
}

/// Two-character fallback initials for custom or unbranded providers.
pub fn provider_initials(name: &str) -> String {
    let initials: String = name
        .split_whitespace()
        .filter_map(|word| word.chars().next())
        .take(2)
        .map(|character| character.to_ascii_uppercase())
        .collect();
    if initials.is_empty() {
        "AI".to_owned()
    } else {
        initials
    }
}

/// Bundled OpenAgent mark SVG bytes.
pub const fn openagent_mark_bytes() -> &'static [u8] {
    OPENAGENT_MARK_BYTES
}

/// Combines GPUI Kit's bundled icons with OpenAgent's embedded brand SVGs.
#[derive(Clone, Copy, Debug, Default)]
pub struct OpenAgentAssets;

impl AssetSource for OpenAgentAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if path == OPENAGENT_MARK_PATH {
            return Ok(Some(Cow::Borrowed(OPENAGENT_MARK_BYTES)));
        }
        if let Some((_, _, bytes)) = PROVIDER_SVGS
            .iter()
            .find(|(_, svg_path, _)| *svg_path == path)
        {
            return Ok(Some(Cow::Borrowed(bytes)));
        }
        if let Some((_, bytes)) = CHAT_ICONS.iter().find(|(name, _)| *name == path) {
            return Ok(Some(Cow::Borrowed(bytes)));
        }
        KitAssets.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut results = KitAssets.list(path)?;
        if OPENAGENT_MARK_PATH.starts_with(path) {
            results.push(SharedString::from(OPENAGENT_MARK_PATH));
        }
        if path.is_empty() || BRAND_PREFIX.starts_with(path) || path.starts_with(BRAND_PREFIX) {
            for (_, svg_path, _) in PROVIDER_SVGS {
                if svg_path.starts_with(path) {
                    results.push(SharedString::from(*svg_path));
                }
            }
        }
        for (name, _) in CHAT_ICONS {
            if name.starts_with(path) {
                results.push(SharedString::from(*name));
            }
        }
        results.sort();
        results.dedup();
        Ok(results)
    }
}
