# Drag release regression

The board owns its drag gesture, because a lazy card row can disappear during edge scrolling. When the row owned the gesture, subsequent mouse movement and mouse-up stopped reaching the drag controller. The lifted card and insertion gap remained stuck even though the application still responded.

The opt-in `APP_DRAG_RELEASE_TEST=1` path uses a synthetic long lane and sends mouse events directly to its test window. It verifies the source row has been recycled, pointer updates still arrive, insertion order changes, release persists the expected order, and the drag state clears. It then checks ordinary cross-lane, within-lane and cancelled drops. Controller-only tests do not cover the gesture-owner lifetime.

Run a build with `TEST_TOOLS` (plain `build.sh` includes them), then invoke its executable with:

```sh
APP_STORE="$(mktemp -d /tmp/openboard-drag-release.XXXXXX)/store.sqlite" \
APP_SEED=1 APP_SNAPSHOT=/tmp/openboard-drag-release-shots \
APP_DRAG_RELEASE_TEST=1 /Applications/OpenBoard.app/Contents/MacOS/OpenBoard
```

The focused runner emits `RELEASE` and `DROP` diagnostics and exits. It does not run the full snapshot suite or switch light/dark appearances. Never point it at personal data.
