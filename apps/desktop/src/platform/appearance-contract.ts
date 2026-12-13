/** The only persisted appearance preference. No connection data or secrets. */
export type AppearanceMode = "light" | "dark" | "system"
export const APPEARANCE_STORAGE_KEY = "openagent.appearance.v1"
export function parseAppearanceMode(value: unknown): AppearanceMode {
  return value === "light" || value === "dark" || value === "system" ? value : "system"
}
