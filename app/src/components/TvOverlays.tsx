import { For, Show, createMemo, createRoot, createSignal, onCleanup, onMount } from "solid-js";
import { Portal } from "solid-js/web";
import { pendingAsk } from "../dialogs";
import type { GamepadAction } from "../gamepad";
import { focus } from "../spatial";

type TextTarget = HTMLInputElement | HTMLTextAreaElement;

const overlays = createRoot(() => {
  const [keyboard, setKeyboard] = createSignal<TextTarget | null>(null);
  const [picker, setPicker] = createSignal<HTMLSelectElement | null>(null);
  return { keyboard, setKeyboard, picker, setPicker };
});

export const openKeyboard = (el: TextTarget) => overlays.setKeyboard(el);
export const openPicker = (el: HTMLSelectElement) => overlays.setPicker(el);
export const overlayOpen = () => !!overlays.keyboard() || !!overlays.picker();
export const keyboardOpen = () => !!overlays.keyboard();
export const pickerOpen = () => !!overlays.picker();
export function closeOverlays() {
  overlays.setKeyboard(null);
  overlays.setPicker(null);
}

/** Controller input for whichever overlay is open; set by the mounted overlay. */
let overlayHandler: ((a: GamepadAction) => void) | null = null;
/** Route a controller action to an open keyboard/picker. Returns false when none is open. */
export function overlayAction(action: GamepadAction): boolean {
  if (!overlayHandler) return false;
  overlayHandler(action);
  return true;
}

/** Set a field's value the way typing would, so the app's input handlers run. */
function writeValue(el: TextTarget, value: string, caret: number) {
  const proto = el instanceof HTMLTextAreaElement ? HTMLTextAreaElement.prototype : HTMLInputElement.prototype;
  Object.getOwnPropertyDescriptor(proto, "value")?.set?.call(el, value);
  try {
    el.setSelectionRange(caret, caret);
  } catch {
    // number/email fields have no caret API
  }
  el.dispatchEvent(new Event("input", { bubbles: true }));
}

function caretOf(el: TextTarget): [number, number] {
  try {
    if (el.selectionStart != null && el.selectionEnd != null) return [el.selectionStart, el.selectionEnd];
  } catch {
    // no caret API
  }
  return [el.value.length, el.value.length];
}

// ---------------------------------------------------------------- keyboard

type Key = { id: string; label: string; w?: number; insert?: string };

const LETTERS = ["1234567890", "qwertyuiop", "asdfghjkl'", "zxcvbnm,.-"];
const SYMBOLS = ["1234567890", "!@#$%&*()_", "/\\:;?+=\"~`", "[]{}<>|^€£"];

function rows(symbols: boolean, caps: boolean, multiline: boolean): Key[][] {
  const chars = (symbols ? SYMBOLS : LETTERS).map((row) =>
    [...row].map((c) => {
      const ch = caps && !symbols ? c.toUpperCase() : c;
      return { id: `c${ch}`, label: ch, insert: ch };
    }),
  );
  return [
    ...chars,
    [
      { id: "shift", label: caps ? "ABC" : "abc", w: 1.5 },
      { id: "symbols", label: symbols ? "ABC" : "#+=", w: 1.5 },
      { id: "space", label: "Space", w: multiline ? 2.5 : 4, insert: " " },
      ...(multiline ? [{ id: "newline", label: "↵", w: 1.5, insert: "\n" }] : []),
      { id: "backspace", label: "⌫", w: 1.5 },
      { id: "done", label: "Done", w: 1.5 },
    ],
  ];
}

