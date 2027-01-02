import type { ReactNode } from "react";
import React from "react";
import ReactDOM from "react-dom/client";
import App from "./App";
import { applicationsIcon, install, installer, openInstalled } from "./api";
import Installer from "./ui/Installer";

interface ErrorBoundaryState {
  error: Error | null;
}

class ErrorBoundary extends React.Component<
  { children: ReactNode },
  ErrorBoundaryState
> {
  state: ErrorBoundaryState = { error: null };

  static getDerivedStateFromError(error: Error): ErrorBoundaryState {
    return { error };
  }

  render() {
    if (this.state.error !== null) {
      return (
        <main className="flex h-screen flex-col items-center justify-center gap-4 p-8 text-center">
          <h1 className="text-xl font-bold text-danger">
            Something went wrong
          </h1>
          <p className="max-w-lg text-sm opacity-80 wrap-anywhere">
            {this.state.error.message}
          </p>
          <button type="button" onClick={() => window.location.reload()}>
            Reload Dandelion
          </button>
        </main>
      );
    }
    return this.props.children;
  }
}

const root = ReactDOM.createRoot(
  document.getElementById("root") as HTMLElement,
);

installer()
  .then((info) =>
    root.render(
      <React.StrictMode>
        <ErrorBoundary>
          {info === null ? (
            <App />
          ) : (
            <Installer
              replaces={info.replaces}
              loadFolderIcon={applicationsIcon}
              onInstall={install}
              onOpenInstalled={openInstalled}
            />
          )}
        </ErrorBoundary>
      </React.StrictMode>,
    ),
  )
  .catch((cause) =>
    root.render(
      <main className="flex h-screen flex-col items-center justify-center gap-4 p-8 text-center">
        <h1 className="text-xl font-bold text-danger">
          Could not start Dandelion
        </h1>
        <p className="max-w-lg text-sm opacity-80 wrap-anywhere">
          {String(cause)}
        </p>
        <button type="button" onClick={() => window.location.reload()}>
          Retry
        </button>
      </main>,
    ),
  );
