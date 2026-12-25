#!/bin/zsh
# Build with ./build.sh first (test tools required). Uses only a fresh /tmp store.
# Optional argument: a separate release .app, for before/after comparisons.
set -euo pipefail
app=${1:-"/Applications/OpenBoard.app"}
output=$(mktemp -d /tmp/OpenBoard-profile.XXXXXX)
print "Drag profile: $output"
# Launch both baseline and candidate through LaunchServices so a direct executable launch
# cannot silently leave one inactive. The report still records focus changes during the run.
caffeinate -d -u open -n -W -a "$app" \
  --env APP_STORE="$output/store.sqlite" --env APP_SEED=1 \
  --env APP_DRAG_PROFILE="$output/report.json" \
  --env APP_DRAG_PROFILE_PHASES="${APP_DRAG_PROFILE_PHASES:-sweep,down,up}" \
  --env APP_DRAG_PROFILE_ROUNDS="${APP_DRAG_PROFILE_ROUNDS:-3}" \
  --env APP_DRAG_PROFILE_SECONDS="${APP_DRAG_PROFILE_SECONDS:-6}" \
  --env APP_DRAG_PROFILE_CARD_STYLE="${APP_DRAG_PROFILE_CARD_STYLE:-solid}" \
  --env APP_DRAG_PROFILE_NATIVE_SCROLL="${APP_DRAG_PROFILE_NATIVE_SCROLL:-1}" \
  --env APP_DRAG_PROFILE_RASTER_CARDS="${APP_DRAG_PROFILE_RASTER_CARDS:-1}" \
  --env APP_DRAG_PROFILE_COMPOSITE_GLASS="${APP_DRAG_PROFILE_COMPOSITE_GLASS:-1}" \
  --stdout "$output/run.log" --stderr "$output/errors.log"
cat "$output/run.log" "$output/errors.log"
[[ -s "$output/report.json" ]] || { print -u2 "Invalid profile: the app produced no report."; exit 1; }
if grep -Eq '"callbacks"[[:space:]]*:[[:space:]]*0([,[:space:]]|$)' "$output/report.json"; then
  print -u2 "Invalid profile: a phase received no display callbacks. Check the display session and retry."
  exit 1
fi
print "Main-run-loop callback intervals and rendering counters: $output/report.json"
print "These intervals are not GPU presentation times. Compare identical release builds and workloads."
