// `nsh test` builds the crate and runs this file headless; `open(".")` starts the root.
// Set GITUBLO_ROOTS to a folder of test repositories to keep the run short and the
// same everywhere: with no folders set, the app shows its first-run screen.
import { expect, open, test } from "nsh/test";

test("scans, opens a project and comes back", async () => {
  const app = await open(".", { width: 1440, height: 900, platform: "macos" });
  if (app.texts().includes("Choose the folders that hold your Git repositories.")) {
    expect(app.texts()).toContain("Choose folders…");
    return;
  }
  expect(app.texts()).toContain("All projects");
  await app.waitUntil(() => app.texts().some((t) => t.startsWith("Watching ")), { timeout: 30000 });
  if (app.texts().some((t) => t.startsWith("Watching 0 "))) return;
  await app.press("id:row-0");
  await app.waitFor("History");
  await app.press("All projects");
  await app.waitUntil(() => app.texts().some((t) => t.startsWith("Watching ")));
});

// A folder that does not exist: the drop must not write the config file.
test("a dropped folder with no repository shows a short message", async () => {
  const app = await open(".", { width: 1440, height: 900, platform: "macos" });
  const target = app.texts().includes("Choose folders…") ? "id:choose-folders" : "id:change-folders";
  await app.dropFiles(target, ["file:///gitublo-test-no-such-folder"]);
  await app.waitFor("No Git repository in gitublo-test-no-such-folder", { timeout: 10000 });
});

// With the demo folders (GITUBLO_ROOTS), the query has a typo on purpose.
test("the command palette opens a project", async () => {
  const app = await open(".", { width: 1440, height: 900, platform: "macos" });
  if (app.texts().includes("Choose folders…")) return;
  await app.waitUntil(() => app.texts().some((t) => t.startsWith("Watching ")), { timeout: 30000 });
  if (app.texts().some((t) => t.startsWith("Watching 0 "))) return;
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
    // The table behind keeps only the projects the palette found.
    expect(app.shows("id:row-0")).toBe(true);
    expect(app.shows("id:row-1")).toBe(false);
  }
  await app.keyboard.press("enter");
  await app.waitFor("History");
  expect(app.shows("id:palette")).toBe(false);
  if (demo) expect(app.texts()).toContain("order-service");
  await app.keyboard.press("escape");
  await app.waitUntil(() => app.texts().some((t) => t.startsWith("Watching ")));
});

// The box is a button: a press on its edge, away from the label, opens the palette.
test("a press on the edge of the search box opens the palette", async () => {
  const app = await open(".", { width: 1440, height: 900, platform: "macos" });
  if (app.texts().includes("Choose folders…")) return;
  await app.press("id:search-box", { position: { x: 3, y: 3 } });
  await app.waitFor("id:palette-input");
  await app.keyboard.press("escape");
  expect(app.shows("id:palette")).toBe(false);
});

test("the commit search filters the history", async () => {
  const app = await open(".", { width: 1440, height: 900, platform: "macos" });
  if (app.texts().includes("Choose folders…")) return;
  await app.waitUntil(() => app.texts().some((t) => t.startsWith("Watching ")), { timeout: 30000 });
  if (app.texts().some((t) => t.startsWith("Watching 0 "))) return;
  await app.press("id:row-0");
  await app.waitFor("History");
  await app.type("id:commit-search", "no-such-commit-zz");
  await app.waitFor("No commit matches");
  expect(app.texts().some((t) => t.startsWith("0 of "))).toBe(true);
});
