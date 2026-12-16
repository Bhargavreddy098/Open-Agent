import { Buffer } from "node:buffer"
import { Secret } from "@openagent/ai"

import type {
    BifrostManagementOptions,
    BifrostProviderSummary,
    BifrostCreateProviderInput,
    BifrostUpdateProviderInput,
    BifrostCreateKeyInput,
    BifrostKeySummary,
    BifrostCreateCustomProviderInput,
    BifrostModelSummary,
    BifrostDiscoverModelsInput,
    BifrostKeyDiscoveryStatus,
    BifrostVirtualKeyScope,
    BifrostScopedVirtualKey,
    BifrostSyncVirtualKeyInput,
} from "./contracts.ts"

import {
    parseProviderList,
    parseProviderRecord,
    parseKeyRecord,
    validateCustomProviderId,
    validateProviderBaseURL,
    validateProviderId,
    validateKeyId,
    parseKeyDiscoveryStatus,
    parseModelList,
    parseScopedVirtualKey,
} from "./schemas.ts"

import { buildCreateKeyPayload } from "./keys.ts"

import {
    buildCreateProviderPayload,
    buildCreateCustomProviderPayload,
    buildUpdateProviderPayload,
} from "./providers.ts"

import {
    buildModelListPath,
    buildModelRefreshPath,
} from "./models.ts"

import {
    buildVirtualKeyPayload,
    assertModelsAccessible,
    assertModelPermissionsMatch,
} from "./virtual-keys.ts"
class MissingResource extends Error {}
function record(value: unknown): Record<string, unknown> {
    if (!value || typeof value !== "object" || Array.isArray(value)) throw new Error("Invalid management record")
    return value as Record<string, unknown>
}

export class BifrostManagementClient {
    async createCustomProvider(
        input: BifrostCreateCustomProviderInput,
    ): Promise<BifrostProviderSummary> {
        const payload =
            buildCreateCustomProviderPayload(input)

        const response = await this.request(
            "/api/providers",
            "POST",
            payload,
        )

        const provider = parseProviderRecord(response)

        if (provider.name !== input.provider) {
            throw new Error(
                "Unexpected Bifrost custom provider identity",
            )
        }

        return provider
    }
    private readonly baseURL: string
    private readonly username: string
    private readonly password: Secret
    private readonly fetchImpl: typeof globalThis.fetch

    constructor(options: BifrostManagementOptions) {
        const url = new URL(options.baseURL)

        const isLoopback =
            url.hostname === "localhost" ||
            url.hostname === "127.0.0.1" ||
            url.hostname === "[::1]"

        if (
            url.protocol !== "https:" &&
            !(url.protocol === "http:" && isLoopback)
        ) {
            throw new Error(
                "Bifrost management requires HTTPS or loopback HTTP",
            )
        }

        if (
            url.username ||
            url.password ||
            url.search ||
            url.hash ||
            url.pathname !== "/"
        ) {
            throw new Error(
                "Bifrost management URL must be a clean server origin",
            )
        }

        if (
            !options.username.trim() ||
            options.username.includes(":") ||
            !Secret.value(options.password)
        ) {
            throw new Error("Missing or invalid management credentials")
        }

        this.baseURL = url.origin
        this.username = options.username
        this.password = options.password
        this.fetchImpl = options.fetchImpl ?? globalThis.fetch
    }

    private async request(
        path: string,
        method: "GET" | "POST" | "PUT" | "DELETE" = "GET",
        body?: Readonly<Record<string, unknown>>,
        timeoutMs = 15_000,
    ): Promise<unknown> {
        const credentials = Buffer.from(
            `${this.username}:${Secret.value(this.password)}`,
            "utf8",
        ).toString("base64")

        let response: Response

        try {
            response = await this.fetchImpl(
                `${this.baseURL}${path}`,
                {
                    method,
                    headers: {
                        Authorization: `Basic ${credentials}`,
                        Accept: "application/json",
                        ...(body !== undefined
                            ? { "Content-Type": "application/json" }
                            : {}),
                    },
                    ...(body !== undefined
                        ? { body: JSON.stringify(body) }
                        : {}),
                    redirect: "error",
                    signal: AbortSignal.timeout(timeoutMs),
                },
            )
        } catch {
            throw new Error("Bifrost management request failed")
        }

        if (response.status === 404 && method === "GET") throw new MissingResource()
        if (!response.ok) {
            throw new Error(
                `Bifrost management API returned HTTP ${response.status}`,
            )
        }

        try {
            if (method === "DELETE") return
            return await response.json()
        } catch {
            throw new Error("Invalid Bifrost management JSON response")
        }
    }

