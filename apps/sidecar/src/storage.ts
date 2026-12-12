import { homedir } from "node:os"
import { join } from "node:path"

export const resolveSidecarDataDir = (options?: {
  readonly dataDir?: string
  readonly env?: Readonly<Record<string, string | undefined>>
}): string => {
  const env = options?.env ?? process.env
  return options?.dataDir?.trim() || env.OPENAGENT_DATA_DIR?.trim() || join(homedir(), ".openagent", "desktop")
}
