import { startSidecarServer, type SidecarServerHandle } from "./server.ts"

interface ReadyHandshake {
  readonly type: "ready"
  readonly host: "127.0.0.1"
  readonly port: number
}

const run = async (): Promise<void> => {
  const token = process.env.OPENAGENT_SIDECAR_TOKEN
  if (typeof token !== "string" || token.trim().length === 0) {
    console.error("Missing required OPENAGENT_SIDECAR_TOKEN environment variable")
    process.exit(1)
  }

  let handle: SidecarServerHandle | undefined
  try {
    handle = await startSidecarServer({
      token: token.trim(),
      host: "127.0.0.1",
      port: 0,
      enableFixtureTools: process.env.OPENAGENT_ENABLE_FIXTURE_TOOL === "1",
    })

    const ready: ReadyHandshake = {
      type: "ready",
      host: handle.host,
      port: handle.port,
    }
    process.stdout.write(`${JSON.stringify(ready)}\n`)

    const shutdown = async (): Promise<void> => {
      try {
        await handle?.close()
      } catch (closeError: unknown) {
        const message = closeError instanceof Error ? closeError.message : String(closeError)
        console.error(`Error stopping sidecar server: ${message}`)
      } finally {
        process.exit(0)
      }
    }

    process.once("SIGINT", () => {
      void shutdown()
    })
    process.once("SIGTERM", () => {
      void shutdown()
    })
  } catch (error: unknown) {
    const message = error instanceof Error ? error.message : String(error)
    console.error(`Failed to start sidecar server: ${message}`)
    if (handle !== undefined) {
      try {
        await handle.close()
      } catch (closeErr: unknown) {
        void closeErr
      }
    }
    process.exit(1)
  }
}

void run()
