import { describe, expect, test } from "bun:test"

// Compile-time drift tests: every type on the root public surface must be identical to
// its single canonical source in `packages/ai/src/core/*.ts` (FR-008 / Core VIII / R-01).
// These use only `import type`, so they erase at runtime and pull no Effect code into
// the root surface test bundle. Public types are read from public-types.ts (the root
// surface module that re-exports the canonical core types).

type Equal<A, B> = (<T>() => T extends A ? 1 : 2) extends <T>() => T extends B ? 1 : 2
  ? true
  : false
type Assert<T extends true> = T

// Public root-surface types (public-types.ts re-exports canonical types and mirrors MediaAsset-bearing types)
import type {
  GenerationOptions,
  HttpTimeout,
  HttpOptions,
  CacheHint,
  CachePolicy,
  CacheSetting,
  MediaSource,
  TextPart,
  ReasoningPart,
  MediaPart,
  ToolCallPart,
  ToolResultPart,
  UserContentPart,
  AssistantContentPart,
  UserMessage,
  AssistantMessage,
  ToolMessage,
  Message,
  UserMediaInput,
  Usage,
  FinishReason,
  Finish,
  AIPartialResponse,
  StandardSchemaIssue,
  StandardJsonSchemaOptions,
  StandardJsonSchemaConverter,
  StandardTypedSchema,
  ToolDefinition,
  ToolExecuteContext,
  StreamEvent,
  ModelKind,
  ProviderAuthConfig,
  ApiDescriptor,
  ModelRecord,
  FetchMiddleware,
  PromiseTool,
  ToolChoice,
  LLMRequest,
  RequestInput,
  MediaAsset,
  PublicSchemaInput,
  InferPublicSchema,
  PromiseApiWithOptions,
  PromiseProviderSettings,
  PromiseModelSettings,
  LoopStep,
  CollectedResult,
} from "../../src/public-types.ts"

// Canonical core sources
import type {
  GenerationOptions as CoreGenerationOptions,
  HttpTimeout as CoreHttpTimeout,
  HttpOptions as CoreHttpOptions,
  CacheHint as CoreCacheHint,
  CachePolicy as CoreCachePolicy,
  CacheSetting as CoreCacheSetting,
} from "../../src/core/options.ts"
import type { MediaAsset as CoreMediaAsset, MediaSource as CoreMediaSource } from "../../src/core/media.ts"
import type {
  TextPart as CoreTextPart,
  ReasoningPart as CoreReasoningPart,
  MediaPart as CoreMediaPart,
  ToolCallPart as CoreToolCallPart,
  ToolResultPart as CoreToolResultPart,
  UserContentPart as CoreUserContentPart,
  AssistantContentPart as CoreAssistantContentPart,
  UserMessage as CoreUserMessage,
  AssistantMessage as CoreAssistantMessage,
  ToolMessage as CoreToolMessage,
  Message as CoreMessage,
  UserMediaInput as CoreUserMediaInput,
} from "../../src/core/message.ts"
import type {
  Usage as CoreUsage,
  FinishReason as CoreFinishReason,
  Finish as CoreFinish,
  StreamEvent as CoreStreamEvent,
} from "../../src/core/stream-event.ts"
import type { AIPartialResponse as CoreAIPartialResponse } from "../../src/core/errors.ts"
import type {
  InferSchemaType as CoreInferSchemaType,
  SchemaInput as CoreSchemaInput,
  StandardSchemaIssue as CoreStandardSchemaIssue,
  StandardJsonSchemaOptions as CoreStandardJsonSchemaOptions,
  StandardJsonSchemaConverter as CoreStandardJsonSchemaConverter,
  StandardTypedSchema as CoreStandardTypedSchema,
} from "../../src/core/schema-adapter.ts"
import type {
  PromiseTool as CorePromiseTool,
  ToolChoice as CoreToolChoice,
  ToolDefinition as CoreToolDefinition,
  ToolExecuteContext as CoreToolExecuteContext,
} from "../../src/core/tool.ts"
import type {
  ApiDescriptor as CoreApiDescriptor,
  LLMRequest as CoreLLMRequest,
  ModelKind as CoreModelKind,
  ModelRecord as CoreModelRecord,
  ProviderAuthConfig as CoreProviderAuthConfig,
  RequestInput as CoreRequestInput,
} from "../../src/core/request.ts"
import type { FetchMiddleware as CoreFetchMiddleware } from "../../src/core/transport.ts"
import type { ApiWithOptions as CoreApiWithOptions } from "../../src/registry/api.ts"
import type {
  ModelSettings as CoreModelSettings,
  ProviderSettings as CoreProviderSettings,
} from "../../src/registry/provider.ts"
import type {
  CollectedResult as CoreCollectedResult,
  LoopStep as CoreLoopStep,
} from "../../src/runtime/stream-results.ts"

