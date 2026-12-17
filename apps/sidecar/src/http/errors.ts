/**
 * Typed request failure shared by every domain. Routes catch it and map
 * `status` and `code` to the HTTP error envelope through `sendError`.
 */
export class SidecarRequestError extends Error {
  readonly status: number
  readonly code: string

  constructor(
    status: number,
    code: string,
    message: string,
    options?: { readonly cause?: unknown },
  ) {
    super(message, options)
    this.name = "SidecarRequestError"
    this.status = status
    this.code = code
  }
}
