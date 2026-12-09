#!/bin/bash
# Builds a home folder of invented repositories and its config, for the README
# screenshots. Usage: tools/demo/mkdemo.sh <home>. Dates are relative to now.
# macOS only: it uses BSD `date -v`.
set -eu
home=${1:?usage: tools/demo/mkdemo.sh <home>}
mkdir -p "$home"
home=$(cd "$home" && pwd)
D=$home/code
rm -rf "$D"; mkdir -p "$D"; mkdir -p "$D/work" "$D/side-projects" "$D/.remotes"
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1
NOW=$(date +%s)
who() { export GIT_AUTHOR_NAME="$1" GIT_AUTHOR_EMAIL="$2" GIT_COMMITTER_NAME="$1" GIT_COMMITTER_EMAIL="$2"; }
who "Ann Author" ann@example.org
# c <dir> <hours-ago> <file> <line> <message>
c() {
  local d=$1 h=$2 f=$3 line=$4 msg=$5
  mkdir -p "$(dirname "$d/$f")"; echo "$line" >> "$d/$f"
  git -C "$d" add -A
  local t="$(( NOW - h * 3600 )) +0100"
  GIT_AUTHOR_DATE="$t" GIT_COMMITTER_DATE="$t" git -C "$d" commit -q -m "$msg"
}
mk() { mkdir -p "$1"; git -C "$1" init -q -b main; }
# origin <dir> <url>: a bare origin to track, then the public-looking URL
origin() {
  local d=$1 name; name=$(basename "$d")
  git clone -q --bare "$d" "$D/.remotes/$name.git"
  git -C "$d" remote add origin "$D/.remotes/$name.git"
  git -C "$d" fetch -q origin
  git -C "$d" branch -q -u origin/main main
  git -C "$d" remote set-url origin "$2"
}

r=$D/work/shop-frontend; mk $r
c $r 300 package.json '{"name":"shop-frontend"}' "chore: set up the project"
c $r 290 src/cart/cart.test.ts 'test("cart")' "test(cart): add the first cart tests"
c $r 280 src/cart/cart.ts 'export const cart = []' "feat(cart): add the cart store"
c $r 230 src/cart/totals.ts 'export const total = 0' "refactor(cart): split the totals helper"
who "Bea Builder" bea@example.org
c $r 200 src/cart/totals.ts '// round' "fix(cart): round totals to two decimals"
c $r 150 src/checkout/address.ts 'export {}' "feat(checkout): add the address step"
c $r 148 README.md '# Shop' "docs(readme): explain the checkout flow"
who "Ann Author" ann@example.org
c $r 75 package.json '{"vite":"6.1"}' "chore(deps): bump vite to 6.1"
c $r 60 src/checkout/pay.ts '// pay' $'feat(checkout): pay with a saved card\n\nCo-Authored-By: Bea Builder <bea@example.org>'
who "Bea Builder" bea@example.org
c $r 50 src/checkout/pay.ts '// brand' "fix(checkout): show the card brand"
who "Ann Author" ann@example.org
c $r 40 packages/storefront/src/features/api/client.ts 'export const get = fetch' "feat(api): add the storefront client"
origin $r git@gitlab.example.com:acme/web/shop-frontend.git
# A branch merged into main by a merge commit, still checked out in a worktree.
git -C $r checkout -q -b feat/promo-banner
c $r 36 src/home/banner.tsx 'export const Banner = null' "feat(home): show a promo banner"
git -C $r checkout -q main
t="$(( NOW - 34 * 3600 )) +0100"
GIT_AUTHOR_DATE="$t" GIT_COMMITTER_DATE="$t" git -C $r merge -q --no-ff -m "Merge branch 'feat/promo-banner'" feat/promo-banner
git -C $r update-ref refs/remotes/origin/main main
# Releases: an annotated tag on the merge, a lightweight one on an older fix.
GIT_COMMITTER_DATE="$t" git -C $r tag -a v2.3.0 -m "Release 2.3.0" main
git -C $r tag v2.2.1 main~2
git -C $r worktree add -q "$D/work/shop-frontend.wt/promo-banner" feat/promo-banner
git -C $r worktree add -q -b fix/coupon-rounding "$D/work/shop-frontend.wt/coupon-rounding"
w=$D/work/shop-frontend.wt/coupon-rounding
c $w 2 src/coupon.ts 'export const round = Math.round' "fix(coupon): round discounts down"
printf 'export const round = Math.floor\n' > $w/src/coupon.ts
# Branches with a merge request and no worktree: only origin has them.
for b in feat/wishlist chore/upgrade-vite perf/lazy-images; do
  git -C $r checkout -q -b "$b" main
  c $r 30 "src/${b#*/}.ts" 'export {}' "feat: start ${b#*/}"
  git -C $r update-ref "refs/remotes/origin/$b" HEAD
  git -C $r checkout -q main
  git -C $r branch -q -D "$b"
