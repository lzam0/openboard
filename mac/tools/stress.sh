#!/bin/zsh
# Repeats everyday actions in the installed app on a copy of a store in /tmp and prints memory after
# each round: footprint (what Activity Monitor shows), malloc in use, and malloc held.
# Usage: tools/stress.sh [rounds] [actions] [store]
#   actions: comma list of pager,tabs,select,type,search,sheet (default: all)
#   store:   a .sqlite to copy (default: the sample data)
# Extra settings: APP_STRESS_HOLD=<s> keeps the app open at the end (to inspect it with heap or
# footprint), MallocStackLogging=1 records allocation stacks for malloc_history.
set -euo pipefail
name=OpenBoard
rounds=${1:-20}
actions=${2:-}
source=${3:-}
dir=/tmp/$name-stress
rm -rf "$dir" && mkdir -p "$dir"
if [[ -n $source ]]; then
  cp "$source" "$dir/store.sqlite"
  [[ -f $source-wal ]] && cp "$source-wal" "$dir/store.sqlite-wal"
  seed=0
else
  seed=1
fi
APP_STORE="$dir/store.sqlite" APP_SEED=$seed APP_STRESS=$rounds APP_STRESS_ONLY=$actions \
  "/Applications/$name.app/Contents/MacOS/$name" 2>&1 | grep --line-buffered STRESS
