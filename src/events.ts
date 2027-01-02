import { listen } from "@tauri-apps/api/event";
import { getCurrentWebview } from "@tauri-apps/api/webview";

const EVENT_DEEP_LINK = "dandelion://deep-link";
const EVENT_STATE_UPDATED = "dandelion://state-updated";

function hasTauriEvents() {
  return (
    typeof window !== "undefined" &&
    typeof (window as { __TAURI_INTERNALS__?: { transformCallback?: unknown } })
      .__TAURI_INTERNALS__?.transformCallback === "function"
  );
}

/** Subscribes to immediate deep-link notifications from Rust. No-op outside Tauri. */
export async function onDeepLink(handler: () => void): Promise<() => void> {
  if (!hasTauriEvents()) {
    return () => {};
  }
  try {
    return await listen(EVENT_DEEP_LINK, handler);
  } catch {
    return () => {};
  }
}

/** Subscribes to backend state tick updates from Rust. No-op outside Tauri. */
export async function onStateUpdated(handler: () => void): Promise<() => void> {
  if (!hasTauriEvents()) {
    return () => {};
  }
  try {
    return await listen(EVENT_STATE_UPDATED, handler);
  } catch {
    return () => {};
  }
}

/** Subscribes to native file drag-and-drop events on the Tauri webview. */
export async function onFileDrop(handlers: {
  onHover: (hovering: boolean) => void;
  onDrop: (paths: string[]) => void;
}): Promise<() => void> {
  if (!hasTauriEvents()) {
    return () => {};
  }
  try {
    return await getCurrentWebview().onDragDropEvent((event) => {
      const payload = event.payload;
      if (payload.type === "enter" || payload.type === "over") {
        handlers.onHover(true);
      } else if (payload.type === "leave") {
        handlers.onHover(false);
      } else if (payload.type === "drop") {
        handlers.onHover(false);
        const torrents = payload.paths.filter((path) =>
          path.toLowerCase().endsWith(".torrent"),
        );
        if (torrents.length > 0) {
          handlers.onDrop(torrents);
        }
      }
    });
  } catch {
    return () => {};
  }
}
