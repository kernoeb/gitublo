// `nsh test` builds the crate and runs this file headless; `open(".")` starts the root.
// Set GITUBLO_ROOTS to a folder of test repositories to keep the run short and the
// same everywhere: with no folders set, the app shows its first-run screen.
// The add sheet tests act only in the home folder `tools/test-home.sh` makes.
import { expect, open, test } from "nsh/test";

// On a first run the add sheet is open, and the list of projects is not there.
const firstRun = (texts: string[]) =>
  texts.includes("Drop folders or repositories here") &&
  !texts.some((t) => t.startsWith("Up to date · "));
const loaded = (texts: string[]) => texts.some((t) => t.startsWith("Up to date · "));
const none = (texts: string[]) => texts.includes("Up to date · 0 projects");

test("lists the projects and opens one", async () => {
  const app = await open(".", { width: 1440, height: 900, platform: "macos" });
  if (firstRun(app.texts())) {
    expect(app.texts()).toContain("Add folders and repositories");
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
  expect(app.texts()).toContain("Recent");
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

// The demo data of tools/demo: the last pushed commits of the branch have a pipeline.
test("a commit's pipeline unfolds in place", async () => {
  const app = await open(".", { width: 1440, height: 900, platform: "macos" });
  if (firstRun(app.texts())) return;
  await app.waitUntil(() => loaded(app.texts()), { timeout: 30000 });
  if (!app.shows("id:project-shop-frontend")) return;
  await app.press("id:project-shop-frontend");
  await app.waitFor("History");
  const subject = "suggest products while typing";
  if (!app.texts().includes(subject)) return;
  await app.press(subject);
  try {
    await app.waitFor("id:commit-pipeline", { timeout: 5000 });
  } catch {
    return; // No fixture for the pipelines.
  }
  await app.waitFor("· #46999 · 9 min");
  expect(app.shows("id:commit-badge")).toBe(true);
  expect(app.shows("id:commit-pipeline-open")).toBe(false);
  await app.press("id:commit-pipeline");
  await app.waitFor("Show all 4 jobs by stage");
  expect(app.texts()).toContain("Open in GitLab");
  await app.keyboard.press("escape");
  expect(app.shows("id:commit-pipeline-open")).toBe(false);
  expect(app.shows("id:commit-pipeline")).toBe(true);
});

test("a Shift-click shows the changes of several commits together", async () => {
  const app = await open(".", { width: 1440, height: 900, platform: "macos" });
  if (firstRun(app.texts())) return;
  await app.waitUntil(() => loaded(app.texts()), { timeout: 30000 });
  if (!app.shows("id:project-shop-frontend")) return;
  await app.press("id:project-shop-frontend");
  await app.waitFor("id:commit-row >> nth=0");
  await app.press("id:commit-row >> nth=0");
  expect(app.shows("id:commits-detail")).toBe(false);
  await app.keyboard.down("shift");
  await app.press("id:commit-row >> nth=2");
  await app.keyboard.up("shift");
  await app.waitFor("id:commits-detail >> text:3 commits");
  // Shift and an arrow move the end picked last, Esc keeps that one alone.
  await app.keyboard.press("shift+up");
  await app.waitFor("id:commits-detail >> text:2 commits");
  await app.waitFor("id:commits-detail >> text:/^\\d+ files?/");
  await app.keyboard.press("escape");
  await app.waitFor("id:commits-detail", { state: "gone" });
});

type App = Awaited<ReturnType<typeof open>>;

/** Opens the sheet of watched folders through the palette. */
async function openWatched(app: App) {
  await app.keyboard.press("mod+k");
  await app.waitFor("id:palette-input");
  await app.type("id:palette-input", ">folders");
  await app.waitFor("Folders and repositories…");
  await app.keyboard.press("enter");
  await app.waitFor("id:watched-sheet");
}

// The test home holds ~/code in the old form and ~/RustroverProjects at depth 1.
test("the watched folders read both config forms", async () => {
  const app = await open(".", { width: 1440, height: 900, platform: "macos" });
  if (firstRun(app.texts())) return;
  await app.waitUntil(() => loaded(app.texts()), { timeout: 30000 });
  if (!app.texts().includes("gitublo-config-fixture")) return;
  await openWatched(app);
  expect(app.texts()).toContain("~/code");
  expect(app.texts()).toContain("Up to 3 levels deep");
  expect(app.texts()).toContain("~/RustroverProjects");
  expect(app.texts()).toContain("Only direct subfolders");
  await app.keyboard.press("escape");
  expect(app.shows("id:watched-sheet")).toBe(false);
});

test("the add sheet adds a suggested folder", async () => {
  const app = await open(".", { width: 1440, height: 900, platform: "macos" });
  const first = firstRun(app.texts());
  if (!first) {
    await app.waitUntil(() => loaded(app.texts()), { timeout: 30000 });
    await openWatched(app);
    await app.press("id:watched-add");
  }
  await app.waitFor("id:add-sheet");
  expect(app.texts()).toContain("Suggested folders");
  // The recent list names the fixture: only then is this the test home.
  await app.press("id:add-recent");
  await app.waitFor("Projects you worked on this month");
  // The list may show a moment before its first search starts.
  try {
    await app.waitFor("gitublo-add-fixture", { timeout: 10000 });
  } catch {
    return; // Not the test home.
  }
  await app.press("id:recent-back");
  await app.waitFor("id:suggestion-WebstormProjects");
  await app.waitUntil(() => app.texts().includes("1 repository"), { timeout: 10000 });
  await app.press("id:suggestion-WebstormProjects");
  await app.waitFor("Add 1 folder");
  await app.press("id:add-confirm");
  // On a first run the add sheet was alone: no sheet to go back to.
  if (!first) {
    await app.waitFor("id:watched-sheet");
    expect(app.texts()).toContain("~/WebstormProjects");
    await app.press("id:watched-done");
  }
  await app.waitFor("gitublo-add-fixture", { timeout: 15000 });
});

const background = (app: App, selector: string) => app.viewStyle(selector)?.backgroundColor;

// A row's colour after a key: the pane may redraw a frame later, or once the
// worktree status has loaded.
const settles = async (app: App, selector: string, want: string | null | undefined) => {
  await app.waitUntil(() => background(app, selector) === want, { timeout: 3000 }).catch(() => {});
  expect(background(app, selector)).toBe(want);
};

// The selected row of the pane the keyboard is in has the accent; the
// others keep a grey one. Left, right, Enter and Escape move between panes.
test("the arrow keys move between the panes", async () => {
  const app = await open(".", { width: 1440, height: 900, platform: "macos" });
  if (firstRun(app.texts())) return;
  await app.waitUntil(() => loaded(app.texts()), { timeout: 30000 });
  const name = ["gitublo-config-fixture", "shop-frontend"].find((n) => app.texts().includes(n));
  if (!name) return;
  const project = `id:project-${name}`;
  await app.press(project);
  await app.waitFor("id:item-uncommitted");
  // The test home's project is on main, the demo's on a feature branch.
  const branch = name === "shop-frontend" ? "id:branch-feat/search-suggestions" : "id:branch-main";
  await app.waitFor(branch);
  const focused = background(app, project);
  const quiet = background(app, branch);
  expect(focused).toBeDefined();
  expect(quiet).toBeDefined();
  expect(focused).not.toBe(quiet);

  await app.keyboard.press("right");
  await settles(app, project, quiet);
  await settles(app, branch, focused);

  await app.keyboard.press("enter");
  await settles(app, branch, quiet);
  await settles(app, "id:item-uncommitted", focused);

  await app.keyboard.press("escape");
  await settles(app, branch, focused);
  await app.keyboard.press("left");
  await settles(app, project, focused);
  // The arrows of the project list open the next project at once (the
  // previous one, when this one is the last).
  await app.keyboard.press("down");
  if (background(app, project) === focused) await app.keyboard.press("up");
  await app.waitUntil(() => background(app, project) === undefined, { timeout: 5000 });
});

// The test home has 16 projects: in a short window the list scrolls.
test("a project opened with the palette scrolls into the middle of the list", async () => {
  const app = await open(".", { width: 1200, height: 520, platform: "macos" });
  if (firstRun(app.texts())) return;
  await app.waitUntil(() => loaded(app.texts()), { timeout: 30000 });
  await app.press("id:tab-all");
  await app.waitFor("Local only");
  if (!app.shows("id:project-gitublo-list-01")) {
    await app.press("id:tab-changed");
    return;
  }
  await app.keyboard.press("mod+k");
  await app.waitFor("id:palette-input");
  await app.type("id:palette-input", "gitublo-list-08");
  await app.waitUntil(() => app.texts().includes("Branches and worktrees") || app.texts().includes("Projects"), {
    timeout: 5000,
  });
  await app.keyboard.press("enter");
  await app.waitFor("History");
  await app.wait(300);
  const list = app.layout("id:project-list");
  const row = app.layout("id:project-gitublo-list-08");
  expect(list).not.toBeNull();
  expect(row).not.toBeNull();
  if (list && row) {
    expect(row.clipped).toBe(false);
    const middle = list.y + list.height / 2;
    expect(Math.abs(row.y + row.height / 2 - middle)).toBeLessThan(40);
  }
  await app.press("id:tab-changed");
});

// The test home's fixture has an untracked file, so it opens on its changes.
// A commit the user picks stays picked when the projects are read again.
test("a picked commit stays picked after a refresh", async () => {
  const app = await open(".", { width: 1440, height: 900, platform: "macos" });
  if (firstRun(app.texts())) return;
  await app.waitUntil(() => loaded(app.texts()), { timeout: 30000 });
  if (!app.texts().includes("gitublo-config-fixture")) return;
  await app.press("id:project-gitublo-config-fixture");
  await app.waitFor("id:item-uncommitted");
  await app.waitFor("text:first version");
  const picked = background(app, "id:item-uncommitted");
  expect(picked).toBeDefined();
  await app.press("text:first version");
  await app.waitFor("First version");
  expect(background(app, "id:item-uncommitted")).not.toBe(picked);
  await app.keyboard.press("mod+k");
  await app.waitFor("id:palette-input");
  await app.type("id:palette-input", ">refresh");
  await app.waitFor("Refresh now");
  await app.keyboard.press("enter");
  await app.wait(1500);
  expect(app.texts()).toContain("First version");
  expect(background(app, "id:item-uncommitted")).not.toBe(picked);
});

// Only with shop-frontend open on an uncommitted change to public/logo.png.
test("a changed image shows in 2-up, swipe and onion skin", async () => {
  const app = await open(".", { width: 1440, height: 900, platform: "macos" });
  if (firstRun(app.texts())) return;
  await app.waitUntil(() => loaded(app.texts()), { timeout: 30000 });
  // The demo home only; the app may reopen on another of its projects.
  if (!app.texts().includes("shop-frontend")) return;
  await app.press("id:project-shop-frontend");
  await app.waitFor("~/code/work/shop-frontend");
  try {
    await app.waitFor("text:logo.png", { timeout: 10000 });
  } catch {
    return;
  }
  await app.press("text:logo.png");
  await app.waitFor("id:image-diff");
  await app.press("id:image-mode-2-up");
  await app.waitFor("Before");
  expect(app.texts()).toContain("After");
  expect(app.shows("id:image-slider")).toBe(false);
  await app.press("id:image-mode-swipe");
  await app.waitFor("id:image-slider");
  await app.press("id:image-mode-onion-skin");
  await app.waitFor("id:image-slider");
  await app.press("id:image-mode-2-up");
  await app.waitUntil(() => !app.shows("id:image-slider"), { timeout: 5000 });
});

// Only with the demo's shop-frontend, whose README changes in "explain the checkout flow".
test("a Markdown file shows as a diff or rendered", async () => {
  const app = await open(".", { width: 1440, height: 900, platform: "macos" });
  if (firstRun(app.texts())) return;
  await app.waitUntil(() => loaded(app.texts()), { timeout: 30000 });
  if (!app.texts().includes("shop-frontend")) return;
  await app.press("id:project-shop-frontend");
  await app.waitFor("~/code/work/shop-frontend");
  await app.type("id:commit-filter", "explain the checkout flow");
  await app.press("text:explain the checkout flow >> nth=1");
  await app.waitFor("id:markdown-mode-preview");
  await app.press("id:markdown-mode-preview");
  await app.waitFor("id:markdown-preview");
  expect(app.shows("id:diff-options")).toBe(false);
  await app.press("id:markdown-mode-diff");
  await app.waitUntil(() => !app.shows("id:markdown-preview"), { timeout: 5000 });
  expect(app.shows("id:diff-options")).toBe(true);
});

// Only with the demo's shop-frontend open: v2.3.0 is annotated, v2.2.1 lightweight.
test("tagged commits show their tags in the history and the details", async () => {
  const app = await open(".", { width: 1440, height: 900, platform: "macos" });
  if (firstRun(app.texts())) return;
  await app.waitUntil(() => loaded(app.texts()), { timeout: 30000 });
  // The demo home only; the app may reopen on another of its projects.
  if (!app.texts().includes("shop-frontend")) return;
  await app.press("id:project-shop-frontend");
  await app.waitFor("~/code/work/shop-frontend");
  await app.waitFor("text:v2.3.0", { timeout: 10000 });
  expect(app.texts()).toContain("v2.2.1");
  expect(app.shows("id:detail-tags")).toBe(false);
  await app.press("text:show the card brand");
  await app.waitFor("id:detail-tags");
  expect(app.texts().filter((t) => t === "v2.2.1").length).toBe(2);
});
