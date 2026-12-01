#!/usr/bin/env bash
# Record the terminal captures into captures/<name>/. Run inside `nix develop .#demo`.
#
#   capture.sh              every script, and Herdr
#   capture.sh cli-list     one (a file in scripts/, without .py)
#   capture.sh herdr        the Herdr screenshots (macOS with Herdr installed; opens a second window)
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")"

for tool in agg ffmpeg ffprobe jq scree python3; do
  command -v "$tool" >/dev/null || { echo "missing $tool: run inside 'nix develop .#demo'" >&2; exit 1; }
done

# A missing font would silently record in a fallback face.
if [ -z "${MAPLE_FONT_DIR:-}" ]; then
  echo "MAPLE_FONT_DIR is unset: run inside 'nix develop .#demo'" >&2; exit 1
fi

names=("$@")
if [ ${#names[@]} -eq 0 ]; then
  for f in scripts/*.py; do f="${f##*/}"; names+=("${f%.py}"); done
  names+=(herdr)
fi

# The sample project lives in a neutral folder: its path shows up in the JSON on screen. A script
# with DEMO = "repo" uses demo/ in the checkout instead (Claude Code has to trust the folder, and
# it already trusts that one).
neutral=/private/tmp/scree-demo
mkdir -p "$neutral"
cp ../seed.sh ../env.sh "$neutral/"

for name in "${names[@]}"; do
  if [ "$name" = herdr ]; then
    echo "capturing herdr"
    python3 -I herdr/capture.py
    continue
  fi
  script="scripts/$name.py"
  demo="$neutral"
  grep -q '^DEMO = "repo"' "$script" && demo=..
  stage=$(sed -n 's/^SEED = "\(.*\)"/\1/p' "$script")
  "$demo/seed.sh" "${stage:-base}" >/dev/null
  rm -rf "captures/$name"
  echo "capturing $name"
  python3 -I record.py "$script" "captures/$name"
done
