/**
 * Spatial (d-pad) navigation over the regular app UI, used by Big Picture
 * for every page except its own spotlight home. Focus moves to the nearest
 * focusable control in the pressed direction, so any button, field or card
 * the mouse can reach is reachable with a controller too.
 */

export type Dir = "up" | "down" | "left" | "right";

const FOCUSABLE =
  'button, a[href], input:not([type="hidden"]), select, textarea, summary, [tabindex]:not([tabindex="-1"])';
const TEXT_TYPES = new Set(["", "text", "search", "url", "email", "number", "password", "tel"]);
/** Attribute marking the element focused by the controller (drives the focus ring). */
export const FOCUS_ATTR = "data-sn-focus";

/** Where focus was last, so navigation continues sensibly after that element disappears. */
let lastRect: DOMRect | null = null;

export function isTextField(el: EventTarget | null): el is HTMLInputElement | HTMLTextAreaElement {
  if (el instanceof HTMLTextAreaElement) return !el.readOnly;
  return el instanceof HTMLInputElement && TEXT_TYPES.has(el.type) && !el.readOnly;
}

function isDisabled(el: HTMLElement): boolean {
  return (el as HTMLButtonElement).disabled === true || el.getAttribute("aria-disabled") === "true";
}

/** The region navigation is confined to: an open popover, else the topmost modal, else the app. */
export function scope(): HTMLElement {
  const active = document.activeElement;
  const pop = active instanceof HTMLElement ? active.closest<HTMLElement>(".popover") : null;
  if (pop) return pop;
  const modals = document.querySelectorAll<HTMLElement>(".modal-backdrop");
  if (modals.length) return modals[modals.length - 1];
  return document.querySelector<HTMLElement>(".app") ?? document.body;
}

export function modalOpen(): boolean {
  return !!document.querySelector(".modal-backdrop");
}

function candidates(root: HTMLElement): HTMLElement[] {
  return [...root.querySelectorAll<HTMLElement>(FOCUSABLE)].filter((el) => {
    if (isDisabled(el) || el.closest("[data-sn-skip]")) return false;
    // A control inside a focusable card (e.g. a card's hover Play button) is reached through the card.
    const card = el.parentElement?.closest<HTMLElement>('[role="button"][tabindex]');
    if (card && root.contains(card)) return false;
    const r = el.getBoundingClientRect();
    if (r.width < 2 || r.height < 2) return false;
    return el.checkVisibility ? el.checkVisibility({ checkVisibilityCSS: true }) : true;
  });
}

function current(list: HTMLElement[]): HTMLElement | null {
  const active = document.activeElement as HTMLElement | null;
  return active && list.includes(active) ? active : null;
}

export function focus(el: HTMLElement, scroll: ScrollLogicalPosition = "nearest") {
  document.querySelectorAll(`[${FOCUS_ATTR}]`).forEach((x) => x.removeAttribute(FOCUS_ATTR));
  el.focus({ preventScroll: true });
  el.setAttribute(FOCUS_ATTR, "");
  el.scrollIntoView({ block: scroll, inline: "nearest", behavior: "smooth" });
  lastRect = el.getBoundingClientRect();
}

/** Drop the controller focus ring once focus moves some other way (mouse, Tab). */
export function installFocusTracking(): () => void {
  const onOut = (e: FocusEvent) => (e.target as HTMLElement | null)?.removeAttribute?.(FOCUS_ATTR);
  document.addEventListener("focusout", onOut);
  return () => {
    document.removeEventListener("focusout", onOut);
    document.querySelectorAll(`[${FOCUS_ATTR}]`).forEach((x) => x.removeAttribute(FOCUS_ATTR));
    lastRect = null;
  };
}

function inViewport(r: DOMRect): boolean {
  return r.bottom > 0 && r.right > 0 && r.top < innerHeight && r.left < innerWidth;
}

function nearestTo(list: HTMLElement[], x: number, y: number): HTMLElement | null {
  let best: HTMLElement | null = null;
  let bestD = Infinity;
  for (const el of list) {
    const r = el.getBoundingClientRect();
    if (!inViewport(r)) continue;
    const dx = Math.max(r.left - x, 0, x - r.right);
    const dy = Math.max(r.top - y, 0, y - r.bottom);
    const d = dx * dx + dy * dy * 2;
    if (d < bestD) {
      bestD = d;
      best = el;
    }
  }
  return best;
}

/**
 * Focus a sensible starting control in the current scope. `fresh` ignores where focus
 * was before (a new page), starting from the page content instead of the title bar.
 */
