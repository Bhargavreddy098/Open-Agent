import { AIError, InvalidRequest } from "../../core/errors.ts"
import type { CacheHint, CachePolicy, CacheSetting } from "../../core/options.ts"

export interface AnthropicCacheControl {
  readonly type: "ephemeral"
  readonly ttl?: string
}

const toAnthropicMarker = (hint: CacheHint | undefined, fallbackTtl?: string): AnthropicCacheControl => {
  const ttl = hint?.ttl ?? fallbackTtl
  return {
    type: "ephemeral",
    ...(ttl !== undefined ? { ttl } : {}),
  }
}

export interface AnthropicSystemBlock {
  readonly type: "text"
  readonly text: string
  cache_control?: AnthropicCacheControl
}

export interface AnthropicToolBlock {
  readonly name: string
  readonly description?: string
  readonly input_schema: Record<string, unknown>
  cache_control?: AnthropicCacheControl
}

export interface AnthropicMessagePayload {
  readonly role: "user" | "assistant"
  readonly content: Array<Record<string, unknown>>
}

export interface AnthropicCacheTarget {
  readonly tools: Array<AnthropicToolBlock>
  readonly system: Array<AnthropicSystemBlock>
  readonly messages: Array<AnthropicMessagePayload>
  readonly toolManualHints: ReadonlyArray<CacheHint | undefined>
  readonly systemManualHints: ReadonlyArray<CacheHint | undefined>
  readonly messagePartManualHints: ReadonlyArray<ReadonlyArray<CacheHint | undefined>>
}

const MAX_ANTHROPIC_BREAKPOINTS = 4

/**
 * Apply manual CacheHints and automatic/granular CachePolicy breakpoints onto
 * compiled Anthropic Messages payloads while enforcing Anthropic's 4-breakpoint cap.
 */
export const applyAnthropicCacheControl = (
  target: AnthropicCacheTarget,
  cacheSetting: CacheSetting,
): void => {
  let manualCount = 0

  for (let i = 0; i < target.tools.length; i += 1) {
    const hint = target.toolManualHints[i]
    if (hint !== undefined) {
      target.tools[i]!.cache_control = toAnthropicMarker(hint)
      manualCount += 1
    }
  }

  for (let i = 0; i < target.system.length; i += 1) {
    const hint = target.systemManualHints[i]
    if (hint !== undefined) {
      target.system[i]!.cache_control = toAnthropicMarker(hint)
      manualCount += 1
    }
  }

  for (let m = 0; m < target.messages.length; m += 1) {
    const msg = target.messages[m]!
    const partHints = target.messagePartManualHints[m] ?? []
    for (let p = 0; p < msg.content.length; p += 1) {
      const hint = partHints[p]
      if (hint !== undefined) {
        msg.content[p]!.cache_control = toAnthropicMarker(hint)
        manualCount += 1
      }
    }
  }

  if (manualCount > MAX_ANTHROPIC_BREAKPOINTS) {
    throw new AIError({
      reason: new InvalidRequest({
        message: `Anthropic Messages supports at most ${MAX_ANTHROPIC_BREAKPOINTS} cache_control breakpoints, got ${manualCount} manual CacheHint markers`,
        parameter: "cache",
      }),
    })
  }

  if (cacheSetting === "none") {
    return
  }

  const policy: CachePolicy = cacheSetting === "auto" ? {} : cacheSetting
  let remaining = MAX_ANTHROPIC_BREAKPOINTS - manualCount
  if (remaining <= 0) {
    return
  }

  const marker = toAnthropicMarker(undefined, policy.ttl)
  const placeOn = (block: { cache_control?: AnthropicCacheControl } | undefined): boolean => {
    if (!block || remaining <= 0 || block.cache_control !== undefined) {
      return false
    }
    block.cache_control = { ...marker }
    remaining -= 1
    return true
  }

  // 1. Last tool definition
  if (policy.tools !== false && target.tools.length > 0) {
    placeOn(target.tools[target.tools.length - 1])
  }

  // 2. First system part
  if (policy.system !== false && target.system.length > 0) {
    placeOn(target.system[0])
  }

  // 3. Last system part when distinct
  if (policy.system !== false && target.system.length > 1) {
    placeOn(target.system[target.system.length - 1])
  }

  // 4. Message boundary breakpoint(s)
  if (policy.messages !== false && target.messages.length > 0 && remaining > 0) {
    const msgPolicy = policy.messages
    if (msgPolicy === undefined) {
      const lastMsg = target.messages[target.messages.length - 1]
      const lastBlock = lastMsg?.content[lastMsg.content.length - 1]
      placeOn(lastBlock as { cache_control?: AnthropicCacheControl } | undefined)
    } else if (msgPolicy === "latest-user-message") {
      for (let i = target.messages.length - 1; i >= 0; i -= 1) {
        const msg = target.messages[i]!
        if (msg.role === "user" && msg.content.length > 0) {
          placeOn(msg.content[msg.content.length - 1] as { cache_control?: AnthropicCacheControl })
          break
        }
      }
    } else if (msgPolicy === "latest-assistant") {
      for (let i = target.messages.length - 1; i >= 0; i -= 1) {
        const msg = target.messages[i]!
        if (msg.role === "assistant" && msg.content.length > 0) {
          placeOn(msg.content[msg.content.length - 1] as { cache_control?: AnthropicCacheControl })
          break
        }
      }
    } else if (typeof msgPolicy === "object" && msgPolicy !== null && "tail" in msgPolicy) {
      const count = Math.min(msgPolicy.tail, target.messages.length)
      for (let i = target.messages.length - 1; i >= target.messages.length - count && remaining > 0; i -= 1) {
        const msg = target.messages[i]!
        if (msg.content.length > 0) {
          placeOn(msg.content[msg.content.length - 1] as { cache_control?: AnthropicCacheControl })
        }
      }
    }
  }
}

/**
 * Translate CacheSetting ttl & affinity into OpenAI Responses / ChatCompletions fields.
 */
export const applyOpenAICacheFields = (
  body: Record<string, unknown>,
  cacheSetting: CacheSetting,
  affinity?: string,
): void => {
  if (affinity !== undefined && body.prompt_cache_key === undefined) {
    body.prompt_cache_key = affinity
  }
  if (typeof cacheSetting === "object" && cacheSetting !== null && cacheSetting.ttl !== undefined) {
    if (cacheSetting.ttl === "24h") {
      body.prompt_cache_retention = "24h"
    } else {
      body.prompt_cache_options = { ttl: cacheSetting.ttl }
    }
  }
}
