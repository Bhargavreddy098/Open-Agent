const secretStore = new WeakMap<Secret, string>()
const REDACTED = "<redacted>"
const NODE_INSPECT_SYMBOL = Symbol.for("nodejs.util.inspect.custom")

export class Secret {
  private constructor(raw: string) {
    secretStore.set(this, raw)
  }

  static make(raw: string): Secret {
    return new Secret(raw)
  }

  static value(secret: Secret): string {
    return secretStore.get(secret) ?? ""
  }

  static isSecret(value: unknown): value is Secret {
    return value instanceof Secret
  }

  toString(): string {
    return REDACTED
  }

  toJSON(): string {
    return REDACTED
  }

  valueOf(): string {
    return REDACTED
  }

  [Symbol.toPrimitive](): string {
    return REDACTED
  }

  [NODE_INSPECT_SYMBOL](): string {
    return REDACTED
  }
}
