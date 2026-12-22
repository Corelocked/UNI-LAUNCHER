import { save } from "@tauri-apps/plugin-dialog";
import { ask } from "../dialogs";
import { For, Show, createEffect, createMemo, createResource, createSignal, onCleanup, onMount } from "solid-js";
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

/** A year of days as week columns that stretch to the section's width. */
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
  pct?: number;
  game?: GameView;
  platform?: Parameters<typeof PlatformBadge>[0]["platform"];
  onClick?: () => void;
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
                classList={{ clickable: !!r.onClick }}
                tabIndex={0}
                onClick={() => r.onClick?.()}
                onKeyDown={(e) => e.key === "Enter" && r.onClick?.()}
                onMouseEnter={(e) => props.tip.show(e, r.label, detail())}
                onFocus={(e) => props.tip.show(e, r.label, detail())}
                onMouseLeave={props.tip.hide}
                onBlur={props.tip.hide}
              >
                <span class="rank-n">{i() + 1}</span>
                <Show
                  when={r.game}
                  fallback={
                    <Show when={r.platform}>
                      {(p) => (
                        <span class="rank-icon">
                          <PlatformBadge platform={p()} size="md" />
                        </span>
                      )}
                    </Show>
                  }
                >
                  {(g) => (
                    <span class="rank-thumb" style={{ background: placeholderArt(g().title) }}>
                      <TileArt game={g()} />
                    </span>
                  )}
                </Show>
                <span class="rank-main">
                  <span class="rank-name-row">
                    <span class="rank-name">{r.label}</span>
                    <Show when={r.pct != null}>
                      <span class="rank-pct">{r.pct}%</span>
                    </Show>
                  </span>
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

