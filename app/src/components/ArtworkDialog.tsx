import { open } from "@tauri-apps/plugin-dialog";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { For, Show, createSignal, onCleanup, onMount } from "solid-js";
import { api, artUrl } from "../api";
import { ART_SLOTS, artWarnings, type ArtSlotSpec } from "../artSpec";
import { placeholderArt } from "../format";
import { store } from "../store";
import type { GameView } from "../types";
import { Art } from "./GameCard";
import { Icon } from "./Icon";

const IMAGE_EXT = ["png", "jpg", "jpeg", "webp"];
const isImage = (p: string) => IMAGE_EXT.includes(p.split(".").pop()?.toLowerCase() ?? "");

/** Pick, preview and reset a game's cover, landscape and logo art. */
export function ArtworkDialog(props: { game: GameView; onClose: () => void }) {
  const [busy, setBusy] = createSignal<string | null>(null);
  const [dropTarget, setDropTarget] = createSignal<string | null>(null);
  const custom = (kind: string) => props.game.custom_art.find((c) => c.kind === kind);
  const image = (kind: ArtSlotSpec["kind"]) => props.game[kind];

  async function apply(spec: ArtSlotSpec, path: string) {
    setBusy(spec.kind);
    try {
      const [w, h] = await api.setArt(props.game.id, spec.kind, path);
      await store.refresh();
      const warn = artWarnings(spec, w, h);
      store.toast(warn.length ? `${spec.label} updated. ${warn[0]}` : `${spec.label} updated`, warn.length ? "error" : undefined);
    } catch (e) {
      store.toast(String(e), "error");
    } finally {
      setBusy(null);
    }
  }

  async function choose(spec: ArtSlotSpec) {
    const picked = await open({
      multiple: false,
      title: `Choose ${spec.label.toLowerCase()} art for ${props.game.title}`,
      filters: [{ name: "Images", extensions: IMAGE_EXT }],
    });
    if (typeof picked === "string") await apply(spec, picked);
  }

  async function reset(spec: ArtSlotSpec) {
    setBusy(spec.kind);
    await store.act(() => api.resetArt(props.game.id, spec.kind), `${spec.label} reset to the default`);
    setBusy(null);
  }

  // Files dropped from Explorer arrive as paths through Tauri, not as DOM drop events.
  onMount(() => {
    const slotAt = (x: number, y: number) => {
      const el = document.elementFromPoint(x / devicePixelRatio, y / devicePixelRatio)?.closest<HTMLElement>("[data-slot]");
      return el?.dataset.slot ?? null;
    };
    const un = getCurrentWebview().onDragDropEvent((e) => {
      const p = e.payload;
      if (p.type === "over" || p.type === "enter") setDropTarget(slotAt(p.position.x, p.position.y));
      else if (p.type === "leave") setDropTarget(null);
      else if (p.type === "drop") {
        const slot = slotAt(p.position.x, p.position.y);
        setDropTarget(null);
        const spec = ART_SLOTS.find((s) => s.kind === slot);
        const file = p.paths.find(isImage);
        if (spec && file) void apply(spec, file);
        else if (spec) store.toast("Drop a PNG, JPEG or WebP image", "error");
      }
    });
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && props.onClose();
    window.addEventListener("keydown", onKey);
    onCleanup(() => {
      void un.then((f) => f());
      window.removeEventListener("keydown", onKey);
    });
  });

  return (
    <div class="modal-backdrop" onClick={(e) => e.target === e.currentTarget && props.onClose()}>
      <div class="modal art-dialog" role="dialog" aria-label={`Artwork for ${props.game.title}`}>
        <header class="art-dialog-head">
          <div>
            <h3>Artwork</h3>
            <p class="muted">
              {props.game.title} · choose an image or drop one onto a slot. PNG, JPEG or WebP, up to 40 MB.
            </p>
          </div>
          <button class="bar-btn" title="Close (Esc)" onClick={props.onClose}>
            <Icon name="close" size={16} />
          </button>
        </header>

        <div class="art-slots">
          <For each={ART_SLOTS}>
            {(spec) => {
              const c = () => custom(spec.kind);
              const warnings = () => (c() ? artWarnings(spec, c()!.width, c()!.height) : []);
              return (
                <section class={`art-slot art-slot-${spec.kind}`}>
                  <button
                    class="art-slot-preview"
                    data-slot={spec.kind}
                    classList={{ drop: dropTarget() === spec.kind, busy: busy() === spec.kind }}
                    style={{ background: spec.kind === "logo" ? undefined : placeholderArt(props.game.title) }}
                    title={`Choose ${spec.label.toLowerCase()} image`}
                    disabled={!!busy()}
                    onClick={() => choose(spec)}
                  >
                    <Show
                      when={image(spec.kind)}
                      fallback={<span class="art-slot-empty">No {spec.label.toLowerCase()} yet</span>}
                    >
                      {(img) => <Art src={artUrl(img())} title="" fit={spec.kind === "logo" ? "contain" : "cover"} />}
                    </Show>
                    <span class="art-slot-overlay">
                      <Icon name="edit" size={18} />
                      {dropTarget() === spec.kind ? "Drop to use" : busy() === spec.kind ? "Processing…" : "Change"}
                    </span>
                  </button>

                  <div class="art-slot-info">
                    <div class="art-slot-title">
                      <strong>{spec.label}</strong>
                      <span class="art-slot-state" classList={{ custom: !!c() }}>
                        {c() ? `Custom · ${c()!.width} × ${c()!.height}` : "Default"}
                      </span>
                    </div>
                    <dl class="art-spec">
                      <dt>Recommended</dt>
                      <dd>
                        {spec.best[0]} × {spec.best[1]} px · {spec.ratioLabel}
                      </dd>
                      <dt>Minimum</dt>
                      <dd>
                        {spec.min[0]} × {spec.min[1]} px
                      </dd>
                      <dt>Used for</dt>
                      <dd>{spec.usedFor}</dd>
                    </dl>
                    <p class="hint">{spec.tip}</p>
                    <For each={warnings()}>
                      {(w) => (
                        <p class="art-warn">
                          <Icon name="warning" size={14} /> {w}
                        </p>
                      )}
                    </For>
                    <div class="action-row">
                      <button class="btn" disabled={!!busy()} onClick={() => choose(spec)}>
                        Choose image…
                      </button>
                      <Show when={c()}>
                        <button class="btn" disabled={!!busy()} onClick={() => reset(spec)}>
                          Reset
                        </button>
                      </Show>
                    </div>
                  </div>
                </section>
              );
            }}
          </For>
        </div>
      </div>
    </div>
  );
}
