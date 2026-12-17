import { expect, test } from "bun:test"
import { randomBytes, randomUUID } from "node:crypto"
import { mkdtempSync, rmSync, writeFileSync } from "node:fs"
import { connect, createServer } from "node:net"
import { tmpdir } from "node:os"
import { join } from "node:path"
import { Secret } from "@openagent/ai"

import { BifrostManagementClient, type BifrostManagementOptions } from "../../src/gateway/bifrost/index.ts"
import { EgressBlockedError, startEgressGuard, type EgressGuardHandle } from "../../src/gateway/egress-guard.ts"
import { ProviderConnectionService } from "../../src/gateway/connections/service.ts"
import { SqliteConnectionStore } from "../../src/gateway/connections/store.ts"
import { createInferenceBridge } from "../../src/harness/freehand/index.ts"
import { InMemorySecretVault } from "../../src/storage/vault.ts"
import { createSidecarApp } from "../../src/server.ts"

const runAcceptance = process.env.OPENAGENT_RUN_BIFROST_ACCEPTANCE_TESTS === "1"
const BIFROST_IMAGE =
    "maximhq/bifrost@sha256:5968d007ba4f74ee01bc4ceb071decb9927a0b7bb43dbb9072208f75e2d522e3"
const UPSTREAM_INITIAL_KEY = "sk-acceptance-upstream-initial"
const UPSTREAM_ROTATED_KEY = "sk-acceptance-upstream-rotated"
const MODEL_ID = "acceptance-model"
const PROVIDER_ID = "acceptance"

const TEST_CA_CERT = `-----BEGIN CERTIFICATE-----
MIIDPzCCAiegAwIBAgIUMJN5uNf8WHqTWEDWo2QVIKRcmFowDQYJKoZIhvcNAQEL
BQAwJzElMCMGA1UEAwwcT3BlbkFnZW50IEFjY2VwdGFuY2UgVGVzdCBDQTAeFw0y
NjEyMTYxMTA0NTNaFw0zNjEyMTMxMTA0NTNaMCcxJTAjBgNVBAMMHE9wZW5BZ2Vu
dCBBY2NlcHRhbmNlIFRlc3QgQ0EwggEiMA0GCSqGSIb3DQEBAQUAA4IBDwAwggEK
AoIBAQCfT7QyEXT1ej4pGbTyEGDVN9SILdRV4YKc4GxACZs1YPRchNwaurLTtXWA
tjTgTBXKirinSBMKkMf2yZYpvn3nPTW1cKstT+3X39IW3oTgXYCQx9UycxotqK1X
dlSU7k0mvlUhfOOUItneeEsOrxy/8Gm0V5cO5T4XMlKVDC8LPJRBPI597m6bsR+Y
74zyOKA7bkYtDTmtN6nyhfcOl/f4ifLnuKNNKJrgUIgbnEHgErbsZhQNzcfnHngA
EUlmSzj+No9OeaqfSZ8l9p1P3+musA8uxEZZnt1SI/GvdAjjNTKhWavgGzJz6TjU
bym2WakK6XMbpCL87x3UwbybmemNAgMBAAGjYzBhMB0GA1UdDgQWBBR/d0OuOsgz
gIz6bCWGAz2ML/Y+FzAfBgNVHSMEGDAWgBR/d0OuOsgzgIz6bCWGAz2ML/Y+FzAP
BgNVHRMBAf8EBTADAQH/MA4GA1UdDwEB/wQEAwIBBjANBgkqhkiG9w0BAQsFAAOC
AQEALoveN7Gu/Tki+yDg0+QX3h1/1lQQ5kJ4/3C4toiGvSwMscKH/03pg2ZGG8Jj
K82RuxPfeGgALN3b1E/ZXlMOa/59ZStShtuig6b9u8PpZmkbzTO5lnlggejIxLb4
cdsEcEbg7Cd4zbLOUK9eLOUpEfhBXFl5qhYk677VG4fSMngIn7rerFwzcZdIL97T
zC1y5C6CC+hnKc2NAtoWEGugw8BXG2u+tGT1R3HFTa5pF8w5G9m0v4vL4K/QZH+4
kR3puTNleZtx8oMZc4rRcuGVVvPYQRlpLTVoC2wIEvKlrlwhxtNvMQYGnGONRq3h
AGR5bzHI09xVA/haF1uYd6WR4A==
-----END CERTIFICATE-----`

