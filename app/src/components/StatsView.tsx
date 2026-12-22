import { ask, save } from "@tauri-apps/plugin-dialog";
import { For, Show, createMemo, createResource, createSignal, onCleanup, onMount } from "solid-js";
import { api, artUrl, events, thumbUrl } from "../api";
import { useClock } from "../clock";
import { duration, elapsed, hours, placeholderArt, relativeTime, when } from "../format";
import { PLATFORMS } from "../platforms";
import { store } from "../store";
import type { GameView, Stats } from "../types";
import { Art, TileArt } from "./GameCard";
import { Icon } from "./Icon";
import { PlatformBadge } from "./PlatformBadge";

const RANGES: { label: string; days: number | null }[] = [
  { label: "7 days", days: 7 },
  { label: "30 days", days: 30 },
  { label: "1 year", days: 365 },
  { label: "All time", days: null },
];

/** Heatmap buckets (fixed, so a cell's shade always means the same thing). */
const LEVELS = [
  { min: 1, label: "Under 30 min" },
  { min: 30 * 60, label: "30 min – 1 h" },
  { min: 60 * 60, label: "1 – 2 h" },
  { min: 2 * 60 * 60, label: "2 h or more" },
];

function level(secs: number): number {
  let l = 0;
  LEVELS.forEach((b, i) => secs >= b.min && (l = i + 1));
  return l;
}

const dayFmt = new Intl.DateTimeFormat(undefined, { weekday: "short", month: "short", day: "numeric", year: "numeric" });
const monthFmt = new Intl.DateTimeFormat(undefined, { month: "short" });
const parseDay = (d: string) => new Date(`${d}T12:00:00`);
const plural = (n: number, word: string) => `${n} ${word}${n === 1 ? "" : "s"}`;

/** Floating tooltip shared by all marks on the page. */
function useTooltip() {
  const [tip, setTip] = createSignal<{ x: number; y: number; title: string; body: string } | null>(null);
  const show = (e: MouseEvent | FocusEvent, title: string, body: string) => {
    const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
    setTip({ x: r.left + r.width / 2, y: r.top, title, body });
  };
  const hide = () => setTip(null);
  const Tip = () => (
    <Show when={tip()}>
      {(t) => (
        <div class="chart-tip" role="tooltip" style={{ left: `${t().x}px`, top: `${t().y}px` }}>
          <strong>{t().title}</strong>
          <span>{t().body}</span>
        </div>
      )}
    </Show>
  );
  return { show, hide, Tip };
}

/** A year of days as week columns that stretch to the card's width. */
function Heatmap(props: { stats: Stats; tip: ReturnType<typeof useTooltip> }) {
  const grid = createMemo(() => {
    const days = props.stats.daily;
    if (!days.length) return { weeks: [] as ({ day: string; secs: number } | null)[][], months: [] as { col: number; label: string }[] };
    const firstDow = (parseDay(days[0].day).getDay() + 6) % 7; // Monday = 0
    const cells: ({ day: string; secs: number } | null)[] = [...Array(firstDow).fill(null), ...days];
    const weeks = [];
    for (let i = 0; i < cells.length; i += 7) weeks.push(cells.slice(i, i + 7));
    const months: { col: number; label: string }[] = [];
    let last = -1;
    weeks.forEach((w, col) => {
      const first = w.find((c) => c);
      if (!first) return;
      const m = parseDay(first.day).getMonth();
      if (m !== last) {
        if (col > 0 || w[0]) months.push({ col, label: monthFmt.format(parseDay(first.day)) });
        last = m;
      }
    });
    return { weeks, months };
  });

  return (
    <div class="heatmap" style={{ "--weeks": String(grid().weeks.length) }}>
      <div class="heatmap-months" aria-hidden="true">
        <For each={grid().months}>{(m) => <span style={{ "grid-column": `${m.col + 1}` }}>{m.label}</span>}</For>
      </div>
      <div class="heatmap-dows" aria-hidden="true">
        <span>Mon</span>
        <span />
        <span>Wed</span>
        <span />
        <span>Fri</span>
        <span />
        <span />
      </div>
      <div class="heatmap-grid" role="img" aria-label="Daily play time over the last year; details in the session list below">
        <For each={grid().weeks}>
          {(week) => (
            <div class="heatmap-col">
              <For each={week}>
                {(c) =>
                  c ? (
                    <span
                      class={`hm-cell hm-${level(c.secs)}`}
                      onMouseEnter={(e) =>
                        props.tip.show(e, dayFmt.format(parseDay(c.day)), c.secs ? duration(c.secs) : "No play")
                      }
                      onMouseLeave={props.tip.hide}
                    />
                  ) : (
                    <span class="hm-cell hm-pad" />
                  )
                }
              </For>
            </div>
          )}
        </For>
      </div>
    </div>
  );
}

