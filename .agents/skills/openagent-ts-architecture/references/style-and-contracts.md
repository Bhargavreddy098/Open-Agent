# TypeScript Style, Contracts, and Architecture Patterns

All examples below conform to `tsconfig.base.json` (`strict`, `exactOptionalPropertyTypes`, `noUncheckedIndexedAccess`, `verbatimModuleSyntax`) and `scripts/lint.ts`.

## 1. Discriminated Unions and Exhaustive `switch`

```typescript
// GOOD: Explicit discriminated union + exhaustive switch + readonly fields
export type RunEvent =
  | { readonly type: "run-start"; readonly runId: string }
  | { readonly type: "text-delta"; readonly delta: string }
  | { readonly type: "run-finish"; readonly status: "completed" | "cancelled" | "error" }

export const describeRunEvent = (event: RunEvent): string => {
  switch (event.type) {
    case "run-start":
      return `Started ${event.runId}`
    case "text-delta":
      return event.delta
    case "run-finish":
      return `Finished (${event.status})`
    default: {
      const unreachable: never = event
      return unreachable
    }
  }
}

// BAD: Nested ternary + untyped stringly object + cryptic variable names
// const describe = (e: any) => e.t === "a" ? e.x : e.t === "b" ? e.y : "z"
```

## 2. `exactOptionalPropertyTypes` and Boundary Validation

With `exactOptionalPropertyTypes: true`, `{ status?: number }` does **not** accept `{ status: undefined }`. Conditionally spread optional properties only when defined:

```typescript
export interface ErrorPayload {
  readonly code: string
  readonly message: string
  readonly status?: number
}

// GOOD: Conditional spread avoids assigning explicit `undefined` to optional property
export const buildErrorPayload = (
  code: string,
  message: string,
  status?: number,
): ErrorPayload => ({
  code,
  message,
  ...(status !== undefined ? { status } : {}),
})

// GOOD: Validate `unknown` once at ingress
export const parsePortInput = (raw: unknown): number => {
  if (typeof raw !== "object" || raw === null || !("port" in raw)) {
    throw new Error("Missing port field")
  }
  const candidate = raw.port
  if (typeof candidate !== "number" || !Number.isInteger(candidate) || candidate < 1 || candidate > 65535) {
    throw new Error("Port must be an integer between 1 and 65535")
  }
  return candidate
}
```

## 3. `async / await`, `try / catch / finally`, and Cancellation

```typescript
export interface LeaseGuard {
  release(): Promise<void>
}

// GOOD: Early guards, AbortSignal check, try/catch/finally, safe unknown narrowing
export const runWithLease = async <T>(
  lease: LeaseGuard,
  signal: AbortSignal,
  task: (signal: AbortSignal) => Promise<T>,
): Promise<T> => {
  if (signal.aborted) {
    throw new Error("Operation aborted before execution")
  }

  try {
    return await task(signal)
  } catch (error: unknown) {
    const message = error instanceof Error ? error.message : "Unexpected execution failure"
    throw new Error(message, { cause: error })
  } finally {
    try {
      await lease.release()
    } catch (releaseError: unknown) {
      const releaseMsg = releaseError instanceof Error ? releaseError.message : String(releaseError)
      console.error(`Failed releasing lease: ${releaseMsg}`)
    }
  }
}

// BAD: .then() chains, empty catch {}, or leaked lease on error
// task(signal).then((r) => { lease.release(); return r }).catch(() => {})
```
