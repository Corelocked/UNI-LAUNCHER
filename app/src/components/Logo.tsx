import { LOGO_HOLES, LOGO_SOLID } from "../logo";

/** The Uni Launcher sea-urchin mark, drawn in currentColor. */
export function Logo(props: { size?: number }) {
  const id = `logo-cut-${Math.random().toString(36).slice(2, 8)}`;
  return (
    <svg
      class="logo"
      viewBox="0 0 100 100"
      width={props.size ?? 24}
      height={props.size ?? 24}
      aria-hidden="true"
    >
      <mask id={id}>
        <rect width="100" height="100" fill="#fff" />
        <path d={LOGO_HOLES} fill="#000" />
      </mask>
      <path
        d={LOGO_SOLID}
        fill="currentColor"
        stroke="currentColor"
        stroke-width="0.9"
        stroke-linejoin="round"
        mask={`url(#${id})`}
      />
    </svg>
  );
}
