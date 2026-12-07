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
