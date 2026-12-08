import type { Effect } from "effect"
import { AIError, InvalidRequest } from "./errors.ts"
import type { CacheHint } from "./options.ts"
import {
  compileSchemaToJsonSchema,
  decodeWithSchema,
  type InferSchemaType,
  type SchemaInput,
} from "./schema-adapter.ts"

export interface ToolDefinition {
  readonly name: string
  readonly description?: string
  readonly parameters: Record<string, unknown>
  readonly outputSchema?: Record<string, unknown>
  readonly cache?: CacheHint
}

export interface ToolExecuteContext {
  readonly signal: AbortSignal
}

export interface PromiseTool<
  Name extends string = string,
  Input = unknown,
  Output = unknown,
> extends ToolDefinition {
  readonly name: Name
  readonly input: SchemaInput<Input>
  readonly output?: SchemaInput<Output>
  readonly execute: (input: Input, context: ToolExecuteContext) => Output | Promise<Output>
}

export interface EffectTool<
  Name extends string = string,
  Input = unknown,
  Output = unknown,
> extends ToolDefinition {
  readonly name: Name
  readonly input: SchemaInput<Input>
  readonly output?: SchemaInput<Output>
  readonly execute: (
    input: Input,
    context: ToolExecuteContext,
  ) => Effect.Effect<Output, unknown, never>
}

export type AnyToolLike =
  | ToolDefinition
  | PromiseTool<string, never, unknown>
  | EffectTool<string, never, unknown>

export type ToolsInput =
  | ReadonlyArray<ToolDefinition>
  | Readonly<Record<string, ToolDefinition>>

export type ToolChoice =
  | "auto"
  | "none"
  | "required"
  | { readonly type: "tool"; readonly name: string }

export type InferToolOutput<OutputSchema> =
  OutputSchema extends undefined
    ? unknown
    : InferSchemaType<OutputSchema>

export const ToolDefinition = {
  make: (input: ToolDefinition): ToolDefinition => ({
    name: input.name,
    ...(input.description !== undefined ? { description: input.description } : {}),
    parameters: input.parameters,
    ...(input.outputSchema !== undefined ? { outputSchema: input.outputSchema } : {}),
    ...(input.cache !== undefined ? { cache: input.cache } : {}),
  }),
} as const

const validateToolName = (name: string): void => {
  if (typeof name !== "string" || name.trim().length === 0) {
    throw new AIError({
      reason: new InvalidRequest({
        message: "Tool requires a non-empty name",
        parameter: "tools",
      }),
    })
  }
}

export function makePromiseTool<
  Name extends string,
  InputSchema extends SchemaInput<unknown>,
  OutputSchema extends SchemaInput<unknown> | undefined = undefined,
>(config: {
  readonly name: Name
  readonly description?: string
  readonly input: InputSchema
  readonly output?: OutputSchema
  readonly cache?: CacheHint
  readonly execute: (
    input: InferSchemaType<InputSchema>,
    context: ToolExecuteContext,
  ) => InferToolOutput<OutputSchema> | Promise<InferToolOutput<OutputSchema>>
}): PromiseTool<Name, InferSchemaType<InputSchema>, InferToolOutput<OutputSchema>> {
  validateToolName(config.name)
  const parameters = compileSchemaToJsonSchema(config.input, `tools.${config.name}.input`, "input")
  const outputSchema =
    config.output !== undefined
      ? compileSchemaToJsonSchema(config.output, `tools.${config.name}.output`, "output")
      : undefined

  return {
    name: config.name,
    ...(config.description !== undefined ? { description: config.description } : {}),
    parameters,
    ...(outputSchema !== undefined ? { outputSchema } : {}),
    ...(config.cache !== undefined ? { cache: config.cache } : {}),
    input: config.input as SchemaInput<InferSchemaType<InputSchema>>,
    ...(config.output !== undefined
      ? { output: config.output as SchemaInput<InferToolOutput<OutputSchema>> }
      : {}),
    execute: config.execute,
  }
}

export function makeEffectTool<
  Name extends string,
  InputSchema extends SchemaInput<unknown>,
  OutputSchema extends SchemaInput<unknown> | undefined = undefined,
>(config: {
  readonly name: Name
  readonly description?: string
  readonly input: InputSchema
  readonly output?: OutputSchema
  readonly cache?: CacheHint
  readonly execute: (
    input: InferSchemaType<InputSchema>,
    context: ToolExecuteContext,
  ) => Effect.Effect<InferToolOutput<OutputSchema>, unknown, never>
}): EffectTool<Name, InferSchemaType<InputSchema>, InferToolOutput<OutputSchema>> {
  validateToolName(config.name)
  const parameters = compileSchemaToJsonSchema(config.input, `tools.${config.name}.input`, "input")
  const outputSchema =
    config.output !== undefined
      ? compileSchemaToJsonSchema(config.output, `tools.${config.name}.output`, "output")
      : undefined

  return {
    name: config.name,
    ...(config.description !== undefined ? { description: config.description } : {}),
    parameters,
    ...(outputSchema !== undefined ? { outputSchema } : {}),
    ...(config.cache !== undefined ? { cache: config.cache } : {}),
    input: config.input as SchemaInput<InferSchemaType<InputSchema>>,
    ...(config.output !== undefined
      ? { output: config.output as SchemaInput<InferToolOutput<OutputSchema>> }
      : {}),
    execute: config.execute,
  }
}

