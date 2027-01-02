#!/usr/bin/env bash
# Fast-forward a data-only branch. A rerun of an older main commit is a no-op.
set -euo pipefail
file=$1
sha=$(git rev-parse HEAD)
test "$sha" = "$GITHUB_SHA"
python3 - "$file" "$sha" <<'PY'
import json, sys
with open(sys.argv[1]) as stream:
    data = json.load(stream)
if data["sha"] != sys.argv[2] or data["format"] != 1:
    raise SystemExit("Unexpected dashboard revision")
PY

branch=refs/heads/progress-data
set --
if test -n "$(git ls-remote origin "$branch")"; then
  git fetch --no-tags origin "$branch"
  set -- -p "$(git rev-parse FETCH_HEAD)"
fi
if test "$(git ls-remote origin refs/heads/main | cut -f1)" != "$sha"; then
  echo "Skipping superseded revision $sha"
  exit 0
fi
if test "$#" -gt 0; then
  git show FETCH_HEAD:progress.json | python3 tools/progress_history.py "$file"
else
  echo '{}' | python3 tools/progress_history.py "$file"
fi
blob=$(git hash-object -w "$file")
tree=$(printf '100644 blob %s\tprogress.json\n' "$blob" | git mktree)
commit=$(git -c user.name='github-actions[bot]' -c user.email='41898282+github-actions[bot]@users.noreply.github.com' \
  commit-tree "$tree" "$@" -m "chore(progress): refresh checks for ${sha:0:12}")
git push origin "$commit:$branch"
