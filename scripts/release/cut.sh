#!/usr/bin/env bash
# Cuts a release of voxstrata locally: the version, the locks, a commit and an annotated tag.
#
# Usage: scripts/release/cut.sh <version>       (X.Y.Z, or X.Y.Z-rc.N for a prerelease)
#
# 1. Refuses (exit 2), changing nothing: a version which is not X.Y.Z or X.Y.Z-rc.N, a branch
#    other than main, a tree which is not clean (untracked files count), a main which differs
#    from origin/main after `git fetch origin main`, a tag v<version> here or on origin, the
#    version the files hold already, no cargo or npm.
# 2. `versions.py set <version>`, then `cargo update --workspace` for the three locks (the
#    workspace, crates/voxstrata-wasm and wasm/host) and
#    `npm install --package-lock-only --ignore-scripts` in wasm/js and crates/contracts/npm,
#    then `versions.py check v<version>`.
# 3. Commits "release: v<version>" and tags it, annotated, v<version>.
#
# It never pushes: it prints the push for the controller, and the npm dist-tag the release
# workflow gives the packages (next for a prerelease). Any failure after 1 resets main to where
# it was and deletes the tag, and exits 1; so does a SIGINT (Ctrl-C) or a SIGTERM, which then
# exits 130 or 143. Who cuts which release: docs/development.md#releases.
set -eEuo pipefail

HERE=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
ROOT=$(cd "$HERE/../.." && pwd)
VERSIONS=("python3" "$HERE/versions.py" --root "$ROOT")

refuse() {
  echo "cut.sh: $*" >&2
  exit 2
}

[[ $# == 1 ]] || refuse "usage: cut.sh <version>"
version=$1
tag="v$version"
npm_tag=$("${VERSIONS[@]}" npm-tag "$version" 2>/dev/null) ||
  refuse "$version is not a version (X.Y.Z or X.Y.Z-rc.N)"

cd "$ROOT"
branch=$(git symbolic-ref --quiet --short HEAD || true)
[[ "$branch" == main ]] || refuse "on ${branch:-a detached HEAD}, not main"
[[ -z "$(git status --porcelain --untracked-files=all)" ]] ||
  refuse "the tree is not clean: commit or remove the changes first"
git fetch --quiet --no-tags origin main ||
  refuse "cannot fetch main from origin"
[[ "$(git rev-parse HEAD)" == "$(git rev-parse origin/main)" ]] ||
  refuse "main is not origin/main: pull or push first"
! git rev-parse --quiet --verify "refs/tags/$tag" >/dev/null ||
  refuse "the tag $tag exists here"
! git ls-remote --exit-code --tags origin "refs/tags/$tag" >/dev/null ||
  refuse "the tag $tag exists on origin"
! "${VERSIONS[@]}" check "$tag" 2>/dev/null ||
  refuse "the files hold $version already"
for tool in cargo npm; do
  command -v "$tool" >/dev/null || refuse "no $tool on PATH"
done

start=$(git rev-parse HEAD)
# rollback <exit status> [<signal>]: main back to where it was, the tag gone. A second signal
# while it runs is ignored, so that the rollback itself is never cut short.
rollback() {
  local status=$? code=$1 cause=${2:-}
  trap - ERR
  trap '' INT TERM
  echo "cut.sh: failed (${cause:-exit $status}): main goes back to $start" >&2
  git reset --quiet --hard "$start"
  git clean --quiet -fd
  git tag -d "$tag" >/dev/null 2>&1 || true
  exit "$code"
}
trap 'rollback 1' ERR
trap 'rollback 130 SIGINT' INT
trap 'rollback 143 SIGTERM' TERM

echo "==> versions"
"${VERSIONS[@]}" set "$version"
echo "==> Cargo locks"
cargo update --quiet --workspace
cargo update --quiet --workspace --manifest-path crates/voxstrata-wasm/Cargo.toml
cargo update --quiet --workspace --manifest-path wasm/host/Cargo.toml
echo "==> npm locks"
for dir in wasm/js crates/contracts/npm; do
  npm install --prefix "$dir" --package-lock-only --ignore-scripts --no-audit --no-fund \
    --loglevel=error
done
"${VERSIONS[@]}" check "$tag"

git add --all
git status --short
git commit --quiet -m "release: $tag"
git tag -a "$tag" -m "voxstrata $tag"
trap - ERR INT TERM

echo "==> cut $tag at $(git rev-parse --short HEAD) (npm dist-tag $npm_tag); push it with:"
echo "git push origin main $tag"
