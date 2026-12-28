#!/usr/bin/env python3
"""Writes invented merge request JSON for GITUBLO_FORGE_FIXTURE, in the shapes
glab api and gh api return. Usage: mkfixture.py <dir> [<demo home>]
With the home mkdemo.sh made, the commits of shop-frontend get pipelines too."""
import datetime
import json
import os
import shutil
import subprocess
import sys

out = sys.argv[1]
shutil.rmtree(out, ignore_errors=True)
now = datetime.datetime.now(datetime.timezone.utc)


def ago(hours):
    return (now - datetime.timedelta(hours=hours)).strftime("%Y-%m-%dT%H:%M:%S.000Z")


def write(path, data):
    path = os.path.join(out, path)
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w") as f:
        json.dump(data, f)


GL = "gitlab.example.com"
pid = iter(range(100, 200))


def gl(project, iid, title, branch, hours, author, status, desc="", draft=False,
       conflicts=False, pipeline=None, fork=False):
    p = next(pid)
    mr = {
        "id": 5000 + iid, "iid": iid, "project_id": 7, "source_project_id": 99 if fork else 7,
        "title": title, "description": desc, "state": "opened", "draft": draft,
        "web_url": f"https://{GL}/{project}/-/merge_requests/{iid}",
        "source_branch": branch, "target_branch": "main",
        "author": {"id": p, "username": author[0], "name": author[1]},
        "detailed_merge_status": status, "has_conflicts": conflicts,
        "updated_at": ago(hours),
    }
    detail = dict(mr)
    pid_ = 48213 if iid == 812 else 900 + iid
    detail["head_pipeline"] = {"id": pid_, "status": pipeline,
                               "web_url": f"https://{GL}/{project}/-/pipelines/{pid_}"} if pipeline else None
    detail["sha"] = "5" * 40
    return mr, detail


def gl_project(project, mrs):
    write(f"{GL}/projects/{project}/merge_requests.json", [m for m, _ in mrs])
    for _, d in mrs:
        write(f"{GL}/projects/{project}/merge_requests/{d['iid']}.json", d)


ANN = ("ann", "Ann Author")
BEA = ("bea", "Bea Builder")
CARL = ("carl", "Carl Coder")
DANA = ("dana", "Dana Dev")

SEARCH = """Shows up to eight product suggestions under the search field while the user types.

## What changes

- a new `useSuggestions` hook asks `/api/search/suggest` **200 ms** after the last key
- the list closes on <kbd>Esc</kbd> and when the field loses focus
- results are cached for the session, so typing back does not ask again

## How to test

1. Run `npm run dev` and open the shop
2. Type `sho` in the search field: shoes, shorts and shirts show
3. Press the down arrow, then Enter: the product page opens

| Case | Before | After |
|---|---|---|
| Requests while typing "shoes" | 5 | 1 |
| Time to first suggestion | n/a | 240 ms |

> [!NOTE]
> The suggestion endpoint ships in billing-api 2.3, already deployed.

Closes [SHOP-142](https://issues.example.com/SHOP-142).
"""

COUPON = """Coupons gave one cent too much on some totals: `Math.round` rounded half up.

```ts
export const round = (cents: number) => Math.floor(cents)
```

- [x] unit tests for 0.5 and 0.49
- [ ] check the totals in the staging shop
"""

PARQUET = """Writes the nightly import as Parquet as well as CSV, so the analytics team can read it directly.

The CSV output stays for now. We remove it once the dashboards read Parquet.
"""

gl_project("acme/web/shop-frontend", [
    gl("acme/web/shop-frontend", 812, "Suggest products while typing", "feat/search-suggestions", 2, ANN,
       "not_approved", SEARCH, pipeline="running"),
    gl("acme/web/shop-frontend", 815, "Round coupon discounts down", "fix/coupon-rounding", 3, ANN,
       "ci_must_pass", COUPON, pipeline="failed"),
    gl("acme/web/shop-frontend", 803, "Wish list on the product page", "feat/wishlist", 30, BEA,
       "mergeable", "A heart on each product adds it to the wish list.", pipeline="success"),
    gl("acme/web/shop-frontend", 798, "Upgrade Vite to version 6", "chore/upgrade-vite", 52, CARL,
       "mergeable", "Bumps Vite and its plugins. No change to the build output.", pipeline="success"),
    gl("acme/web/shop-frontend", 821, "Lazy load product images", "perf/lazy-images", 20, BEA,
       "ci_still_running", "Images below the fold load when they come into view.", pipeline="running"),
    gl("acme/web/shop-frontend", 823, "Fix the cart badge on Safari", "fix/safari-badge", 26, CARL,
       "ci_must_pass", "The badge overlapped the icon on Safari 17.", pipeline="failed"),
])
write(f"{GL}/projects/acme/web/shop-frontend.json", {"id": 7, "visibility": "private"})
write(f"{GL}/projects/acme/backend/order-service.json", {"id": 8, "visibility": "internal"})
write(f"{GL}/projects/acme/data/data-pipeline.json", {"id": 9, "visibility": "private"})
write(f"{GL}/projects/acme/design/design-tokens.json", {"id": 10, "visibility": "public"})

