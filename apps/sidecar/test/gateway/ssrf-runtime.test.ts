import { describe, expect, test } from "bun:test"
import { randomBytes, randomUUID } from "node:crypto"
import { mkdtempSync, rmSync, writeFileSync } from "node:fs"
import { createServer, connect, type Server, type Socket } from "node:net"
import { tmpdir } from "node:os"
import { join } from "node:path"
import { Secret } from "@openagent/ai"

import {
    BifrostManagementClient,
    type BifrostManagementOptions,
} from "../../src/gateway/bifrost/index.ts"
import {
    EgressBlockedError,
    startEgressGuard,
    type EgressGuardHandle,
} from "../../src/gateway/egress-guard.ts"

const runRuntimeTests = process.env.OPENAGENT_RUN_SSRF_RUNTIME_TESTS === "1"
const BIFROST_IMAGE =
    "maximhq/bifrost@sha256:5968d007ba4f74ee01bc4ceb071decb9927a0b7bb43dbb9072208f75e2d522e3"

const PUBLIC_CERT = `-----BEGIN CERTIFICATE-----
MIIDDTCCAfWgAwIBAgIUIf1ibarMNK+bJEo9J5OOKmitjCIwDQYJKoZIhvcNAQEL
BQAwFjEUMBIGA1UEAwwLcHVibGljLnRlc3QwHhcNMjYxMjE2MTAzMjA4WhcNMjYx
MjE4MTAzMjA4WjAWMRQwEgYDVQQDDAtwdWJsaWMudGVzdDCCASIwDQYJKoZIhvcN
AQEBBQADggEPADCCAQoCggEBALjSHrZYs7a7t+gUKH6chVdbp/WyMpL0o/9izPH/
mzb12CyYv4Me5mIxsUwr4y/wmTYGQXL2j6GG7Lppqo5g4YT4AoF14Z0qNgAY6jH9
U21XC/PrnFyC04ryq98U0RShB/cU4BXCpZxsNAFqVUlk3tgSBVGDwkhlYcxx8WEF
i8bQpFE/VUe4U7+d9IP2k4q2hGjOxEq1IIVDfYNfe99BbRlFG6H0xxnYmkG8/zq9
aPXjYC0/mkdoDNMJLAYOlBot3zQzPV+x+8nPsBm4dw7BedBTngbn6IquY5QlohjS
ExtTRxwMYMgnuYP9OzOQA0VFiaAGv8LXvlF7hrYwIrbhGt8CAwEAAaNTMFEwHQYD
VR0OBBYEFFajz7xBygGobNrIjb6t6+eygGw4MB8GA1UdIwQYMBaAFFajz7xBygGo
bNrIjb6t6+eygGw4MA8GA1UdEwEB/wQFMAMBAf8wDQYJKoZIhvcNAQELBQADggEB
AHDTyxv0I8KS7lu4tcy/iRKiNbinShEVkIgykP7NcOSfHW5oi5P7aunnwYVVyLs2
LuH4oCfTIPUOeeindZqtMal7dO5lAD/OD5U1AgzJa6iDk0Q66TPmi0A2/AXGQZbM
HDCAtDu7KTKXsTZYmENxTGyj+o3A/udhOYC0EMk7EotS1kroUX8VIROFjUsYW3cq
VEH2WwHNGvmERDSHGNp945mc7qc69y0AMCVqql6CFk9qiP/LWYj5q3s6J32zxWih
OWQDvaQ7mNIhsW2nFDiNxnz4Mzy9eM512DjLmW+/kvFiIQWgSv0oGoN+cxJ2nFpU
VBGMlKpYk29VQ2okuyo1uuU=
-----END CERTIFICATE-----`

