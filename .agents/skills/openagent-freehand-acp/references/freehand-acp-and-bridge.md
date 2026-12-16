# Freehand ACP, Bridge, and Relay Reference

Verified against `apps/sidecar/src/harness/freehand/*` and `integrations/freehand/*`.

## 1. Bounds & Constants

| Component | Constant / Limit | Value | Source |
|---|---|---|---|
| Startup record | `MAX_STARTUP_RECORD_BYTES` | `4096` bytes (4-byte BE length) | `worker.py`, `process-contracts.ts` |
| ACP frame | `MAX_FRAME_BYTES` | `16 MiB` | `acp-client.ts` |
| ACP notification queue | `MAX_QUEUED_NOTIFICATIONS` / bytes | `128` entries / `32 MiB` | `acp-client.ts` |
| Bridge HTTP bounds | Header / Body / SSE event | `16 KiB` / `16 MiB` / `16 MiB` | `inference-bridge.ts` |
| Relay framing | `MAX_RELAY_RECORD_BYTES` / chunk | `96 KiB` / `64 KiB` | `inference-bridge.ts`, `loopback_relay.py` |
| Grant & retry bounds | `GRANT_TTL_MS` / retry watchdog | `15 min` / `3` failures / `10 s` | `inference-bridge.ts` |

## 2. Trust Domain Isolation

| Domain | Credential Held | Network Reachability |
|---|---|---|
| Freehand worker (`worker.py`) | Ephemeral HMAC bearer grant only | Loopback relay + tool bridge only |
| Host relay + Inference bridge | Vault-resolved `x-bf-vk` (`Secret`) in memory | Bifrost origin (`validateTrustedInferenceUrl`) |
| Sidecar host (`SandboxManager`) | Sidecar bearer token | Local Docker CLI (`DOCKER_*` stripped) |

## 3. Handshake-Only vs Inference Mode

- **`handshakeOnly: true`**: No relay or HMAC grant is started; `session/prompt` is rejected locally (`OpenAgent` protocol inspection only).
- **`handshakeOnly: false`**: Pins `provider = "openai-chat"`, `api_base = <relayOrigin>`, `api_key_env = "OPENAGENT_WORKER_GRANT"`, and `pinnedModel`. The worker never controls target URL, provider, or model routing.
