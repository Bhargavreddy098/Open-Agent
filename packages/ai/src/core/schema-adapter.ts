import { Schema, SchemaRepresentation } from "effect"
import { AIError, InvalidRequest } from "./errors.ts"

export interface StandardSchemaIssue {
  readonly message: string
  readonly path?: ReadonlyArray<PropertyKey | { readonly key: PropertyKey }>
}

export type StandardSchemaResult<Output> =
  | { readonly value: Output; readonly issues?: undefined }
  | { readonly issues: ReadonlyArray<StandardSchemaIssue> }

export interface StandardJsonSchemaOptions {
  readonly target: string
  readonly libraryOptions?: Record<string, unknown>
}

export interface StandardJsonSchemaConverter {
  readonly input: (options: StandardJsonSchemaOptions) => Record<string, unknown>
  readonly output?: (options: StandardJsonSchemaOptions) => Record<string, unknown>
}

export interface StandardSchemaProps<Input = unknown, Output = Input> {
  readonly version: 1
  readonly vendor: string
  readonly validate: (value: unknown) => StandardSchemaResult<Output> | Promise<StandardSchemaResult<Output>>
  readonly jsonSchema?: StandardJsonSchemaConverter
  readonly types?: { readonly input: Input; readonly output: Output }
}

export interface StandardTypedSchema<Input = unknown, Output = Input> {
  readonly "~standard": StandardSchemaProps<Input, Output>
}

export type JsonSchemaObject = Record<string, unknown>

export interface EffectSchemaLike<A = unknown> {
  readonly Type: A
  readonly ast: object
}

export type SchemaInput<T = unknown> =
  | EffectSchemaLike<T>
  | StandardTypedSchema<unknown, T>
  | JsonSchemaObject

export type InferSchemaType<S> =
  S extends { readonly Type: infer A; readonly ast: object }
    ? A
    : S extends StandardTypedSchema<infer _I, infer O>
      ? O
      : unknown

const isPlainObject = (value: unknown): value is Record<string, unknown> =>
  typeof value === "object" && value !== null && !Array.isArray(value)

export const isEffectSchema = (value: unknown): value is Schema.ConstraintDecoder<unknown> =>
  Schema.isSchema(value)

export const isStandardSchema = (value: unknown): value is StandardTypedSchema<unknown, unknown> => {
  if (!isPlainObject(value) || !("~standard" in value)) {
    return false
  }
  const std = value["~standard"]
  return (
    isPlainObject(std) &&
    std.version === 1 &&
    typeof std.validate === "function"
  )
}

export const hasStandardJsonSchema = (schema: StandardTypedSchema<unknown, unknown>): boolean => {
  const std = schema["~standard"]
  return isPlainObject(std.jsonSchema) && typeof std.jsonSchema.input === "function"
}

const formatIssues = (issues: ReadonlyArray<StandardSchemaIssue>): string =>
  issues
    .map((issue) => {
      if (!issue.path || issue.path.length === 0) {
        return issue.message
      }
      const pathStr = issue.path
        .map((seg) => (typeof seg === "object" && seg !== null && "key" in seg ? String(seg.key) : String(seg)))
        .join(".")
      return `${pathStr}: ${issue.message}`
    })
    .join("; ")

/**
 * Compile an Effect Schema, Standard Schema (+ Standard JSON Schema), or raw JSON Schema
 * into a serializable JSON Schema object.
 */
export const compileSchemaToJsonSchema = (
  schema: unknown,
  parameter = "schema",
  mode: "input" | "output" = "input",
): Record<string, unknown> => {
  if (isEffectSchema(schema)) {
    const document = SchemaRepresentation.toRepresentation(schema.ast)
    return SchemaRepresentation.toJsonSchemaDocument(document).schema as unknown as Record<string, unknown>
  }

  if (isStandardSchema(schema)) {
    if (!hasStandardJsonSchema(schema)) {
      throw new AIError({
        reason: new InvalidRequest({
          message: `Standard Schema (${schema["~standard"].vendor}) must implement Standard JSON Schema (~standard.jsonSchema)`,
          parameter,
        }),
      })
    }
    const converter = schema["~standard"].jsonSchema!
    const fn = mode === "output" && typeof converter.output === "function" ? converter.output : converter.input
    let generated: Record<string, unknown>
    try {
      generated = fn({ target: "draft-2020-12" })
    } catch (draft2020Err: unknown) {
      try {
        generated = fn({ target: "draft-07" })
      } catch (draft07Err: unknown) {
        throw new AIError({
          reason: new InvalidRequest({
            message: `Failed to generate JSON Schema from Standard Schema (${schema["~standard"].vendor})`,
            parameter,
          }),
          cause: draft07Err ?? draft2020Err,
        })
      }
    }
    if (!isPlainObject(generated)) {
      throw new AIError({
        reason: new InvalidRequest({
          message: `Standard JSON Schema converter for "${parameter}" must return an object`,
          parameter,
        }),
      })
    }
    return { ...generated }
  }

  if (isPlainObject(schema)) {
    return { ...schema }
  }

  throw new AIError({
    reason: new InvalidRequest({
      message: `Invalid schema supplied for "${parameter}"; expected Effect Schema, Standard Schema, or JSON Schema object`,
      parameter,
    }),
  })
}

/**
 * Validate and decode an unknown value against an Effect Schema, Standard Schema,
 * or raw JSON Schema (pass-through).
 */
export const decodeWithSchema = async <T = unknown>(
  schema: unknown,
  value: unknown,
  parameter = "schema",
): Promise<T> => {
  if (isEffectSchema(schema)) {
    try {
      return Schema.decodeUnknownSync(schema)(value) as T
    } catch (error: unknown) {
      const msg = error instanceof Error ? error.message : String(error)
      throw new AIError({
        reason: new InvalidRequest({
          message: `Schema validation failed for "${parameter}": ${msg}`,
          parameter,
        }),
        cause: error,
      })
    }
  }

  if (isStandardSchema(schema)) {
    try {
      const result = await schema["~standard"].validate(value)
      if (result.issues && result.issues.length > 0) {
        throw new AIError({
          reason: new InvalidRequest({
            message: `Schema validation failed for "${parameter}": ${formatIssues(result.issues)}`,
            parameter,
          }),
        })
      }
      return (result as { readonly value: T }).value
    } catch (error: unknown) {
      if (error instanceof AIError) {
        throw error
      }
      const msg = error instanceof Error ? error.message : String(error)
      throw new AIError({
        reason: new InvalidRequest({
          message: `Schema validation failed for "${parameter}": ${msg}`,
          parameter,
        }),
        cause: error,
      })
    }
  }

  if (isPlainObject(schema)) {
    return value as T
  }

  throw new AIError({
    reason: new InvalidRequest({
      message: `Invalid schema supplied for "${parameter}"`,
      parameter,
    }),
  })
}