const PUBLIC_KEY = `-----BEGIN PRIVATE KEY-----
MIIEuwIBADANBgkqhkiG9w0BAQEFAASCBKUwggShAgEAAoIBAQC40h62WLO2u7fo
FCh+nIVXW6f1sjKS9KP/Yszx/5s29dgsmL+DHuZiMbFMK+Mv8Jk2BkFy9o+hhuy6
aaqOYOGE+AKBdeGdKjYAGOox/VNtVwvz65xcgtOK8qvfFNEUoQf3FOAVwqWcbDQB
alVJZN7YEgVRg8JIZWHMcfFhBYvG0KRRP1VHuFO/nfSD9pOKtoRozsRKtSCFQ32D
X3vfQW0ZRRuh9McZ2JpBvP86vWj142AtP5pHaAzTCSwGDpQaLd80Mz1fsfvJz7AZ
uHcOwXnQU54G5+iKrmOUJaIY0hMbU0ccDGDIJ7mD/TszkANFRYmgBr/C175Re4a2
MCK24RrfAgMBAAECgf8LG8Fvhme6vQGR7vZZelJ/th0l3t+3X7k84YpJROqiqRDG
q+oL+eU16YfnkPWu3+G6+oN28/CRGVg+H6yld9ZGfDdTZS8ZYo+Ajvn4dk18d5+B
f/xSl/SrFZi8ibtPzPiEh+qPbewD4q1Q1450NDQFLgtFmcUkhk8xcOaRJdUX0w+i
eWEMzKV9vs8jtFeo5SDbC5CBbJNqt96uNUDjcc9Rt+CsaujilihqVaml8oyaYeKz
vIumIHo27FZfSeDmwxVQiO+rXfHOATV60z3O6tAgXQpfu5HWoZ1mjw2u8uZkwOpW
87ju/rydPlahwhOSARUFv7qROV6CJoz/+GX31TkCgYEA+xCcyOFN0viQCH9464Ls
TjWLMcsVUDWlJv9/GcaQ7JaRRuDIW/M4bJRwaOvxL88w9NX71MedZr6rsLjS8PYy
m/4trPrwicQR4zutUQRQqSyiJCxDlW1fT9tJFA14HcBHNfrivDDfnko2bxbne0oV
fx2LxklC3hJFyoSuUJA1tNcCgYEAvHQo1Uxfiyr0NOEbEtMGZkwAd5ll9DtX9XkB
qIkSwVc6XbJfdVbf0QoHo57l0YCsfMVNduKiF4f4on393JDFDYMBjF3T9ERtXie3
48gTSldNEevp2nxgznFhoqhFvH2I43kRYW6fDXp1Lo7jYMVDoslpS8v79N1Arer+
4mahATkCgYAmp1YcL2P1+ULjrAyH5e5P1DqL/gJYCQpWSLve0g15/2x6hx0R2w5y
2R+9Z6YIgFO/Pjq5dcosCWsRmEMRyjXcgnOx0Ci8bS172LJEaO+qPC7ydsYo+V/V
QaOsrK4zlmjgTLIf2z5ydmaPD+2vs6Y/neLpMlpTKmkIVwknaix6nQKBgQCndxnq
Icoto2gLrZYfbkMbmKI5palCFZIeYv+kQtrV0KvfI2lMnnyaCC2tqsBTIeMlpTcn
VFHyUzQRQaDb5hIV5br0f1SglkYSC32P/vWVdGraaCgRrcFg8sRuhNYjn/KLIcTe
Li1NDusfCn7oOaPW/uCBKK2ndQ3K/y6tBcJBkQKBgAcQfpnzEiG3e9UDe00Y2bzF
aAa2h9mzK6bK23YXOZm+xjhnrHxveVldMz6xelvbXWd1u/GUwJjOF5LyB7gMu26j
2A/cbBAY1CIZigfAk9qCH7lalA6nQbgZ5vNa7dqIx0sQ8Ofe6S6ZI6Y9kqbLY8BQ
znNBLDAgfHF6QdNT/eDR
-----END PRIVATE KEY-----`

const listenServer = async (server: Server): Promise<number> =>
    new Promise((resolve, reject) => {
        server.once("error", reject)
        server.listen(0, "127.0.0.1", () => {
            const address = server.address()
            if (address === null || typeof address === "string") {
                reject(new Error("Server did not bind a TCP port"))
                return
            }
            resolve(address.port)
        })
    })