export function focusFirst(preferred?: string, fresh = false): boolean {
  const root = scope();
  const list = candidates(root);
  if (!list.length) return false;
  const pick =
    (preferred && list.find((el) => el.matches(preferred))) ||
    (!fresh && lastRect && nearestTo(list, lastRect.left + lastRect.width / 2, lastRect.top + lastRect.height / 2)) ||
    list
      .filter((el) => inViewport(el.getBoundingClientRect()) && !el.closest(".topbar"))
      .sort((a, b) => {
        const ra = a.getBoundingClientRect();
        const rb = b.getBoundingClientRect();
        return ra.top - rb.top || ra.left - rb.left;
      })[0] ||
    list[0];
  focus(pick);
  return true;
}

// Focus search after Android's FocusFinder: a candidate sharing the row/column ("beam")
// beats one that doesn't, otherwise a distance weighted towards the pressed direction decides.

function isCandidate(src: DOMRect, r: DOMRect, dir: Dir): boolean {
  switch (dir) {
    case "left":
      return (src.right > r.right || src.left >= r.right) && src.left > r.left;
    case "right":
      return (src.left < r.left || src.right <= r.left) && src.right < r.right;
    case "up":
      return (src.bottom > r.bottom || src.top >= r.bottom) && src.top > r.top;
    case "down":
      return (src.top < r.top || src.bottom <= r.top) && src.bottom < r.bottom;
  }
}

function inBeam(src: DOMRect, r: DOMRect, dir: Dir): boolean {
  return dir === "left" || dir === "right"
    ? r.bottom > src.top && r.top < src.bottom
    : r.right > src.left && r.left < src.right;
}

function beyond(src: DOMRect, r: DOMRect, dir: Dir): boolean {
  switch (dir) {
    case "left":
      return src.left >= r.right;
    case "right":
      return src.right <= r.left;
    case "up":
      return src.top >= r.bottom;
    case "down":
      return src.bottom <= r.top;
  }
}

function majorDistance(src: DOMRect, r: DOMRect, dir: Dir): number {
  const d = { left: src.left - r.right, right: r.left - src.right, up: src.top - r.bottom, down: r.top - src.bottom }[dir];
  return Math.max(0, d);
}

function majorDistanceToFarEdge(src: DOMRect, r: DOMRect, dir: Dir): number {
  const d = { left: src.left - r.left, right: r.right - src.right, up: src.top - r.top, down: r.bottom - src.bottom }[dir];
  return Math.max(1, d);
}

function minorDistance(src: DOMRect, r: DOMRect, dir: Dir): number {
  return dir === "left" || dir === "right"
    ? Math.abs(src.top + src.height / 2 - (r.top + r.height / 2))
    : Math.abs(src.left + src.width / 2 - (r.left + r.width / 2));
}

/** Whether `a` wins over `b` because it lines up with the source and `b` doesn't. */
function beamBeats(src: DOMRect, a: DOMRect, b: DOMRect, dir: Dir): boolean {
  if (inBeam(src, b, dir) || !inBeam(src, a, dir)) return false;
  if (!beyond(src, b, dir)) return true;
  if (dir === "left" || dir === "right") return true;
  return majorDistance(src, a, dir) < majorDistanceToFarEdge(src, b, dir);
}

function weighted(src: DOMRect, r: DOMRect, dir: Dir): number {
  const major = majorDistance(src, r, dir);
  const minor = minorDistance(src, r, dir);
  return 13 * major * major + minor * minor;
}

function better(src: DOMRect, a: DOMRect, best: DOMRect | null, dir: Dir): boolean {
  if (!isCandidate(src, a, dir)) return false;
  if (!best) return true;
  if (beamBeats(src, a, best, dir)) return true;
  if (beamBeats(src, best, a, dir)) return false;
  return weighted(src, a, dir) < weighted(src, best, dir);
}

function scrollParent(el: Element | null): HTMLElement | null {
  for (let n = el?.parentElement ?? null; n; n = n.parentElement) {
    const s = getComputedStyle(n);
    if (/(auto|scroll|overlay)/.test(s.overflowY) && n.scrollHeight > n.clientHeight + 1) return n;
  }
  return null;
}

/** The scroll container under the middle of the screen (or holding the focused control). */
function activeScroller(): HTMLElement | null {
  const active = document.activeElement;
  if (active && active !== document.body && scope().contains(active)) {
    const s = scrollParent(active);
    if (s) return s;
  }
  const root = scope();
  const r = root === document.body ? new DOMRect(0, 0, innerWidth, innerHeight) : root.getBoundingClientRect();
  const hit = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2);
  return hit ? scrollParent(hit) ?? (hit instanceof HTMLElement && hit.scrollHeight > hit.clientHeight + 1 ? hit : null) : null;
}

