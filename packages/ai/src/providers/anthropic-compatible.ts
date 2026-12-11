import { Messages } from "../apis.ts"
import { Provider } from "../registry/provider.ts"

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
