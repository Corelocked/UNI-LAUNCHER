import { expect, test } from "@playwright/test";
import { join } from "node:path";

// Exercise the production bundle without touching the user's library, OS settings or games.
test.use({ viewport: { width: 960, height: 600 } });

test.beforeEach(async ({ page }) => {
  await page.route("http://localhost/**", route => {
    const file = new URL(route.request().url()).pathname.slice(1) || "index.html";
    return route.fulfill({ path: join(process.cwd(), "dist", file) });
  });
  await page.addInitScript(() => {
    const settings = JSON.parse(localStorage.getItem("settings")) ?? { "ui:update_check": false };
    const games = ["Hades", "Portal", "Celeste"].map((title, i) => ({
      id: i + 1, title, sort_title: title, collections: [], custom_art: [], installed: i !== 2,
      sources: ["steam", "gog"].map((platform, j) => {
        const subscription = i === 0 && j === 1;
        return {
          id: 10 * i + j + 1, title, platform, installed: i !== 2, extra_args: [],
          owned: !subscription, access: subscription ? "subscription" : "owned",
        };
      }),
    }));
    const responses = {
      theme_active: { colors: {}, typography: {}, window: {}, shape: {}, background: {}, base: "dark" },
      platforms: [], platform_icons: [], collections_list: [], accounts_list: [], activity_live: [],
      library_scan: [], library_list: games, update_jobs: [], settings_all: settings, startup_mode: "off", "plugin:event|listen": 1,
    };
    window.launches = [];
    window.calls = [];
    window.library = games;
    const callbacks = [];
    const listeners = {};
    window.emitEvent = (event, payload) => listeners[event]({ event, id: 1, payload });
    window.__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener() {} };
    window.__TAURI_INTERNALS__ = {
      metadata: { currentWindow: { label: "main" }, currentWebview: { label: "main" } },
      transformCallback: callback => callbacks.push(callback),
      unregisterCallback() {},
      convertFileSrc: path => path,
      async invoke(command, args) {
        if (command === "plugin:event|listen") listeners[args.event] = callbacks[args.handler - 1];
        if (command.startsWith("source_")) window.calls.push([command, args]);
        if (command === "source_update_plan") {
          return { from: "4.7.0", to: "4.8.0", download_bytes: 2 ** 31, disk_bytes: 2 ** 32, finish_only: false };
        }
        if (command.startsWith("plugin:dialog|")) {
          window.question = JSON.stringify(args);
          return command.endsWith("message") ? (args.buttons?.OkCancelCustom?.[0] ?? "Yes") : true;
        }
        if (command === "library_scan" && window.sampleArt) {
          games[0].cover = { path: "/test-art/cover.webp", version: window.sampleArt };
          games[0].hero = { path: "/test-art/hero.webp", version: window.sampleArt };
          games[0].title = "Hades " + ++window.scans;
        }
        if (command === "setting_set") {
          if (args.key === window.failSetting) throw "Could not save preference";
          settings[args.key] = args.value;
          localStorage.setItem("settings", JSON.stringify(settings));
        }
        if (command.startsWith("taskbar_")) {
          const bar = window.taskbar ??= JSON.parse(localStorage.getItem("taskbar")) ?? { installed: null, bundled: "0.7.2-15", running: false, startup: false, offered: true };
          const action = args?.action;
          if (action) window.calls.push([command, action]);
          if (action && action === window.failTaskbar) throw "The taskbar is still running";
          if (action === "offered") bar.offered = true;
          if (action === "install") Object.assign(bar, { installed: bar.bundled, running: true, startup: true });
          if (action === "remove") Object.assign(bar, { installed: null, running: false, startup: false });
          if (action === "start" || action === "stop") bar.running = bar.startup = action === "start";
          if (action?.startsWith("startup_")) bar.startup = action === "startup_on";
          return structuredClone(bar);
        }
        if (command === "take_quick") return localStorage.getItem("quick") === "true";
        if (command === "source_launch") window.launches.push(args);
        if (command === "library_search") {
          if (args.query === "hades") await new Promise(resolve => { window.finishSearch = resolve; });
          return args.query === "hades" ? [1] : [2];
        }
        return structuredClone(responses[command] ?? null);
      },
    };
  });
  await page.goto("http://localhost/");
  await expect(page.locator(".lib-count").first()).toContainText("2 installed");
});

const openSettings = page => page.getByTitle("Settings", { exact: true }).click();
const selectTab = (page, name) => page.locator(".settings-nav").getByRole("tab", { name, exact: true }).click();
const openLibrary = page => page.getByRole("button", { name: "Library", exact: true }).first().click();

