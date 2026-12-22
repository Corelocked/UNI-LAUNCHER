import { createVirtualizer } from "@tanstack/solid-virtual";
import { type JSX, Index, createEffect, createSignal, on, onCleanup, onMount } from "solid-js";

const PAD = 24;

/**
 * Row-virtualized responsive grid: only rows in (and just around) the
 * viewport exist in the DOM, and `Index` recycles row/item nodes while
 * scrolling, so 1,000+ items cost about as much as a few dozen.
 */
export function VirtualGrid<T>(props: {
  items: T[];
  /** Minimum item width in px; columns are derived from it. */
  minWidth: number;
  /** Item height / width for the media area. */
  ratio: number;
  /** Extra fixed height below the media (title lines). */
  metaHeight: number;
  gap: number;
  /** Changes to this value scroll back to the top (new search, filter, sort). */
  resetKey: unknown;
  children: (item: () => T, index: number) => JSX.Element;
}) {
  let scrollEl!: HTMLDivElement;
  const [width, setWidth] = createSignal(0);

  onMount(() => {
    // Apply on the next frame: re-laying out rows inside the observer callback
    // would trigger a "ResizeObserver loop" error when the scrollbar toggles.
    let frame = 0;
    const ro = new ResizeObserver(([entry]) => {
      cancelAnimationFrame(frame);
      frame = requestAnimationFrame(() => setWidth(entry.contentRect.width));
    });
    setWidth(scrollEl.clientWidth);
    ro.observe(scrollEl);
    onCleanup(() => {
      cancelAnimationFrame(frame);
      ro.disconnect();
    });
  });

  const inner = () => Math.max(0, width() - PAD * 2);
  const cols = () => Math.max(1, Math.floor((inner() + props.gap) / (props.minWidth + props.gap)));
  const itemW = () => (inner() - props.gap * (cols() - 1)) / cols();
  const rowH = () => Math.round(itemW() * props.ratio + props.metaHeight + props.gap);
  const rowCount = () => Math.ceil(props.items.length / cols());

  const virtualizer = createVirtualizer({
    get count() {
      return rowCount();
    },
    getScrollElement: () => scrollEl,
    estimateSize: () => rowH(),
    overscan: 3,
    paddingStart: PAD,
    paddingEnd: PAD,
  });

  createEffect(on(rowH, () => virtualizer.measure(), { defer: true }));
  createEffect(on(() => props.resetKey, () => scrollEl.scrollTo({ top: 0 }), { defer: true }));

  return (
    <div class="grid-scroll" ref={scrollEl}>
      <div class="grid-inner" style={{ height: `${virtualizer.getTotalSize()}px` }}>
        <Index each={virtualizer.getVirtualItems()}>
          {(row) => (
            <div
              class="grid-row"
              style={{
                transform: `translateY(${row().start}px)`,
                height: `${rowH() - props.gap}px`,
                left: `${PAD}px`,
                right: `${PAD}px`,
                "grid-template-columns": `repeat(${cols()}, minmax(0, 1fr))`,
                gap: `${props.gap}px`,
              }}
            >
              <Index each={props.items.slice(row().index * cols(), (row().index + 1) * cols())}>
                {(item, i) => props.children(item, row().index * cols() + i)}
              </Index>
            </div>
          )}
        </Index>
      </div>
    </div>
  );
}
