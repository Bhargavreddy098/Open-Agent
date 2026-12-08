import { ChatCompletions, Responses } from "../apis.ts"
import { Provider } from "../registry/provider.ts"

export const openai = Provider.make({
  id: "openai",
  baseURL: "https://api.openai.com/v1",
  auth: Provider.apiKey("OPENAI_API_KEY"),
  apis: {
    language: [Responses, ChatCompletions],
  },
})
