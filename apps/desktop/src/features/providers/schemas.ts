import type { CatalogProvider, ConnectionInput } from "./contracts.ts"

const apiKeyProviders = new Set(["openai", "anthropic", "gemini", "deepseek", "groq", "mistral", "openrouter",
  "xai", "cerebras", "cohere", "perplexity", "fireworks", "huggingface", "minimax"])

export const supportsKey = (provider: CatalogProvider) => provider.kind === "custom" || apiKeyProviders.has(provider.id)

export function validateForm(input: ConnectionInput) {
  if (!/^[a-z0-9][a-z0-9_-]{0,63}$/.test(input.providerId)) return "Use lowercase letters, digits, hyphens or underscores for the identifier."
  if (!input.displayName.trim() || input.displayName.length > 100) return "Enter a display name of up to 100 characters."
  if (!input.apiKey.trim()) return "Enter an API key."
  if (input.customBaseProvider || input.baseURL) {
    const url = URL.parse(input.baseURL ?? "")
    if (!url || url.protocol !== "https:" || url.username || url.password || url.search || url.hash) return "Enter an HTTPS base URL without credentials, query or fragment."
  }
}
