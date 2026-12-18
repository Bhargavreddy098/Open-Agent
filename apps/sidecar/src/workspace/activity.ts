//! Activity feed and unread state persisted in the lifecycle store.

import type { ActivityRecord, LifecycleStore } from "../sessions/store.ts"

export type { ActivityRecord }

export class ActivityError extends Error {
  readonly status: number
  readonly code: string

  constructor(status: number, code: string, message: string) {
    super(message)
    this.name = "ActivityError"
    this.status = status
    this.code = code
  }
}

export interface ActivityListOptions {
  readonly limit?: number
  readonly unreadOnly?: boolean
}

export interface ActivityService {
  list(options?: ActivityListOptions): { readonly items: ReadonlyArray<ActivityRecord>; readonly unreadCount: number }
  markRead(request: { readonly ids?: ReadonlyArray<string>; readonly all?: boolean }): {
    readonly updated: number
    readonly unreadCount: number
  }
}

export interface ActivityServiceOptions {
  readonly store: LifecycleStore
}

const ID_PATTERN = /^[A-Za-z0-9-]{1,80}$/

export const createActivityService = (options: ActivityServiceOptions): ActivityService => ({
  list: (listOptions = {}) => {
    const limit = listOptions.limit ?? 50
    const unreadOnly = listOptions.unreadOnly ?? false
    if (!Number.isSafeInteger(limit) || limit < 1 || limit > 200) {
      throw new ActivityError(400, "INVALID_REQUEST", "limit must be an integer 1..200")
    }
    if (typeof unreadOnly !== "boolean") {
      throw new ActivityError(400, "INVALID_REQUEST", "unreadOnly must be a boolean")
    }
    return {
      items: options.store.activityFeed(limit, unreadOnly),
      unreadCount: options.store.unreadActivityCount(),
    }
  },

  markRead: (request) => {
    if (request.all === true) {
      if (request.ids !== undefined) {
        throw new ActivityError(400, "INVALID_REQUEST", "Use either all or ids, not both")
      }
      const updated = options.store.markActivityRead(null)
      return { updated, unreadCount: options.store.unreadActivityCount() }
    }
    if (request.all !== undefined && request.all !== false) {
      throw new ActivityError(400, "INVALID_REQUEST", "all must be true when supplied")
    }
    if (!Array.isArray(request.ids) || request.ids.length === 0 || request.ids.length > 200 ||
      request.ids.some((id) => typeof id !== "string" || !ID_PATTERN.test(id))) {
      throw new ActivityError(400, "INVALID_REQUEST", "ids must contain 1..200 activity ids")
    }
    const ids = Array.from(new Set(request.ids))
    const updated = options.store.markActivityRead(ids)
    return { updated, unreadCount: options.store.unreadActivityCount() }
  },
})
