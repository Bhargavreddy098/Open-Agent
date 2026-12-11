import { Schema } from "effect"
import { AIError } from "./errors.ts"
import { Secret } from "./secret.ts"

export const RateLimitDetailsSchema = Schema.Struct({
  kind: Schema.Literal("rate-limit"),
  status: Schema.optional(Schema.Number),
  code: Schema.optional(Schema.String),
  retryAfterMs: Schema.optional(Schema.Number),
})

export const QuotaExceededDetailsSchema = Schema.Struct({
  kind: Schema.Literal("quota-exceeded"),
  status: Schema.optional(Schema.Number),
  code: Schema.optional(Schema.String),
  retryAfterMs: Schema.optional(Schema.Number),
})

export const ContextOverflowDetailsSchema = Schema.Struct({
  kind: Schema.Literal("context-overflow"),
  status: Schema.optional(Schema.Number),
  code: Schema.optional(Schema.String),
})

export const PayloadTooLargeDetailsSchema = Schema.Struct({
  kind: Schema.Literal("payload-too-large"),
  status: Schema.optional(Schema.Number),
  code: Schema.optional(Schema.String),
})

export const InvalidReasoningDetailsSchema = Schema.Struct({
  kind: Schema.Literal("invalid-reasoning"),
  status: Schema.optional(Schema.Number),
  code: Schema.optional(Schema.String),
})

export const InvalidRequestDetailsSchema = Schema.Struct({
  kind: Schema.Literal("invalid-request"),
  status: Schema.optional(Schema.Number),
  code: Schema.optional(Schema.String),
  parameter: Schema.optional(Schema.String),
})

export const AuthDetailsSchema = Schema.Struct({
  kind: Schema.Literal("auth"),
  status: Schema.optional(Schema.Number),
  code: Schema.optional(Schema.String),
})

export const ContentFilterDetailsSchema = Schema.Struct({
  kind: Schema.Literal("content-filter"),
  status: Schema.optional(Schema.Number),
  code: Schema.optional(Schema.String),
})

export const ProviderDetailsSchema = Schema.Struct({
  kind: Schema.Literal("provider"),
  status: Schema.optional(Schema.Number),
  code: Schema.optional(Schema.String),
  retryAfterMs: Schema.optional(Schema.Number),
})

export const TimeoutDetailsSchema = Schema.Struct({
  kind: Schema.Literal("timeout"),
  timeoutMs: Schema.optional(Schema.Number),
})

export const NetworkDetailsSchema = Schema.Struct({
  kind: Schema.Literal("network"),
  code: Schema.optional(Schema.String),
})

export const UnsupportedDetailsSchema = Schema.Struct({
  kind: Schema.Literal("unsupported"),
  operation: Schema.optional(Schema.String),
})

export const AIErrorDetailsSchema = Schema.Union(
  RateLimitDetailsSchema,
  QuotaExceededDetailsSchema,
  ContextOverflowDetailsSchema,
  PayloadTooLargeDetailsSchema,
  InvalidReasoningDetailsSchema,
  InvalidRequestDetailsSchema,
  AuthDetailsSchema,
  ContentFilterDetailsSchema,
  ProviderDetailsSchema,
  TimeoutDetailsSchema,
  NetworkDetailsSchema,
  UnsupportedDetailsSchema,
)

export const AIErrorSchema: Schema.Schema<AIError> = Schema.declare(
  (value): value is AIError => value instanceof AIError,
  { identifier: "AIError" },
)

export const SecretSchema: Schema.Schema<Secret> = Schema.declare(
  (value): value is Secret => Secret.isSecret(value),
  { identifier: "Secret" },
)
