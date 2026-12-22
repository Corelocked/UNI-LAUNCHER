import { getVersion } from "@tauri-apps/api/app";
import { relaunch } from "@tauri-apps/plugin-process";
import { check, type Update } from "@tauri-apps/plugin-updater";
import { createRoot, createSignal } from "solid-js";
import { store } from "./store";

/** Setting (UI-only) that turns automatic update checks off. */
export const AUTO_CHECK_KEY = "ui:update_check";
const FIRST_CHECK_MS = 20_000;
const CHECK_EVERY_MS = 6 * 3600_000;

/**
 * App self-update from GitHub Releases (Tauri updater). Releases are signed
 * with the maintainer's key; the app refuses anything not signed with it.
 */
export const updates = createRoot(() => {
  const [available, setAvailable] = createSignal<Update | null>(null);
  const [checking, setChecking] = createSignal(false);
  const [progress, setProgress] = createSignal<number | null>(null);
  const [version, setVersion] = createSignal("");
  const [dialogOpen, setDialogOpen] = createSignal(false);
  void getVersion().then(setVersion).catch(() => {});

  /** `manual` reports "up to date" and errors; automatic checks stay quiet. */
  async function checkNow(manual = false) {
    if (checking()) return;
    setChecking(true);
    try {
      const update = await check();
      setAvailable(update);
      if (manual && !update) store.toast(`You're on the latest version (${version()})`);
      if (manual && update) setDialogOpen(true);
    } catch (e) {
      if (manual) store.toast(`Couldn't check for updates: ${e}`, "error");
      else console.warn("update check failed", e);
    } finally {
      setChecking(false);
    }
  }

  async function install() {
    const update = available();
    if (!update || progress() !== null) return;
    let total = 0;
    let done = 0;
    setProgress(0);
    try {
      await update.downloadAndInstall((e) => {
        if (e.event === "Started") total = e.data.contentLength ?? 0;
        else if (e.event === "Progress") {
          done += e.data.chunkLength;
          setProgress(total ? done / total : 0);
        } else if (e.event === "Finished") setProgress(1);
      });
      // On Windows the installer closes the app itself; elsewhere restart into the new version.
      await relaunch();
    } catch (e) {
      setProgress(null);
      store.toast(`Update failed: ${e}`, "error");
    }
  }

  function start() {
    const auto = () => store.settings()[AUTO_CHECK_KEY] !== false;
    setTimeout(() => auto() && void checkNow(), FIRST_CHECK_MS);
    setInterval(() => auto() && void checkNow(), CHECK_EVERY_MS);
  }

  return { available, checking, progress, version, checkNow, install, start, dialogOpen, setDialogOpen };
});