function HeatmapLegend() {
  return (
    <div class="heatmap-legend">
      <span>Less</span>
      <span class="hm-cell hm-0" title="No play" />
      <For each={LEVELS}>{(l, i) => <span class={`hm-cell hm-${i() + 1}`} title={l.label} />}</For>
      <span>More</span>
    </div>
  );
}

interface RankRow {
  key: string;
  label: string;
  secs: number;
  sub?: string;
  game?: GameView;
  platform?: Parameters<typeof PlatformBadge>[0]["platform"];
}

/** Ranked rows: art or launcher icon, name, a thin bar for magnitude, the value. */
function RankList(props: { rows: RankRow[]; tip: ReturnType<typeof useTooltip>; empty: string }) {
  const max = () => Math.max(1, ...props.rows.map((r) => r.secs));
  return (
    <Show when={props.rows.length} fallback={<p class="act-empty">{props.empty}</p>}>
      <ol class="rank-list">
        <For each={props.rows}>
          {(r, i) => {
            const detail = () => `${duration(r.secs)}${r.sub ? ` · ${r.sub}` : ""}`;
            return (
              <li
                tabIndex={0}
                onMouseEnter={(e) => props.tip.show(e, r.label, detail())}
                onFocus={(e) => props.tip.show(e, r.label, detail())}
                onMouseLeave={props.tip.hide}
                onBlur={props.tip.hide}
              >
                <span class="rank-n">{i() + 1}</span>
                <Show
                  when={r.game}
                  fallback={
                    <Show when={r.platform}>{(p) => <span class="rank-icon"><PlatformBadge platform={p()} size="lg" /></span>}</Show>
                  }
                >
                  {(g) => (
                    <span class="rank-thumb" style={{ background: placeholderArt(g().title) }}>
                      <TileArt game={g()} />
                    </span>
                  )}
                </Show>
                <span class="rank-main">
                  <span class="rank-name">{r.label}</span>
                  <span class="rank-track">
                    <span class="rank-fill" style={{ width: `${Math.max(2, (r.secs / max()) * 100)}%` }} />
                  </span>
                </span>
                <span class="rank-value">{hours(r.secs)}</span>
              </li>
            );
          }}
        </For>
      </ol>
    </Show>
  );
}

function ExportMenu(props: { onExport: (f: "csv" | "json") => void }) {
  const [open, setOpen] = createSignal(false);
  let root!: HTMLDivElement;
  onMount(() => {
    const onDown = (e: PointerEvent) => open() && !root.contains(e.target as Node) && setOpen(false);
    window.addEventListener("pointerdown", onDown);
    onCleanup(() => window.removeEventListener("pointerdown", onDown));
  });
  return (
    <div class="popover-wrap" ref={root}>
      <button class="btn" onClick={() => setOpen(!open())}>
        Export
      </button>
      <Show when={open()}>
        <div class="popover popover-menu">
          <button onClick={() => (setOpen(false), props.onExport("csv"))}>Sessions as CSV</button>
          <button onClick={() => (setOpen(false), props.onExport("json"))}>Sessions as JSON</button>
        </div>
      </Show>
    </div>
  );
}

