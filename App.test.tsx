// `nsh test` builds the crate and runs this file headless; `open(".")` starts the root.
// Set GITUBLO_ROOTS to a folder of test repositories to keep the run short and the
// same everywhere: with no folders set, the app shows its first-run screen.
import { expect, open, test } from "nsh/test";

const firstRun = (texts: string[]) => texts.includes("Choose folders…");
const loaded = (texts: string[]) => texts.some((t) => t.startsWith("Up to date · "));
const none = (texts: string[]) => texts.includes("Up to date · 0 projects");

test("lists the projects and opens one", async () => {
  const app = await open(".", { width: 1440, height: 900, platform: "macos" });
  if (firstRun(app.texts())) {
    expect(app.texts()).toContain("Choose the folders that hold your Git repositories.");
    return;
  }
  expect(app.texts()).toContain("Changed");
  expect(app.texts()).toContain("All");
  await app.waitUntil(() => loaded(app.texts()), { timeout: 30000 });
  if (none(app.texts())) return;
  // The demo folders have changes in shop-frontend, a favourite.
  if (!app.texts().includes("shop-frontend")) return;
  await app.press("id:project-shop-frontend");
  await app.waitFor("History");
  expect(app.texts()).toContain("Uncommitted changes");
});

// A folder that does not exist: the drop must not write the config file.
test("a dropped folder with no repository shows a short message", async () => {
  const app = await open(".", { width: 1440, height: 900, platform: "macos" });
  const target = firstRun(app.texts()) ? "id:choose-folders" : "id:search-box";
  await app.dropFiles(target, ["file:///gitublo-test-no-such-folder"]);
  await app.waitFor("No Git repository in gitublo-test-no-such-folder", { timeout: 10000 });
});

// With the demo folders (GITUBLO_ROOTS), the query has a typo on purpose.
test("the command palette opens a project", async () => {
  const app = await open(".", { width: 1440, height: 900, platform: "macos" });
  if (firstRun(app.texts())) return;
  await app.waitUntil(() => loaded(app.texts()), { timeout: 30000 });
  if (none(app.texts())) return;
  await app.keyboard.press("mod+k");
  await app.waitFor("id:palette-input");
  expect(app.texts()).toContain("Projects");
  await app.type("id:palette-input", ">refresh");
  await app.waitFor("Refresh now");
  await app.clear("id:palette-input");
  const demo = app.texts().includes("order-service");
  if (demo) {
    await app.type("id:palette-input", "ordre-serv");
    await app.waitUntil(() => app.texts().includes("Branches and worktrees"), { timeout: 5000 });
  }
  await app.keyboard.press("enter");
  await app.waitFor("History");
  expect(app.shows("id:palette")).toBe(false);
  if (demo) expect(app.texts()).toContain("order-service");
});

// The box is a button: a press on its edge, away from the label, opens the palette.
test("a press on the edge of the search box opens the palette", async () => {
  const app = await open(".", { width: 1440, height: 900, platform: "macos" });
  if (firstRun(app.texts())) return;
  await app.press("id:search-box", { position: { x: 3, y: 3 } });
  await app.waitFor("id:palette-input");
  await app.keyboard.press("escape");
  expect(app.shows("id:palette")).toBe(false);
});

test("the commit filter filters the history", async () => {
  const app = await open(".", { width: 1440, height: 900, platform: "macos" });
  if (firstRun(app.texts())) return;
  await app.waitUntil(() => loaded(app.texts()), { timeout: 30000 });
  if (none(app.texts())) return;
  if (!app.texts().includes("History")) {
    await app.keyboard.press("mod+k");
    await app.waitFor("id:palette-input");
    await app.keyboard.press("enter");
    await app.waitFor("History");
  }
  await app.type("id:commit-filter", "no-such-commit-zz");
  await app.waitFor("No commit matches");
});

test("the diff options menu opens and closes", async () => {
  const app = await open(".", { width: 1440, height: 900, platform: "macos" });
  if (firstRun(app.texts())) return;
  await app.waitUntil(() => loaded(app.texts()), { timeout: 30000 });
  if (!app.texts().includes("History")) return;
  await app.press("id:diff-options");
  await app.waitFor("Highlight changes by");
  expect(app.texts()).toContain("Show the whole file");
  await app.keyboard.press("escape");
  expect(app.shows("id:diff-menu")).toBe(false);
});
