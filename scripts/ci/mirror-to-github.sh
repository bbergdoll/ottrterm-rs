#!/usr/bin/env bash
# Check that a release tag is safe to publish, or push it and main to GitHub.
#
#   mirror-to-github.sh check   check only; changes nothing on GitHub
#   mirror-to-github.sh push    check, then push main and the tag
#
# Run in a full clone (all branches and tags), with:
#   TAG            the release tag, e.g. v0.1.3
#   MIRROR_REPO    the GitHub repository, as owner/name
#   GH_TOKEN       a GitHub token that can write its contents
#   PRIVATE_HOSTS  names that must not become public (host names, IP addresses),
#                  separated by spaces or newlines. Kept outside the repository.
# MIRROR_URL overrides the URL pushed to (used for testing).
set -euo pipefail

mode=${1:-}
case "$mode" in check | push) ;; *) echo "usage: $0 check|push" >&2; exit 2 ;; esac

fail() { echo "::error::$*" >&2; exit 1; }

: "${TAG:?}" "${MIRROR_REPO:?}"
[ -n "${GH_TOKEN:-}" ] || fail "The GH_RELEASE_TOKEN secret is not set."

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

# One pattern per line. An unset list must stop the release, not skip the check.
printf '%s\n' "${PRIVATE_HOSTS:-}" | tr -s ' \t\r,' '\n' | sed '/^$/d' > "$tmp/patterns"
[ -s "$tmp/patterns" ] || fail "The PRIVATE_HOSTS variable is not set."

url=${MIRROR_URL:-https://github.com/$MIRROR_REPO.git}
# In the environment, so the token is in neither the arguments nor .git/config.
auth=$(printf 'x-access-token:%s' "$GH_TOKEN" | base64 | tr -d '\n')
github() {
  GIT_TERMINAL_PROMPT=0 GIT_CONFIG_COUNT=2 \
    GIT_CONFIG_KEY_0="http.https://github.com/.extraheader" \
    GIT_CONFIG_VALUE_0="AUTHORIZATION: basic $auth" \
    GIT_CONFIG_KEY_1="credential.helper" GIT_CONFIG_VALUE_1="" \
    git "$@"
}

# actions/checkout replaces an annotated tag with a plain one; get the real tag.
git fetch --quiet --force origin "+refs/tags/$TAG:refs/tags/$TAG" "+refs/heads/main:refs/remotes/origin/main"
commit=$(git rev-parse --verify "refs/tags/$TAG^{commit}")
git merge-base --is-ancestor "$commit" refs/remotes/origin/main ||
  fail "$TAG is not on main. Merge it to main first."

github fetch --quiet --no-tags "$url" "+refs/heads/main:refs/mirror/main"
push_main=true
if git merge-base --is-ancestor "$commit" refs/mirror/main; then
  push_main=false # already there, e.g. when the job is run again
elif ! git merge-base --is-ancestor refs/mirror/main "$commit"; then
  fail "GitHub main has commits that $TAG does not. Bring them into main here first."
fi

# The files, the tag, and everything in the history not on GitHub yet: a name that
# was added and later removed is still public once its commits are.
git archive --format=tar "$commit" > "$tmp/tree"
git cat-file -p "refs/tags/$TAG" > "$tmp/tag"
git log --format=raw -p -m --text --no-ext-diff --no-textconv --no-color \
  "refs/mirror/main..$commit" > "$tmp/history"
for part in tree tag history; do
  status=0
  LC_ALL=C grep -aiF -c -f "$tmp/patterns" "$tmp/$part" > "$tmp/count" || status=$?
  case "$status" in
    1) ;;
    0)
      echo "Matches in the $part:" >&2
      LC_ALL=C grep -aiF -f "$tmp/patterns" "$tmp/$part" | cut -c1-200 | sed -n 1,20p >&2 || true
      fail "The $part of $TAG names a private host (see PRIVATE_HOSTS). Nothing was pushed."
      ;;
    *) fail "Could not search the $part." ;;
  esac
done
echo "$TAG is safe to publish."

[ "$mode" = push ] || exit 0
refs=("refs/tags/$TAG:refs/tags/$TAG")
if [ "$push_main" = true ]; then refs+=("$commit:refs/heads/main"); fi
# Never forced: GitHub refuses anything but a fast-forward and a new tag.
github push --atomic "$url" "${refs[@]}"