function OnScreenKeyboard(props: { target: TextTarget }) {
  const [symbols, setSymbols] = createSignal(false);
  const [caps, setCaps] = createSignal(false);
  const [pos, setPos] = createSignal({ row: 1, col: 0 });
  const [text, setText] = createSignal(props.target.value);
  const multiline = props.target instanceof HTMLTextAreaElement;
  const layout = createMemo(() => rows(symbols(), caps(), multiline));
  const label = () => {
    const owner = props.target.closest("label");
    const caption = owner?.querySelector(":scope > span")?.textContent ?? owner?.firstChild?.textContent;
    return props.target.getAttribute("aria-label") || caption?.trim() || props.target.placeholder || "Text";
  };

  const close = () => overlays.setKeyboard(null);

  function insert(s: string) {
    const el = props.target;
    const [a, b] = caretOf(el);
    const v = el.value.slice(0, a) + s + el.value.slice(b);
    if (el.maxLength > 0 && v.length > el.maxLength) return;
    writeValue(el, v, a + s.length);
    setText(el.value);
  }
  function backspace() {
    const el = props.target;
    const [a, b] = caretOf(el);
    if (a === b && a === 0) return;
    const start = a === b ? a - 1 : a;
    writeValue(el, el.value.slice(0, start) + el.value.slice(b), start);
    setText(el.value);
  }
  function done() {
    close();
    // Fields that commit on Enter (search, rename) get one; a textarea would take it as a new line.
    if (!multiline) props.target.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
  }

  function press(k: Key) {
    if (k.insert != null) insert(k.insert);
    else if (k.id === "backspace") backspace();
    else if (k.id === "shift") setCaps(!caps());
    else if (k.id === "symbols") setSymbols(!symbols());
    else if (k.id === "done") done();
  }

  /** Column under the same horizontal position in another row (rows have different key widths). */
  function colAt(row: Key[], x: number) {
    let start = 0;
    for (let i = 0; i < row.length; i++) {
      const w = row[i].w ?? 1;
      if (x < start + w) return i;
      start += w;
    }
    return row.length - 1;
  }
  function centerOf(row: Key[], col: number) {
    let start = 0;
    for (let i = 0; i < col; i++) start += row[i].w ?? 1;
    return start + (row[col].w ?? 1) / 2;
  }

  function navigate(dx: number, dy: number) {
    const L = layout();
    const { row, col } = pos();
    if (dy) {
      const next = (row + dy + L.length) % L.length;
      setPos({ row: next, col: colAt(L[next], centerOf(L[row], col)) });
    } else {
      const len = L[row].length;
      setPos({ row, col: (col + dx + len) % len });
    }
  }

  onMount(() => {
    props.target.focus({ preventScroll: true });
    overlayHandler = (a) => {
      if (a === "up") navigate(0, -1);
      else if (a === "down") navigate(0, 1);
      else if (a === "left") navigate(-1, 0);
      else if (a === "right") navigate(1, 0);
      else if (a === "confirm") {
        const { row, col } = pos();
        press(layout()[row][col]);
      } else if (a === "back") close();
      else if (a === "secondary") backspace();
      else if (a === "favorite") insert(" ");
      else if (a === "menu") done();
      else if (a === "prevTab") setCaps(!caps());
      else if (a === "nextTab") setSymbols(!symbols());
    };
    onCleanup(() => {
      overlayHandler = null;
      if (props.target.isConnected) focus(props.target);
    });
  });

  return (
    <div class="osk" data-sn-skip role="dialog" aria-label="On-screen keyboard">
      <div class="osk-preview">
        <span class="osk-label">{label()}</span>
        <span class="osk-text">
          {props.target.type === "password" ? "•".repeat(text().length) : text()}
          <span class="osk-caret" />
        </span>
      </div>
      <For each={layout()}>
        {(row, r) => (
          <div class="osk-row">
            <For each={row}>
              {(k, c) => (
                <button
                  type="button"
                  tabIndex={-1}
                  class="osk-key"
                  classList={{
                    active: pos().row === r() && pos().col === c(),
                    wide: !!k.w,
                    on: (k.id === "shift" && caps()) || (k.id === "symbols" && symbols()),
                    done: k.id === "done",
                  }}
                  style={{ "flex-grow": k.w ?? 1 }}
                  // Keep focus in the text field so its own blur/commit logic doesn't fire.
                  onPointerDown={(e) => e.preventDefault()}
                  onClick={() => {
                    setPos({ row: r(), col: c() });
                    press(k);
                  }}
                >
                  {k.label}
                </button>
              )}
            </For>
          </div>
        )}
      </For>
    </div>
  );
}

// ---------------------------------------------------------------- dropdown picker