    async listProviders(): Promise<
        ReadonlyArray<BifrostProviderSummary>
    > {
        const response = await this.request("/api/providers")

        return parseProviderList(response)
    }

    async createProvider(
        input: BifrostCreateProviderInput,
    ): Promise<BifrostProviderSummary> {
        const payload = buildCreateProviderPayload(input)

        const response = await this.request(
            "/api/providers",
            "POST",
            payload,
        )

        const provider = parseProviderRecord(response)

        if (provider.name !== input.provider) {
            throw new Error("Unexpected Bifrost provider identity")
        }

        return provider
    }

    async updateProvider(
        input: BifrostUpdateProviderInput,
    ): Promise<BifrostProviderSummary> {
        const providerId =
            input.baseProvider !== undefined
                ? validateCustomProviderId(input.provider)
                : validateProviderId(input.provider)

        const current = record(
            await this.request(`/api/providers/${encodeURIComponent(providerId)}`),
        )
        const payload = buildUpdateProviderPayload(
            current,
            input.baseURL,
            input.egressProxyUrl,
            input.baseProvider,
        )

        const response = await this.request(
            `/api/providers/${encodeURIComponent(providerId)}`,
            "PUT",
            payload,
        )

        const updated = parseProviderRecord(response)
        if (updated.name !== providerId) {
            throw new Error("Unexpected Bifrost provider identity")
        }

        return updated
    }

    async deleteProvider(provider: string): Promise<void> {
        const id = validateCustomProviderId(provider)
        const providers = await this.listProviders()
        if (!providers.some((entry) => entry.name === id)) {
            return
        }

        await this.request(`/api/providers/${encodeURIComponent(id)}`, "DELETE")
    }
    async createKey(
        input: BifrostCreateKeyInput,
    ): Promise<BifrostKeySummary> {
        const provider = validateProviderId(input.provider)
        const payload = buildCreateKeyPayload(input)

        const response = await this.request(
            `/api/providers/${encodeURIComponent(provider)}/keys`,
            "POST",
            payload,
        )

        const key = parseKeyRecord(response)

        if (key.name !== input.name.trim()) {
            throw new Error("Unexpected Bifrost key identity")
        }

        return key
    }
    async listProviderModels(
        input: BifrostDiscoverModelsInput,
    ): Promise<ReadonlyArray<BifrostModelSummary>> {
        const path = buildModelListPath(input)

        const response = await this.request(path)

        return parseModelList(
            response,
            input.provider,
            input.keyId,
        )
    }

    async refreshProviderKeyModels(
        input: BifrostDiscoverModelsInput,
    ): Promise<BifrostKeyDiscoveryStatus> {
        const path = buildModelRefreshPath(input)

        const response = await this.request(
            path,
            "POST",
            undefined,
            120_000,
        )

        const key = parseKeyDiscoveryStatus(response)

        if (key.id !== input.keyId) {
            throw new Error(
                "Unexpected Bifrost key identity",
            )
        }

        return key
    }

    async discoverModels(
        input: BifrostDiscoverModelsInput,
    ): Promise<ReadonlyArray<BifrostModelSummary>> {
        const key = await this.refreshProviderKeyModels(input)

        if (
            !key.enabled ||
            key.status !== "success"
        ) {
            throw new Error("Model discovery failed")
        }

        return this.listProviderModels(input)
    }

    async createScopedVirtualKey(
        scope: BifrostVirtualKeyScope,
    ): Promise<BifrostScopedVirtualKey> {
        const payload = buildVirtualKeyPayload(scope)

        const catalog = await this.listProviderModels({
            provider: scope.provider,
            keyId: scope.keyId,
        })

        assertModelsAccessible(scope.modelIds, catalog)

        const response = await this.request(
            "/api/governance/virtual-keys",
            "POST",
            payload,
        )

        const key = parseScopedVirtualKey(
            response,
            scope,
        )

        assertModelPermissionsMatch(
            scope.modelIds,
            key.modelIds,
        )

        return key
    }

