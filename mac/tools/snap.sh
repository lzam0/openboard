#!/bin/zsh
# Opens the installed app on a fresh sample store in /tmp, saves a light and a
# dark PNG of every page to /tmp/OpenBoard-shots, then quits.
set -euo pipefail
name=OpenBoard
store_dir=/tmp/$name-snap
shots=/tmp/$name-shots

rm -rf "$store_dir" "$shots"
# A crashed run leaves saved window state, and the next launch then blocks on a "reopen windows?" alert.
rm -rf "$HOME/Library/Saved Application State/com.igorsyrbu.openboard.savedState"

APP_STORE="$store_dir/store.sqlite" APP_SEED=1 APP_SNAPSHOT="$shots" \
  APP_CONNECTOR_SAMPLES="${0:A:h:h:h}/samples/connector" \
  "/Applications/$name.app/Contents/MacOS/$name"
