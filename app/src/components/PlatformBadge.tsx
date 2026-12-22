import { Show } from "solid-js";
import { PLATFORMS } from "../platforms";
import { store } from "../store";
import type { PlatformId } from "../types";

/** The launcher's real icon when it is installed, otherwise a coloured monogram. */
export function PlatformBadge(props: { platform: PlatformId; size?: "sm" | "md" | "lg"; dim?: boolean }) {
  const style = () => PLATFORMS[props.platform];
  const icon = () => store.platformIcons()[props.platform];
  return (
    <Show
      when={icon()}
      fallback={
        <span
          class={`badge badge-${props.size ?? "sm"}`}
          classList={{ "badge-dim": props.dim }}
          style={{ background: style().bg, color: style().fg }}
          title={style().name}
          aria-label={style().name}
        >
          {style().mark}
        </span>
      }
    >
      {(src) => (
        <img
          class={`badge badge-icon badge-${props.size ?? "sm"}`}
          classList={{ "badge-dim": props.dim }}
          src={src()}
          alt={style().name}
          title={style().name}
          draggable={false}
        />
      )}
    </Show>
  );
}
