import { ChatCompletions } from "../apis.ts"
import { Provider } from "../registry/provider.ts"

export const bifrost = Provider.make({
    id: "bifrost",

    requireBaseURL: true,

    apis: {
        language: [
            ChatCompletions.with({
                metadataKey: "bifrost",

                auth: Provider.apiKey("BIFROST_VIRTUAL_KEY", {
                    header: "x-bf-vk",
                    prefix: "",
                }),
            }),
        ],
    },
})