export function StatsView() {
  const [range, setRange] = createSignal<number | null>(30);
  // Wrapped in an object: a bare `null` ("All time") would make the resource skip fetching.
  const [stats, { refetch }] = createResource(() => ({ days: range() }), ({ days }) => api.stats(days));
  const current = () => stats.latest;
  const [sessions, { refetch: refetchSessions }] = createResource(() => api.sessions(100));
  const tip = useTooltip();
  const now = useClock();
  const games = createMemo(() => new Map(store.games().map((g) => [g.id, g])));

  onMount(() => {
    // New sessions (a game just closed) refresh the dashboard.
    const un = events.live(() => {
      void refetch();
      void refetchSessions();
    });
    onCleanup(() => void un.then((f) => f()));
  });

  async function exportAs(format: "csv" | "json") {
    const path = await save({
      defaultPath: `play-sessions.${format}`,
      filters: [{ name: format.toUpperCase(), extensions: [format] }],
    });
    if (!path) return;
    try {
      const n = await api.exportSessions(path, format);
      store.toast(`Exported ${plural(n, "session")}`);
    } catch (e) {
      store.toast(String(e), "error");
    }
  }

  async function remove(id: number, title: string) {
    const yes = await ask(`Delete this ${title} session? Its time is removed from your stats.`, {
      title: "Delete session",
      kind: "warning",
    });
    if (!yes) return;
    await api.deleteSession(id).catch((e) => store.toast(String(e), "error"));
    void refetchSessions();
    void refetch();
    void store.refresh();
  }

  const periodLabel = () => (range() === null ? "all time" : `last ${RANGES.find((r) => r.days === range())?.label}`);

  /** The banner game: most played in the period, else most played ever. */
  const spotlight = createMemo(() => {
    const s = current();
    const top = s?.top_games[0];
    if (top) return { game: games().get(top.game_id), title: top.title, secs: top.secs, sessions: top.sessions, period: periodLabel() };
    const best = [...store.games()].sort((a, b) => (b.playtime_secs ?? 0) - (a.playtime_secs ?? 0))[0];
    if (!best?.playtime_secs) return null;
    return { game: best, title: best.title, secs: best.playtime_secs, sessions: 0, period: "all time" };
  });
  const yearSecs = () => current()?.daily.reduce((n, d) => n + d.secs, 0) ?? 0;

  return (
    <div class="stats-scroll">
      <div class="act">
        <header class="page-head">
          <div>
            <h1>Activity</h1>
            <p>Your play time across every launcher</p>
          </div>
          <div class="act-tools">
            <div class="tabbar" role="tablist" aria-label="Period">
              <For each={RANGES}>
                {(r) => (
                  <button
                    role="tab"
                    class="tab"
                    aria-selected={range() === r.days}
                    classList={{ active: range() === r.days }}
                    onClick={() => setRange(r.days)}
                  >
                    {r.label}
                  </button>
                )}
              </For>
            </div>
            <ExportMenu onExport={exportAs} />
          </div>
        </header>

        <Show when={store.live().length}>
          <section class="act-live">
            <For each={store.live()}>
              {(l) => (
                <div class="act-live-card">
                  <span class="act-live-art" style={{ background: placeholderArt(l.title) }}>
                    <Show when={games().get(l.game_id)}>{(g) => <TileArt game={g()} />}</Show>
                  </span>
                  <span class="act-live-text">
                    <span class="act-eyebrow">
                      <span class="live-dot" /> Playing now
                    </span>
                    <strong>{l.title}</strong>
                    <span class="muted">
                      {PLATFORMS[l.platform].name} · {elapsed(l.started_at, now())}
                    </span>
                  </span>
                </div>
              )}
            </For>
          </section>
        </Show>

        <Show when={current()} fallback={<p class="muted">Loading…</p>}>
          {(s) => (
            <>
              <section class="act-hero">
                <Show when={spotlight()?.game?.hero ?? spotlight()?.game?.cover}>
                  {(img) => <Art src={artUrl(img())} title="" class="act-hero-img" />}
                </Show>
                <div class="act-hero-shade" />
                <div class="act-hero-body">
                  <Show
                    when={spotlight()}
                    fallback={
                      <>
                        <span class="act-eyebrow">No play time yet</span>
                        <h2>Play something to see your stats</h2>
                      </>
                    }
                  >
                    {(sp) => (
                      <>
                        <span class="act-eyebrow">Most played · {sp().period}</span>
                        <h2>{sp().title}</h2>
                        <p>
                          {duration(sp().secs)}
                          <Show when={sp().sessions}> · {plural(sp().sessions, "session")}</Show>
                          <Show when={sp().game?.last_played}> · last played {relativeTime(sp().game!.last_played)}</Show>
                        </p>
                      </>
                    )}
                  </Show>
                </div>
                <dl class="act-stats">
                  <div>
                    <dt>All-time playtime</dt>
                    <dd>{hours(s().total_secs)}</dd>
                    <small>platform totals + tracked</small>
                  </div>
                  <div>
                    <dt>Tracked · {periodLabel()}</dt>
                    <dd>{hours(s().tracked_secs)}</dd>
                    <small>
                      {plural(s().sessions, "session")}
                      <Show when={s().idle_secs > 0}> · {hours(s().idle_secs)} idle excluded</Show>
                    </small>
                  </div>
                  <div>
                    <dt>Current streak</dt>
                    <dd>{plural(s().current_streak, "day")}</dd>
                    <small>longest {plural(s().longest_streak, "day")}</small>
                  </div>
                  <div>
                    <dt>Games played</dt>
                    <dd>{s().games_played}</dd>
                    <small>{periodLabel()}</small>
                  </div>
                </dl>
              </section>

              <section class="act-card">
                <header class="act-card-head">
                  <h3>Daily activity</h3>
                  <span class="muted">{hours(yearSecs())} tracked in the last year</span>
                  <HeatmapLegend />
                </header>
                <Heatmap stats={s()} tip={tip} />
              </section>

              <div class="act-cols">
                <section class="act-card">
                  <header class="act-card-head">
                    <h3>Top games</h3>
                    <span class="muted">{periodLabel()}</span>
                  </header>
                  <RankList
                    tip={tip}
                    empty="No play time in this period yet."
                    rows={s().top_games.map((g) => ({
                      key: String(g.game_id),
                      label: g.title,
                      secs: g.secs,
                      game: games().get(g.game_id),
                      sub: g.sessions ? `${plural(g.sessions, "tracked session")}` : undefined,
                    }))}
                  />
                </section>
                <section class="act-card">
                  <header class="act-card-head">
                    <h3>By launcher</h3>
                    <span class="muted">{periodLabel()}</span>
                  </header>
                  <RankList
                    tip={tip}
                    empty="No play time in this period yet."
                    rows={s().by_platform.map((p) => ({
                      key: p.platform,
                      label: PLATFORMS[p.platform].name,
                      secs: p.secs,
                      platform: p.platform,
                    }))}
                  />
                </section>
              </div>
            </>
          )}
        </Show>

        <section class="act-card">
          <header class="act-card-head">
            <h3>Recent sessions</h3>
          </header>
          <Show when={sessions()?.length} fallback={<p class="act-empty">Sessions appear here after you play something.</p>}>
            <ul class="session-list">
              <For each={sessions()}>
                {(x) => (
                  <li>
                    <span class="session-thumb" style={{ background: placeholderArt(x.title) }}>
                      <Show when={games().get(x.game_id)}>
                        {(g) => (
                          <Art
                            src={thumbUrl(g().hero) ?? artUrl(g().cover)}
                            fallback={artUrl(g().hero ?? g().cover)}
                            title=""
                          />
                        )}
                      </Show>
                    </span>
                    <span class="session-main">
                      <strong>{x.title}</strong>
                      <span class="muted">
                        <PlatformBadge platform={x.platform} /> {when(x.started_at)}
                      </span>
                    </span>
                    <span class="session-time">
                      <Show when={!x.open} fallback={<span class="session-live"><span class="live-dot" /> Running</span>}>
                        <strong>{duration(x.active_secs)}</strong>
                        <Show when={x.idle_secs}>
                          <span class="muted">{duration(x.idle_secs)} idle</span>
                        </Show>
                      </Show>
                    </span>
                    <Show when={!x.open}>
                      <button class="tab-tool session-del" title="Delete session" onClick={() => remove(x.id, x.title)}>
                        <Icon name="trash" size={15} />
                      </button>
                    </Show>
                  </li>
                )}
              </For>
            </ul>
          </Show>
        </section>

        <p class="hint act-note">
          Periods and the heatmap use sessions recorded by this app. “All time” also includes totals reported by
          platforms (e.g. Steam), counted once.
        </p>
      </div>
      <tip.Tip />
    </div>
  );
}
