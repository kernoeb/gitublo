#!/bin/sh
# Builds a home folder for `nsh test`: HOME=<dir> nsh test. The add sheet test
# only adds folders when it finds the repositories made here. Run it again
# before each test run: the add test changes the config.
set -eu
home=${1:?usage: tools/test-home.sh <folder>}
mkdir -p "$home"
home=$(cd "$home" && pwd)
repo() {
    [ -d "$1/.git" ] && return 0
    mkdir -p "$1"
    git -C "$1" init -q -b main
    echo "# $(basename "$1")" > "$1/README.md"
    git -C "$1" add README.md
    GIT_AUTHOR_NAME=Test GIT_AUTHOR_EMAIL=test@example.com \
    GIT_COMMITTER_NAME=Test GIT_COMMITTER_EMAIL=test@example.com \
        git -C "$1" -c commit.gpgsign=false commit -q -m "feat: first version"
    echo "draft" > "$1/notes.md"
}
repo "$home/code/gitublo-config-fixture"
repo "$home/RustroverProjects/gitublo-depth-fixture"
repo "$home/WebstormProjects/gitublo-add-fixture"
# Enough projects for the list to scroll in a short window.
for n in 01 02 03 04 05 06 07 08 09 10 11 12 13 14; do
    repo "$home/code/gitublo-list-$n"
    rm -f "$home/code/gitublo-list-$n/notes.md"
done
mkdir -p "$home/.config/gitublo"
# One root in the old form, one in the new.
cat > "$home/.config/gitublo/config.json" <<JSON
{ "roots": ["~/code", { "path": "~/RustroverProjects", "depth": 1 }] }
JSON
