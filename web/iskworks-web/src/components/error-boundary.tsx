import { Component, type ReactNode } from "react";

/**
 * Keeps a crash while rendering from blanking everything around it. The usual
 * cause is a tab left open during a deploy, whose old code can't read the new
 * API's answers, so it offers a reload.
 */
export class ErrorBoundary extends Component<{ children: ReactNode }, { failed: boolean }> {
  state = { failed: false };

  static getDerivedStateFromError() {
    return { failed: true };
  }

  render() {
    if (!this.state.failed) return this.props.children;
    return (
      <div className="space-y-2 p-4 text-sm" role="alert">
        <p className="font-semibold text-foreground">Something went wrong here</p>
        <p className="text-muted">ISK Works may have been updated since you opened this page. Reloading usually fixes it.</p>
        <button className="iw-button-secondary" onClick={() => window.location.reload()} type="button">Reload</button>
      </div>
    );
  }
}
