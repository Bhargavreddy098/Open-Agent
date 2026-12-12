/**
 * Known providers for Bifrost transports/v2.6.0.
 *
 * Source:
 * https://github.com/maximhq/bifrost/blob/transports/v2.6.0/ui/lib/constants/logs.ts
 *
 * Update this registry when upgrading Bifrost.
 */

export const KNOWN_PROVIDERS = [
    ["anthropic", "Anthropic"],
    ["azure", "Azure"],
    ["bedrock", "AWS Bedrock"],
    ["bedrock_mantle", "AWS Bedrock Mantle"],
    ["sagemaker", "AWS SageMaker"],
    ["cerebras", "Cerebras"],
    ["cohere", "Cohere"],
    ["deepseek", "DeepSeek"],
    ["gemini", "Google Gemini"],
    ["groq", "Groq"],
    ["huggingface", "Hugging Face"],
    ["mistral", "Mistral AI"],
    ["ollama", "Ollama"],
    ["opencode-go", "OpenCode Go"],
    ["opencode-zen", "OpenCode Zen"],
    ["openai", "OpenAI"],
    ["openrouter", "OpenRouter"],
    ["parasail", "Parasail"],
    ["elevenlabs", "ElevenLabs"],
    ["perplexity", "Perplexity"],
    ["sgl", "SGLang"],
    ["vertex", "Vertex AI"],
    ["nebius", "Nebius Token Factory"],
    ["xai", "xAI"],
    ["replicate", "Replicate"],
    ["vllm", "vLLM"],
    ["runway", "Runway"],
    ["runware", "Runware"],
    ["fireworks", "Fireworks AI"],
    ["sarvam", "Sarvam AI"],
    ["wafer", "Wafer"],
    ["minimax", "MiniMax"],
    ["byteplus", "BytePlus"],
    ["machgen", "MachGen"],
    ["baseten", "Baseten"],
    ["kimchi", "Kimchi"],
    ["databricks", "Databricks"],
    ["cloudflare", "Cloudflare"],
    ["github-copilot", "GitHub Copilot"],
    ["typesafe", "TypeSafe"],
    ["soniox", "Soniox"],
] as const

export type KnownProviderId =
    (typeof KNOWN_PROVIDERS)[number][0]