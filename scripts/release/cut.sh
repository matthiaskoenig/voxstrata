#!/usr/bin/env bash
# Cuts a release of voxstrata: the version, the locks and a commit on main, which it pushes; once
# CI has passed on that commit, the annotated tag, which it pushes too and which starts the
# release workflow (.github/workflows/release.yml). It pushes: run it as the maintainer who
# releases.
#
# Usage: scripts/release/cut.sh <version>         (X.Y.Z, or X.Y.Z-rc.N for a prerelease)
#        scripts/release/cut.sh --tag <version>   (only the steps 5 and 6, on main as it is)
#
# 1. Refuses (exit 2), changing nothing: a version which is not X.Y.Z or X.Y.Z-rc.N, a branch
#    other than main, a tree which is not clean (untracked files count), a main which differs
#    from origin/main after `git fetch origin main`, a tag v<version> here or on origin, the
#    version the files hold already, no cargo, npm, gh or python3, an origin which is no GitHub
#    repository (its URL names the repository for gh: github.com/<owner>/<name>, https or ssh).
# 2. `versions.py set <version>`, then `cargo update --workspace` for the three locks (the
#    workspace, crates/voxstrata-wasm and wasm/host) and
#    `npm install --package-lock-only --ignore-scripts` in wasm/js and crates/contracts/npm,
#    then `versions.py check v<version>`.
# 3. Commits "release: v<version>".
# 4. Pushes main (`git push origin main`).
# 5. Waits for the run of ci.yml on that commit (scripts/release/ci_run.py through gh, up to
#    CUT_CI_TIMEOUT seconds, default 7200), which must succeed and hold the artifacts the release
#    publishes (packages and showcase).
# 6. Tags the commit, annotated, v<version>, and pushes the tag (`git push origin v<version>`).
#
# Any failure in 2 to 4, a SIGINT (Ctrl-C) or a SIGTERM there, resets main to where it was and
# exits 1 (130 or 143 for a signal). After the push nothing is undone: when CI fails on the commit
# it prints the failed jobs and exits 1, leaving main with the release commit and no tag. Fix
# forward: a flake rerun on GitHub, or a fix pushed to main (the files keep the version), then
# `cut.sh --tag <version>`, which refuses as 1 does but requires the files to hold the version,
# and tags main's head once CI has passed on it. A wait cut short (a timeout, a Ctrl-C) resumes
# the same way. Who cuts which release: docs/development.md#releases.
set -eEuo pipefail

HERE=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
ROOT=$(cd "$HERE/../.." && pwd)
VERSIONS=("python3" "$HERE/versions.py" --root "$ROOT")

refuse() {
  echo "cut.sh: $*" >&2
  exit 2
}

TAG_ONLY=0
if [[ $# == 2 && $1 == --tag ]]; then
  TAG_ONLY=1
  shift
fi
[[ $# == 1 ]] || refuse "usage: cut.sh <version> | cut.sh --tag <version>"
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
if [[ $TAG_ONLY == 1 ]]; then
  "${VERSIONS[@]}" check "$tag" >/dev/null 2>&1 ||
    refuse "the files do not hold $version: cut it first (cut.sh $version)"
  tools=(gh python3)
else
  ! "${VERSIONS[@]}" check "$tag" 2>/dev/null ||
    refuse "the files hold $version already (cut.sh --tag $version tags main once CI passed)"
  tools=(cargo npm gh python3)
fi
for tool in "${tools[@]}"; do
  command -v "$tool" >/dev/null || refuse "no $tool on PATH"
done
# The GitHub repository of origin, owner/name, from its URL as configured (https or ssh), for gh.
origin_url=$(git config --get remote.origin.url || true)
[[ "$origin_url" =~ github\.com[:/]([^/]+/[^/]+)$ ]] ||
  refuse "origin ($origin_url) is no GitHub repository"
repo=${BASH_REMATCH[1]%.git}

# wait_and_tag: steps 5 and 6 on HEAD, which is on origin's main.
wait_and_tag() {
  local commit status=0
  commit=$(git rev-parse HEAD)
  echo "==> CI on $commit (scripts/release/ci_run.py; Ctrl-C stops the wait," \
    "cut.sh --tag $version resumes it)"
  python3 "$HERE/ci_run.py" wait "$commit" --repo "$repo" --artifacts packages,showcase \
    --timeout "${CUT_CI_TIMEOUT:-7200}" --interval "${CUT_CI_INTERVAL:-30}" \
    --grace "${CUT_CI_GRACE:-300}" >/dev/null || status=$?
  case $status in
    0) ;;
    1)
      echo "cut.sh: CI failed on $commit (the failed jobs above): main has the commit, no tag." \
        "Fix forward: rerun the failed jobs on GitHub for a flake, or push a fix to main;" \
        "then cut.sh --tag $version" >&2
      exit 1
      ;;
    *)
      case $status in
        3) why="no run of ci.yml on main at $commit with the artifacts packages and showcase" ;;
        4) why="the CI run of $commit has not ended within ${CUT_CI_TIMEOUT:-7200} s" ;;
        5) why="could not reach the GitHub API (gh, above) to wait for the CI run of $commit" ;;
        130) why="the wait for the CI run of $commit was stopped" ;;
        *) why="the wait for the CI run of $commit failed (status $status)" ;;
      esac
      echo "cut.sh: $why: main has the commit, no tag. Once CI has passed on it:" \
        "cut.sh --tag $version" >&2
      exit 1
      ;;
  esac
  git tag -a "$tag" -m "voxstrata $tag"
  git push --quiet origin "refs/tags/$tag" || {
    git tag -d "$tag" >/dev/null
    echo "cut.sh: the push of $tag failed: the tag is deleted here; cut.sh --tag $version" \
      "tries again" >&2
    exit 1
  }
  echo "==> pushed $tag at $(git rev-parse --short HEAD) (npm dist-tag $npm_tag): the release" \
    "workflow publishes it"
}

if [[ $TAG_ONLY == 1 ]]; then
  wait_and_tag
  exit 0
fi

start=$(git rev-parse HEAD)
# rollback <exit status> [<signal>]: main back to where it was, before the push. A second signal
# while it runs is ignored, so that the rollback itself is never cut short.
rollback() {
  local status=$? code=$1 cause=${2:-}
  trap - ERR
  trap '' INT TERM
  echo "cut.sh: failed (${cause:-exit $status}): main goes back to $start" >&2
  git reset --quiet --hard "$start"
  git clean --quiet -fd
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
echo "==> push main ($(git rev-parse --short HEAD), release: $tag)"
git push --quiet origin main
trap - ERR INT TERM

wait_and_tag
