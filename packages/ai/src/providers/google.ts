import { Gemini } from "../apis.ts"
import { Provider } from "../registry/provider.ts"

export const google = Provider.make({
  id: "google",
  baseURL: "https://generativelanguage.googleapis.com/v1beta",
  auth: Provider.apiKey(["GEMINI_API_KEY", "GOOGLE_GENERATIVE_AI_API_KEY"], {
    header: "x-goog-api-key",
    prefix: "",
  }),
  apis: {
    language: Gemini,
  },
})