done
# The main worktree works on the search suggestions, with uncommitted changes.
git -C $r checkout -q -b feat/search-suggestions
c $r 23 src/search/useSuggestions.ts 'export function useSuggestions() {}' $'feat(search): suggest products while typing\n\nShow up to eight products under the search field. The list asks the API\nonce the user stops typing, and closes on Esc.\n\nRefs SHOP-142\n\nCo-Authored-By: Bea Builder <bea@example.org>'
who "Bea Builder" bea@example.org
c $r 22 src/search/useSuggestions.test.ts 'test("empty")' "test(search): cover the empty query"
who "Ann Author" ann@example.org
c $r 7 src/search/SearchField.tsx 'export const SearchField = null' "fix(search): keep the list open while typing"
c $r 6 src/search/legacyAutocomplete.ts "$(printf 'export const old = 1\n%.0s' $(seq 1 57))" "chore(search): keep the old autocomplete for now"
c $r 3 src/search/useSuggestions.ts '// debounce' "perf(search): wait 200 ms before each request"
# The 2 newest commits are not pushed: they show the arrow.
git -C $r update-ref refs/remotes/origin/feat/search-suggestions HEAD~2
git -C $r branch -q -u origin/feat/search-suggestions
cat > $r/src/search/useSuggestions.ts <<'TS'
import { useEffect, useState } from "react"
const DELAY = 200

export function useSuggestions(query: string) {
  const [items, setItems] = useState<Product[]>([])
  useEffect(() => {
    const timer = setTimeout(() => fetchSuggestions(query).then(setItems), DELAY)
    return () => clearTimeout(timer)
  }, [query])
  return items
}
TS
printf 'export const SearchField = null\nexport const open = true\n' > $r/src/search/SearchField.tsx
printf '.suggestions { position: absolute }\n.suggestions li { padding: 6px 10px }\n' > $r/src/search/suggestions.css
printf 'export const get = (url: string) => fetch(url, { credentials: "include" })\n' > $r/packages/storefront/src/features/api/client.ts
rm $r/src/search/legacyAutocomplete.ts

r=$D/work/order-service; mk $r
c $r 330 go.mod 'module acme/orders' "chore: start the order service"
c $r 240 orders.go 'package orders' "feat(api): list orders by customer"
who "Carl Coder" carl@example.org
c $r 120 orders.go '// cancel' "feat(api): cancel an order before shipping"
c $r 90 orders_test.go 'package orders' "test(api): cover order cancelling"
git -C $r worktree add -q -b feat/refunds "$D/work/order-service.wt/refunds"
w=$D/work/order-service.wt/refunds
c $w 80 refunds.go 'package orders' "feat(refunds): refund a cancelled order"
t="$(( NOW - 75 * 3600 )) +0100"
GIT_AUTHOR_DATE="$t" GIT_COMMITTER_DATE="$t" git -C $r merge -q --no-ff -m "Merge branch 'feat/refunds'" feat/refunds
origin $r git@gitlab.example.com:acme/backend/order-service.git
git -C $r tag v1.4.0
c $r 40 orders.go '// retry' "fix(db): retry once when the connection drops"
c $r 26 orders.go '// idx' "perf(db): add an index on customer_id"
c $r 5 README.md '# Order service' "docs: explain how to run the tests"
printf 'package orders\n\n// Refund sends the money back.\nfunc Refund() {}\n' > $r/refunds.go
who "Ann Author" ann@example.org

