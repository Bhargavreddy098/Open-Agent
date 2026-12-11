import {
  compileRequestInternal,
  type CompiledRequest,
  type LLMRequest,
  type RequestInput,
} from "./core/request.ts"
import type { LLMRequest as PublicLLMRequest, RequestInput as PublicRequestInput } from "./public-types.ts"

export const compileRequest = (
  request: RequestInput | LLMRequest | PublicRequestInput | PublicLLMRequest,
): CompiledRequest => compileRequestInternal(request, { redactSecrets: true })

export { TestLLM, TestLLMTag, type ScriptedResponse, type TestLLMControl, type TestLLMGate } from "./testing/test-llm.ts"
export { TestAI, type PartialAIServiceImpl, type PartialMediaGroupImpl } from "./testing/test-ai.ts"
export { createEchoApi, echoApi, echoProvider, type EchoNativeOptions } from "./testing/echo-api.ts"
