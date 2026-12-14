import "@astryxdesign/core/reset.css"
import "@astryxdesign/core/astryx.css"
import "./tokens.css"
import { Theme } from "@astryxdesign/core/theme"
import React from "react"
import { createRoot } from "react-dom/client"
import { App } from "./App.tsx"
import { defaultThemeSlug, themes } from "./astryx-themes.ts"
import { AppearanceContext, useAppearancePreference } from "./platform/index.ts"

const DesktopRoot = () => {
  const appearance = useAppearancePreference()
  return (
    <AppearanceContext.Provider value={appearance}>
      <Theme theme={themes[defaultThemeSlug]} mode={appearance.mode}>
        <App />
      </Theme>
    </AppearanceContext.Provider>
  )
}

const rootElement = document.getElementById("root")
if (rootElement !== null) {
  createRoot(rootElement).render(
    <React.StrictMode>
      <DesktopRoot />
    </React.StrictMode>,
  )
}
