// Small stroke icon set (24x24 grid, drawn for this app).
const PATHS = {
  controller: "M7 6h10q3 0 4 5l1 6q0 3-3 2l-4-4H9l-4 4q-3 1-3-2l1-6q1-5 4-5ZM6 11h4M8 9v4M15 12h.1M18 10h.1",
  user: "M12 12a4 4 0 1 0 0-8 4 4 0 0 0 0 8ZM4.5 20a7.5 7.5 0 0 1 15 0",
  settings:
    "M12 15a3 3 0 1 0 0-6 3 3 0 0 0 0 6ZM19.4 13.5l1.6 1.2-2 3.4-1.9-.7a7.6 7.6 0 0 1-2 1.2L14.8 21h-4l-.3-2.4a7.6 7.6 0 0 1-2-1.2l-1.9.7-2-3.4 1.6-1.2a7.7 7.7 0 0 1 0-3L4.6 9.3l2-3.4 1.9.7a7.6 7.6 0 0 1 2-1.2L10.8 3h4l.3 2.4a7.6 7.6 0 0 1 2 1.2l1.9-.7 2 3.4-1.6 1.2a7.7 7.7 0 0 1 0 3Z",
  sliders: "M4 7h9M17 7h3M4 17h3M11 17h9M15 5v4M9 15v4",
  filter: "M4 6h16M7 12h10M10 18h4",
  search: "M11 18a7 7 0 1 0 0-14 7 7 0 0 0 0 14ZM20 20l-4-4",
  grid: "M4 4h6v6H4zM14 4h6v6h-6zM4 14h6v6H4zM14 14h6v6h-6z",
  tiles: "M3 5h8v6H3zM13 5h8v6h-8zM3 14h8v6H3zM13 14h8v6h-8z",
  list: "M8 6h12M8 12h12M8 18h12M4 6h.01M4 12h.01M4 18h.01",
  plus: "M12 5v14M5 12h14",
  refresh: "M20 11a8 8 0 0 0-14.3-4.9L4 8M4 4v4h4M4 13a8 8 0 0 0 14.3 4.9L20 16M20 20v-4h-4",
  folder: "M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2Z",
  star: "M12 3.5l2.6 5.3 5.9.9-4.3 4.1 1 5.8-5.2-2.7-5.2 2.7 1-5.8-4.3-4.1 5.9-.9Z",
  play: "M8 5.5v13l10.5-6.5Z",
  close: "M6 6l12 12M18 6L6 18",
  desktop: "M3 4h18v13H3zM3 13h18M9 21h6M12 17v4",
  minimize: "M5 12h14",
  maximize: "M5 5h14v14H5z",
  restore: "M8 8h11v11H8zM5 16V5h11",
  dots: "M6 6h.01M12 6h.01M18 6h.01M6 12h.01M12 12h.01M18 12h.01M6 18h.01M12 18h.01M18 18h.01",
  more: "M6 12h.01M12 12h.01M18 12h.01",
  activity: "M3 12h4l3-7 4 14 3-7h4",
  home: "M4 11l8-7 8 7v9h-5v-6H9v6H4Z",
  library: "M4 4h4v16H4zM10 4h4v16h-4zM16 5l4 1-3 14-4-1",
  warning: "M12 4l9 16H3ZM12 10v4M12 17h.01",
  chevron: "M9 6l6 6-6 6",
  chevronUp: "M6 15l6-6 6 6",
  chevronDown: "M6 9l6 6 6-6",
  arrowRight: "M5 12h14M13 6l6 6-6 6",
  edit: "M4 20h4L19 9l-4-4L4 16ZM13 7l4 4",
  trash: "M4 7h16M10 11v6M14 11v6M6 7l1 13h10l1-13M9 7V4h6v3",
  external: "M14 4h6v6M20 4l-9 9M18 14v5a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1V7a1 1 0 0 1 1-1h5",
  gift: "M4 11h16v9H4ZM3 7h18v4H3ZM12 7v13M12 7C10 3 6 3 7 6c.5 1.4 3 1 5 1M12 7c2-4 6-4 5-1-.5 1.4-3 1-5 1",
  split: "M16 3h5v5M21 3l-7 7M16 21h5v-5M21 21l-7-7M3 12h11",
  upload: "M12 16V4M7 9l5-5 5 5M4 20h16",
  download: "M12 4v12M7 11l5 5 5-5M4 20h16",
  palette: "M12 3a9 9 0 1 0 0 18h1.5a2.5 2.5 0 0 0 0-5H12a2 2 0 0 1-2-2 9 9 0 0 1 2-11ZM7.5 10.5h.01M10.5 7.5h.01M14.5 7.5h.01M17.5 10.5h.01",
  cloud: "M7 18h10a4 4 0 0 0 .8-7.9A5.5 5.5 0 0 0 7.2 8.7 3.8 3.8 0 0 0 7 18Z",
  eye: "M2.5 12s3.5-6 9.5-6 9.5 6 9.5 6-3.5 6-9.5 6-9.5-6-9.5-6ZM12 15a3 3 0 1 0 0-6 3 3 0 0 0 0 6Z",
  eyeOff: "M3 3l18 18M10.6 10.6a2.5 2.5 0 0 0 2.8 2.8M9.9 5.2A9.7 9.7 0 0 1 12 5c6 0 9.5 7 9.5 7a16.4 16.4 0 0 1-3.2 4.1M6.6 6.6A16.5 16.5 0 0 0 2.5 12s3.5 7 9.5 7a9.7 9.7 0 0 0 3.4-.6",
  check: "M5 12.5l4.5 4.5L19 7.5",
  drive: "M4 13h16v6a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1v-6ZM4 13l2.2-6.5A2 2 0 0 1 8.1 5h7.8a2 2 0 0 1 1.9 1.5L20 13M8 16.5h.01M11 16.5h.01",
  image: "M4 5h16a1 1 0 0 1 1 1v12a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1V6a1 1 0 0 1 1-1ZM8.5 10.5a1.5 1.5 0 1 0 0-3 1.5 1.5 0 0 0 0 3ZM21 15l-5-5-6 6-2.5-2.5L3 18",
} as const;

export type IconName = keyof typeof PATHS;

export function Icon(props: { name: IconName; size?: number; solid?: boolean }) {
  const size = () => props.size ?? 18;
  const thick = () => props.name === "dots" || props.name === "more";
  return (
    <svg
      class="icon"
      viewBox="0 0 24 24"
      width={size()}
      height={size()}
      fill={props.solid ? "currentColor" : "none"}
      stroke="currentColor"
      stroke-width={thick() ? 3 : 1.75}
      stroke-linecap="round"
      stroke-linejoin="round"
      aria-hidden="true"
    >
      <path d={PATHS[props.name]} />
    </svg>
  );
}