test("library defaults and controller prompts survive window recreation", async ({ page }) => {
  await openSettings(page);
  const dialog = page.getByRole("dialog", { name: "Settings" });
  await dialog.getByLabel("Open launcher to").selectOption("library");
  await selectTab(page, "Library");
  await dialog.getByLabel("Show installed games only").uncheck();
  await dialog.getByLabel("Default sort").selectOption("az");
  await dialog.getByLabel("All games density").selectOption("compact");
  await dialog.getByLabel("All games layout").selectOption("grid");
  await page.keyboard.press("Control+f");
  await page.keyboard.type("prompts");
  await page.keyboard.press("Enter");
  await dialog.getByLabel("Button prompts").selectOption("playstation");
  await page.reload();
  await expect(page.locator(".app")).toHaveClass(/page-library/);
  await expect(page.locator(".library-grid .card-title")).toHaveText(["Celeste", "Hades", "Portal"]);
  await openSettings(page);
  await selectTab(page, "Controller");
  await expect(dialog.getByLabel("Button prompts")).toHaveValue("playstation");
  await selectTab(page, "Library");
  await expect(dialog.getByLabel("All games density")).toHaveValue("compact");
});

test("covers and fallback artwork stay visible after rescans", async ({ page }) => {
  await page.route("http://localhost/test-art/**", route => {
    if (route.request().url().includes(".thumb.webp")) return route.fulfill({ status: 404 });
    return route.fulfill({ path: join(process.cwd(), "src-tauri", "icons", "128x128.png") });
  });
  await openLibrary(page);
  await page.getByTitle("Covers", { exact: true }).click();
  const card = page.locator(".library-grid .card").first();
  const cover = card.locator(".art-img");
  const hero = page.locator(".detail .art-img").first();
  await page.evaluate(() => { window.scans = 0; });
  for (const [scan, version] of [[1, 1], [2, 1], [3, 2]]) {
    await page.evaluate(value => { window.sampleArt = value; }, version);
    await page.getByTitle("Rescan launchers and sync accounts").click();
    await expect(card).toHaveAttribute("aria-label", "Hades " + scan);
    if (scan === 1) await card.click();
    await expect(cover).toHaveAttribute("src", "/test-art/cover.webp?v=" + version);
    await expect(hero).toHaveAttribute("src", "/test-art/hero.webp?v=" + version);
    // A decoded image with opacity zero still passes Playwright's visibility check.
    await expect(cover).toHaveClass(/\bloaded\b/);
    await expect(hero).toHaveClass(/\bloaded\b/);
    await expect(cover).toHaveCSS("opacity", "1");
    await expect(hero).toHaveCSS("opacity", "1");
  }
});

test("failed preference writes restore the previous value", async ({ page }) => {
  await page.evaluate(() => { window.failSetting = "ui:haptics"; });
  await openSettings(page);
  await selectTab(page, "Controller");
  const toggle = page.getByLabel(/Vibrate on launch/);
  await toggle.click();
  await expect(page.getByText("Could not save preference")).toBeVisible();
  await expect(toggle).toBeChecked();
});

test("subscription filter uses the matching copy and single-platform results stay visible", async ({ page }) => {
  await openLibrary(page);
  await page.getByTitle("Sort and filter").click();
  await page.locator(".library .popover select").first().selectOption("subscription");
  await page.getByTitle("Sort and filter").click();
  await expect(page.locator(".library .chip")).toHaveCount(0);
  for (const [layout, selector] of [["Tiles", ".tile-title"], ["Covers", ".card-title"], ["List", ".list-row"]]) {
    await page.getByTitle(layout, { exact: true }).click();
    const results = page.locator(".library-grid " + selector);
    await expect(results).toHaveCount(1);
    await expect(results).toContainText("Hades");
    await expect(results).toBeVisible();
  }
});

test("an earlier search cannot replace the latest results", async ({ page }) => {
  await openLibrary(page);
  const input = page.locator(".library input[type=search]");
  await input.fill("hades");
  await page.waitForFunction(() => Boolean(window.finishSearch));
  await input.fill("portal");
  const titles = page.locator(".library-grid .tile-title");
  await expect(titles).toHaveText(["Portal"]);
  await page.evaluate(() => window.finishSearch());
  await expect(titles).toHaveText(["Portal"]);
});

test("Big Picture keeps its window and yields to Quick Launch on startup", async ({ page }) => {
  await openSettings(page);
  await page.getByLabel("Open launcher to").selectOption("tv");
  await page.reload();
  await expect(page.getByTitle("Exit Big Picture").first()).toBeVisible();
  await page.keyboard.press("Enter");
  await expect.poll(() => page.evaluate(() => window.launches[0]?.keepWindow)).toBe(true);
  await page.evaluate(() => localStorage.setItem("quick", "true"));
  await page.reload();
  await expect(page.locator(".quick input")).toBeFocused();
  await expect(page.getByTitle("Exit Big Picture")).toHaveCount(0);
});