function nudgeRange(el: HTMLInputElement, dir: Dir) {
  if (dir === "left") el.stepDown();
  else el.stepUp();
  el.dispatchEvent(new Event("input", { bubbles: true }));
  el.dispatchEvent(new Event("change", { bubbles: true }));
}

export function move(dir: Dir) {
  const root = scope();
  const list = candidates(root);
  const cur = current(list);
  if (cur instanceof HTMLInputElement && cur.type === "range" && (dir === "left" || dir === "right")) {
    nudgeRange(cur, dir);
    return;
  }
  const from = cur?.getBoundingClientRect() ?? lastRect;
  if (!from) {
    focusFirst();
    return;
  }
  let best: HTMLElement | null = null;
  let bestRect: DOMRect | null = null;
  for (const el of list) {
    if (el === cur || el.contains(cur) || (cur && cur.contains(el))) continue;
    const r = el.getBoundingClientRect();
    if (better(from, r, bestRect, dir)) {
      best = el;
      bestRect = r;
    }
  }
  if (best) {
    focus(best);
    return;
  }
  // Nothing further that way: reveal more of the page (virtualized lists render on scroll).
  if (dir === "up" || dir === "down") {
    const sc = activeScroller();
    sc?.scrollBy({ top: (dir === "down" ? 1 : -1) * sc.clientHeight * 0.4, behavior: "smooth" });
  }
}

/** Scroll a screenful and keep focus on the control nearest the same spot. */
export function page(delta: 1 | -1) {
  const sc = activeScroller();
  if (!sc) return;
  const cur = document.activeElement as HTMLElement | null;
  const r = cur && cur !== document.body ? cur.getBoundingClientRect() : null;
  const x = r ? r.left + r.width / 2 : innerWidth / 2;
  const y = r ? r.top + r.height / 2 : innerHeight / 2;
  sc.scrollBy({ top: delta * sc.clientHeight * 0.85, behavior: "instant" });
  // Give virtualized lists a frame to render the newly exposed rows.
  requestAnimationFrame(() =>
    requestAnimationFrame(() => {
      const next = nearestTo(candidates(scope()), x, y);
      if (next) focus(next);
    }),
  );
}

export type Activation = { kind: "text"; el: HTMLInputElement | HTMLTextAreaElement } | { kind: "select"; el: HTMLSelectElement } | { kind: "clicked"; el: HTMLElement } | null;

/** Press the focused control. Text fields and dropdowns are returned for the caller's own UI. */
export function activate(): Activation {
  const list = candidates(scope());
  const cur = current(list);
  if (!cur) {
    focusFirst();
    return null;
  }
  if (isTextField(cur)) return { kind: "text", el: cur };
  if (cur instanceof HTMLSelectElement) return { kind: "select", el: cur };
  cur.click();
  return { kind: "clicked", el: cur };
}

/** Close the innermost popover or modal. Returns false when there was nothing to close. */
export function back(): boolean {
  const pop = document.querySelector<HTMLElement>(".popover");
  if (pop) {
    const trigger = pop.closest(".popover-wrap")?.querySelector<HTMLElement>(":scope > button");
    // Popovers close on a pointerdown outside themselves.
    document.body.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true }));
    if (trigger) requestAnimationFrame(() => focus(trigger));
    return true;
  }
  const modals = document.querySelectorAll<HTMLElement>(".modal-backdrop");
  if (modals.length) {
    // Every modal closes when its backdrop is clicked.
    modals[modals.length - 1].dispatchEvent(new MouseEvent("click", { bubbles: true }));
    requestAnimationFrame(() => {
      if (!current(candidates(scope()))) focusFirst();
    });
    return true;
  }
  return false;
}

/** Switch to the previous/next tab of the first tab strip in an open modal (e.g. Settings sections). */
export function cycleModalTabs(delta: 1 | -1): boolean {
  const root = scope();
  if (!root.classList.contains("modal-backdrop")) return false;
  const tabs = [...root.querySelectorAll<HTMLElement>('[role="tablist"] [role="tab"]')].filter((t) => !isDisabled(t));
  if (tabs.length < 2) return false;
  const idx = Math.max(0, tabs.findIndex((t) => t.getAttribute("aria-selected") === "true"));
  const next = tabs[(idx + delta + tabs.length) % tabs.length];
  next.click();
  focus(next);
  return true;
}
