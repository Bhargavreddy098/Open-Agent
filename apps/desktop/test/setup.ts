import { ensureDomGlobals } from "./dom-env.ts"

ensureDomGlobals()

const { cleanup } = await import("@testing-library/react")
const { setPlatformOverride, VIEWPORT_PRESETS } = await import("../src/platform/index.ts")

export function setTestViewport(width: number, height: number): void {
  Object.defineProperty(window, "innerWidth", { value: width, configurable: true, writable: true })
  Object.defineProperty(window, "innerHeight", { value: height, configurable: true, writable: true })
}

export function cleanupDesktopTest() {
  cleanup()
  document.body.innerHTML = ""
  if (typeof globalThis.localStorage !== "undefined") {
    globalThis.localStorage.clear()
  }
  setPlatformOverride(undefined)
  setTestViewport(VIEWPORT_PRESETS.compact.width, VIEWPORT_PRESETS.compact.height)
}