# A big pipeline: 16 stages, 54 jobs: 38 passed, 1 failed, 3 running, 12 waiting.
stages = ["sidecar", "build", "build-and-test", "bundle", "docker", "scan", "release", "deploy",
          "deliver", "test-win", "test-linux", "test-proxy", "coverage", "coverage-merge", "sonarqube", "notify"]
per_stage = {"sidecar": 2, "build": 6, "build-and-test": 6, "bundle": 3, "docker": 5, "scan": 3,
             "release": 3, "deploy": 3, "deliver": 2, "test-win": 4, "test-linux": 5, "test-proxy": 3,
             "coverage": 3, "coverage-merge": 2, "sonarqube": 2, "notify": 2}
names = {"test-win": ["crawl network shares", "read office files", "unit tests", "service install"],
         "release": ["publish image", "tag the release", "publish notes"],
         "test-proxy": ["through squid", "with basic auth", "without proxy"]}
jobs = []
jid = 700000
for st in stages:
    for k in range(per_stage[st]):
        jid += 1
        base = names.get(st, [])
        name = f"{st}: {base[k]}" if k < len(base) else f"{st}-{k + 1}"
        status, dur = "success", 40 + (jid * 7) % 300
        if st in ("deploy", "deliver", "coverage-merge", "sonarqube", "notify"):
            status, dur = ("manual" if st == "deploy" else "created"), None
        if st == "test-win" and k == 0:
            status, dur = "failed", 241
        if (st == "release" and k == 0) or (st == "test-proxy" and k == 0) or (st == "test-linux" and k == 4):
            status, dur = "running", None
        jobs.append({"id": jid, "name": name, "stage": st, "status": status, "duration": dur,
                     "web_url": f"https://{GL}/acme/web/shop-frontend/-/jobs/{jid}"})
# Jobs come newest first, as GitLab sends them.
jobs.reverse()
print("jobs", len(jobs), {s: sum(1 for j in jobs if j["status"] == s) for s in set(j["status"] for j in jobs)})
write(f"{GL}/projects/acme/web/shop-frontend/pipelines/48213.json",
      {"id": 48213, "status": "running", "web_url": f"https://{GL}/acme/web/shop-frontend/-/pipelines/48213",
       "duration": None, "started_at": ago(0.2)})
write(f"{GL}/projects/acme/web/shop-frontend/pipelines/48213/jobs.json", jobs)
for iid, st in [(815, "failed"), (803, "success"), (798, "success"), (821, "running"), (823, "failed")]:
    pj = [{"id": 800000 + iid * 10 + k, "name": f"{n}", "stage": n, "status": "success", "duration": 60,
           "web_url": f"https://{GL}/acme/web/shop-frontend/-/jobs/{iid}{k}"} for k, n in enumerate(["build", "test", "lint"])]
    if st == "failed":
        pj[1]["status"] = "failed"
    if st == "running":
        pj[2]["status"], pj[2]["duration"] = "running", None
    write(f"{GL}/projects/acme/web/shop-frontend/pipelines/{900 + iid}.json",
          {"id": 900 + iid, "status": st, "web_url": f"https://{GL}/acme/web/shop-frontend/-/pipelines/{900 + iid}",
           "duration": 180 if st != "running" else None, "started_at": ago(1)})
    write(f"{GL}/projects/acme/web/shop-frontend/pipelines/{900 + iid}/jobs.json", pj)

# The pipelines of the commits: some have none, as when several are pushed at once.
if len(sys.argv) > 2:
    repo = os.path.join(sys.argv[2], "code/work/shop-frontend")
    base = f"{GL}/projects/acme/web/shop-frontend/pipelines"

    def shas(rev):
        return subprocess.run(["git", "-C", repo, "log", "--first-parent", "--format=%H", rev],
                              check=True, capture_output=True, text=True).stdout.split()

    listed = []

    def commit_pipeline(sha, ref, status):
        n = 47000 - len(listed)
        url = f"https://{GL}/acme/web/shop-frontend/-/pipelines/{n}"
        listed.append({"id": n, "sha": sha, "ref": ref, "status": status, "web_url": url})
        write(f"{base}/{n}.json", {"id": n, "status": status, "web_url": url,
                                   "duration": 540 if status != "running" else None, "started_at": ago(0.1)})
        names = ["build", "test", "lint", "deploy"]
        states = {"failed": ["success", "failed", "failed", "created"],
                  "running": ["success", "running", "success", "created"]}.get(status, ["success"] * 4)
        write(f"{base}/{n}/jobs.json", [
            {"id": 900000 + n * 10 + k, "name": name, "stage": name, "status": st,
             "duration": 60 * (k + 1) if st in ("success", "failed") else None, "web_url": f"{url}/{k}"}
            for k, (name, st) in enumerate(zip(names, states))])

    main = shas("main")
    branch = shas("origin/feat/search-suggestions")
    for sha, status in zip([s for s in branch if s not in main], ["running", None, "failed"]):
        if status:
            commit_pipeline(sha, "feat/search-suggestions", status)
    for sha, status in zip(main, ["success", "failed", "success", "success", None, "success", "canceled", "success"]):
        if status:
            commit_pipeline(sha, "main", status)
    write(f"{base}.json", listed)