const TEST_LEAF_CERT = `-----BEGIN CERTIFICATE-----
MIIDVDCCAjygAwIBAgIUB8nTe0Qy6F08Bmc67NHvFpMGN8EwDQYJKoZIhvcNAQEL
BQAwJzElMCMGA1UEAwwcT3BlbkFnZW50IEFjY2VwdGFuY2UgVGVzdCBDQTAeFw0y
NjEyMTYxMTA0NTNaFw0zNjEyMTMxMTA0NTNaMBYxFDASBgNVBAMMC3B1YmxpYy50
ZXN0MIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8AMIIBCgKCAQEAsepyfNfeWhH1j1+A
zpie6xyD0phLsLAyEk87bp6AdVRtJUXdTkJfKODLd0BjYh9k/J6Rn2nw2dIPzjdf
Y/nJVLsIOdrQNJLJVE94pB43NesYzO8t8tHefBB5d0vwtXnM2rzud742K2N2RBOC
qgMH3yS1VH7fIuKwruqebfaCcFNdyYERbyuPexKKPNHxBp2Pn4ZZGjH0BywkhL3m
dl+wyKCfJ7mj+B5PPCO0zWm6Bw7mR5LUwyr/MBeY7wnByr4EbKSU76R9WUjy/FZe
9+HBmlo/KHY4TDfATme+KAdQh5BGRxs4/tISLIJdB9iH5cAuZgPPUMh6v1DO4n0/
pNijnwIDAQABo4GIMIGFMBYGA1UdEQQPMA2CC3B1YmxpYy50ZXN0MAkGA1UdEwQC
MAAwCwYDVR0PBAQDAgWgMBMGA1UdJQQMMAoGCCsGAQUFBwMBMB0GA1UdDgQWBBRO
W0e/jT4jbv69xDPyqTx9JH0VfzAfBgNVHSMEGDAWgBR/d0OuOsgzgIz6bCWGAz2M
L/Y+FzANBgkqhkiG9w0BAQsFAAOCAQEALZhUM6jMAvHN7NrOChDGmKzQcVHx8ne0
R85d6az3Cvj4vcRSxF+krnOqs0s/glA85avVUopM+zm/pQPnpdGyeCgcWjeLFmeO
GjLkkRFrVy+0NpcNygUXXsZFUeTF+eXAZ/Ag5EzGlALdAM5Rns5xJAFt3kKfOo/x
JJxEqiV15WXGozMNziUGamvMf0BjwXOhye6nn7MdP3uPm7dAUmCd5zpWx+WGZo53
pGxVThJHrrJWxvmYvyglH+sj058XIZArTtA2L+52M/ONY2yvWM+UO0GTOdU6mzS7
6yWvDuV41X9D5xYcp/K/wUXVCVgc1e3ppBEQExpBmaku89HGm/daCg==
-----END CERTIFICATE-----`

const TEST_LEAF_KEY = `-----BEGIN PRIVATE KEY-----
MIIEvQIBADANBgkqhkiG9w0BAQEFAASCBKcwggSjAgEAAoIBAQCx6nJ8195aEfWP
X4DOmJ7rHIPSmEuwsDISTztunoB1VG0lRd1OQl8o4Mt3QGNiH2T8npGfafDZ0g/O
N19j+clUuwg52tA0kslUT3ikHjc16xjM7y3y0d58EHl3S/C1eczavO53vjYrY3ZE
E4KqAwffJLVUft8i4rCu6p5t9oJwU13JgRFvK497Eoo80fEGnY+fhlkaMfQHLCSE
veZ2X7DIoJ8nuaP4Hk88I7TNaboHDuZHktTDKv8wF5jvCcHKvgRspJTvpH1ZSPL8
Vl734cGaWj8odjhMN8BOZ74oB1CHkEZHGzj+0hIsgl0H2IflwC5mA89QyHq/UM7i
fT+k2KOfAgMBAAECggEABuU7QrNrHrqLdd8RsvAfWKVmRoc4h8SMbEE94G+sMt/u
yv8GML5Jyd/Mgvav42GsHE5Y/oCwoQCPNELZI5rOvsXw760XXLJDs0zRNCsnoKNX
9rleYobXxJ8u1fzPe3kZA3FHHMT2fIACWWkYK1aqu29Ex92S8Fsw1daqBUEElS3V
QRKKZx+x084+den77tBy4xvbrVqFqUJCaNtZxLV/cdh1pYW87VLMWsW8JzM746rQ
30hWioMo/AueuIr5y+19OC5DXruyCUdMmRgCo6dHvsbQfb1vUQImTJigxa07Gtg9
9bcDRm3M8YlEEYp4PrDg/qTCtylJaMeD06U2TpcsoQKBgQD2vjxlQjg6VwbdL7Iq
n2Ajs/6sqCXp8XRIfhFDHKrB8mu87RHbbUquH0/TLfw7U47oa4OieTjSXOvuv+Hm
39rITEHpRkoqxbLTWrQpTaCrT+zKPOXAPd24PO8e/dDEvjlv7nbEjChVfMZwZ4eb
UVyq30hShCQFgfXjJxlHi13eewKBgQC4ly6NXlOW55Dj3RrARovdP+oqGyXwtV+a
ZtmGuIVYhzLrTUMm+VE+LsJARMfkZ9adS5wdcOFLJCSITZ/CCGO5VnWp8tH6/rCK
1F6B5OuuEiG9BzACfkeOcYdmfd3GPE171/CM5QySbC93bhHaUiivhIoqkJKpcN16
70rG72cYLQKBgH80xjhB8nEJSs2feFAHCG5/rk1fBuTcCWISNF4QGmyQyUCGTA1/
A+BO3j12WLJROrzSKPQLYOL66tuUayc2wzk+L0DPbw8sCyxxd65PigSn2ODOkngQ
rQz9xR2KJyY3F6+AFhTwWR7xi/CJP10wjgC9yjBYVaXNQXIRRzQeQo+fAoGAHYjj
A++RxFVs02ivPRCMlGwDlZUebvM2RsgqCepAO7f2J7wHAJdnrmFg51OaACu1JRnR
8sv64ED6L2zsIOmiuybgUL7vZg+WQ8BTFsmABCwWhd4+ikeWP25e0cFV2MARTb1x
WbnUVyFEPwG3jY0TwXGdgc38CWxro53iAw6PGkkCgYEA5Oeg/JBAGqgsocLus9OD
51VGJ8gpUQh6bSNZ+PLTry6ZHZFTIXb92jcfd/Uat45wCem5jlosKpQMqqSnllUr
nPvUbUWXBWqXuoTB1nsyCocsktonZF2MazhZ/4/JHUAEXOsrLkMKgRnq7epkw0NB
mQe4N1dS4wIHQDpAwReLAdE=
-----END PRIVATE KEY-----`