describe("Canonical contract single sourcing (FR-008)", () => {
  test("re-exported public types are type-identical to their core canonical source", () => {
    const _assertions: readonly [
      Assert<Equal<GenerationOptions, CoreGenerationOptions>>,
      Assert<Equal<HttpTimeout, CoreHttpTimeout>>,
      Assert<Equal<HttpOptions, CoreHttpOptions>>,
      Assert<Equal<CacheHint, CoreCacheHint>>,
      Assert<Equal<CachePolicy, CoreCachePolicy>>,
      Assert<Equal<CacheSetting, CoreCacheSetting>>,
      Assert<Equal<MediaSource, CoreMediaSource>>,
      Assert<Equal<TextPart, CoreTextPart>>,
      Assert<Equal<ReasoningPart, CoreReasoningPart>>,
      Assert<Equal<ToolCallPart, CoreToolCallPart>>,
      Assert<Equal<ToolResultPart, CoreToolResultPart>>,
      Assert<Equal<ToolMessage, CoreToolMessage>>,
      Assert<Equal<Usage, CoreUsage>>,
      Assert<Equal<FinishReason, CoreFinishReason>>,
      Assert<Equal<Finish, CoreFinish>>,
      Assert<Equal<StandardSchemaIssue, CoreStandardSchemaIssue>>,
      Assert<Equal<StandardJsonSchemaOptions, CoreStandardJsonSchemaOptions>>,
      Assert<Equal<StandardJsonSchemaConverter, CoreStandardJsonSchemaConverter>>,
      Assert<Equal<StandardTypedSchema, CoreStandardTypedSchema>>,
      Assert<Equal<ToolDefinition, CoreToolDefinition>>,
      Assert<Equal<ToolExecuteContext, CoreToolExecuteContext>>,
      Assert<Equal<ModelKind, CoreModelKind>>,
      Assert<Equal<ProviderAuthConfig, CoreProviderAuthConfig>>,
      Assert<Equal<ApiDescriptor, CoreApiDescriptor>>,
      Assert<Equal<ModelRecord, CoreModelRecord>>,
      Assert<Equal<FetchMiddleware, CoreFetchMiddleware>>,
    ] = [
      true, true, true, true, true, true, true, true, true, true, true, true, true, true, true,
      true, true, true, true, true, true, true, true, true, true, true,
    ]
    void _assertions
  })

  test("retained dual-surface mirrors stay aligned with canonical core/registry contracts", () => {
    const _mirrorAssertions: readonly [
      Assert<Equal<Omit<MediaPart, "media">, Omit<CoreMediaPart, "media">>>,
      Assert<Equal<MediaPart["media"], MediaAsset>>,
      Assert<Equal<Extract<UserContentPart, { readonly type: "text" }>, Extract<CoreUserContentPart, { readonly type: "text" }>>>,
      Assert<Equal<Exclude<AssistantContentPart, MediaPart>, Exclude<CoreAssistantContentPart, CoreMediaPart>>>,
      Assert<Equal<Omit<UserMessage, "content">, Omit<CoreUserMessage, "content">>>,
      Assert<Equal<UserMessage["content"], ReadonlyArray<UserContentPart>>>,
      Assert<Equal<Omit<AssistantMessage, "content">, Omit<CoreAssistantMessage, "content">>>,
      Assert<Equal<AssistantMessage["content"], ReadonlyArray<AssistantContentPart>>>,
      Assert<Equal<Message, UserMessage | AssistantMessage | ToolMessage>>,
      Assert<Equal<CoreMessage, CoreUserMessage | CoreAssistantMessage | CoreToolMessage>>,
      Assert<Equal<Extract<UserMediaInput, { readonly type: "text" }>, Extract<CoreUserMediaInput, { readonly type: "text" }>>>,
      Assert<Equal<Omit<Extract<UserMediaInput, { readonly type: "media" }>, "media">, Omit<Extract<CoreUserMediaInput, { readonly type: "media" }>, "media">>>,
      Assert<Equal<Exclude<StreamEvent, { readonly type: "media" | "step-finish" | "finish" }>, Exclude<CoreStreamEvent, { readonly type: "media" | "step-finish" | "finish" }>>>,
      Assert<Equal<Omit<Extract<StreamEvent, { readonly type: "media" }>, "asset">, Omit<Extract<CoreStreamEvent, { readonly type: "media" }>, "asset">>>,
      Assert<Equal<Extract<StreamEvent, { readonly type: "media" }>["asset"], MediaAsset>>,
      Assert<Equal<Omit<Extract<StreamEvent, { readonly type: "step-finish" }>, "message">, Omit<Extract<CoreStreamEvent, { readonly type: "step-finish" }>, "message">>>,
      Assert<Equal<Omit<Extract<StreamEvent, { readonly type: "finish" }>, "message">, Omit<Extract<CoreStreamEvent, { readonly type: "finish" }>, "message">>>,
      Assert<Equal<Omit<AIPartialResponse, "message">, Omit<CoreAIPartialResponse, "message">>>,
      Assert<Equal<AIPartialResponse["message"], AssistantMessage>>,
      Assert<Equal<PromiseTool, CorePromiseTool>>,
      Assert<Equal<ToolChoice, CoreToolChoice>>,
      Assert<Equal<PublicSchemaInput, CoreSchemaInput>>,
      Assert<Equal<InferPublicSchema<{ readonly Type: number; readonly ast: object }>, CoreInferSchemaType<{ readonly Type: number; readonly ast: object }>>>,
      Assert<Equal<Omit<LLMRequest, "messages" | "schema" | "until">, Omit<CoreLLMRequest, "messages" | "schema" | "until">>>,
      Assert<Equal<Omit<RequestInput, "prompt" | "messages" | "tools" | "toolChoice" | "schema" | "until">, Omit<CoreRequestInput, "prompt" | "messages" | "tools" | "toolChoice" | "schema" | "until">>>,
      Assert<Equal<Omit<MediaAsset, "toJSON">, Pick<CoreMediaAsset, "source" | "mediaType" | "origin">>>,
      Assert<Equal<PromiseApiWithOptions, CoreApiWithOptions>>,
      Assert<Equal<PromiseProviderSettings, CoreProviderSettings>>,
      Assert<Equal<PromiseModelSettings, CoreModelSettings>>,
      Assert<Equal<Omit<LoopStep, "message">, Omit<CoreLoopStep, "message">>>,
      Assert<Equal<LoopStep["message"], AssistantMessage>>,
      Assert<Equal<Omit<CollectedResult, "message" | "steps" | "messages">, Omit<CoreCollectedResult, "message" | "steps" | "messages">>>,
    ] = [
      true, true, true, true, true, true, true, true, true, true, true, true, true, true, true,
      true, true, true, true, true, true, true, true, true, true, true, true, true, true, true,
      true, true,
    ]
    void _mirrorAssertions
  })
})
