export interface WebRequestLimiter {
  readonly run: <T>(signal: AbortSignal, operation: () => Promise<T>) => Promise<T>
}

export const createAbortError = (reason?: unknown): DOMException => {
  if (reason instanceof DOMException && reason.name === "AbortError") {
    return reason
  }
  const message =
    reason instanceof Error && reason.message.length > 0
      ? reason.message
      : "The operation was aborted"
  return new DOMException(message, "AbortError")
}

export const createWebRequestLimiter = (maxConcurrent: number): WebRequestLimiter => {
  if (!Number.isSafeInteger(maxConcurrent) || maxConcurrent < 1) {
    throw new Error("maxConcurrent must be a positive integer")
  }

  let active = 0
  const waiting: Array<() => void> = []

  const acquire = async (signal: AbortSignal): Promise<void> => {
    if (signal.aborted) {
      throw createAbortError(signal.reason)
    }

    if (active < maxConcurrent) {
      active += 1
      return
    }

    await new Promise<void>((resolve, reject) => {
      const wake = (): void => {
        signal.removeEventListener("abort", onAbort)
        resolve()
      }
      const onAbort = (): void => {
        const index = waiting.indexOf(wake)
        if (index >= 0) {
          waiting.splice(index, 1)
        }
        reject(createAbortError(signal.reason))
      }
      signal.addEventListener("abort", onAbort, { once: true })
      waiting.push(wake)
    })

    if (signal.aborted) {
      throw createAbortError(signal.reason)
    }
    active += 1
  }

  const release = (): void => {
    active -= 1
    const next = waiting.shift()
    if (next !== undefined) {
      next()
    }
  }

  return {
    run: async <T>(signal: AbortSignal, operation: () => Promise<T>): Promise<T> => {
      await acquire(signal)
      try {
        if (signal.aborted) {
          throw createAbortError(signal.reason)
        }
        return await operation()
      } finally {
        release()
      }
    },
  }
}
