import { createContext, useContext, useState } from "react"
import { APPEARANCE_STORAGE_KEY, parseAppearanceMode, type AppearanceMode } from "./appearance-contract.ts"

interface AppearancePreference {
  readonly mode: AppearanceMode
  readonly setMode: (mode: AppearanceMode) => void
  readonly persistenceWarning: boolean
}

export const AppearanceContext = createContext<AppearancePreference | undefined>(undefined)
export const useAppearance = () => useContext(AppearanceContext)

function readMode(): AppearanceMode {
  try {
    return parseAppearanceMode(globalThis.localStorage.getItem(APPEARANCE_STORAGE_KEY))
  } catch (error: unknown) {
    void error
    return "system"
  }
}

export function useAppearancePreference(): AppearancePreference {
  const [mode, setModeState] = useState<AppearanceMode>(readMode)
  const [persistenceWarning, setWarning] = useState(false)
  const setMode = (next: AppearanceMode): void => {
    setModeState(next)
    try {
      globalThis.localStorage.setItem(APPEARANCE_STORAGE_KEY, next)
      setWarning(false)
    } catch (error: unknown) {
      void error
      setWarning(true)
    }
  }
  return { mode, setMode, persistenceWarning }
}