function ExportMenu(props: { onExport: (f: "csv" | "json") => void; glass?: boolean }) {
  const [open, setOpen] = createSignal(false);
  let root!: HTMLDivElement;
  onMount(() => {
    const onDown = (e: PointerEvent) => open() && !root.contains(e.target as Node) && setOpen(false);
    window.addEventListener("pointerdown", onDown);
    onCleanup(() => window.removeEventListener("pointerdown", onDown));
  });
  return (
    <div class="popover-wrap" ref={root}>
      <button class={props.glass ? "btn-glass act-export-glass" : "btn"} onClick={() => setOpen(!open())}>
        <Icon name="download" size={14} /> Export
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

export function StatsView(props: {
  onBackdrop?: (src: string | undefined) => void;
  onScrollProgress?: (p: number) => void;
}) {
  let scroller!: HTMLDivElement;
  let breakdownEl!: HTMLDivElement;

  const [range, setRange] = createSignal<number | null>(30);
  // Wrapped in an object: a bare `null` ("All time") would make the resource skip fetching.
  const [stats, { refetch }] = createResource(() => ({ days: range() }), ({ days }) => api.stats(days));
  const current = () => stats.latest;
  const [sessions, { refetch: refetchSessions }] = createResource(() => api.sessions(100));
  const tip = useTooltip();
  const now = useClock();
  const games = createMemo(() => new Map(store.games().map((g) => [g.id, g])));

  const openGame = (gameId: number) => {
    if (!games().has(gameId)) return;
    store.setSelectedId(gameId);
    store.navigate("library");
  };

  onMount(() => {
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

  /** Live session takes hero spotlight; otherwise the most-played game in the chosen period. */
  const primaryLive = () => store.live()[0] ?? null;

  const spotlight = createMemo(() => {
    const live = primaryLive();
    if (live) {
      return {
        live,
        game: games().get(live.game_id),
        gameId: live.game_id,
        title: live.title,
        secs: 0,
        sessions: 0,
        period: "playing now",
      };
    }
    const s = current();
    const top = s?.top_games[0];
    if (top) {
      return {
        live: null,
        game: games().get(top.game_id),
        gameId: top.game_id,
        title: top.title,
        secs: top.secs,
        sessions: top.sessions,
        period: periodLabel(),
      };
    }
    const best = [...store.games()].sort((a, b) => (b.playtime_secs ?? 0) - (a.playtime_secs ?? 0))[0];
    if (!best?.playtime_secs) return null;
    return {
      live: null,
      game: best,
      gameId: best.id,
      title: best.title,
      secs: best.playtime_secs,
      sessions: 0,
      period: "all time",
    };
  });

  // Push spotlight game's full-bleed hero art into the app backdrop (mirrors Home & Store).
  const [logoFailed, setLogoFailed] = createSignal(false);
  createEffect(() => {
    const g = spotlight()?.game;
    setLogoFailed(false);
    props.onBackdrop?.(artUrl(g?.hero ?? g?.cover));
  });
  onCleanup(() => {
    props.onBackdrop?.(undefined);
    props.onScrollProgress?.(0);
  });

  const yearSecs = () => current()?.daily.reduce((n, d) => n + d.secs, 0) ?? 0;
  const platformTotalSecs = () => Math.max(1, current()?.by_platform.reduce((n, p) => n + p.secs, 0) ?? 0);

  function onScroll() {
    const h = Math.max(1, scroller.clientHeight);
    const p = Math.min(1, scroller.scrollTop / h);
    props.onScrollProgress?.(p);
  }

  function scrollToBreakdown() {
    breakdownEl?.scrollIntoView({ behavior: "smooth", block: "start" });
  }

  return (
    <div class="scroller act-scroller" ref={scroller} onScroll={onScroll}>
      {/* Full-viewport cinematic Activity Hero (mirrors Home & Store) */}
      <section class="home act-hero-stage">
        <div class="act-hero-top">
          <div class="act-range-pills" role="tablist" aria-label="Period">
            <For each={RANGES}>
              {(r) => (
                <button
                  role="tab"
                  aria-selected={range() === r.days}
                  classList={{ active: range() === r.days }}
                  onClick={() => setRange(r.days)}
                >
                  {r.label}
                </button>
              )}
            </For>
          </div>
          <ExportMenu onExport={exportAs} glass />
        </div>

        <div class="home-info">
          <Show
            when={spotlight()}
            fallback={
              <>
                <span class="store-hero-pill">Activity</span>
                <h1 class="home-title">Your play time, unified</h1>
                <p class="home-meta-row">Play any game across your launchers to start building your timeline and streak.</p>
              </>
            }
          >
            {(sp) => (
              <>
                <Show
                  when={sp().live}
                  fallback={<span class="store-hero-pill">Most played · {sp().period}</span>}
                >
                  {(l) => (
                    <span class="home-live-pill">
                      <span class="live-dot" /> Playing now · {elapsed(l().started_at, now())}
                    </span>
                  )}
                </Show>

                <Show
                  when={sp().game?.logo && !logoFailed()}
                  fallback={<h1 class="home-title">{sp().title}</h1>}
                >
                  <div class="home-logo">
                    <Art
                      src={artUrl(sp().game!.logo)}
                      title={sp().title}
                      fit="contain"
                      onError={() => setLogoFailed(true)}
                    />
                  </div>
                  <h1 class="sr-only">{sp().title}</h1>
                </Show>

                <div class="home-meta-row">
                  <Show
                    when={sp().live}
                    fallback={
                      <>
                        <span>{duration(sp().secs)}</span>
                        <Show when={sp().sessions}>
                          <span class="home-meta-dot" aria-hidden="true" />
                          <span>{plural(sp().sessions, "session")}</span>
                        </Show>
                        <Show when={sp().game?.last_played}>
                          <span class="home-meta-dot" aria-hidden="true" />
                          <span>Last played {relativeTime(sp().game!.last_played)}</span>
                        </Show>
                      </>
                    }
                  >
                    {(l) => (
                      <>
                        <PlatformBadge platform={l().platform} size="sm" />
                        <span>{PLATFORMS[l().platform].name}</span>
                        <Show when={sp().game?.playtime_secs}>
                          <span class="home-meta-dot" aria-hidden="true" />
                          <span>{duration(sp().game!.playtime_secs)} total</span>
                        </Show>
                      </>
                    )}
                  </Show>
                </div>

                <div class="home-actions">
                  <Show when={sp().game}>
                    <button class="btn btn-primary btn-lg" onClick={() => openGame(sp().gameId)}>
                      View in library
                    </button>
                  </Show>
                  <button class="btn-glass" onClick={scrollToBreakdown}>
                    Breakdown <Icon name="arrowRight" size={14} />
                  </button>
                </div>
              </>
            )}
          </Show>
        </div>

        {/* Bottom Glass KPI Dock (mirrors Home's Recently Played shelf) */}
        <Show when={current()}>
          {(s) => (
            <div class="home-shelf">
              <div class="home-shelf-head">
                <span class="home-shelf-label">Overview · {periodLabel()}</span>
                <button class="home-view-all" onClick={scrollToBreakdown}>
                  Heatmap &amp; sessions
                  <Icon name="arrowRight" size={14} />
                </button>
              </div>
              <dl class="act-kpi-dock">
                <div class="act-kpi">
                  <dt>All-time playtime</dt>
                  <dd>{hours(s().total_secs)}</dd>
                  <small>platform totals + tracked</small>
                </div>
                <div class="act-kpi">
                  <dt>Tracked · {periodLabel()}</dt>
                  <dd>{hours(s().tracked_secs)}</dd>
                  <small>
                    {plural(s().sessions, "session")}
                    <Show when={s().idle_secs > 0}> · {hours(s().idle_secs)} idle excluded</Show>
                  </small>
                </div>
                <div class="act-kpi">
                  <dt>Current streak</dt>
                  <dd>{plural(s().current_streak, "day")}</dd>
                  <small>longest {plural(s().longest_streak, "day")}</small>
                </div>
                <div class="act-kpi">
                  <dt>Games played</dt>
                  <dd>{s().games_played}</dd>
                  <small>{periodLabel()}</small>
                </div>
              </dl>
            </div>
          )}
        </Show>
      </section>

      {/* Scroll-down open Activity Breakdown (mirrors Library & Store Catalog) */}
      <div class="act-breakdown" ref={breakdownEl}>
        <div class="act-breakdown-inner">
          <header class="act-bar">
            <div>
              <h2>Activity breakdown</h2>
              <p class="muted">{hours(yearSecs())} tracked over the last year</p>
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

          <Show when={store.live().length > 1}>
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
                      <span class="muted">{PLATFORMS[l.platform].name}</span>
                    </span>
                    <span class="act-live-elapsed">{elapsed(l.started_at, now())}</span>
                  </div>
                )}
              </For>
            </section>
          </Show>

          <Show when={current()} fallback={<p class="act-empty">Loading activity…</p>}>
            {(s) => (
              <>
                <section class="store-section">
                  <header class="act-card-head">
                    <h3>Daily activity</h3>
                    <span class="muted">Last 12 months</span>
                    <HeatmapLegend />
                  </header>
                  <div class="act-heatmap-wrap">
                    <Heatmap stats={s()} tip={tip} />
                  </div>
                </section>

                <div class="act-cols">
                  <section class="store-section">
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
                        onClick: games().has(g.game_id) ? () => openGame(g.game_id) : undefined,
                      }))}
                    />
                  </section>

                  <section class="store-section">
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
                        pct: Math.round((p.secs / platformTotalSecs()) * 100),
                        platform: p.platform,
                      }))}
                    />
                  </section>
                </div>
              </>
            )}
          </Show>

          <section class="store-section">
            <header class="act-card-head"><h3>Finished this year</h3></header>
            <div class="action-row">
              <For each={store.games().filter(g => !g.hidden && g.finished_at && new Date(g.finished_at * 1000).getFullYear() === new Date().getFullYear())}
                fallback={<span class="muted">Mark a game as finished in its details to see it here.</span>}>
                {g => <button class="btn" onClick={() => openGame(g.id)}>{g.title} · {new Date(g.finished_at! * 1000).toLocaleDateString()}</button>}
              </For>
            </div>
          </section>
          <section class="store-section">
            <header class="act-card-head">
              <h3>Recent sessions</h3>
              <Show when={sessions()?.length}>
                {(n) => <span class="muted">{plural(n(), "session")}</span>}
              </Show>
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
                        <button class="session-title-btn" onClick={() => openGame(x.game_id)}>
                          {x.title}
                        </button>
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
                          <Icon name="trash" size={14} />
                        </button>
                      </Show>
                    </li>
                  )}
                </For>
              </ul>
            </Show>
          </section>

          <p class="hint act-note">
            Periods and the heatmap use sessions recorded by this app. “All time” also includes platform-reported totals
            (e.g. Steam) without double counting.
          </p>
        </div>
      </div>
      <tip.Tip />
    </div>
  );
}
