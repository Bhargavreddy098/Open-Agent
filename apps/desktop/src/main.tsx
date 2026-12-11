import "@astryxdesign/core/reset.css"
import "@astryxdesign/core/astryx.css"
import "./tokens.css"
import { Theme } from "@astryxdesign/core/theme"
import React from "react"
import { createRoot } from "react-dom/client"
import { App } from "./App.tsx"
import { defaultThemeSlug, themes } from "./astryx-themes.ts"

const rootElement = document.getElementById("root")
if (rootElement !== null) {
  createRoot(rootElement).render(
    <React.StrictMode>
      <Theme theme={themes[defaultThemeSlug]} mode="light">
        <App />
      </Theme>
    </React.StrictMode>,
  )
}
