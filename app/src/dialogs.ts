import { ask as nativeAsk } from "@tauri-apps/plugin-dialog";
import { createRoot, createSignal } from "solid-js";
import { store } from "./store";

export interface AskOptions {
  title?: string;
  kind?: "info" | "warning" | "error";
  okLabel?: string;
  cancelLabel?: string;
}

export interface AskRequest extends AskOptions {
  message: string;
  resolve: (yes: boolean) => void;
}

/** The in-app confirmation waiting for an answer (Big Picture only). */
export const pendingAsk = createRoot(() => {
  const [request, setRequest] = createSignal<AskRequest | null>(null);
  return { request, setRequest };
});

/**
 * Yes/No confirmation. Uses the native dialog normally; in Big Picture it is
 * drawn in the window instead, because a native message box can't be operated
 * with a controller.
 */
export function ask(message: string, options: AskOptions = {}): Promise<boolean> {
  if (!store.tv()) return nativeAsk(message, options);
  return new Promise((resolve) => {
    // A newer question replaces an unanswered one; the old one counts as "No".
    pendingAsk.request()?.resolve(false);
    pendingAsk.setRequest({
      ...options,
      message,
      resolve: (yes) => {
        pendingAsk.setRequest(null);
        resolve(yes);
      },
    });
  });
}