r=$D/work/billing-api; mk $r
c $r 600 pom.xml '<project/>' "chore: create the billing API"
c $r 420 Invoice.java 'class Invoice {}' "feat(invoice): create invoices from orders"
origin $r https://github.com/acme/billing-api.git
# Someone else pushed 12 commits: the local branch is behind.
tmp=$D/.remotes/billing-clone; git clone -q "$D/.remotes/billing-api.git" $tmp
who "Dana Dev" dana@example.org
for i in $(seq 1 12); do c $tmp $((400 - i * 20)) Invoice.java "// $i" "fix(invoice): handle case $i of VAT rounding"; done
git -C $tmp push -q origin main
git -C $r remote set-url origin "$D/.remotes/billing-api.git"; git -C $r fetch -q origin
git -C $r remote set-url origin https://github.com/acme/billing-api.git
rm -rf $tmp
who "Ann Author" ann@example.org

r=$D/work/design-tokens; mk $r
c $r 500 tokens.json '{}' "chore: add the token file"
c $r 100 tokens.json '{"blue":"#5b8cff"}' "feat(colour): add the brand blue"
c $r 70 tokens.json '{"space":8}' "feat(spacing): add an 8-point grid"
origin $r git@gitlab.example.com:acme/design/design-tokens.git
for i in 1 2 3 4; do c $r $((50 - i * 10)) tokens.json "{\"radius\":$i}" "feat(radius): add radius step $i"; done

r=$D/work/data-pipeline; mk $r
c $r 900 pipeline.py 'import csv' "chore: start the nightly import"
c $r 870 pipeline.py '# dedupe' "feat(import): drop duplicate rows"
origin $r git@gitlab.example.com:acme/data/data-pipeline.git
printf 'import csv\n# dedupe\n# work in progress: parquet output\n' > $r/pipeline.py
touch -t "$(date -v-6d +%Y%m%d%H%M)" $r/pipeline.py

r=$D/side-projects/recipe-box; mk $r
c $r 200 index.html '<h1>Recipes</h1>' "feat: list recipes"
c $r 30 app.js 'const recipes = []' "feat(search): filter recipes by ingredient"
c $r 8 style.css 'body{}' "style: use a softer background"
origin $r https://github.com/ann-author/recipe-box.git
c $r 1 app.js '// favourites' "feat(favourites): star a recipe"
c $r 1 app.js '// share' "feat(share): copy a link to a recipe"

r=$D/side-projects/dotfiles; mk $r
c $r 2000 .zshrc 'export EDITOR=vim' "chore: first dotfiles"
c $r 1200 .gitconfig '[user]' "chore(git): add aliases"
origin $r https://github.com/ann-author/dotfiles.git

r=$D/side-projects/weather-cli; mk $r
c $r 160 main.rs 'fn main() {}' "feat: print today's forecast"
c $r 110 main.rs '// units' "feat(units): show Celsius or Fahrenheit"
c $r 12 main.rs '// cache' "perf: cache answers for ten minutes"
echo 'temp' > $r/main.rs.orig
git -C $r stash -q -u
echo '// wind' >> $r/main.rs
# Feature branches for the merge request demo, with a local upstream ref.
branch() {
  git -C "$1" checkout -q -b "$2"
  git -C "$1" update-ref "refs/remotes/origin/$2" HEAD
  git -C "$1" branch -q -u "origin/$2"
}
branch $D/work/data-pipeline feat/parquet-output
branch $D/side-projects/recipe-box feat/share-links

mkdir -p "$home/.config/gitublo"
cat > "$home/.config/gitublo/config.json" <<JSON
{
  "roots": ["~/code/work", "~/code/side-projects"],
  "depth": 3,
  "favourites": ["$D/work/shop-frontend", "$D/side-projects/recipe-box"],
  "diff": { "highlight": 2, "side_by_side": false, "hide_whitespace": true, "wrap": false, "whole_file": false },
  "updates": false
}
JSON
echo "demo home in $home"
