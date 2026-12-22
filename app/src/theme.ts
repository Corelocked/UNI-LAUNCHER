import { createSignal } from "solid-js";
import type { Theme } from "./types";

// Applies a validated theme pack to the document. Uses CSSOM setProperty so a
// value can never escape its declaration; custom CSS (validated in Rust) goes
// into a dedicated <style> element.

const [cardAspect, setCardAspect] = createSignal(2 / 3);
/** Card width / height, from the active theme. Read by the virtual grid. */
export { cardAspect };

function styleEl(id: string): HTMLStyleElement {
  let el = document.getElementById(id) as HTMLStyleElement | null;
  if (!el) {
    el = document.createElement("style");
    el.id = id;
    document.head.appendChild(el);
  }
  return el;
}

let appliedTokens: string[] = [];

export function applyTheme(theme: Theme) {
  const root = document.documentElement;
  // Tokens the new theme omits fall back to the stylesheet defaults.
  for (const token of appliedTokens) root.style.removeProperty(`--${token}`);
  appliedTokens = Object.keys(theme.colors);
  for (const [token, value] of Object.entries(theme.colors)) {
    root.style.setProperty(`--${token}`, value);
  }
  const t = theme.typography;
  t.font ? root.style.setProperty("--font", t.font) : root.style.removeProperty("--font");
  root.style.setProperty("--font-size", `${t.size ?? 14}px`);

  const r = theme.shape.radius ?? 10;
  root.style.setProperty("--radius", `${r}px`);
  root.style.setProperty("--radius-sm", `${Math.round(r * 0.6)}px`);
  const [w, h] = (theme.shape.card_aspect ?? "2/3").split("/").map(Number);
  setCardAspect(w > 0 && h > 0 ? w / h : 2 / 3);
  root.style.setProperty("--card-aspect", `${w} / ${h}`);

  root.dataset.base = theme.base;
  root.style.colorScheme = theme.base;
  root.dataset.effect = theme.window.effect;

  const bg = theme.background;
  if (bg.image) {
    root.style.setProperty("--bg-image", `url("${bg.image}")`);
    root.style.setProperty("--bg-blur", `${bg.blur}px`);
    root.style.setProperty("--bg-opacity", String(bg.opacity));
  } else {
    root.style.setProperty("--bg-image", "none");
  }

  styleEl("theme-custom-css").textContent = theme.css ?? "";
}