function SelectPicker(props: { target: HTMLSelectElement }) {
  const options = [...props.target.options];
  const [idx, setIdx] = createSignal(Math.max(0, props.target.selectedIndex));
  let list!: HTMLDivElement;
  const close = () => overlays.setPicker(null);

  function choose(i: number) {
    const o = options[i];
    if (!o || o.disabled) return;
    close();
    if (props.target.value !== o.value) {
      props.target.value = o.value;
      props.target.dispatchEvent(new Event("input", { bubbles: true }));
      props.target.dispatchEvent(new Event("change", { bubbles: true }));
    }
  }
  function step(d: number) {
    let i = idx();
    for (let n = 0; n < options.length; n++) {
      i = (i + d + options.length) % options.length;
      if (!options[i].disabled) break;
    }
    setIdx(i);
    list.querySelector<HTMLElement>(`[data-i="${i}"]`)?.scrollIntoView({ block: "nearest" });
  }

  onMount(() => {
    list.querySelector<HTMLElement>(`[data-i="${idx()}"]`)?.scrollIntoView({ block: "center" });
    overlayHandler = (a) => {
      if (a === "up" || a === "left") step(-1);
      else if (a === "down" || a === "right") step(1);
      else if (a === "pagePrev") step(-5);
      else if (a === "pageNext") step(5);
      else if (a === "confirm") choose(idx());
      else if (a === "back") close();
    };
    onCleanup(() => {
      overlayHandler = null;
      if (props.target.isConnected) focus(props.target);
    });
  });

  const title = () =>
    props.target.closest("label")?.firstChild?.textContent?.trim() || props.target.getAttribute("aria-label") || "Choose";

  return (
    <div class="modal-backdrop bp-picker-backdrop" data-sn-skip onClick={(e) => e.target === e.currentTarget && close()}>
      <div class="bp-picker" role="listbox" aria-label={title()}>
        <h3>{title()}</h3>
        <div class="bp-picker-list" ref={list}>
          <For each={options}>
            {(o, i) => (
              <button
                type="button"
                tabIndex={-1}
                data-i={i()}
                role="option"
                aria-selected={i() === props.target.selectedIndex}
                class="bp-picker-item"
                classList={{ active: i() === idx(), current: i() === props.target.selectedIndex }}
                disabled={o.disabled}
                onClick={() => choose(i())}
              >
                {o.textContent}
              </button>
            )}
          </For>
        </div>
      </div>
    </div>
  );
}

// ---------------------------------------------------------------- confirmation

function AskDialog() {
  return (
    <Show when={pendingAsk.request()}>
      {(req) => {
        let cancelBtn!: HTMLButtonElement;
        let okBtn!: HTMLButtonElement;
        onMount(() => focus(req().kind === "warning" ? cancelBtn : okBtn));
        return (
          <div class="modal-backdrop" onClick={(e) => e.target === e.currentTarget && req().resolve(false)}>
            <div class="modal bp-ask" role="alertdialog" aria-label={req().title ?? "Confirm"}>
              <h3>{req().title ?? "Confirm"}</h3>
              <p>{req().message}</p>
              <div class="action-row bp-ask-actions">
                <button class="btn" ref={cancelBtn} onClick={() => req().resolve(false)}>
                  {req().cancelLabel ?? "Cancel"}
                </button>
                <button
                  class="btn"
                  classList={{ "btn-primary": req().kind !== "warning", "btn-danger": req().kind === "warning" }}
                  ref={okBtn}
                  onClick={() => req().resolve(true)}
                >
                  {req().okLabel ?? (req().kind === "warning" ? "Yes" : "OK")}
                </button>
              </div>
            </div>
          </div>
        );
      }}
    </Show>
  );
}

/** Keyboard, dropdown picker and confirmation overlays used by Big Picture. */
export function TvOverlays() {
  onCleanup(() => {
    closeOverlays();
    pendingAsk.request()?.resolve(false);
  });
  return (
    <Portal>
      <AskDialog />
      <Show when={overlays.picker()} keyed>
        {(el) => <SelectPicker target={el} />}
      </Show>
      <Show when={overlays.keyboard()} keyed>
        {(el) => <OnScreenKeyboard target={el} />}
      </Show>
    </Portal>
  );
}
