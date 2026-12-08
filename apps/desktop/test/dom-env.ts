import { GlobalWindow } from "happy-dom"

const PRESERVED_GLOBALS = new Set([
  "globalThis",
  "global",
  "console",
  "process",
  "Buffer",
  "setTimeout",
  "clearTimeout",
  "setInterval",
  "clearInterval",
  "setImmediate",
  "clearImmediate",
  "queueMicrotask",
  "fetch",
  "Request",
  "Response",
  "Headers",
  "URL",
  "URLSearchParams",
  "TextEncoder",
  "TextDecoder",
  "AbortController",
  "AbortSignal",
  "ReadableStream",
  "WritableStream",
  "TransformStream",
  "crypto",
  "Error",
  "TypeError",
  "RangeError",
  "SyntaxError",
  "DOMException",
  "Array",
  "Object",
  "Function",
  "Promise",
  "Map",
  "Set",
  "WeakMap",
  "WeakSet",
  "Symbol",
  "Reflect",
  "Proxy",
  "Math",
  "JSON",
  "Date",
  "RegExp",
  "Number",
  "String",
  "Boolean",
  "BigInt",
  "Infinity",
  "NaN",
  "undefined",
])

let installed = false

export const ensureDomGlobals = (): void => {
  if (installed) {
    return
  }
  const win = new GlobalWindow({ url: "http://localhost:1420/" })
  const globals = globalThis as Record<string, unknown>

  globals.window = win
  const winRecord = win as unknown as Record<string, unknown>
  for (const key of Object.getOwnPropertyNames(win)) {
    if (PRESERVED_GLOBALS.has(key) || key in globals) {
      continue
    }
    const descriptor = Object.getOwnPropertyDescriptor(winRecord, key)
    if (descriptor && descriptor.value !== undefined) {
      globals[key] = descriptor.value
    }
  }

  for (const explicitKey of [
    "document",
    "navigator",
    "location",
    "localStorage",
    "HTMLElement",
    "HTMLInputElement",
    "HTMLTextAreaElement",
    "HTMLButtonElement",
    "HTMLFormElement",
    "Element",
    "Node",
    "Text",
    "Comment",
    "DocumentFragment",
    "Event",
    "CustomEvent",
    "UIEvent",
    "FocusEvent",
    "InputEvent",
    "KeyboardEvent",
    "MouseEvent",
    "MutationObserver",
    "HTMLDialogElement",
    "requestAnimationFrame",
    "cancelAnimationFrame",
  ]) {
    if (winRecord[explicitKey] !== undefined) {
      globals[explicitKey] = winRecord[explicitKey]
    }
  }
  if (globals.CSS === undefined) {
    globals.CSS = {
      escape: (value: string): string =>
        value.replace(/([^\w-])/g, (ch) => `\\${ch}`),
    }
  }
  const dialogProto = (
    win.HTMLDialogElement as unknown as {
      prototype?: {
        showModal?: () => void
        close?: () => void
      }
    }
  )?.prototype
  if (dialogProto) {
    if (typeof dialogProto.showModal !== "function") {
      dialogProto.showModal = function (this: { setAttribute(name: string, val: string): void }): void {
        this.setAttribute("open", "")
      }
    }
    if (typeof dialogProto.close !== "function") {
      dialogProto.close = function (this: {
        removeAttribute(name: string): void
        dispatchEvent(event: unknown): void
      }): void {
        this.removeAttribute("open")
        this.dispatchEvent(new win.Event("close"))
      }
    }
  }
  globals.getComputedStyle = win.getComputedStyle.bind(win)
  installed = true
}

ensureDomGlobals()