    async syncVirtualKeyPermissions(
        input: BifrostSyncVirtualKeyInput,
    ): Promise<BifrostScopedVirtualKey> {
        const virtualKeyId = validateKeyId(
            input.virtualKeyId,
        )

        const path =
            `/api/governance/virtual-keys/${encodeURIComponent(virtualKeyId)}`

        const currentResponse = await this.request(path)

        const current = parseScopedVirtualKey(
            currentResponse,
            input,
        )

        if (current.id !== virtualKeyId) {
            throw new Error("Unexpected virtual key identity")
        }

        const payload = buildVirtualKeyPayload(
            input,
            current.providerConfigId,
        )

        const catalog = await this.listProviderModels({
            provider: input.provider,
            keyId: input.keyId,
        })

        assertModelsAccessible(
            input.modelIds,
            catalog,
        )

        const response = await this.request(
            path,
            "PUT",
            payload,
        )

        const updated = parseScopedVirtualKey(
            response,
            input,
        )

        if (updated.id !== virtualKeyId) {
            throw new Error("Unexpected virtual key identity")
        }

        assertModelPermissionsMatch(
            input.modelIds,
            updated.modelIds,
        )

        return updated
    }

    async verifyEndpoint(provider: string, baseURL?: string, customBase?: string) {
        const data = record(await this.request("/api/providers/" + validateProviderId(provider)))
        const config = data.network_config == null ? {} : record(data.network_config)
        const custom = data.custom_provider_config == null ? undefined : record(data.custom_provider_config)
        const url = config.base_url
        const expectedUrl = baseURL ? validateProviderBaseURL(baseURL) : undefined
        if (data.name !== provider || (url != null && typeof url !== "string") ||
            (url ? validateProviderBaseURL(String(url)) : undefined) !== expectedUrl ||
            (custom !== undefined) !== (customBase !== undefined) || custom?.base_provider_type !== customBase) {
            throw new Error("Provider endpoint does not match")
        }
    }

    async revokeOwned(provider: string, name: string, keyId?: string, virtualId?: string) {
        const path = "/api/providers/" + validateProviderId(provider) + "/keys"
        let payload: unknown
        try {
            payload = await this.request(path)
        } catch (error) {
            if (!(error instanceof MissingResource) || (await this.listProviders()).some(p => p.name === provider)) throw error
            payload = []
        }
        const rawKeys = Array.isArray(payload) ? payload : record(payload).keys
        const total = Array.isArray(payload) ? undefined : record(payload).total
        const keys = rawKeys === null && total === 0 ? [] : rawKeys
        if (!Array.isArray(keys) || (total !== undefined && total !== keys.length)) throw new Error("Incomplete key list")
        const matches = keys.map(parseKeyRecord).filter(k => k.name === name || k.id === keyId)
        const key = matches[0]
        if (matches.length > 1 || (key && (key.name !== name || (keyId && key.id !== keyId)))) {
            throw new Error("Key ownership mismatch")
        }
        const id = key?.id ?? keyId
        if (!id) return
        validateKeyId(id)
        const root = "/api/governance/virtual-keys"
        if (!virtualId) {
            const expected = "openagent-" + id
            const result = record(await this.request(root + "?search=" + expected + "&limit=100"))
            const rawEntries = result.virtual_keys
            const entries =
                rawEntries === null && (result.total_count === 0 || result.count === 0)
                    ? []
                    : rawEntries
            if (!Array.isArray(entries) || entries.length >= 100) throw new Error("Incomplete virtual key list")
            const found = entries.map(record).filter(k => k.name === expected)
            if (found.length > 1 || (found[0] && typeof found[0].id !== "string")) throw new Error("Ambiguous virtual key")
            if (found[0]) virtualId = validateKeyId(String(found[0].id))
        }
        if (virtualId) {
            const target = root + "/" + validateKeyId(virtualId)
            try {
                const current = parseScopedVirtualKey(await this.request(target), { provider, keyId: id, modelIds: [] })
                if (current.id !== virtualId) throw new Error("Virtual key ownership mismatch")
                await this.request(target, "DELETE")
            } catch (error) {
                if (!(error instanceof MissingResource)) throw error
            }
        }
        if (key) await this.request(path + "/" + id, "DELETE")
    }
}
