import anthropic from "../assets/providers/anthropic.svg"
import azure from "../assets/providers/azure.svg"
import cerebras from "../assets/providers/cerebras.svg"
import cloudflare from "../assets/providers/cloudflare.svg"
import cohere from "../assets/providers/cohere.svg"
import deepseek from "../assets/providers/deepseek.svg"
import elevenlabs from "../assets/providers/elevenlabs.svg"
import fireworks from "../assets/providers/fireworks.svg"
import gemini from "../assets/providers/gemini.svg"
import githubCopilot from "../assets/providers/github-copilot.svg"
import groq from "../assets/providers/groq.svg"
import huggingface from "../assets/providers/huggingface.svg"
import minimax from "../assets/providers/minimax.svg"
import mistral from "../assets/providers/mistral.svg"
import nebius from "../assets/providers/nebius.svg"
import ollama from "../assets/providers/ollama.svg"
import openai from "../assets/providers/openai.svg"
import opencode from "../assets/providers/opencode.svg"
import openrouter from "../assets/providers/openrouter.svg"
import perplexity from "../assets/providers/perplexity.svg"
import replicate from "../assets/providers/replicate.svg"
import vllm from "../assets/providers/vllm.svg"
import xai from "../assets/providers/xai.svg"

// Only local, audited assets. A custom provider never controls an image URL.
const PROVIDER_LOGOS = {
  anthropic,
  azure,
  cerebras,
  cloudflare,
  cohere,
  deepseek,
  elevenlabs,
  fireworks,
  gemini,
  "github-copilot": githubCopilot,
  groq,
  huggingface,
  minimax,
  mistral,
  nebius,
  ollama,
  openai,
  "opencode-go": opencode,
  "opencode-zen": opencode,
  openrouter,
  perplexity,
  replicate,
  vllm,
  xai,
} as const

interface ProviderLogoProps {
  readonly providerId?: string | undefined
  readonly name: string
  readonly size?: "sm" | "md" | "lg"
}

const getInitials = (name: string): string => {
  const letters = name
    .trim()
    .split(/\s+/)
    .filter(Boolean)
    .map((word) => word[0])
    .join("")
    .slice(0, 2)
    .toUpperCase()

  return letters || "AI"
}

export const ProviderLogo = ({
  providerId,
  name,
  size = "md",
}: ProviderLogoProps) => {
  const logoSrc =
    providerId && Object.hasOwn(PROVIDER_LOGOS, providerId)
      ? PROVIDER_LOGOS[providerId as keyof typeof PROVIDER_LOGOS]
      : undefined

  const className = logoSrc
    ? `oa-provider-logo oa-provider-logo--${size} oa-provider-logo--brand`
    : `oa-provider-logo oa-provider-logo--${size}`

  return (
    <span aria-hidden="true" className={className}>
      {logoSrc ? <img src={logoSrc} alt="" draggable={false} /> : getInitials(name)}
    </span>
  )
}
