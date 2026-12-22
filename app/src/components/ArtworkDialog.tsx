import { open } from "@tauri-apps/plugin-dialog";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { For, Show, createResource, createSignal, onCleanup, onMount } from "solid-js";
import { api, artUrl } from "../api";
import { ART_SLOTS, artWarnings, type ArtSlotSpec } from "../artSpec";
import { placeholderArt } from "../format";
import { store } from "../store";
import type { GameView } from "../types";
import { Art } from "./GameCard";
import { Icon } from "./Icon";

const IMAGE_EXT = ["png", "jpg", "jpeg", "webp"];
const isImage = (p: string) => IMAGE_EXT.includes(p.split(".").pop()?.toLowerCase() ?? "");

/** Pick, browse online, paste URL, or reset a game's cover, landscape and logo art. */
export function ArtworkDialog(props: { game: GameView; onClose: () => void }) {
  const [busy, setBusy] = createSignal<string | null>(null);
  const [dropTarget, setDropTarget] = createSignal<string | null>(null);
  const [browsing, setBrowsing] = createSignal<ArtSlotSpec | null>(null);
  const [searchText, setSearchText] = createSignal("");
  const [submittedQuery, setSubmittedQuery] = createSignal<string | undefined>(undefined);
  const [urlInput, setUrlInput] = createSignal("");

  const custom = (kind: string) => props.game.custom_art.find((c) => c.kind === kind);
  const image = (kind: ArtSlotSpec["kind"]) => props.game[kind];

  const [candidates] = createResource(
    () => {
      const slot = browsing();
      return slot ? { id: props.game.id, kind: slot.kind, query: submittedQuery() } : false;
    },
    ({ id, kind, query }) => api.searchArt(id, kind, query),
  );

  function openBrowser(spec: ArtSlotSpec) {
    setSearchText(props.game.title);
    setSubmittedQuery(undefined);
    setUrlInput("");
    setBrowsing(spec);
  }

  async function applyFile(spec: ArtSlotSpec, path: string) {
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

  async function applyUrl(spec: ArtSlotSpec, url: string) {
    const clean = url.trim();
    if (!clean) return;
    setBusy(spec.kind);
    try {
      const [w, h] = await api.setArtUrl(props.game.id, spec.kind, clean);
      await store.refresh();
      const warn = artWarnings(spec, w, h);
      store.toast(warn.length ? `${spec.label} updated. ${warn[0]}` : `${spec.label} updated`, warn.length ? "error" : undefined);
      setBrowsing(null);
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
    if (typeof picked === "string") await applyFile(spec, picked);
  }

  async function reset(spec: ArtSlotSpec) {
    setBusy(spec.kind);
    await store.act(() => api.resetArt(props.game.id, spec.kind), `${spec.label} reset to default`);
    setBusy(null);
  }

  async function refetchDefault() {
    setBusy("refresh");
    try {
      await api.refreshGameArt(props.game.id);
      store.toast("Refreshing artwork in background…");
    } catch (e) {
      store.toast(String(e), "error");
    } finally {
      setBusy(null);
    }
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
        if (spec && file) void applyFile(spec, file);
        else if (spec) store.toast("Drop a PNG, JPEG or WebP image", "error");
      }
    });
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        if (browsing()) setBrowsing(null);
        else props.onClose();
      }
    };
    window.addEventListener("keydown", onKey);
    onCleanup(() => {
      void un.then((f) => f());
      window.removeEventListener("keydown", onKey);
    });
  });

  return (
    <div class="modal-backdrop" onClick={(e) => e.target === e.currentTarget && props.onClose()}>
      <div class="modal art-dialog" role="dialog" aria-label={`Artwork for ${props.game.title}`}>
        <Show
          when={browsing()}
          fallback={
            <>
              <header class="art-dialog-head">
                <div>
                  <h3>Artwork</h3>
                  <p class="muted">
                    {props.game.title} · browse online, pick a file, or drop an image onto a slot.
                  </p>
                </div>
                <div class="action-row">
                  <button
                    class="btn"
                    title="Re-fetch automatic HD artwork for this game"
                    disabled={!!busy()}
                    onClick={refetchDefault}
                  >
                    <Icon name="refresh" size={14} /> Re-fetch
                  </button>
                  <button class="bar-btn" title="Close (Esc)" onClick={props.onClose}>
                    <Icon name="close" size={16} />
                  </button>
                </div>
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
                            {dropTarget() === spec.kind ? "Drop to use" : busy() === spec.kind ? "Processing…" : "Choose file"}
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
                            <dt>Used for</dt>
                            <dd>{spec.usedFor}</dd>
                          </dl>
                          <For each={warnings()}>
                            {(w) => (
                              <p class="art-warn">
                                <Icon name="warning" size={14} /> {w}
                              </p>
                            )}
                          </For>
                          <div class="action-row">
                            <button class="btn btn-primary" disabled={!!busy()} onClick={() => openBrowser(spec)}>
                              <Icon name="search" size={14} /> Browse online
                            </button>
                            <button class="btn" disabled={!!busy()} onClick={() => choose(spec)}>
                              File…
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
            </>
          }
        >
          {(spec) => (
            <div class="art-browser">
              <header class="art-dialog-head">
                <div>
                  <h3>
                    Browse {spec().label.toLowerCase()} art · {props.game.title}
                  </h3>
                  <p class="muted">
                    Click any image to apply it in HD. Add a free SteamGridDB key in Settings → Library for hundreds more
                    community options.
                  </p>
                </div>
                <div class="action-row">
                  <button class="btn" disabled={!!busy()} onClick={() => setBrowsing(null)}>
                    Back
                  </button>
                  <button class="bar-btn" title="Close (Esc)" onClick={props.onClose}>
                    <Icon name="close" size={16} />
                  </button>
                </div>
              </header>

              <div class="art-browser-bar">
                <form
                  class="input-row"
                  onSubmit={(e) => {
                    e.preventDefault();
                    setSubmittedQuery(searchText().trim() || undefined);
                  }}
                >
                  <input
                    type="search"
                    value={searchText()}
                    placeholder="Search another title…"
                    onInput={(e) => setSearchText(e.currentTarget.value)}
                    spellcheck={false}
                  />
                  <button type="submit" class="btn" disabled={candidates.loading}>
                    <Icon name="search" size={14} /> Search
                  </button>
                </form>

                <form
                  class="input-row"
                  onSubmit={(e) => {
                    e.preventDefault();
                    void applyUrl(spec(), urlInput());
                  }}
                >
                  <input
                    type="url"
                    value={urlInput()}
                    placeholder="Or paste an https:// image URL…"
                    onInput={(e) => setUrlInput(e.currentTarget.value)}
                    spellcheck={false}
                  />
                  <button type="submit" class="btn btn-primary" disabled={!!busy() || !urlInput().trim().startsWith("https://")}>
                    {busy() ? "Saving…" : "Use URL"}
                  </button>
                </form>
              </div>

              <Show
                when={!candidates.loading}
                fallback={<p class="act-empty">Searching Steam and SteamGridDB…</p>}
              >
                <Show
                  when={(candidates() ?? []).length > 0}
                  fallback={
                    <p class="act-empty">
                      No artwork found for “{submittedQuery() ?? props.game.title}”. Try a simpler title, paste an image
                      URL above, or add a free SteamGridDB API key in Settings → Library.
                    </p>
                  }
                >
                  <div class={`art-pick-grid art-pick-${spec().kind}`}>
                    <For each={candidates()}>
                      {(item) => (
                        <button
                          class="art-pick-card"
                          disabled={!!busy()}
                          onClick={() => void applyUrl(spec(), item.url)}
                          title={`Use ${item.source}${item.label ? ` · ${item.label}` : ""}`}
                        >
                          <div class="art-pick-img">
                            <img src={item.thumb} alt="" loading="lazy" decoding="async" />
                          </div>
                          <div class="art-pick-meta">
                            <span>{item.label ?? item.source}</span>
                            <small class="muted">
                              {item.width && item.height ? `${item.width}×${item.height}` : item.source}
                            </small>
                          </div>
                        </button>
                      )}
                    </For>
                  </div>
                </Show>
              </Show>
            </div>
          )}
        </Show>
      </div>
    </div>
  );
}
