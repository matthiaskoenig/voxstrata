#!/usr/bin/env bash
# The key of the cached Playwright browsers, to $GITHUB_OUTPUT: the image, the architecture and
# the version of @playwright/test which viewer/package-lock.json resolves. That version decides
# which builds `playwright install` fetches and nothing else does, so an entry under it holds
# exactly the browsers the tests of this checkout ask for. Run by .github/actions/playwright,
# from the root of the checkout.
set -euo pipefail

version="$(jq -er '.packages["node_modules/@playwright/test"].version' viewer/package-lock.json)"
echo "key=playwright-$RUNNER_OS-$RUNNER_ARCH-$version" >> "$GITHUB_OUTPUT"