const reservePort = async (): Promise<number> => {
    const server = createServer()
    const port = await listenServer(server)
    await new Promise<void>((resolve) => server.close(() => resolve()))
    return port
}

const startTcpCanary = async () => {
    let connections = 0
    const sockets = new Set<Socket>()
    const server = createServer((socket) => {
        connections += 1
        sockets.add(socket)
        socket.once("close", () => sockets.delete(socket))
        socket.once("error", () => {})
        socket.end("HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
    })
    const port = await listenServer(server)
    return {
        port,
        connections: () => connections,
        close: async () => {
            for (const socket of sockets) socket.destroy()
            await new Promise<void>((resolve) => server.close(() => resolve()))
        },
    }
}

const waitForGateway = async (baseURL: string, containerName: string): Promise<void> => {
    const deadline = Date.now() + 60_000
    while (Date.now() < deadline) {
        try {
            const response = await fetch(`${baseURL}/health`, {
                signal: AbortSignal.timeout(2_000),
            })
            if (response.ok) return
        } catch {
            continue
        }
        await new Promise((resolve) => setTimeout(resolve, 400))
    }
    let logs = ""
    try {
        logs = docker(["logs", containerName])
    } catch (logError) {
        void logError
    }
    throw new Error(`Isolated Bifrost container did not become healthy: ${logs.slice(-1000)}`)
}

const docker = (args: ReadonlyArray<string>): string => {
    const result = Bun.spawnSync(["docker", ...args], {
        stdout: "pipe",
        stderr: "pipe",
    })
    if (result.exitCode !== 0) {
        throw new Error(
            `docker ${args[0]} failed: ${result.stderr.toString().trim().slice(0, 500)}`,
        )
    }
    return result.stdout.toString().trim()
}

interface RuntimeContext {
    readonly client: BifrostManagementClient
    readonly guard: EgressGuardHandle
    readonly guardProxyUrl: string
    readonly blockedCanary: Awaited<ReturnType<typeof startTcpCanary>>
    readonly publicRequests: Array<string>
    readonly setRedirectTo: (target: string | null) => void
    readonly createGuardedProvider: (
        provider: string,
        baseURL: string,
        extraNetwork?: Record<string, unknown>,
    ) => Promise<void>
    readonly discoverModels: (provider: string) => Promise<unknown>
}

const startRuntime = async (): Promise<{ context: RuntimeContext; close: () => Promise<void> }> => {
    const suffix = randomUUID().replaceAll("-", "").slice(0, 12)
    const containerName = `openagent-ssrf-${suffix}`
    const dataDir = mkdtempSync(join(tmpdir(), "openagent-ssrf-"))
    const username = "openagent-admin"
    const password = randomBytes(24).toString("hex")
    writeFileSync(join(dataDir, "pricing.json"), "{}")
    writeFileSync(join(dataDir, "model-parameters.json"), "{}")
    writeFileSync(
        join(dataDir, "config.json"),
        JSON.stringify({
            disable_onboarding: true,
            encryption_key: randomBytes(32).toString("hex"),
            auth_config: {
                is_enabled: true,
                admin_username: username,
                admin_password: password,
            },
            framework: {
                pricing: {
                    pricing_url: "file:///app/data/pricing.json",
                    model_parameters_url: "file:///app/data/model-parameters.json",
                    pricing_sync_interval: 86400,
                    mcp_library_sync_interval: 0,
                    live_models_sync_interval: 0,
                },
            },
        }),
    )
    const port = await reservePort()
    const baseURL = `http://127.0.0.1:${port}`
    const blockedCanary = await startTcpCanary()
    const publicRequests: Array<string> = []
    let redirectTo: string | null = null
    const publicCanary = Bun.serve({
        hostname: "127.0.0.1",
        port: 0,
        tls: { cert: PUBLIC_CERT, key: PUBLIC_KEY },
        fetch(request) {
            const path = new URL(request.url).pathname
            publicRequests.push(path)
            if (redirectTo !== null) {
                return new Response(null, {
                    status: 302,
                    headers: { Location: redirectTo },
                })
            }
            return Response.json({
                object: "list",
                data: [{ id: "public-model", object: "model", created: 0, owned_by: "test" }],
            })
        },
    })
    const publicPort = publicCanary.port ?? 0
    const guard = await startEgressGuard({
        resolveHost: async (hostname) => {
            switch (hostname) {
                case "blocked.test":
                case "rebind.test":
                    return [{ address: "127.0.0.1", family: 4 }]
                case "mixed.test":
                    return [
                        { address: "93.184.216.34", family: 4 },
                        { address: "127.0.0.1", family: 4 },
                    ]
                case "public.test":
                    return [{ address: "93.184.216.34", family: 4 }]
                default:
                    throw new EgressBlockedError("Unexpected hostname in runtime fixture")
            }
        },
        connectUpstream: (address, upstreamPort) => {
            if (address === "93.184.216.34") {
                return connect({ host: "127.0.0.1", port: publicPort })
            }
            return connect({ host: address, port: upstreamPort })
        },
    })
    const guardProxyUrl = guard.proxyUrl("host.docker.internal")
    const mountSource = dataDir.replaceAll("\\", "/")
    try {
        docker([
            "run",
            "-d",
            "--pull=never",
            "--name",
            containerName,
            "--user",
            "1000:0",
            "--restart",
            "no",
            "--cap-drop",
            "ALL",
            "--security-opt",
            "no-new-privileges",
            "--read-only",
            "--tmpfs",
            "/tmp:rw,noexec,nosuid,nodev,size=64m",
            "--mount",
            `type=bind,source=${mountSource},target=/app/data`,
            "--publish",
            `127.0.0.1:${port}:8080`,
            "--add-host",
            "host.docker.internal:host-gateway",
            "--add-host",
            "blocked.test:127.0.0.1",
            "--add-host",
            "mixed.test:127.0.0.1",
            "--add-host",
            "rebind.test:127.0.0.1",
            "--add-host",
            "public.test:127.0.0.1",
            BIFROST_IMAGE,
        ])
        await waitForGateway(baseURL, containerName)
    } catch (error) {
        try {
            docker(["rm", "-f", containerName])
        } catch (cleanupError) {
            void cleanupError
        }
        await guard.close()
        await blockedCanary.close()
        publicCanary.stop(true)
        rmSync(dataDir, { recursive: true, force: true })
        throw error
    }

    const options: BifrostManagementOptions = {
        baseURL,
        username,
        password: Secret.make(password),
    }
    const client = new BifrostManagementClient(options)
    const managementRequest = async (
        path: string,
        method: "GET" | "POST" | "PUT",
        body?: Record<string, unknown>,
    ): Promise<Response> => {
        const credentials = Buffer.from(`${username}:${password}`, "utf8").toString("base64")
        return fetch(`${baseURL}${path}`, {
            method,
            headers: {
                Authorization: `Basic ${credentials}`,
                ...(body ? { "Content-Type": "application/json" } : {}),
            },
            ...(body ? { body: JSON.stringify(body) } : {}),
            redirect: "error",
            signal: AbortSignal.timeout(30_000),
        })
    }
    const createGuardedProvider = async (
        provider: string,
        providerBaseURL: string,
        extraNetwork: Record<string, unknown> = {},
    ) => {
        const response = await managementRequest("/api/providers", "POST", {
            provider,
            custom_provider_config: {
                base_provider_type: "openai",
                is_key_less: false,
                allowed_requests: {
                    list_models: true,
                    chat_completion: true,
                    chat_completion_stream: true,
                },
            },
            network_config: {
                base_url: providerBaseURL,
                allow_private_network: false,
                default_request_timeout_in_seconds: 10,
                max_retries: 0,
                retry_backoff_initial: "500ms",
                retry_backoff_max: "5s",
                stream_idle_timeout_in_seconds: 10,
                keep_alive_timeout_in_seconds: 10,
                max_conns_per_host: 100,
                ...extraNetwork,
            },
            proxy_config: { type: "http", url: guardProxyUrl },
        })
        const text = await response.text()
        if (!response.ok) {
            throw new Error(`Provider creation failed (${response.status}): ${text.slice(0, 300)}`)
        }
    }
    const discoverModels = async (provider: string): Promise<unknown> => {
        const key = await client.createKey({
            provider,
            name: `${provider}-key`,
            apiKey: Secret.make("sk-runtime-test"),
        })
        return client.discoverModels({ provider, keyId: key.id })
    }

    return {
        context: {
            client,
            guard,
            guardProxyUrl,
            blockedCanary,
            publicRequests,
            setRedirectTo: (target) => {
                redirectTo = target
            },
            createGuardedProvider,
            discoverModels,
        },
        close: async () => {
            try {
                docker(["rm", "-f", containerName])
            } finally {
                await guard.close()
                await blockedCanary.close()
                publicCanary.stop(true)
                rmSync(dataDir, { recursive: true, force: true })
            }
        },
    }
}

describe("SSRF runtime enforcement against isolated managed Bifrost", () => {
    test.skipIf(!runRuntimeTests)(
        "blocks prohibited destinations at connection time and allows authorized public tunnels",
        async () => {
            const runtime = await startRuntime()
            const { context } = runtime
            try {
                const blockedBefore = context.guard.stats.blocked
                const suffix = () => randomUUID().replaceAll("-", "").slice(0, 10)

                const blockedProvider = `ssrf-blocked-${suffix()}`
                await context.createGuardedProvider(
                    blockedProvider,
                    `https://blocked.test:${context.blockedCanary.port}`,
                )
                await expect(context.discoverModels(blockedProvider)).rejects.toThrow()
                expect(context.blockedCanary.connections()).toBe(0)
                expect(context.guard.stats.blocked).toBeGreaterThan(blockedBefore)

                const mixedProvider = `ssrf-mixed-${suffix()}`
                await context.createGuardedProvider(
                    mixedProvider,
                    `https://mixed.test:${context.blockedCanary.port}`,
                )
                await expect(context.discoverModels(mixedProvider)).rejects.toThrow()
                expect(context.blockedCanary.connections()).toBe(0)

                const rebindProvider = `ssrf-rebind-${suffix()}`
                await context.createGuardedProvider(
                    rebindProvider,
                    `https://rebind.test:${context.blockedCanary.port}`,
                )
                await expect(context.discoverModels(rebindProvider)).rejects.toThrow()
                expect(context.blockedCanary.connections()).toBe(0)

                const loopbackProvider = `ssrf-loopback-${suffix()}`
                await context.createGuardedProvider(
                    loopbackProvider,
                    `https://127.0.0.1:${context.blockedCanary.port}`,
                )
                await expect(context.discoverModels(loopbackProvider)).rejects.toThrow()
                expect(context.blockedCanary.connections()).toBe(0)

                const publicProvider = `ssrf-public-${suffix()}`
                await context.createGuardedProvider(
                    publicProvider,
                    "https://public.test",
                    { insecure_skip_verify: true },
                )
                const models = await context.discoverModels(publicProvider)
                expect(JSON.stringify(models)).toContain("public-model")
                expect(context.guard.stats.tunnelsOpened).toBeGreaterThan(0)
                expect(context.publicRequests).toContain("/v1/models")

                const prefixProvider = `ssrf-prefix-${suffix()}`
                await context.createGuardedProvider(
                    prefixProvider,
                    "https://public.test/proxy/v2",
                    { insecure_skip_verify: true },
                )
                const prefixedModels = await context.discoverModels(prefixProvider)
                expect(JSON.stringify(prefixedModels)).toContain("public-model")
                expect(context.publicRequests).toContain("/proxy/v2/v1/models")

                context.setRedirectTo(
                    `https://rebind.test:${context.blockedCanary.port}/v1/models`,
                )
                await expect(context.discoverModels(publicProvider)).rejects.toThrow()
                expect(context.blockedCanary.connections()).toBe(0)
            } finally {
                await runtime.close()
            }
        },
        120_000,
    )
})
