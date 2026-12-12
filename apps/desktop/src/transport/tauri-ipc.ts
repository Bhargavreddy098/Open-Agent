import { invoke } from "@tauri-apps/api/core"
import type { SidecarConnection, SidecarStatus, TypedIpcError } from "../contracts/sidecar.ts"

export interface SidecarIpcBridge {
  readonly isBrowserPreview?: boolean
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
export const createTauriIpcBridge = (): SidecarIpcBridge => {
  const runtime = typeof window !== "undefined" && "__TAURI_INTERNALS__" in window
    ? window.__TAURI_INTERNALS__
    : undefined
  const isBrowserPreview = !runtime || typeof runtime !== "object" ||
    !("invoke" in runtime) || typeof runtime.invoke !== "function"

  const invokeCommand: typeof invoke = async (command, args, options) => {
    if (isBrowserPreview) {
      throw new IpcCommandError("BROWSER_PREVIEW", "Browser Preview (Tauri runtime unavailable)")
    }
    try {
      return await invoke(command, args, options)
    } catch (error: unknown) {
      throw toIpcCommandError(error, command)
    }
  }
  return {
    isBrowserPreview,
    getSidecarConnection: () => invokeCommand<SidecarConnection>("get_sidecar_connection"),
    getSidecarStatus: () => invokeCommand<SidecarStatus>("get_sidecar_status"),
    restartSidecar: () => invokeCommand<SidecarConnection>("restart_sidecar"),
    openExternalUrl: (url) => invokeCommand<void>("open_external_url", { url }),
  }
}
