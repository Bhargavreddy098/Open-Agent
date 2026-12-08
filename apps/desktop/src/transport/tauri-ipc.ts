import { invoke } from "@tauri-apps/api/core"
import type { SidecarConnection, SidecarStatus, TypedIpcError } from "../types/sidecar.ts"

export interface SidecarIpcBridge {
  getSidecarConnection(): Promise<SidecarConnection>
  getSidecarStatus(): Promise<SidecarStatus>
  restartSidecar(): Promise<SidecarConnection>
  openExternalUrl?(url: string): Promise<void>
}

export class IpcCommandError extends Error {
  readonly code: string

  constructor(code: string, message: string, options?: { readonly cause?: unknown }) {
    super(message, options)
    this.name = "IpcCommandError"
    this.code = code
  }
}

const toIpcCommandError = (error: unknown, command: string): IpcCommandError => {
  if (typeof error === "object" && error !== null && "code" in error && "message" in error) {
    const typed = error as Partial<TypedIpcError>
    const code = typeof typed.code === "string" ? typed.code : "IPC_ERROR"
    const message = typeof typed.message === "string" ? typed.message : `Tauri IPC "${command}" failed`
    return new IpcCommandError(code, message, { cause: error })
  }
  if (error instanceof Error) {
    return new IpcCommandError("IPC_ERROR", error.message, { cause: error })
  }
  return new IpcCommandError("IPC_ERROR", typeof error === "string" ? error : `Tauri IPC "${command}" failed`, {
    cause: error,
  })
}

/**
 * Creates the production Tauri v2 invoke()-backed IPC bridge.
 */
export const createTauriIpcBridge = (): SidecarIpcBridge => ({
  async getSidecarConnection(): Promise<SidecarConnection> {
    try {
      return await invoke<SidecarConnection>("get_sidecar_connection")
    } catch (error: unknown) {
      throw toIpcCommandError(error, "get_sidecar_connection")
    }
  },
  async getSidecarStatus(): Promise<SidecarStatus> {
    try {
      return await invoke<SidecarStatus>("get_sidecar_status")
    } catch (error: unknown) {
      throw toIpcCommandError(error, "get_sidecar_status")
    }
  },
  async restartSidecar(): Promise<SidecarConnection> {
    try {
      return await invoke<SidecarConnection>("restart_sidecar")
    } catch (error: unknown) {
      throw toIpcCommandError(error, "restart_sidecar")
    }
  },
  async openExternalUrl(url: string): Promise<void> {
    try {
      await invoke<void>("open_external_url", { url })
    } catch (error: unknown) {
      throw toIpcCommandError(error, "open_external_url")
    }
  },
})
