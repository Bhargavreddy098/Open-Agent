export interface VaultSecretPayload {
  readonly apiKey?: string
  readonly accessToken?: string
  readonly refreshToken?: string
  readonly expiresAt?: number
  readonly tokenType?: string
}

export interface SidecarSecretVault {
  getSecret(providerId: string): Promise<VaultSecretPayload | null>
  setSecret(providerId: string, secret: VaultSecretPayload): Promise<void>
  deleteSecret(providerId: string): Promise<void>
}

export class SecretVaultError extends Error {
  readonly code: string

  constructor(code: string, message: string, options?: { readonly cause?: unknown }) {
    super(message, options)
    this.name = "SecretVaultError"
    this.code = code
  }
}

export class InMemorySecretVault implements SidecarSecretVault {
  private readonly store = new Map<string, VaultSecretPayload>()

  async getSecret(providerId: string): Promise<VaultSecretPayload | null> {
    return this.store.get(providerId) ?? null
  }

  async setSecret(providerId: string, secret: VaultSecretPayload): Promise<void> {
    this.store.set(providerId, { ...secret })
  }

  async deleteSecret(providerId: string): Promise<void> {
    this.store.delete(providerId)
  }
}

/**
 * Authenticated loopback HTTP client targeting the Rust OS-keychain VaultServer.
 */
export class HttpSecretVault implements SidecarSecretVault {
  private readonly baseUrl: string
  private readonly token: string
  private readonly fetchImpl: typeof globalThis.fetch

  constructor(options: {
    readonly baseUrl: string
    readonly token: string
    readonly fetchImpl?: typeof globalThis.fetch
  }) {
    if (!/^http:\/\/127\.0\.0\.1:\d+\/?$/.test(options.baseUrl)) {
      throw new Error("Invalid vault endpoint")
    }
    this.baseUrl = options.baseUrl.replace(/\/+$/, "")
    this.token = options.token
    this.fetchImpl = options.fetchImpl ?? globalThis.fetch
  }

  private async requestVault(
    method: "GET" | "PUT" | "DELETE",
    providerId: string,
    errorCode: string,
    fallbackMessage: string,
    body?: VaultSecretPayload,
  ): Promise<Response> {
    try {
      const headers: Record<string, string> = {
        Authorization: `Bearer ${this.token}`,
      }
      const requestInit: RequestInit = {
        method,
        redirect: "error",
        signal: AbortSignal.timeout(10000),
        headers,
      }

      if (body !== undefined) {
        headers["Content-Type"] = "application/json"
        requestInit.body = JSON.stringify(body)
      }

      const response = await this.fetchImpl(
        `${this.baseUrl}/secrets/${encodeURIComponent(providerId)}`,
        requestInit,
      )

      if (!response.ok) {
        throw new SecretVaultError(errorCode, `Vault ${method} failed with HTTP ${response.status}`)
      }
      return response
    } catch (error) {
      if (error instanceof SecretVaultError) {
        throw error
      }
      throw new SecretVaultError(
        errorCode,
        error instanceof Error ? error.message : fallbackMessage,
        { cause: error },
      )
    }
  }

  async getSecret(providerId: string): Promise<VaultSecretPayload | null> {
    const response = await this.requestVault(
      "GET",
      providerId,
      "VAULT_READ_FAILED",
      "Failed reading secret from Rust vault",
    )
    const data = (await response.json()) as { readonly secret?: VaultSecretPayload | null }
    return data.secret ?? null
  }

  async setSecret(providerId: string, secret: VaultSecretPayload): Promise<void> {
    await this.requestVault(
      "PUT",
      providerId,
      "VAULT_WRITE_FAILED",
      "Failed storing secret in Rust vault",
      secret,
    )
  }

  async deleteSecret(providerId: string): Promise<void> {
    await this.requestVault(
      "DELETE",
      providerId,
      "VAULT_DELETE_FAILED",
      "Failed deleting secret from Rust vault",
    )
  }
}

export const resolveSecretVault = (options?: {
  readonly vault?: SidecarSecretVault
  readonly env?: Readonly<Record<string, string | undefined>>
  readonly fetchImpl?: typeof globalThis.fetch
}): SidecarSecretVault => {
  if (options?.vault !== undefined) {
    return options.vault
  }

  const env = options?.env ?? process.env
  const vaultUrl = env.OPENAGENT_VAULT_URL
  const vaultToken = env.OPENAGENT_VAULT_TOKEN

  if (
    typeof vaultUrl === "string" &&
    vaultUrl.length > 0 &&
    typeof vaultToken === "string" &&
    vaultToken.length > 0
  ) {
    return new HttpSecretVault({
      baseUrl: vaultUrl,
      token: vaultToken,
      ...(options?.fetchImpl !== undefined ? { fetchImpl: options.fetchImpl } : {}),
    })
  }

  throw new SecretVaultError("VAULT_UNAVAILABLE", "Secure storage unavailable")
}
