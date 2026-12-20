import { Component, type ErrorInfo, type ReactNode } from "react";
import { useT } from "../i18n";

interface Props {
  children: ReactNode;
}

interface State {
  error: Error | null;
}

/**
 * Fallback UI shown when the boundary below catches a render error.
 * A plain function component so it can use the `useT()` i18n hook — the
 * class-based boundary itself can't, since hooks only work in function
 * components.
 */
function ErrorFallback({
  error,
  onReload,
  onRetry,
}: { error: Error; onReload: () => void; onRetry: () => void }) {
  const t = useT();
  return (
    <div className="flex min-h-screen items-center justify-center bg-gray-950 p-6 text-gray-100">
      <div className="max-w-lg rounded-lg border border-red-800 bg-gray-900 p-6">
        <h1 className="text-lg font-semibold text-red-400">{t.error.title}</h1>
        <p className="mt-2 text-sm text-gray-400">{t.error.body}</p>
        <pre className="mt-4 overflow-x-auto rounded bg-gray-950 p-3 font-mono text-xs text-red-300">
          {error.message}
        </pre>
        <div className="mt-4 flex gap-2">
          <button
            type="button"
            onClick={onReload}
            className="rounded bg-brand-700 px-3 py-1.5 text-sm font-medium text-white transition-colors hover:bg-brand-600"
          >
            {t.error.reload}
          </button>
          <button
            type="button"
            onClick={onRetry}
            className="rounded border border-gray-700 px-3 py-1.5 text-sm font-medium text-gray-200 transition-colors hover:bg-gray-800"
          >
            {t.error.tryAgain}
          </button>
        </div>
      </div>
    </div>
  );
}

/**
 * Top-level error boundary. Without one, any uncaught render error unmounts
 * the whole tree and leaves a blank (dark) page. This catches it and shows the
 * error message plus a reload action, so failures are visible and recoverable.
 */
export class ErrorBoundary extends Component<Props, State> {
  state: State = { error: null };

  static getDerivedStateFromError(error: Error): State {
    return { error };
  }

  componentDidCatch(error: Error, info: ErrorInfo): void {
    console.error("Unhandled UI error:", error, info.componentStack);
  }

  render(): ReactNode {
    const { error } = this.state;
    if (!error) return this.props.children;

    return (
      <ErrorFallback
        error={error}
        onReload={() => window.location.reload()}
        onRetry={() => this.setState({ error: null })}
      />
    );
  }
}