test("a game updates in place with progress, pause and resume", async ({ page }) => {
  await page.evaluate(() => {
    const copy = window.library[0].sources[1];
    Object.assign(copy, { can_direct: true, launch_direct: null });
    copy.update = { status: "available", downloaded: null, total: null, version: "4.8.0", open: {}, in_app: true };
    window.emitEvent("library://scan-finished", []);
  });
  await openLibrary(page);
  await page.getByTitle("Covers", { exact: true }).click();
  const card = page.locator(".library-grid .card").first();
  await expect(card.locator(".card-update")).toHaveText("Update");
  await card.click();
  const detail = page.locator(".detail");
  await detail.locator(".source-chip").nth(1).click();
  const banner = detail.locator(".update-banner");
  await banner.getByRole("button", { name: "Update", exact: true }).click();
  await expect.poll(() => page.evaluate(() => window.calls.map(c => c[0]))).toContain("source_update_start");
  expect(await page.evaluate(() => window.question)).toContain("4.7.0 to 4.8.0");

  const job = (phase, downloaded, error = null) => page.evaluate(
    j => window.emitEvent("updates://jobs", [j]),
    { source_id: 2, title: "Hades", phase, version: "4.8.0", downloaded, total: 2 ** 31, speed: 2 ** 20, error },
  );
  await job("downloading", 2 ** 30);
  await expect(banner).toContainText("Updating to 4.8.0 · 50% of 2.0 GB");
  await expect(banner).toContainText("1.0 MB/s · about 18 min left");
  await expect(banner.getByRole("progressbar")).toHaveAttribute("aria-valuenow", "50");
  await expect(card.locator(".card-update")).toHaveText("Updating 50%");
  await banner.getByRole("button", { name: "Pause" }).click();
  await job("paused", 2 ** 30);
  await banner.getByRole("button", { name: "Resume" }).click();
  await job("failed", 2 ** 30, "the drive is full");
  await expect(banner).toContainText("the drive is full");
  await expect(banner.getByRole("button", { name: "Try again" })).toBeVisible();
  const calls = await page.evaluate(() => window.calls);
  expect(calls.map(c => c[0])).toEqual([
    "source_update_plan", "source_update_start", "source_update_pause", "source_update_start",
  ]);
  expect(calls.every(c => c[1].sourceId === 2)).toBe(true);

  await detail.getByText("Launch options").click();
  await detail.getByLabel("Start with").selectOption("store");
  await expect.poll(() => page.evaluate(() => window.calls.at(-1))).toEqual(
    ["source_set_launch_via", { sourceId: 2, direct: false }],
  );
});

test("the taskbar is set up, switched off and removed in settings", async ({ page }) => {
  await openSettings(page);
  await selectTab(page, "Taskbar");
  const dialog = page.getByRole("dialog", { name: "Settings" });
  const use = dialog.getByLabel("Use the Uni Launcher taskbar");
  await expect(use).not.toBeChecked();
  await expect(dialog.getByRole("button", { name: "Remove…" })).toHaveCount(0);
  await use.click();
  await expect(use).toBeChecked();
  await expect(dialog.getByLabel("Start it with Windows")).toBeChecked();
  await expect(dialog.getByRole("button", { name: /^Update to/ })).toHaveCount(0);
  await use.click();
  await expect(use).not.toBeChecked();
  await expect(dialog.getByText("also after a restart")).toBeVisible();
  await expect(dialog.getByRole("button", { name: "Open taskbar settings" })).toBeDisabled();
  await use.click();
  await expect(use).toBeChecked();
  await page.evaluate(() => { window.failTaskbar = "stop"; });
  await use.click();
  await expect(page.getByText("The taskbar is still running")).toBeVisible();
  await expect(use).toBeChecked();
  await dialog.getByRole("button", { name: "Remove…" }).click();
  await expect(use).not.toBeChecked();
  await expect(use).toBeEnabled();
  expect(await page.evaluate(() => window.calls.map(c => c[1]))).toEqual(["install", "stop", "start", "stop", "remove"]);
});

test("the taskbar is offered once to those who had the launcher before", async ({ page }) => {
  await page.evaluate(() => localStorage.setItem("taskbar", JSON.stringify(
    { installed: null, bundled: "0.7.2-15", running: false, startup: false, offered: false })));
  await page.reload();
  await expect.poll(() => page.evaluate(() => window.calls)).toEqual([["taskbar_do", "offered"], ["taskbar_do", "install"]]);
  expect(await page.evaluate(() => window.question)).toContain("its own taskbar");
});

test("only an older taskbar can be updated from here", async ({ page }) => {
  for (const [installed, count] of [["0.7.2-9", 1], ["0.7.2-15", 0], ["0.7.3", 0]]) {
    await page.evaluate(v => { window.taskbar = { installed: v, bundled: "0.7.2-15", running: true, startup: true, offered: true }; }, installed);
    await openSettings(page);
    await selectTab(page, "Taskbar");
    await expect(page.getByText("Version " + installed)).toBeVisible();
    await expect(page.getByRole("button", { name: "Update to 0.7.2-15" })).toHaveCount(count);
    await page.keyboard.press("Escape");
  }
});
