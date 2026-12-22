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
      library_scan: [], library_list: games, settings_all: settings, startup_mode: "off", "plugin:event|listen": 1,
    };
    window.launches = [];
    window.__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener() {} };
    window.__TAURI_INTERNALS__ = {
      metadata: { currentWindow: { label: "main" }, currentWebview: { label: "main" } },
      transformCallback: () => 1,
      unregisterCallback() {},
      convertFileSrc: path => path,
      async invoke(command, args) {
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