const docker = (args: ReadonlyArray<string>): string => {
    const result = Bun.spawnSync(["docker", ...args], { stdout: "pipe", stderr: "pipe" })
    if (result.exitCode !== 0) {
        throw new Error(`docker ${args[0]} failed: ${result.stderr.toString().trim().slice(0, 500)}`)
    }
    return result.stdout.toString().trim()
}

const waitForGateway = async (baseURL: string, containerName: string): Promise<void> => {
    const deadline = Date.now() + 60_000
    while (Date.now() < deadline) {
        try {
            const response = await fetch(`${baseURL}/health`, { signal: AbortSignal.timeout(2_000) })
            if (response.ok) return
        } catch (error: unknown) {
            void error
            await Bun.sleep(400)
            continue
        }
        await Bun.sleep(400)
    }
    let logs = ""
    try {
        logs = docker(["logs", containerName])
    } catch (error: unknown) {
        void error
    }
    throw new Error(`Isolated Bifrost container did not become healthy: ${logs.slice(-1000)}`)
}

const reservePort = async (): Promise<number> => {
    const server = createServer()
    const port = await new Promise<number>((resolve, reject) => {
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
    await new Promise<void>((resolve) => server.close(() => resolve()))
    return port
}

const waitFor = async (predicate: () => boolean, timeoutMs: number, label: string): Promise<void> => {
    const deadline = Date.now() + timeoutMs
    while (Date.now() < deadline) {
        if (predicate()) return
        await Bun.sleep(100)
    }
    throw new Error(`Timed out waiting for ${label}`)
}

interface UpstreamRequest {
    readonly method: string
    readonly path: string
    readonly authorization: string
    readonly body: Record<string, unknown> | null
}

interface SseEvent {
    readonly event: string
    readonly data: unknown
}

const parseSseEvents = (text: string): Array<SseEvent> => {
    const events: Array<SseEvent> = []
    for (const frame of text.split("\n\n")) {
        if (!frame.trim()) continue
        let eventName = "message"
        const dataLines: Array<string> = []
        for (const line of frame.split("\n")) {
            if (line.startsWith("event:")) {
                eventName = line.slice("event:".length).trim()
            } else if (line.startsWith("data:")) {
                dataLines.push(line.slice("data:".length).trimStart())
            }
        }
        if (dataLines.length === 0) continue
        const raw = dataLines.join("\n")
        try {
            events.push({ event: eventName, data: JSON.parse(raw) as unknown })
        } catch (error: unknown) {
            void error
            events.push({ event: eventName, data: raw })
        }
    }
    return events
}

const startUpstream = () => {
    const requests: Array<UpstreamRequest> = []
    let abortedCount = 0
    let streamMode: "normal" | "gated" = "normal"
    let releaseCurrentGate: (() => void) | null = null

    const server = Bun.serve({
        hostname: "127.0.0.1",
        port: 0,
        tls: { cert: TEST_LEAF_CERT, key: TEST_LEAF_KEY },
        async fetch(request) {
            const url = new URL(request.url)
            const auth = request.headers.get("authorization") ?? ""
            if (request.method === "GET" && url.pathname === "/v1/models") {
                requests.push({ method: "GET", path: url.pathname, authorization: auth, body: null })
                return Response.json({
                    object: "list",
                    data: [{ id: MODEL_ID, object: "model", created: 0, owned_by: "acceptance" }],
                })
            }
            if (request.method === "POST" && url.pathname === "/v1/chat/completions") {
                const raw = await request.text()
                let body: Record<string, unknown> | null = null
                try {
                    const parsed: unknown = JSON.parse(raw)
                    if (parsed !== null && typeof parsed === "object" && !Array.isArray(parsed)) {
                        body = parsed as Record<string, unknown>
                    }
                } catch (error: unknown) {
                    void error
                }
                requests.push({ method: "POST", path: url.pathname, authorization: auth, body })

                let aborted = false
                let streamCancelled = false
                let resolveGate: (() => void) | null = null
                const markAborted = (): void => {
                    if (aborted) return
                    aborted = true
                    abortedCount += 1
                    if (resolveGate !== null) {
                        const release = resolveGate
                        resolveGate = null
                        release()
                    }
                }
                if (request.signal.aborted) markAborted()
                request.signal.addEventListener("abort", markAborted, { once: true })

                const encoder = new TextEncoder()
                const stream = new ReadableStream<Uint8Array>({
                    async start(controller) {
                        const enqueueChunk = (payload: Record<string, unknown>): void => {
                            if (streamCancelled) return
                            controller.enqueue(encoder.encode(`data: ${JSON.stringify(payload)}\n\n`))
                        }
                        const baseChunk = {
                            id: "chatcmpl-acceptance",
                            object: "chat.completion.chunk",
                            created: 1,
                            model: MODEL_ID,
                        }
                        enqueueChunk({
                            ...baseChunk,
                            choices: [{ index: 0, delta: { role: "assistant", content: "Hello " }, finish_reason: null }],
                        })
                        if (streamMode === "gated") {
                            const gate = new Promise<void>((resolve) => {
                                resolveGate = resolve
                                if (aborted) {
                                    resolveGate = null
                                    resolve()
                                }
                            })
                            releaseCurrentGate = () => {
                                if (resolveGate !== null) {
                                    const release = resolveGate
                                    resolveGate = null
                                    release()
                                }
                            }
                            await gate
                            if (aborted || streamCancelled) return
                        }
                        enqueueChunk({
                            ...baseChunk,
                            choices: [{ index: 0, delta: { content: "from acceptance" }, finish_reason: null }],
                        })
                        enqueueChunk({
                            ...baseChunk,
                            choices: [{ index: 0, delta: {}, finish_reason: "stop" }],
                            usage: {
                                prompt_tokens: 7,
                                completion_tokens: 3,
                                total_tokens: 10,
                                prompt_tokens_details: { cached_tokens: 0, cache_write_tokens: 0 },
                                completion_tokens_details: { reasoning_tokens: 0 },
                            },
                        })
                        if (!streamCancelled) {
                            controller.enqueue(encoder.encode("data: [DONE]\n\n"))
                            controller.close()
                        }
                    },
                    cancel() {
                        streamCancelled = true
                        markAborted()
                    },
                })
                return new Response(stream, {
                    status: 200,
                    headers: { "Content-Type": "text/event-stream; charset=utf-8", "Cache-Control": "no-cache" },
                })
            }
            return new Response("Not found", { status: 404 })
        },
    })

    return {
        port: server.port ?? 0,
        requests,
        abortedCount: () => abortedCount,
        setStreamMode: (mode: "normal" | "gated") => {
            streamMode = mode
        },
        releaseGate: () => {
            const release = releaseCurrentGate
            releaseCurrentGate = null
            if (release !== null) release()
        },
        close: async () => {
            await server.stop(true)
        },
    }
}

interface SidecarInstance {
    readonly token: string
    readonly baseURL: string
    readonly store: SqliteConnectionStore
    readonly service: ProviderConnectionService
    readonly server: ReturnType<typeof Bun.serve>
    close: () => Promise<void>
}

interface AcceptanceRuntime {
    readonly containerName: string
    readonly baseURL: string
    readonly vault: InMemorySecretVault
    readonly upstream: ReturnType<typeof startUpstream>
    readonly startSidecar: () => SidecarInstance
    readonly restartGuard: () => Promise<void>
    readonly guardStats: () => { readonly blocked: number; readonly tunnelsOpened: number }
    readonly guardCredential: () => string
    readonly managementJson: (path: string) => Promise<unknown>
    readonly managementStatus: (path: string) => Promise<number>
    readonly listProviderKeys: (provider: string) => Promise<Array<Record<string, unknown>>>
    readonly close: () => Promise<void>
}

const startRuntime = async (): Promise<AcceptanceRuntime> => {
    const suffix = randomUUID().replaceAll("-", "").slice(0, 12)
    const containerName = `openagent-acceptance-${suffix}`
    const dataDir = mkdtempSync(join(tmpdir(), "openagent-acceptance-data-"))
    const sidecarDir = mkdtempSync(join(tmpdir(), "openagent-acceptance-sidecar-"))
    const username = "openagent-admin"
    const password = randomBytes(24).toString("hex")
    writeFileSync(join(dataDir, "pricing.json"), "{}")
    writeFileSync(join(dataDir, "model-parameters.json"), "{}")
    writeFileSync(join(dataDir, "ca.pem"), TEST_CA_CERT)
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
    const upstream = startUpstream()
    const startGuard = async (): Promise<EgressGuardHandle> =>
        startEgressGuard({
            resolveHost: async (hostname) => {
                if (hostname === "public.test") {
                    return [{ address: "93.184.216.34", family: 4 }]
                }
                throw new EgressBlockedError("Unexpected hostname in acceptance fixture")
            },
            connectUpstream: (address, upstreamPort) => {
                if (address === "93.184.216.34") {
                    return connect({ host: "127.0.0.1", port: upstream.port })
                }
                return connect({ host: address, port: upstreamPort })
            },
        })
    let guard = await startGuard()
    const port = await reservePort()
    const baseURL = `http://127.0.0.1:${port}`
    const vault = new InMemorySecretVault()
    const dbPath = join(sidecarDir, "connections.sqlite")
    const gatewayId = randomBytes(16).toString("hex")
    const basicAuth = Buffer.from(`${username}:${password}`, "utf8").toString("base64")

    const managementStatus = async (path: string): Promise<number> => {
        const response = await fetch(`${baseURL}${path}`, {
            headers: { Authorization: `Basic ${basicAuth}` },
            redirect: "error",
            signal: AbortSignal.timeout(15_000),
        })
        await response.arrayBuffer()
        return response.status
    }
    const managementJson = async (path: string): Promise<unknown> => {
        const response = await fetch(`${baseURL}${path}`, {
            headers: { Authorization: `Basic ${basicAuth}`, Accept: "application/json" },
            redirect: "error",
            signal: AbortSignal.timeout(15_000),
        })
        const text = await response.text()
        if (!response.ok) {
            throw new Error(`Management request failed (${response.status})`)
        }
        return JSON.parse(text) as unknown
    }
    const listProviderKeys = async (provider: string): Promise<Array<Record<string, unknown>>> => {
        const payload = await managementJson(`/api/providers/${provider}/keys`)
        if (Array.isArray(payload)) {
            return payload.filter((entry): entry is Record<string, unknown> =>
                entry !== null && typeof entry === "object",
            )
        }
        if (payload !== null && typeof payload === "object" && "keys" in payload) {
            const keys = (payload as { keys?: unknown }).keys
            if (Array.isArray(keys)) {
                return keys.filter((entry): entry is Record<string, unknown> =>
                    entry !== null && typeof entry === "object",
                )
            }
        }
        return []
    }

    const startSidecar = (): SidecarInstance => {
        const store = new SqliteConnectionStore(dbPath)
        const clientOptions: BifrostManagementOptions = {
            baseURL,
            username,
            password: Secret.make(password),
        }
        const client = new BifrostManagementClient(clientOptions)
        const proxyUrl = guard.proxyUrl("host.docker.internal")
        const service = new ProviderConnectionService(
            store,
            client,
            vault,
            { kind: "managed", id: gatewayId },
            proxyUrl,
        )
        const token = randomBytes(16).toString("hex")
        const app = createSidecarApp({
            token,
            connections: service,
            resolverOptions: { env: { BIFROST_BASE_URL: `${baseURL}/v1` } },
        })
        const server = Bun.serve({ hostname: "127.0.0.1", port: 0, fetch: app })
        const sidecarBaseURL = `http://127.0.0.1:${server.port}`
        return {
            token,
            baseURL: sidecarBaseURL,
            store,
            service,
            server,
            close: async () => {
                await server.stop(true)
                store.close()
            },
        }
    }

    try {
        const mountSource = dataDir.replaceAll("\\", "/")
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
            "--env",
            "SSL_CERT_FILE=/app/data/ca.pem",
            "--mount",
            `type=bind,source=${mountSource},target=/app/data`,
            "--publish",
            `127.0.0.1:${port}:8080`,
            "--add-host",
            "host.docker.internal:host-gateway",
            "--add-host",
            "public.test:127.0.0.1",
            BIFROST_IMAGE,
        ])
        await waitForGateway(baseURL, containerName)
    } catch (error: unknown) {
        try {
            docker(["rm", "-f", containerName])
        } catch (cleanupError: unknown) {
            void cleanupError
        }
        await guard.close()
        await upstream.close()
        rmSync(dataDir, { recursive: true, force: true })
        rmSync(sidecarDir, { recursive: true, force: true })
        throw error
    }

    return {
        containerName,
        baseURL,
        vault,
        upstream,
        startSidecar,
        restartGuard: async () => {
            await guard.close()
            guard = await startGuard()
        },
        guardStats: () => guard.stats,
        guardCredential: () => {
            const proxyUrl = new URL(guard.proxyUrl("host.docker.internal"))
            return decodeURIComponent(proxyUrl.password)
        },
        managementJson,
        managementStatus,
        listProviderKeys,
        close: async () => {
            try {
                docker(["rm", "-f", containerName])
            } finally {
                await guard.close()
                await upstream.close()
                rmSync(dataDir, { recursive: true, force: true })
                rmSync(sidecarDir, { recursive: true, force: true })
            }
        },
    }
}

