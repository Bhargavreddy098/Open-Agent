export { BifrostManagementClient } from "./client.ts"

export {
    buildProviderCatalog,
    listProviderCatalog,
} from "./provider-catalog.ts"

export {
    KNOWN_PROVIDERS,
    type KnownProviderId,
} from "./provider-registry.ts"

export type {
    BifrostManagementOptions,
    BifrostProviderSummary,
    BifrostCatalogEntry,
    BifrostCreateProviderInput,
    BifrostUpdateProviderInput,
    BifrostCreateKeyInput,
    BifrostKeySummary,
    BifrostCustomBaseProvider,
    BifrostCreateCustomProviderInput,
    BifrostModelSummary,
    BifrostDiscoverModelsInput,
    BifrostKeyDiscoveryStatus,
    BifrostVirtualKeyScope,
    BifrostScopedVirtualKey,
    BifrostSyncVirtualKeyInput,
} from "./contracts.ts"
export { validateProviderBaseURL, validateCustomProviderId, validateCustomBaseProvider, validateKeyId, validateModelPermissions } from "./schemas.ts"

export {
    HOUND_MCP_CLIENT_NAME,
    HOUND_MCP_ALLOWED_TOOLS,
    HOUND_VIRTUAL_KEY_NAME,
    HOUND_TOOL_EXECUTION_TIMEOUT_SECONDS,
    BifrostMcpError,
    bifrostMcpToolName,
    type BifrostMcpClientSummary,
    type BifrostCreateMcpClientInput,
    type BifrostMcpToolCall,
    type BifrostMcpToolResult,
    type BifrostCreatedMcpVirtualKey,
} from "./mcp.ts"
