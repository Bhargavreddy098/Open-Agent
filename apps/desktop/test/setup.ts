import "./dom-env.ts"
import { afterEach } from "bun:test"
import { cleanup } from "@testing-library/react"

afterEach(() => {
  cleanup()
  document.body.innerHTML = ""
})
