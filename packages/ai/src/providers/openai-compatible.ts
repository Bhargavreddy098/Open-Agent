import { ChatCompletions, Responses } from "../apis.ts"
import { Provider } from "../registry/provider.ts"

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
