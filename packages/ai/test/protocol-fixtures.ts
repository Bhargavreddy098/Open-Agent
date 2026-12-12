import { ChatCompletions, Responses, Messages, Gemini } from "../src/apis.ts"
import { Provider } from "../src/providers.ts"


export const anthropicCompatible = Provider.make({
  id: "anthropic-compatible",
  requireBaseURL: true,
  auth: Provider.apiKey("ANTHROPIC_COMPATIBLE_API_KEY", {
    header: "x-api-key",
    prefix: "",
    authToken: true,
  }),
  apis: {
    language: Messages.with({ metadataKey: "anthropic-compatible" }),
  },
})


export const anthropic = Provider.make({
  id: "anthropic",
  baseURL: "https://anthropic.invalid/v1",
  auth: Provider.apiKey("ANTHROPIC_API_KEY", {
    header: "x-api-key",
    prefix: "",
    authToken: true,
  }),
  apis: {
    language: Messages,
  },
})


export const google = Provider.make({
  id: "google",
  baseURL: "https://gemini.invalid/v1beta",
  auth: Provider.apiKey(["GEMINI_API_KEY", "GOOGLE_GENERATIVE_AI_API_KEY"], {
    header: "x-goog-api-key",
    prefix: "",
  }),
  apis: {
    language: Gemini,
  },
})


export const openaiCompatible = Provider.make({
  id: "openai-compatible",
  requireBaseURL: true,
  auth: Provider.apiKey("OPENAI_COMPATIBLE_API_KEY"),
  apis: {
    language: [
      ChatCompletions.with({ metadataKey: "openai-compatible" }),
      Responses.with({ metadataKey: "openai-compatible" }),
    ],
  },
})


export const openai = Provider.make({
  id: "openai",
  baseURL: "https://openai.invalid/v1",
  auth: Provider.apiKey("OPENAI_API_KEY"),
  apis: {
    language: [Responses, ChatCompletions],
  },
})
