export interface ProviderCatalogEntry {
  readonly id: string
  readonly displayName: string
  readonly kind: "builtin" | "custom"
  /** Gateway registration only. User connection validity is tracked separately. */
  readonly configured: boolean
}

export interface ProviderCatalogResponse {
  readonly providers: ReadonlyArray<ProviderCatalogEntry>
}