export const normalizeToolsInput = (
  tools: ToolsInput | undefined,
): ReadonlyArray<ToolDefinition> | undefined => {
  if (tools === undefined) {
    return undefined
  }

  const ordered: Array<ToolDefinition> = []
  const seen = new Set<string>()

  if (Array.isArray(tools)) {
    for (const item of tools) {
      if (!item || typeof item !== "object") {
        throw new AIError({
          reason: new InvalidRequest({
            message: "Each tool entry must be a valid tool definition",
            parameter: "tools",
          }),
        })
      }
      validateToolName(item.name)
      if (seen.has(item.name)) {
        throw new AIError({
          reason: new InvalidRequest({
            message: `Duplicate tool name "${item.name}" in request.tools`,
            parameter: "tools",
          }),
        })
      }
      seen.add(item.name)
      ordered.push(item)
    }
    return ordered
  }

  if (typeof tools === "object" && tools !== null) {
    for (const [key, item] of Object.entries(tools)) {
      if (!item || typeof item !== "object") {
        throw new AIError({
          reason: new InvalidRequest({
            message: `Tool dictionary entry "${key}" must be a valid tool definition`,
            parameter: "tools",
          }),
        })
      }
      validateToolName(item.name)
      if (item.name !== key) {
        throw new AIError({
          reason: new InvalidRequest({
            message: `Tool dictionary key "${key}" does not match tool.name "${item.name}"`,
            parameter: "tools",
          }),
        })
      }
      if (seen.has(item.name)) {
        throw new AIError({
          reason: new InvalidRequest({
            message: `Duplicate tool name "${item.name}" in request.tools`,
            parameter: "tools",
          }),
        })
      }
      seen.add(item.name)
      ordered.push(item)
    }
    return ordered
  }

  throw new AIError({
    reason: new InvalidRequest({
      message: "tools must be an ordered array or dictionary object",
      parameter: "tools",
    }),
  })
}

export const validateToolChoice = (
  toolChoice: ToolChoice | undefined,
  tools: ReadonlyArray<ToolDefinition> | undefined,
): void => {
  if (toolChoice === undefined) {
    return
  }
  if (toolChoice === "auto" || toolChoice === "none" || toolChoice === "required") {
    return
  }
  if (typeof toolChoice === "object" && toolChoice !== null && toolChoice.type === "tool") {
    if (!tools || !tools.some((t) => t.name === toolChoice.name)) {
      throw new AIError({
        reason: new InvalidRequest({
          message: `toolChoice references unknown tool "${toolChoice.name}"`,
          parameter: "toolChoice",
        }),
      })
    }
    return
  }
  throw new AIError({
    reason: new InvalidRequest({
      message: "Invalid toolChoice value",
      parameter: "toolChoice",
    }),
  })
}

const STRUCTURED_OUTPUT_BASE_NAME = "__openagent_structured_output__"

export const resolveStructuredOutputToolName = (
  tools: ReadonlyArray<ToolDefinition> | undefined,
): string => {
  if (!tools || !tools.some((t) => t.name === STRUCTURED_OUTPUT_BASE_NAME)) {
    return STRUCTURED_OUTPUT_BASE_NAME
  }
  let counter = 1
  while (tools.some((t) => t.name === `${STRUCTURED_OUTPUT_BASE_NAME}_${counter}`)) {
    counter += 1
  }
  return `${STRUCTURED_OUTPUT_BASE_NAME}_${counter}`
}

export const createStructuredOutputTool = (
  schema: unknown,
  existingTools: ReadonlyArray<ToolDefinition> | undefined,
): { readonly name: string; readonly definition: ToolDefinition } => {
  const name = resolveStructuredOutputToolName(existingTools)
  const parameters = compileSchemaToJsonSchema(schema, "schema", "input")
  return {
    name,
    definition: {
      name,
      description: "Return the final structured output matching the required schema.",
      parameters,
    },
  }
}

export const resolveEffectiveToolsAndChoice = (request: {
  readonly tools?: ReadonlyArray<ToolDefinition>
  readonly toolChoice?: ToolChoice
  readonly schema?: unknown
}): {
  readonly tools: ReadonlyArray<ToolDefinition> | undefined
  readonly toolChoice: ToolChoice | undefined
  readonly structuredToolName?: string
} => {
  if (request.schema === undefined) {
    return {
      tools: request.tools,
      toolChoice: request.toolChoice,
    }
  }
  const hidden = createStructuredOutputTool(request.schema, request.tools)
  const combinedTools: ReadonlyArray<ToolDefinition> = [...(request.tools ?? []), hidden.definition]
  const hasUserTools = request.tools !== undefined && request.tools.length > 0
  const effectiveChoice: ToolChoice = hasUserTools
    ? (request.toolChoice ?? "auto")
    : { type: "tool", name: hidden.name }
  return {
    tools: combinedTools,
    toolChoice: effectiveChoice,
    structuredToolName: hidden.name,
  }
}

export const validateToolInput = async (
  tool: ToolDefinition,
  rawInput: unknown,
): Promise<unknown> => {
  if ("input" in tool && tool.input !== undefined) {
    return decodeWithSchema(tool.input, rawInput, `tools.${tool.name}.input`)
  }
  return rawInput
}

export const validateToolOutput = async (
  tool: ToolDefinition,
  rawOutput: unknown,
): Promise<unknown> => {
  if ("output" in tool && tool.output !== undefined) {
    return decodeWithSchema(tool.output, rawOutput, `tools.${tool.name}.output`)
  }
  return rawOutput
}