# Profile pictures: Ann and Carl have one, Bea has none.
import struct, zlib
def png(w, h, colour, face):
    rows = b""
    for y in range(h):
        row = b"\x00"
        for x in range(w):
            dx, dy = (x - w / 2) / w, (y - h * 0.4) / h
            hx, hy = (x - w / 2) / w, (y - h * 1.05) / h
            if dx * dx + dy * dy < 0.035 or hx * hx + hy * hy < 0.16:
                row += bytes(face)
            else:
                row += bytes(colour)
        rows += row
    def chunk(t, d):
        return struct.pack(">I", len(d)) + t + d + struct.pack(">I", zlib.crc32(t + d) & 0xffffffff)
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(rows)) + chunk(b"IEND", b""))
def write_bytes(path, data):
    path = os.path.join(out, path)
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "wb") as f:
        f.write(data)
people = {"ann@example.org": ("ann", (85, 96, 122), (226, 196, 170)),
          "carl@example.org": ("carl", (74, 111, 128), (205, 170, 140)),
          "bea@example.org": (None, None, None)}
for email, (name, colour, face) in people.items():
    if name:
        write_bytes(f"{GL}/uploads/avatar/{name}.png", png(96, 96, colour, face))
    for size in (18, 27, 36, 54):
        q = "email=" + email.replace("@", "%40") + f"&size={size}"
        url = f"https://{GL}/uploads/avatar/{name}.png?width={size}" if name else None
        write(f"{GL}/avatar@{q}.json", {"avatar_url": url})
gl_project("acme/backend/order-service", [
    gl("acme/backend/order-service", 231, "Partial refunds", "feat/partial-refunds", 20, CARL,
       "discussions_not_resolved", "Refund part of an order: one line, or an amount."),
    gl("acme/backend/order-service", 228, "Retry failed webhooks three times", "fix/webhook-retry", 70, DANA,
       "mergeable", "Webhooks that fail now retry after 1, 5 and 30 minutes."),
])
gl_project("acme/data/data-pipeline", [
    gl("acme/data/data-pipeline", 57, "Write the nightly import as Parquet", "feat/parquet-output", 26, ANN,
       "conflict", PARQUET, conflicts=True, pipeline="success"),
])
gl_project("acme/design/design-tokens", [])

GH = "github.com"


def gh(repo, number, title, branch, sha, hours, login, body="", draft=False):
    return {
        "number": number, "title": title, "body": body, "draft": draft, "state": "open",
        "html_url": f"https://{GH}/{repo}/pull/{number}", "user": {"login": login},
        "updated_at": ago(hours).replace(".000", ""),
        "head": {"ref": branch, "sha": sha, "repo": {"full_name": repo}},
        "base": {"ref": "main", "sha": "0" * 40, "repo": {"full_name": repo}},
    }


write(f"{GH}/repos/acme/billing-api/pulls.json", [
    gh("acme/billing-api", 45, "Handle VAT rounding for credit notes", "fix/vat-credit-notes", "a" * 40, 8,
       "dana-dev", "Credit notes now round VAT per line, as invoices do."),
])
SHARE = """Adds a **Share** button on each recipe. It copies a link that opens the recipe directly.

- works offline: the link holds the recipe id only
- the button shows *Copied* for two seconds
"""
write(f"{GH}/repos/ann-author/recipe-box/pulls.json", [
    gh("ann-author/recipe-box", 12, "Copy a link to a recipe", "feat/share-links", "c0ffee" + "1" * 34, 1,
       "ann-author", SHARE),
])
write(f"{GH}/repos/ann-author/recipe-box/pulls/12.json", {"number": 12, "mergeable_state": "clean"})
write(f"{GH}/repos/ann-author/recipe-box/commits/{'c0ffee' + '1' * 34}/check-runs.json", {
    "total_count": 2,
    "check_runs": [{"status": "completed", "conclusion": "success"},
                   {"status": "completed", "conclusion": "success"}],
})
write(f"{GH}/repos/ann-author/dotfiles/pulls.json", [])
print("fixtures in", out)