test.skipIf(!runAcceptance)(
    "managed Bifrost acceptance workflow covers lifecycle, cancellation, restart, rotation, crash recovery, cleanup and Freehand bridge",
    async () => {
        const runtime = await startRuntime()
        const sidecarInstances: Array<SidecarInstance> = []
        let sidecar = runtime.startSidecar()
        sidecarInstances.push(sidecar)
        try {
            const api = async (
                path: string,
                method = "GET",
                body?: unknown,
                target = sidecar,
                signal?: AbortSignal,
            ): Promise<Response> =>
                fetch(`${target.baseURL}${path}`, {
                    method,
                    headers: {
                        Authorization: `Bearer ${target.token}`,
                        ...(body !== undefined ? { "Content-Type": "application/json" } : {}),
                    },
                    ...(body !== undefined ? { body: JSON.stringify(body) } : {}),
                    ...(signal !== undefined ? { signal } : {}),
                    redirect: "error",
                })

            const connectResponse = await api("/v1/provider-connections", "POST", {
                providerId: PROVIDER_ID,
                displayName: "Acceptance Provider",
                apiKey: UPSTREAM_INITIAL_KEY,
                baseURL: "https://public.test",
                customBaseProvider: "openai",
            })
            expect(connectResponse.status).toBe(201)
            const connectText = await connectResponse.text()
            expect(connectText).not.toContain(UPSTREAM_INITIAL_KEY)
            expect(connectText).not.toContain("sk-bf-")
            expect(connectText).not.toContain(runtime.guardCredential())
            const providerPayload = await runtime.managementJson(`/api/providers/${PROVIDER_ID}`)
            expect(JSON.stringify(providerPayload)).not.toContain(runtime.guardCredential())
            expect(JSON.stringify(providerPayload)).not.toContain(UPSTREAM_INITIAL_KEY)
            const connection = JSON.parse(connectText) as {
                id: string
                status: string
                modelIds: Array<string>
            }
            expect(connection.status).toBe("connected")
            expect(connection.modelIds).toContain(MODEL_ID)
            const modelId = connection.modelIds[0]
            if (modelId === undefined) throw new Error("Model discovery returned no models")
            const initialModelRequests = runtime.upstream.requests.filter((item) => item.path === "/v1/models")
            expect(initialModelRequests.length).toBeGreaterThanOrEqual(1)
            expect(initialModelRequests.every((item) => item.authorization === `Bearer ${UPSTREAM_INITIAL_KEY}`)).toBe(true)

            const initialKeys = await runtime.listProviderKeys(PROVIDER_ID)
            expect(initialKeys).toHaveLength(1)
            expect(String(initialKeys[0]?.name ?? "")).toStartWith("openagent-")
            const initialVirtualKeyId = sidecar.store.get(connection.id)?.virtualKeyId
            expect(initialVirtualKeyId).toBeDefined()
            const initialCredential = await sidecar.service.resolveCredential(connection.id, modelId)
            const initialVirtualKey = Secret.value(initialCredential.apiKey)
            expect(initialVirtualKey.length).toBeGreaterThan(0)
            expect(initialVirtualKey).not.toBe(UPSTREAM_INITIAL_KEY)

            const modelRequestCountBeforeCache = runtime.upstream.requests
                .filter((item) => item.path === "/v1/models").length
            const cachedModels = await api(`/v1/provider-connections/${connection.id}/models`)
            expect(cachedModels.status).toBe(200)
            const cachedBody = await cachedModels.json() as { source: string; models: Array<{ id: string }> }
            expect(cachedBody.source).toBe("cache")
            expect(cachedBody.models.map((item) => item.id)).toContain(modelId)
            expect(runtime.upstream.requests.filter((item) => item.path === "/v1/models"))
                .toHaveLength(modelRequestCountBeforeCache)

            const refreshResponse = await api(`/v1/provider-connections/${connection.id}/models/refresh`, "POST")
            expect(refreshResponse.status).toBe(200)
            const refreshBody = await refreshResponse.json() as { source: string }
            expect(refreshBody.source).toBe("remote")
            expect(runtime.upstream.requests.filter((item) => item.path === "/v1/models").length)
                .toBeGreaterThan(modelRequestCountBeforeCache)

            const runResponse = await api("/v1/agent/run", "POST", {
                connectionId: connection.id,
                model: modelId,
                prompt: "Say hello",
            })
            expect(runResponse.status).toBe(200)
            const runText = await runResponse.text()
            expect(runText).not.toContain(UPSTREAM_INITIAL_KEY)
            const runEvents = parseSseEvents(runText)
            const textDeltas = runEvents
                .filter((event) => event.event === "text-delta")
                .map((event) => (event.data as { text?: string }).text ?? "")
            expect(textDeltas.join("")).toBe("Hello from acceptance")
            expect(runEvents.find((event) => event.event === "turn-finish")?.data)
                .toMatchObject({ finish: { reason: "stop" } })
            const runFinishEvent = runEvents.find((event) => event.event === "run-finish")
            expect(runFinishEvent?.data).toMatchObject({ status: "completed" })
            expect((runFinishEvent?.data as { error?: unknown }).error).toBeUndefined()
            expect(runEvents.some((event) => event.event === "finish" || event.event === "error")).toBe(false)
            const streamedRequest = runtime.upstream.requests
                .filter((item) => item.path === "/v1/chat/completions")
                .at(-1)
            expect(streamedRequest?.authorization).toBe(`Bearer ${UPSTREAM_INITIAL_KEY}`)

            runtime.upstream.setStreamMode("gated")
            const cancelController = new AbortController()
            const cancelResponse = await api(
                "/v1/agent/run",
                "POST",
                { connectionId: connection.id, model: modelId, prompt: "Cancel this stream" },
                sidecar,
                cancelController.signal,
            )
            expect(cancelResponse.status).toBe(200)
            const reader = cancelResponse.body?.getReader()
            if (reader === undefined) throw new Error("Agent stream had no body")
            const decoder = new TextDecoder()
            let cancelBuffer = ""
            while (!cancelBuffer.includes("event: text-delta")) {
                const chunk = await reader.read()
                if (chunk.done) break
                if (chunk.value !== undefined) cancelBuffer += decoder.decode(chunk.value, { stream: true })
            }
            expect(cancelBuffer).toContain("event: text-delta")
            cancelController.abort()
            try {
                await reader.cancel()
            } catch (error: unknown) {
                void error
            }
            await waitFor(() => runtime.upstream.abortedCount() >= 1, 8_000, "upstream cancellation")
            runtime.upstream.releaseGate()
            runtime.upstream.setStreamMode("normal")
            expect(runtime.upstream.abortedCount()).toBeGreaterThanOrEqual(1)

            const credentialBeforeRestart = runtime.guardCredential()
            await sidecar.close()
            await runtime.restartGuard()
            expect(runtime.guardCredential()).not.toBe(credentialBeforeRestart)
            sidecar = runtime.startSidecar()
            sidecarInstances.push(sidecar)
            const tunnelCountBeforeRestart = runtime.guardStats().tunnelsOpened
            const listedAfterRestart = await api("/v1/provider-connections")
            expect(listedAfterRestart.status).toBe(200)
            const listedBody = await listedAfterRestart.json() as {
                connections: Array<{ id: string; status: string; modelIds: Array<string> }>
            }
            expect(listedBody.connections).toHaveLength(1)
            expect(listedBody.connections[0]?.status).toBe("connected")
            expect(listedBody.connections[0]?.modelIds).toContain(modelId)

            const postRestartRun = await api("/v1/agent/run", "POST", {
                connectionId: connection.id,
                model: modelId,
                prompt: "After restart",
            })
            expect(postRestartRun.status).toBe(200)
            const postRestartEvents = parseSseEvents(await postRestartRun.text())
            expect(postRestartEvents.some((event) => event.event === "text-delta")).toBe(true)
            expect(postRestartEvents.find((event) => event.event === "run-finish")?.data)
                .toMatchObject({ status: "completed" })
            expect(runtime.guardStats().tunnelsOpened).toBeGreaterThan(tunnelCountBeforeRestart)

            const rotateResponse = await api(`/v1/provider-connections/${connection.id}/rotate`, "POST", {
                apiKey: UPSTREAM_ROTATED_KEY,
            })
            expect(rotateResponse.status).toBe(200)
            const rotatedText = await rotateResponse.text()
            expect(rotatedText).not.toContain(UPSTREAM_ROTATED_KEY)
            expect(rotatedText).not.toContain("sk-bf-")
            const rotatedConnection = JSON.parse(rotatedText) as {
                status: string
                cleanupPending?: boolean
            }
            expect(rotatedConnection.status).toBe("connected")
            expect(rotatedConnection.cleanupPending).toBeUndefined()
            const rotatedCredential = await sidecar.service.resolveCredential(connection.id, modelId)
            const rotatedVirtualKey = Secret.value(rotatedCredential.apiKey)
            expect(rotatedVirtualKey).not.toBe(initialVirtualKey)
            const rotatedVirtualKeyId = sidecar.store.get(connection.id)?.virtualKeyId
            expect(rotatedVirtualKeyId).toBeDefined()
            expect(rotatedVirtualKeyId).not.toBe(initialVirtualKeyId)
            expect(await runtime.managementStatus(`/api/governance/virtual-keys/${initialVirtualKeyId ?? ""}`)).toBe(404)
            const oldKeyProbe = await fetch(`${runtime.baseURL}/v1/models`, {
                headers: { "x-bf-vk": initialVirtualKey },
                redirect: "error",
                signal: AbortSignal.timeout(15_000),
            })
            expect([401, 403]).toContain(oldKeyProbe.status)
            await oldKeyProbe.arrayBuffer()
            const keysAfterRotation = await runtime.listProviderKeys(PROVIDER_ID)
            expect(keysAfterRotation).toHaveLength(1)
            expect(String(keysAfterRotation[0]?.name ?? "")).toStartWith("openagent-")

            const refreshAfterRotation = await api(`/v1/provider-connections/${connection.id}/models/refresh`, "POST")
            expect(refreshAfterRotation.status).toBe(200)
            const latestModelRequest = runtime.upstream.requests
                .filter((item) => item.path === "/v1/models")
                .at(-1)
            expect(latestModelRequest?.authorization).toBe(`Bearer ${UPSTREAM_ROTATED_KEY}`)

            const hostSessionSecret = randomBytes(32).toString("hex")
            const bridge = createInferenceBridge({
                hostSessionSecret,
                trustedBifrostBaseUrl: `${runtime.baseURL}/v1`,
                resolveCredential: (connectionId, model) => sidecar.service.resolveCredential(connectionId, model),
                snapshot: {
                    pricingVersion: "acceptance-v1",
                    providerId: PROVIDER_ID,
                    pinnedModel: modelId,
                    contextWindow: 4096,
                    maxOutputTokens: 512,
                    inputRate: 100,
                    outputRate: 100,
                },
                ceilings: { requests: 5, tokens: 10_000, cost: 1_000_000 },
                connectionId: connection.id,
                pinnedModel: modelId,
                generation: "acceptance-gen-1",
                runId: "acceptance-run-1",
            })
            try {
                bridge.activateRun("acceptance-run-1")
                const bridgeResponse = await fetch(`${bridge.url}/chat/completions`, {
                    method: "POST",
                    headers: {
                        "Content-Type": "application/json",
                        "X-OpenAgent-Session": hostSessionSecret,
                        Authorization: `Bearer ${bridge.grant.bearerToken}`,
                    },
                    body: JSON.stringify({
                        model: modelId,
                        stream: true,
                        messages: [{ role: "user", content: "Hello from Freehand" }],
                    }),
                })
                expect(bridgeResponse.status).toBe(200)
                const bridgeText = await bridgeResponse.text()
                expect(bridgeText).toContain("[DONE]")
                const bridgeTextParts = parseSseEvents(bridgeText).map((event) => {
                    if (event.event !== "message") return ""
                    const data = event.data as { choices?: Array<{ delta?: { content?: string } }> }
                    return data.choices?.[0]?.delta?.content ?? ""
                })
                expect(bridgeTextParts.join("")).toBe("Hello from acceptance")
                expect(bridgeText).not.toContain(rotatedVirtualKey)
                expect(bridgeText).not.toContain(UPSTREAM_ROTATED_KEY)
                expect(bridge.ledger.spent.tokens).toBe(10)
                const bridgeRequest = runtime.upstream.requests
                    .filter((item) => item.path === "/v1/chat/completions")
                    .at(-1)
                expect(bridgeRequest?.authorization).toBe(`Bearer ${UPSTREAM_ROTATED_KEY}`)
                expect(String(bridgeRequest?.body?.model ?? "")).toContain(modelId)
            } finally {
                await bridge.close()
            }

            docker(["kill", runtime.containerName])
            const failedDuringCrash = await api("/v1/agent/run", "POST", {
                connectionId: connection.id,
                model: modelId,
                prompt: "During crash",
            })
            if (failedDuringCrash.status === 200) {
                const failedEvents = parseSseEvents(await failedDuringCrash.text())
                const failedFinish = failedEvents.find((event) => event.event === "run-finish")
                expect(failedFinish?.data).toMatchObject({ status: "error" })
                expect((failedFinish?.data as { error?: unknown }).error).toBeDefined()
            } else {
                expect([403, 502]).toContain(failedDuringCrash.status)
                await failedDuringCrash.arrayBuffer()
            }
            docker(["start", runtime.containerName])
            await waitForGateway(runtime.baseURL, runtime.containerName)
            const recoveredRun = await api("/v1/agent/run", "POST", {
                connectionId: connection.id,
                model: modelId,
                prompt: "After crash recovery",
            })
            expect(recoveredRun.status).toBe(200)
            const recoveredEvents = parseSseEvents(await recoveredRun.text())
            expect(recoveredEvents.some((event) => event.event === "text-delta")).toBe(true)
            expect(recoveredEvents.find((event) => event.event === "run-finish")?.data)
                .toMatchObject({ status: "completed" })

            docker(["stop", "-t", "1", runtime.containerName])
            const disconnectDuringOutage = await api(`/v1/provider-connections/${connection.id}`, "DELETE")
            expect(disconnectDuringOutage.status).toBe(502)
            const outageErrorText = await disconnectDuringOutage.text()
            expect(outageErrorText).not.toContain(UPSTREAM_ROTATED_KEY)
            expect(sidecar.service.getConnection(connection.id).status).toBe("disconnecting")
            docker(["start", runtime.containerName])
            await waitForGateway(runtime.baseURL, runtime.containerName)
            const recoverResponse = await api(`/v1/provider-connections/${connection.id}/recover`, "POST")
            expect(recoverResponse.status).toBe(200)
            const recoveredConnection = await recoverResponse.json() as { status: string; stale?: boolean }
            expect(recoveredConnection.status).toBe("disconnected")
            expect(recoveredConnection.stale).toBeUndefined()
            expect(await runtime.listProviderKeys(PROVIDER_ID)).toHaveLength(0)
            expect(await runtime.managementStatus(`/api/governance/virtual-keys/${rotatedVirtualKeyId ?? ""}`)).toBe(404)
            const recoveredRecord = sidecar.store.get(connection.id)
            expect(recoveredRecord?.status).toBe("disconnected")
            if (recoveredRecord !== undefined) {
                expect(await runtime.vault.getSecret(recoveredRecord.upstreamKeyName)).toBeNull()
            }
            await expect(sidecar.service.resolveCredential(connection.id, modelId)).rejects.toThrow()

            const reconnectResponse = await api("/v1/provider-connections", "POST", {
                providerId: PROVIDER_ID,
                displayName: "Acceptance Provider",
                apiKey: UPSTREAM_INITIAL_KEY,
                baseURL: "https://public.test",
                customBaseProvider: "openai",
            })
            expect(reconnectResponse.status).toBe(201)
            const reconnectBody = await reconnectResponse.json() as { id: string; status: string }
            expect(reconnectBody.id).toBe(connection.id)
            expect(reconnectBody.status).toBe("connected")
            expect(await runtime.listProviderKeys(PROVIDER_ID)).toHaveLength(1)
            const reconnectRun = await api("/v1/agent/run", "POST", {
                connectionId: connection.id,
                model: modelId,
                prompt: "After reconnect",
            })
            expect(reconnectRun.status).toBe(200)
            expect(parseSseEvents(await reconnectRun.text()).find((event) => event.event === "run-finish")?.data)
                .toMatchObject({ status: "completed" })

            const normalDisconnect = await api(`/v1/provider-connections/${connection.id}`, "DELETE")
            expect(normalDisconnect.status).toBe(200)
            const normalDisconnected = await normalDisconnect.json() as { status: string }
            expect(normalDisconnected.status).toBe("disconnected")
            expect(await runtime.listProviderKeys(PROVIDER_ID)).toHaveLength(0)
            const finalRecord = sidecar.store.get(connection.id)
            if (finalRecord !== undefined) {
                expect(await runtime.vault.getSecret(finalRecord.upstreamKeyName)).toBeNull()
            }

            const deleteResponse = await api(`/v1/provider-connections/${connection.id}/delete`, "POST")
            expect(deleteResponse.status).toBe(200)
            expect((await api("/v1/provider-connections")).status).toBe(200)
            const emptyList = await (await api("/v1/provider-connections")).json() as { connections: Array<unknown> }
            expect(emptyList.connections).toHaveLength(0)
            const providers = await runtime.managementJson("/api/providers") as {
                providers?: Array<{ name?: string }>
            }
            expect((providers.providers ?? []).some((item) => item.name === PROVIDER_ID)).toBe(false)
        } finally {
            for (const instance of sidecarInstances) {
                try {
                    await instance.close()
                } catch (error: unknown) {
                    void error
                }
            }
            await runtime.close()
        }
    },
    240_000,
)

