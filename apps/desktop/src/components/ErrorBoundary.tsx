import React from "react"

export interface ErrorBoundaryProps {
  readonly children: React.ReactNode
}

interface ErrorBoundaryState {
  readonly hasError: boolean
  readonly errorMessage: string
}

/**
 * Native React class Error Boundary isolating unexpected UI rendering exceptions.
 */
export class ErrorBoundary extends React.Component<ErrorBoundaryProps, ErrorBoundaryState> {
  constructor(props: ErrorBoundaryProps) {
    super(props)
    this.state = {
      hasError: false,
      errorMessage: "",
    }
  }

  static getDerivedStateFromError(error: unknown): ErrorBoundaryState {
    const message =
      error instanceof Error ? error.message : "An unexpected desktop UI error occurred"
    return {
      hasError: true,
      errorMessage: message,
    }
  }

  override componentDidCatch(error: unknown, info: React.ErrorInfo): void {
    console.error("ErrorBoundary caught UI rendering error:", error, info.componentStack)
  }

  private readonly handleReset = (): void => {
    this.setState({ hasError: false, errorMessage: "" })
  }

  override render(): React.ReactNode {
    if (this.state.hasError) {
      return (
        <div
          role="alert"
          className="m-6 rounded-[var(--radius-card)] border border-[var(--color-danger)] bg-[var(--color-surface-elevated)] p-6 text-[var(--color-ink)]"
        >
          <h2 className="text-base font-semibold text-[var(--color-danger)]">
            Something went wrong
          </h2>
          <p className="mt-2 text-sm text-[var(--color-ink-muted)]">{this.state.errorMessage}</p>
          <button
            type="button"
            onClick={this.handleReset}
            className="mt-4 rounded-md bg-[var(--color-accent)] px-3 py-1.5 text-sm font-medium text-white hover:bg-[var(--color-accent-hover)]"
          >
            Try again
          </button>
        </div>
      )
    }

    return this.props.children
  }
}
