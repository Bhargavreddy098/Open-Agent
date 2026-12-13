import githubCopilot from "../assets/providers/github-copilot.svg"
import huggingface from "../assets/providers/huggingface.svg"
import ollama from "../assets/providers/ollama.svg"
import opencode from "../assets/providers/opencode.svg"
import anthropic from "../assets/providers/anthropic.svg"
import azure from "../assets/providers/azure.svg"
import cerebras from "../assets/providers/cerebras.svg"
import cloudflare from "../assets/providers/cloudflare.svg"
import cohere from "../assets/providers/cohere.svg"
import deepseek from "../assets/providers/deepseek.svg"
import elevenlabs from "../assets/providers/elevenlabs.svg"
import fireworks from "../assets/providers/fireworks.svg"
import gemini from "../assets/providers/gemini.svg"
import groq from "../assets/providers/groq.svg"
import minimax from "../assets/providers/minimax.svg"
import mistral from "../assets/providers/mistral.svg"
import nebius from "../assets/providers/nebius.svg"
import openai from "../assets/providers/openai.svg"
import openrouter from "../assets/providers/openrouter.svg"
import perplexity from "../assets/providers/perplexity.svg"
import replicate from "../assets/providers/replicate.svg"
import vllm from "../assets/providers/vllm.svg"
import xai from "../assets/providers/xai.svg"

// Only local, audited assets. A custom provider never controls an image URL.
const logos = { "github-copilot": githubCopilot, huggingface, ollama, "opencode-go": opencode, "opencode-zen": opencode, anthropic, azure, cerebras, cloudflare, cohere, deepseek, elevenlabs, fireworks, gemini, groq, minimax, mistral, nebius, openai, openrouter, perplexity, replicate, vllm, xai } as const

interface ProviderLogoProps {
  readonly providerId?: string | undefined
  readonly name: string
  readonly size?: "sm" | "md" | "lg"
}

/** Decorative provider mark; the adjacent text owns the accessible name. */
export function ProviderLogo({ providerId, name, size = "md" }: ProviderLogoProps): React.JSX.Element {
  const src = providerId && Object.hasOwn(logos, providerId)
    ? logos[providerId as keyof typeof logos]
    : undefined
  const initials = name.trim().split(/\s+/).filter(Boolean).map(word => word[0]).join("").slice(0, 2).toUpperCase() || "AI"
  return (
    <span aria-hidden="true" className={`oa-provider-logo oa-provider-logo--${size}${src ? " oa-provider-logo--brand" : ""}`}>
      {src ? <img src={src} alt="" draggable={false} /> : initials}
    </span>
  )
}
