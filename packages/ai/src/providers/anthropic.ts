import { Messages } from "../apis.ts"
import { Provider } from "../registry/provider.ts"

export const anthropic = Provider.make({
  id: "anthropic",
  baseURL: "https://api.anthropic.com/v1",
  auth: Provider.apiKey("ANTHROPIC_API_KEY", {
    header: "x-api-key",
    prefix: "",
    authToken: true,
  }),
  apis: {
    language: Messages,
  },
})
