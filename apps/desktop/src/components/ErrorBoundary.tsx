import { Banner } from "@astryxdesign/core/Banner"
import { Button } from "@astryxdesign/core/Button"
import { Stack } from "@astryxdesign/core/Stack"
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
        <Stack role="alert" className="m-6">
          <Banner
            status="error"
            title="Something went wrong"
            description={this.state.errorMessage}
            endContent={
              <Button
                variant="primary"
                size="sm"
                label="Try again"
                onClick={this.handleReset}
              />
            }
          />
        </Stack>
      )
    }

    return this.props.children
  }
}
