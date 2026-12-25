# Working with OpenBoard tasks

OpenBoard is a local project manager. You can read and change its work items with the `openboard`
command, or with its MCP server (`openboard mcp`). Both use the same rules as the app, every change
shows in the app within a second, and each edit is kept in the task's History.

## Names

- Projects have a key: `WEB`. Use it wherever a project is asked for (the name works too).
- Tasks have an id: `WEB-12` (project key, dash, number). Ids never change.
- Status is a lane. Use the lane name ("In Progress", "Review") or a status word:
  `backlog`, `todo`, `doing`, `done`. A project may have several lanes of one status.
- Labels and modules are named per project. Unknown names are refused with the list of real ones;
  run `openboard projects` to see them, or create them with `label-add` / `module-add` (`create_label` / `create_module`).
- Priority: `none`, `low`, `medium`, `high`, `urgent`. Type: `task`, `bug`, `feature`, `improvement`.
- Due dates are `YYYY-MM-DD`.
- Sprints (cycles) are named per project, like `Sprint 3`. Wherever a sprint is asked for, `current`
  (the running one) and `next` (the first planned one after it) work too. A sprint is `planned`,
  `active`, or `overdue` by its dates until it is completed. `cycle-report` judges it by task count
  against an even pace (within 10 % of the scope, at least one task, is on track) and projects the
  finish from the pace of the last three completed sprints blended with this one's.

## Command

Every command prints JSON. Errors go to stderr with exit code 1 and say what to fix.

```
openboard projects                                  projects, keys, lanes, labels, modules
openboard repository WEB /absolute/path/to/repo     link local working tree (empty path unlinks)
openboard tasks WEB [--status doing] [--label Bug] [--module Launch] [--cycle current] [--blocked] [--all]
              [--archived] [--agent claude] [--session working]
                                                    open work items in board order (--blocked shows only blocked items,
                                                    --all adds done, --archived lists the archived ones instead;
                                                    --cycle lists that sprint's items, done included)
openboard next [WEB] [--label Bug] [--module Launch] [--cycle current]
                                                    top open To Do item by priority, due date, and position
openboard show WEB-12                               one item with notes, links, attachments, and change history (each entry includes `actor`)
openboard search "header bug" [--limit 20]          search every project
openboard add WEB "Title" [--notes …] [--status todo] [--priority high] [--type bug]
              [--commit-id abc1234]
              [--due 2026-12-01] [--label Bug] [--label Design] [--module Launch] [--cycle current] [--top]
openboard label-add WEB "Perf" [--color orange]     create a label in a project
openboard module-add WEB "Checkout" [--description …] create a module in a project
openboard label-edit WEB Bug [--name …] [--color …] rename or recolor a label
openboard module-edit WEB Launch [--name …] [--description …]
openboard cycles WEB [--all]                         sprints with dates, state, goal, and task counts (--all adds completed)
openboard cycle-add WEB ["Sprint 4"] [--start 2026-12-28] [--end 2027-01-10] [--goal …]
                                                    a sprint; by default "Sprint N", two weeks from the Monday on or
                                                    after today or the day after the last sprint ends
openboard cycle-edit WEB "Sprint 4" [--name …] [--start …] [--end …] [--goal …]
openboard cycle-start WEB [SPRINT]                  start a planned sprint today (default: the next one); one runs at a time
openboard cycle-complete WEB [SPRINT] [--to next|backlog|SPRINT]
                                                    complete it (default: current) and move its unfinished items to the
                                                    next sprint (made if missing), another, or out of every sprint
openboard cycle-carry WEB FROM next|backlog|SPRINT  move a sprint's unfinished items without completing it
openboard cycle-delete WEB SPRINT --yes             delete a sprint; its items stay, out of any sprint
openboard cycle-report WEB [SPRINT] [--today …]     how a sprint is going (default: current): a burn-up by
                                                    task count, behind / on track / ahead, the pace and
                                                    projected finish, and what to move, unblock, or start
                                                    when it falls short (suggestions only; nothing changes)
openboard project-add "Mobile App" [--key APP] [--icon …] [--color teal]
openboard project-edit WEB [--name …] [--key …] [--icon …] [--color …] [--notes …]
openboard lane-add WEB Review --status doing [--index N]
                                                    a board lane (todo, doing, done); N counts from
                                                    0 after the backlog
openboard lane-edit WEB Review [--name …] [--status …] [--index N]
                                                    tasks in it follow a new status
openboard edit WEB-12 [--title …] [--notes …] [--append-notes …] [--status doing]
              [--priority …] [--type …] [--due 2026-12-01 | --no-due]
              [--commit-id abc1234 | --no-commit-id]
              [--label …]… [--add-label …] [--remove-label …] [--module … | --no-module]
              [--cycle … | --no-cycle]
              [--agent-session blocked | working --agent claude --claim KEY]
openboard claim WEB-12 --agent claude [--force]     take it before you start: moves it to In Progress;
                                                    prints the claim KEY, yours alone
openboard release WEB-12 [--agent claude --claim KEY]
                                                    hand it back unfinished, for another agent
openboard move WEB-12 "In Progress"                 same as edit --status
openboard done WEB-12                               move to the Done lane
openboard archive WEB-12                            hide it from the board; kept, with its history
openboard restore WEB-12                            bring an archived item back to its lane
openboard history WEB-12 [--actor codex]            the item's History; each entry has a `change` id
openboard history WEB [--actor codex]               History of the project, its lanes, labels, modules
openboard restore-change t12                        set back the value that History entry set, as a
                                                    new edit (brings back an item deleted elsewhere)
openboard link WEB-12 blocks WEB-15                 link items (`blocks`, `relates`) or add `evidence` (<url-or-path>)
openboard unlink WEB-12 <link-id>                   remove a link by its id from `show`
openboard attach WEB-12 /path/to/file [--name …]    copy a local file (up to 100 MB) onto an item
openboard attachments WEB-12                        list an item's attachments with `path` and `exists`
openboard detach WEB-12 <attachment-id>             remove an attachment by its id from `show` or `attachments`
openboard connect WEB-12 github "o/r#24" [--url …]  for connectors (command only): tie an item to one
                                                    outside item per connector (again moves it)
openboard connections [WEB-12] [--connector github] [--outside-id "o/r#24"]
                                                    outside links; with --outside-id, the item it's tied to
openboard connect-state WEB-12 github '{"title":"…"}'
                                                    what both sides last agreed on ('' clears)
openboard disconnect WEB-12 github                  untie it; nothing changes over there
openboard delete WEB-12 --yes                       delete for good (no undo); prefer archive
openboard export [FILE] [--project WEB]             all data, or one project, as an export file
                                                    (printed when there is no FILE)
openboard import FILE [--replace --yes]             add an export file's items (same ids are
                                                    overwritten); --replace deletes everything first;
                                                    attached files come back from `attachments/`
                                                    beside FILE or from the app's backups
openboard import-file WEB export.csv                import Jira CSV, Linear CSV, or GitHub gh JSON offline
openboard changes [--since SEQ] [--follow] [--skip-device ID] [--connector NAME]
                                                    every change after SEQ, one JSON line each
                                                    (--follow keeps printing new ones; leave out
                                                    what device ID made), for sync and connectors;
                                                    --connector starts at its saved position and
                                                    leaves out its own writes (OPENBOARD_ACTOR=NAME)
openboard connector-state github [--position SEQ] [--set KEY=VALUE]… [--unset KEY]… [--clear]
                                                    what a connector keeps on this device: its place
                                                    in the feed and small values (not synced or
                                                    exported); in a batch it saves with the writes
openboard apply < CHANGES                           apply change lines from another device: per
                                                    field the newest edit wins, older ones are kept
                                                    in History
openboard discard-changes --after SEQ               take back this device's own changes after SEQ
                                                    that were never sent (for sync connectors)
openboard batch < CALLS                             many calls, one transaction: JSON lines like
                                                    {"tool": "update_task", "args": {"id": "WEB-12", …}};
                                                    "$1.id" is call 1's answer's id; the first failure
                                                    saves nothing (no delete, detach, export, or import)
openboard connector list | show ID                  installed connectors, their settings and last run
openboard connector add FOLDER [--yes]              shows what it asks for; --yes adds it (an update
                                                    keeps its settings and secrets)
openboard connector set ID KEY [VALUE] [--project P] [--unset]
                                                    a setting; a secret is read from stdin
openboard connector enable|disable ID [--project P] turn it, or its work for a project, on or off
openboard connector every ID 10m|"0 9 * * 1-5"|default
                                                    run a scheduled connector less often, or at the
                                                    times of a cron line (local time)
openboard connector run ID [--check | --options NAME | --action ID [--input PATH]]
openboard connector log ID | remove ID --yes
openboard connector reset ID --yes                  back to just added: settings, secrets, schedule,
                                                    and what it keeps (`connector-state`) go; it's off
openboard connector serve                           run turned-on connectors by their mode until stopped
                                                    (when the app isn't open; one of the two at a time)
openboard mcp                                       run as an MCP server on stdin and stdout
```

A connector is a folder with `connector.json` and a program, kept beside the store (`Connectors/`).
When it runs, it gets `OPENBOARD` (this command), `OPENBOARD_STORE`, `OPENBOARD_CONNECTOR`, and
`OPENBOARD_ACTOR` set to its id, its settings as JSON on stdin, and may only make the calls its
permissions allow (`read`, `write-tasks`, `links`, `create`, `delete`, `apply`).

Notes are Markdown (headings, lists, `- [ ]` checklists, quotes, code, bold, italic, links); the app shows them formatted.

Attachments are local copies (up to 100 MB) stored in `attachments/` beside the database; `attachments` and `show` include each file's `path` and `exists` flag, and `detach` / `remove_attachment` refuse ids from another item.

Link each project to a local Git working tree in Project Settings or with `openboard repository`. Commit IDs resolve to a full commit hash and Git's exact committer timestamp (ISO 8601 with timezone). The timestamp is read-only; only its visibility changes. The UI shows seven characters and copies the full hash; agent output and exports retain the full hash. `--no-commit-id` unlinks the commit and clears its derived timestamp. Repository paths are machine-local and excluded from exports. Existing resolved commits remain readable when the repository is offline.

`--label` repeats; on `edit` it replaces all labels, while `--add-label` and `--remove-label`
change some. `--append-notes` adds a paragraph to the notes; prefer it to rewriting `--notes`.
Each change records an `actor` in History: set `OPENBOARD_ACTOR` on the CLI (defaults to `"cli"`),
while MCP records the client's `clientInfo.name` and app edits record `""`.

## MCP

Add it to Claude Code with `claude mcp add openboard -- openboard mcp`. Tools: `set_project_repository`, `list_projects`,
`list_tasks`, `next_task`, `get_task`, `search_tasks`, `create_task`, `create_tasks`, `create_label`, `create_module`,
`list_cycles`, `create_cycle`, `update_cycle`, `start_cycle`, `complete_cycle`, `carry_cycle`, `cycle_report`, `update_task`, `claim_task`, `release_task`, `archive_task`, `restore_task`, `link_task`, `unlink_task`,
`list_attachments`, `add_attachment`, `remove_attachment`, `get_history`, `restore_change`. They take the same fields as the command, in snake_case (`append_notes`,
`add_labels`, `include_done`, `include_completed`, `archived`, `agent_session`, `blocked`). Sprint tools and the
`cycle` field take an optional `today` (`YYYY-MM-DD`) for scripts; it defaults to this computer's date. There is no
delete tool (sprints included): archive instead, which
the user can undo in the app. Export, import, connector links (`connect` and the rest), and creating or editing
projects and lanes (and editing labels and modules) are on the command only;
`get_task` shows an item's `outside_links`.

## Claiming work

When more than one agent works on a board, claim an item before you start, so no other agent takes
it. `claim_task` with your agent name (`claude`, `codex`; letters, digits, `.`, `-`, `_`) moves the
item to In Progress and marks it `working` for you; the board shows who holds it. The answer has a
`claim` key, given only to you: keep it for as long as you hold the item, and never use a key you
didn't get from your own claim. Another session with the same agent name has its own key, so it
can't take or change your claim. If another agent or session holds the item, the claim is refused:
pick another item. Set `agent_session` to `blocked` (with your `agent` and `claim`) when you're stuck
and keep the item; claiming it again with your `claim`, or setting `working`, goes on. When you
finish, move it to `done`, which ends the claim; to stop without finishing, `release_task` it with
your `agent` and `claim`. `force` takes over an item another agent or session left behind (a lost
key included); use it only when the user asks. To see what you hold, list your items with `agent`
and `session`.

## Good habits

- Read before you write: `show` the task, or `tasks` the lane, so you don't duplicate work.
- Keep titles short and put detail in notes. Add what you did with `append_notes`.
- Claim a task (or move it to `doing`) when you start it and move it to `done` when it's finished.
- The data is the user's own. To get rid of a duplicate or dropped item, archive it; delete only
  when the user asks.

## Where the data is

`~/Library/Application Support/OpenBoard/OpenBoard.sqlite` on a Mac, `~/.local/share/OpenBoard/OpenBoard.sqlite`
on Linux, and `%APPDATA%\OpenBoard\OpenBoard.sqlite` on Windows. Pass `--store <path>` or set
`OPENBOARD_STORE` to use another file, for example a copy in `/tmp` for trying things out.

<!-- The app's built-in guide (`openboard help`, the MCP server's instructions) ends above this line. -->

# Working on OpenBoard's code

For agents and people changing OpenBoard itself. OpenBoard is a local project manager for one person.
The macOS, Windows, and Linux apps share a Rust core and SQLite file format.

## Layout

- `core/` Rust crate `openboard-core`: models, rules, SQLite (`rusqlite`, bundled), JSON export and import. All logic and validation live here.
  - `src/store.rs` the `ProjectStore` object exported to Swift; task edits record a `TaskChange` each (the task's history). `src/db.rs` schema migrations and queries. `src/transfer.rs` export and import. `src/search.rs` the ⌘K search: every word must match somewhere (title, notes, id, labels, module, cycle, project), ranked, any script.
  - `src/agent.rs` what agents use: tools (`list_projects`, `list_tasks`, `get_task`, `search_tasks`, `create_task`, `update_task`, `claim_task`, `release_task`, `archive_task`, `restore_task`, `link_task`, `unlink_task`, the connector links for the command only (`connect_task`, `list_connections`, `set_connection_state`, `disconnect_task`, kept in `outside_link`; `get_task` shows them), `get_history`, `restore_change`, plus `delete_task` for the command only: agents archive instead) that take names people see (`WEB-12`, lane names, label names), the MCP handler, and the command-line parser. `src/bin/openboard.rs` is the `openboard` command (`openboard mcp` serves MCP on stdio). The first part of `AGENTS.md` (above its marker line) is the guide built into the binary (`openboard help`, MCP `instructions`), so keep it in step with the tools.
- `mac/` the macOS app: `Package.swift`, `Info.plist.in`, `build.sh`, `Sources/`, `Tests/`, `tools/` (`snap.sh`, `stress.sh`, `make_icon.swift`). Run `swift build` and `swift test` from inside it. A `build.sh` at the repo root only calls `mac/build.sh`, and the DMG still goes to `dist/` at the root. Names below that don't start with `core/`, `linux/`, `windows/`, `samples/`, or `site/` (`Sources/`, `tools/`, `build.sh`) are inside `mac/`.
- `mac/Sources/OpenBoardCore/` and `mac/Sources/OpenBoardCoreFFI/include/` are generated by `mac/build.sh` (UniFFI). Never edit them; they are git-ignored.
- `mac/Sources/OpenBoard/` the SwiftUI app. `AppModel.swift` holds state and calls the store (projects, labels, modules, and lanes in `AppModel+Projects.swift`; work items, export, and import in `AppModel+Tasks.swift`); views stay thin. The loaded arrays are written only in `AppModel.swift` (`reload`, the `replaceLocally` helpers), and `attempt` wraps every store call so a failure shows as `errorMessage`. `Entry.swift` is `@main`: the app, or the agent command when started as `openboard`.
  - Window (`ContentView.swift`): no title bar and no split view. The sidebar and the page sit side by side on one background (sidebar material plus the project theme); the page is a rounded card inset by the page frame (Settings > Appearance, ⌥⌘F), so sidebar and frame read as one surface. The sidebar resizes by its edge (210 to 320 pt) and hides with ⌘S or the sidebar button (`model.isSidebarVisible`); the traffic lights and the sidebar button (`CornerSidebarToggle`) stay in the window's top left corner either way, the page's top row moves in to clear them while the sidebar is hidden (`pageLeadingRoom`), and the hidden sidebar peeks in from the left edge. The selected work item opens in `TaskPanel` (`TaskDetailView.swift`) on the right, on the same background, with Details and History tabs. Title and notes save after a 2 s pause, on Return, on leaving the field, or with the ✓ that shows while they're unsaved; everything else saves at once. The store folds a title or notes change into the previous one to the same field within a minute (`record_text`), so History shows one entry per edit. Replacing the `.sidebar` command group drops groups placed `before: .sidebar`, so the View menu items all live in one `CommandGroup(replacing: .sidebar)`.
  - Navigation: the sidebar (`SidebarView.swift`) works like Arc's Spaces: one project page at a time (its tabs Overview, Board, Sprint, Modules, Labels, then pins, modules, and labels), project icons along the bottom. `SpacePager.swift` slides pages on a two-finger swipe (a local scroll-event monitor, since SwiftUI has no trackpad swipe), the mouse's back and forward buttons over the sidebar (the same monitor, `.otherMouseDown`, buttons 3 and 4, one project per press), or icon click; pages trail the fingers on a short spring and give way past 45 %, release plays a set-length timing curve, the content switches at 80 % of a slide's duration, when the page has about 1 % left to travel, while the pages keep their own anchor until it ends (timers, not SwiftUI animation completions, which didn't fire reliably), and only the small pager views read the offset, so nothing heavy redraws mid-slide. `SpaceTheme.swift` holds each project's theme (up to three colors, Auto/Light/Dark sidebar, intensity, grain) and blends two themes by the pager's progress over sidebar and window. `ThemeEditor.swift` is the Arc-style editor popover; it previews live and saves on close. `NewProjectPage.swift` is the New Project form: a sidebar page after the last project (`SpacePager.draftID`, a "+" page on overscroll), backed by `model.projectDraft` and saved only by Create (`create_project_from`). `ProjectMenu.swift` is the one project menu everywhere (its items are data, `ProjectMenu.items`, so `AppKit/SidebarMenuFallback.swift` can show them as an AppKit menu when a right-click in the sidebar brings up no SwiftUI menu); `SpaceBar.swift` is the bottom bar: the project list on the left, the projects in the middle as dots like Arc's (four show, more scroll; the current one shows its icon), New Project on the right; `IconPicker.swift` is Arc's space icon picker (Emoji with search and categories, Icon with filled symbols, trash to clear); project icons never sit on a color tile; a project without an icon (the picker's trash) shows a folder on pages and a dot in the bottom bar; `ProjectList.swift` is the list of all projects (⌘P, the list button in the bottom bar); `ManageProjectsView.swift` reorders, archives, and restores. `Pins.swift`: pinned tasks, cycles, and modules, and `SidebarSection` (folding titles). `PaletteCommand` (`PaletteCommands.swift`) lists the commands ⌘K can run. Liquid Glass goes through `Theme.swift`: `liquidGlass(in:)` for surfaces (cards, the task panel's groups), `glassButton()` and `glassMenu()` for buttons and menus (`GlassCapsuleButtonStyle`, a capsule of glass sized by the control size; prominent tints it with the accent; bordered on macOS 15). Every button and menu we style is glass (except the bottom bar's two end icons, bare like Arc's): icon-only ones round (`glassButton(circle: true)`, `glassMenu(circle: true)`), text ones capsules; tabs are `GlassTabs`, dates `GlassDatePicker`, the ⌘K panel and Home/Overview/Modules/Labels cards glass. No `.borderless`/link-style buttons, materials, or segmented pickers in the app's own UI. Native controls (forms, toggles, sliders, Settings, alerts) already draw in the macOS 26 style. Settings › Appearance › Interface style (`SettingKey.interfaceStyle`) turns all of that solid: `liquidGlass(in:)` then draws the control background and a hairline, like a solid board card, so nothing else calls `glassEffect`. Board cards keep their own setting and pass it as `style:`. `mac/tools/snap.sh` can't capture glass (and pages with glass menus come out without their header), so check glass on screen. Solid does show: `solid-*.png`, with `INTERFACE` lines that count each page's glass layers (0 as Solid), and `APP_SET=interfaceStyle=solid` takes every other shot solid too. Tab views live in `ProjectView.swift` and `PlanningViews.swift`. Cycles (sprints) are in the core and on the command and MCP (`core/src/sprint.rs`, the cycle tools in `agent.rs`). The Sprint tab (`SprintView.swift`, actions in `AppModel+Cycles.swift`) shows one sprint at a time (`model.sprintCycleID`, else the core's `current_cycle`): a picker, its state, dates, goal, and done count over the board filtered to its items (`matchesFilters`), with New Sprint… (⌃⌘S, prefilled by `suggest_cycle`), Start Sprint (⌃⌘B), and Complete Sprint… (⌃⌘E, a sheet that picks where unfinished items go) in the Project menu; the task panel and work item sheet have a Sprint field, and ⌘N on the tab starts the item in the shown sprint. Under the summary, `SprintSchedule.swift` shows the core's `cycle_report` (kept as `model.sprintReport`, read again on every reload): a Swift Charts burn-up, the status against an even pace with the projected finish, and its suggestions; Move sends work to the next sprint (`moveToNextSprint`, which makes one if there is none), and nothing else changes data. Sprint rules (one running at a time, unique names, the next sprint) stay in the core. `SPRINT` lines and `sprint-*.png` check it. Work items show as Kanban (`BoardView`, backlog as the first column) or List. `TaskPanel` is the inspector, `NewTaskSheet` the create modal, `SearchPalette` the ⌘K search across all projects (projects, work items, modules) and command bar. Notes are Markdown, edited like Obsidian's Live Preview (`Markdown.swift`): `MarkdownEditor` is an AppKit text view (TextKit 1) where the line with the caret shows its Markdown and the other lines, or all of them once focus leaves, show formatted; `MarkdownStyler` sets the styles and marks characters to hide or draw as a bullet or box, and the layout manager delegate does the hiding. Headings, lists, checklists, quotes, fenced and inline code, rules, bold, italic, strikethrough, links; ⌘B and ⌘I wrap the selection. A fenced block (```` ```yaml ````) is one rounded panel drawn behind its lines (`drawBackground`), with a copy button, the language as its label, and colors from `SyntaxHighlighter` (keywords, strings, numbers, comments, keys, tags; per line, about 25 languages). The editor is as tall as its text (`sizeThatFits`) between `minHeight` and `maxHeight` (220 to 460 in the work item sheet, in the task panel from 150 down to the panel's bottom, at least 360), then scrolls inside its box with a scroller; sizing the editor itself keeps it top aligned (a `.frame` around it would center it), and its text and placeholder colors resolve against the project theme appearance, not the system one. `NOTESFIT` lines and `edit-work-item-long-*.png` check it in the sheet, `NOTESFILL` lines and `task-panel-notes-*.png` in the panel. `MARKDOWN` lines and `notes-editing-*.png` check it. `NewTaskSheet` is the work item sheet (820 wide): it creates a new item (`TaskDraft`), or edits a selected one opened from the task panel's expand button or Task › Open… (⌘O) (`TaskDraft(editing:)`, saved by `AppModel.apply`). Return in the title creates or saves. Shared card parts and menus: `TaskParts.swift`; chips, type and priority icons, palette, and `FlowLayout`: `Theme.swift`.
  - Board dragging (`BoardDrag.swift`) is a plain `DragGesture`, not system drag and drop: the lifted card is a live overlay. On release the task moves at once (lanes reflow while the overlay glides, 0.17 s on a timing curve, not a spring, so it ends on time), the real card waits invisible in its slot, and it takes the overlay's place in the same frame. System drag and drop drops its image on mouse-up and the card reappears elsewhere, which reads as a jump. Lane items carry their own bottom gap instead of stack spacing, so a collapsed dragged card leaves no gap. `mac/tools/snap.sh` logs `DROP` lines; every gap must be 0.
  - The Dock icon (`DockIcon.swift`) is always set at run time (256 px in an 8-bit context, 256 KB), even when it matches the icon `mac/build.sh` baked in (`OAIconStyle`, `OAIconLook`), so it never shows in macOS 26's gray box for icons it can't use as they are. The bundle's `.icns` (`AppIconBundleArt`) stays out of that box too: full-color PNGs (macOS 26 boxes grayscale ones), the tile on the 824-in-1024 grid, no shadow or outline. Check with `NSWorkspace.shared.icon(forFile:)` on a fresh copy with its own bundle id (icons are cached).
  - App icons: 10 drawn styles in black and white, each in a Light look (white tile) and a Dark look (black tile), in `AppIconArt.swift` (shared with `mac/tools/make_icon.swift`, so SwiftUI only, no SF Symbols: their license bars icon use). Settings › Icon picks style and look; the look is the user's choice and doesn't follow the system's dark mode. `DockIcon.swift` shows the choice in the Dock. `mac/build.sh` bakes the choice (or `APP_ICON=<style>`, `APP_ICON_LOOK=light|dark`) into the `.icns`.
  - Settings: keys, defaults, and option enums in `Settings.swift`; the window in `SettingsView.swift`, laid out like System Settings: the panes in a fixed 200 pt sidebar under a search field (⌘F), the pane on the right on one surface with its title (the toolbar background is hidden), in an 880 by 700 window that resizes down to 720 by about 400 (Esc clears a search, then closes it); a pane taller than that scrolls. The sidebar doesn't resize or fold: `navigationSplitViewColumnWidth` (min = max; it only takes effect as the sidebar's outermost modifier) fixes its width, and `FixedSidebar` (`AppKit/`) keeps the AppKit split view item from collapsing, which SwiftUI turns back on as it updates. `SettingsWindowSetup` (`AppKit/`) makes the window resizable. The search field (`SidebarSearchField`, an `NSSearchField` in `AppKit/`) sits above the panes' list, not in it: `.searchable(placement: .sidebar)` makes it the list's first row, which scrolls and bounces with the panes. `SettingsCatalog.swift` lists every control with its label, pane, and search keywords; the window takes its labels from it and each row carries `.settingAnchor` (an id to scroll to and the highlight). Typing in the sidebar lists the matches by pane, and picking one, or Return for the first, opens its pane, scrolls to the row, and highlights it; ⌘K finds settings too and hands one over through `model.revealedSetting`. `SETTINGS` lines check both; per-project name, key, icon, color, and labels in `ProjectSettingsView.swift`; its Save and Edit Theme… write the project, renamed labels, and a typed new label in one transaction (`save_project_settings`), so a refused key writes none of it and the typed text stays. Views read settings with `@AppStorage`; the model reads `model.defaults`. Test runs use their own cleared defaults suite. Connectors: Settings › Connectors (`ConnectorsSettings.swift`, the manifest-drawn fields in `ConnectorFields.swift`, per project in `ProjectConnectors.swift`) goes through `AppModel+Connectors.swift` to the core's `ConnectorHub` (`core/src/connector/app.rs`); connector secrets live in one shared item in the system's password store (`core/src/connector/secrets.rs`; one access prompt, changes under a lock file), the app runs the scheduler while it's open unless `openboard connector serve` holds it, polls `generation()` in its 1 s loop, and adds each connector's fields to `SettingEntry.connectorEntries` for search and ⌘K.
  - Design: task ids like `WEB-12`, type icons, colored state icons, signal-bar priorities, bordered property chips, Filters and Display menus, cycles and modules. Keep it lean: no members, views, pages, or analytics dashboards.
- `linux/` the Linux app, crate `openboard-linux`: GTK 4 through `gtk4-rs`, no libadwaita, on the same core by path. One executable, `openboard`: the window without arguments, the agent command with them.
  - `main.rs` holds `State` and `App`. There is no widget state to keep in step: `App::refresh` reloads from the store and rebuilds sidebar, page, and task panel on the next idle (a board is a few hundred widgets). Scroll positions survive through named `Adjustment`s (`App::adjustment`); the task panel is rebuilt only when what it shows changes (`panel::Key`), so typing and focus survive, and its fields save by reading the task at that moment (`App::edit_task`), never a copy from when the widget was built.
  - `assets.rs` what the binary carries: the Inter font (`fonts/`, SIL OFL), loaded for this process only through fontconfig before GTK starts, and the app icons from `site/shared/icons` for Settings; the first run of a bare binary puts the icon where launchers look.
  - `ui.rs`: widget builders, the icons (drawn with Cairo on a 16 by 16 grid in the text color: no icon theme, no image files), colors, dates, and `stylesheet`, which mixes each project's theme into opaque named colors in front of `style.css`. CSS classes carry an `ob-` prefix because desktop themes style `.card`, `.sidebar`, and `.title`; the provider sits above the user's `gtk.css` for the same reason.
  - `pages.rs` Home, Overview, Kanban, List, Modules, Labels, archived items. `panel.rs` the task panel. `dialogs.rs` prompts, the work item and project forms, Settings, Ctrl K, export, import. `sidebar.rs`.
  - It draws with Cairo unless `GSK_RENDERER` is set (the numbers are in the README and beside the line in `main`). Below 1100 px wide (`State::compact`, half a screen when tiled) the sidebar gives way to an open task panel and Home stacks.
  - Check: `cd linux && cargo test && cargo clippy --all-targets`, then look at the window in light and dark with `OPENBOARD_STORE` on a copy in `/tmp`. `linux/install.sh` builds and installs for the user; in a release download it installs the binary beside it (`release.yml` packs it).
- `samples/sample-data.json` is an export file with test data (5 projects, cycles, modules, labels). A Rust test imports it, so keep it in step with the export format.
- Agent claims: a task's `agent` and `agent_session` (`working`, `blocked`, `idle`, or empty) change only through `claim_task`, `release_task`, and `set_agent_session` in `store.rs`, which take an expected owner (agent name and claim key) and check it inside the transaction. The claim key (`agent_claim`, made by `claim_task` and cleared when the claim ends) tells apart two sessions with one agent name; only the `claim_task` answer shows it, and it is never exported or sent over the C ABI. Every agent is its own process with its own connection, so the store opens its connection with `BEGIN IMMEDIATE` as the default: a write transaction takes the file's write lock before it reads, and a store method that changes tasks, lanes, or their order reads what it changes inside its transaction. `upsert_task` leaves both columns alone on an existing row, so a save from an older copy can't undo a claim. Every path that finishes or archives a task (moves, lane retypes and deletes, archive) ends its claim through `end_claim_if_finished`. Import keeps a claim live in the store, brings a file's held claims in as `idle`, and drops invalid names. The apps show who holds an item and can release it (naming the agent they show); they never claim.
- Lanes: every project has one Backlog lane plus board lanes typed To Do, In Progress, or Done. A task's status is always its lane's type; Rust keeps them in sync.
- `site/` the website: one landing page (`index.html`, `styles.css`, `main.js`, and `theme.js`, a working copy of the theme editor that recolors a small window), plain HTML/CSS/JS with no build step, showing the app's light look. `site/shared/` holds `facts.js` (the numbers and links), `clips/` (videos), `shots/`, and `icons/`. Downloads link to `releases/latest/download/OpenBoard.dmg`.

## Toolchain

- Command Line Tools only, no Xcode. Rust via Homebrew `rustup` (keg-only: `/opt/homebrew/opt/rustup/bin`; `mac/build.sh` adds it to PATH).
- Use `@ViewState`, not `@State`: the `@State` macro needs Xcode's SwiftUIMacros plugin. See `ViewState.swift`.
- Run cargo from inside `core/` so `core/.cargo/config.toml` (macOS 15 deployment target) and `core/uniffi.toml` apply.
- Minimum macOS 15: keep `mac/Package.swift`, `mac/Info.plist.in`, and `core/.cargo/config.toml` in sync.

## Build and check

- Rust tests: `cd core && cargo test`. Every rule gets a test here first. The core is formatted with `cargo fmt` (`core/rustfmt.toml`) and has no clippy warnings; CI checks both (`cargo clippy --all-targets -- -D warnings`).
- CI is one workflow per part, each started only by the paths it builds from (`paths:` on push to `main` and on pull requests; any of them can also be run by hand), so a Windows-only or Linux-only change doesn't wait for a Mac runner. `core.yml` (Core: fmt, clippy, tests on Linux) runs for `core/**`, `samples/**`, and `AGENTS.md`, which the core reads with `include_str!`; `mac.yml` (Mac: `SIGN_IDENTITY=- mac/build.sh` on `macos-26` with the newest Xcode) adds `mac/**`; `linux.yml` (Linux: fmt, clippy, tests with GTK 4) adds `linux/**` and `site/shared/icons/**`, which the binary carries; `windows.yml` adds `windows/**` and `LICENSE`, which the app ships. Each also runs when its own file changes, and a newer push to the same branch cancels its older run. When a build starts reading a file outside these paths (an `include_bytes!`, a `../` in a project file), add that path to its workflow, or a change there ships untested. `release.yml` ignores all of this: a `v*` tag builds and attaches every platform. Mac runners can be short: a job GitHub never starts fails with "not acquired by Runner"; re-run it.
- Agents: the command is the app's own executable started under the name `openboard` (`Entry.swift` checks the name and calls `run_command_line`, which is `core/src/cli.rs`; `src/bin/openboard.rs` is the same for `cargo run` and CI). `mac/build.sh` makes `OpenBoard.app/Contents/Helpers/openboard` a link to `MacOS/OpenBoard` (not in `MacOS/`: the disk ignores case) and links `~/.local/bin/openboard` to it. As an MCP server it rests at about 2 MB. It writes the real store by default; test it with `--store` on a copy in `/tmp` (copy the `-wal` file too). The app polls `PRAGMA data_version` once a second and reloads when another connection wrote; `mac/tools/snap.sh` checks this and logs `AGENT` and `ARCHIVE` lines. Archived tasks (`archived_at`) are left out of `tasks`, search, and the board; `archived_tasks` lists them.
- Build and install: `mac/build.sh` installs `/Applications/OpenBoard.app` (`--open` restarts the app, `--prototype` installs `/Applications/OpenBoard Prototype.app` instead: its own bundle id and settings, a PROTOTYPE band on the icon (`isPrototype` in `AppIconArt.swift`, `Launch.isPrototype`), and a fresh copy of the data in `OpenBoard Prototype/` on each build, so a new migration never reaches the real store; it leaves `~/.local/bin/openboard` alone, `--dmg` writes `dist/OpenBoard-<version>.dmg`, `--clean` removes all build output and stops). `VERSION=x.y.z` stamps a version (the release workflow passes the tag). Local builds sign with the Mac's Apple Development certificate when it has one, so the Keychain's "Always Allow" for connector secrets lasts from build to build (an ad hoc signature changes with every build); `--dmg` and CI stay ad hoc unless `SIGN_IDENTITY` names a certificate (`SIGN_IDENTITY=-` forces ad hoc). The release job signs with the project's own self-signed certificate ("OpenBoard Release Signing", from the `MACOS_CERT_P12` and `MACOS_CERT_PASSWORD` secrets) so the signature, and with it the Keychain's "Always Allow", stays the same from release to release; it is not a Developer ID, so macOS still asks to Open Anyway once. Release builds stay small: symbols stripped (`strip`), the snapshot and stress runners and sample data left out of shipped builds (`--dmg`; plain `mac/build.sh` keeps them for `tools/`), Rust at `opt-level = "s"` (10 % slower than 3 on a 4,000-task search, `"z"` was 60 %), Swift at `-Osize`, and the system SQLite instead of a bundled copy (macOS only; Linux CI bundles it). The shipped app is 5.9 MB (`mac/build.sh --dmg`; a local build with test tools is 6.4 MB). After changes that could move the size or idle CPU and memory, measure again and update `site/shared/facts.js` and the README table.
- Memory: `mac/tools/stress.sh [rounds] [actions] [store]` repeats everyday actions (`Testing/StressRunner.swift`; `APP_STRESS_VIEWS=1` counts the window's AppKit views and layers) and prints footprint and malloc per round; it must level off, not climb. The opt-in actions `theme`, `icon`, `plist`, `sheets`, and `sidebar` open and close those (`popovers alive` should stay 0 or 1); `menu`, `swipe`, and `overlays` scan the sidebar with right-clicks (`RIGHTCLICK` lines) after slides, swipes, popovers, and sheets. SwiftUI's `TextField` leaks a few observers each time it joins the window, so fields shown often use `PlainTextField` (`AppKit/`), and views that show one item after another keep their identity instead of `.id(item)`. SwiftUI's `.popover` keeps every popover it showed alive (1 to 3 MB each), so popovers use `appKitPopover` (`AppKit/AppKitPopover.swift`). Board lanes stack their cards lazily. Sidebar rows are tap targets, not `Button`s (a button adds a focus view and focus ring per row). What memory measurement showed, so it isn't redone: an empty window is about 26 MB, the sidebar adds 7 to 9, Home 6 to 7, a board 13 to 15; Liquid Glass costs 0 to 3 MB, SwiftUI `Menu`s 0.4 MB on a board, and allocator settings (`MallocNanoZone`, `malloc_zone_pressure_relief`) nothing. The traffic lights sit at the roomier toolbar position (`TrafficLights` in `AppKit/MainWindow.swift` moves them, since SwiftUI drops a toolbar from a hidden title bar; `WINDOW` lines). The window opts out of Resume (`ApplePersistenceIgnoreState`, `isRestorable = false`): AppKit photographed the whole window after each change (38 MB at a time); `MainWindowSetup` saves the frame by name.
- After every UI change: `mac/tools/snap.sh`, then look at `/tmp/OpenBoard-shots/*-light.png` and `*-dark.png`.
- Tests, seed data (`APP_SEED=1`), and snapshots run only against `APP_STORE` in `/tmp`. Their code lives in `mac/Sources/OpenBoard/Testing/`, compiled only with `TEST_TOOLS` (`TestTools.swift`); `APP_SET=key=value,…` starts a test run with other settings. Never touch the real store in `~/Library/Application Support/OpenBoard/`.
- A change is done when `cargo test` passes, `mac/build.sh` shows no warnings, and you looked at the light and dark snapshots.

## Rules

- New fields get a migration appended to `MIGRATIONS` in `db.rs` with a default value, so existing data keeps loading. Fork exception: the sprint goal and completion columns (`cycle.goal`, `cycle.completed_at`) are added by `add_sprint_columns`, which runs on every open and leaves the schema version alone, so upstream releases still open the file; the export `VERSION` stays too, since both fields are optional. Make them a real migration and bump `VERSION` before sending them upstream. Bump the export `VERSION` in `transfer.rs` when the file shape changes, and keep importing older versions.
- System controls and colors only; the accent is the system accent. SF Symbols for icons inside the app, never in the app icon. `ContentUnavailableView` for empty states.
- Every action has a menu item and a keyboard shortcut (`AppCommands.swift`). ⌘S is our own Hide Sidebar item (no `SidebarCommands()`: there is no split view). SwiftUI re-reads `Commands` only when AppKit updates the menus (before a real key press or when a menu opens); `mac/tools/snap.sh` presses shortcuts through the menu after forcing that update and logs `SHORTCUT`, `SEARCH`, `NEWPROJECT`, `PROJECTMENU`, `PROJECTLIST`, `PINS`, `COMMAND`, `RENAME`, `HISTORY`, `MODAL`, `CREATE`, `MARKDOWN`, `EDIT`, `NOTESFIT`, `MOUSE`, `LABELS`, `BACKUP`, `SPRINT`, and `TIP` lines to check; a `FAIL` line makes the run exit with status 1.
- One thing open over the window at a time: the search bar, every sheet, the theme and icon popovers, and the prompts are model state whose `didSet` calls `opened(_:)` (`AppModel.swift`), which closes the rest. A new one of these gets a `Presentation` case there. `MODAL` lines show ⌘K, ⌘N, and ⌥⌘P swapping, sheets included.
- Avoid `⌘⌫` and other text-editing shortcuts for destructive menu items: they fire while typing in a field.
- `FEATURE_PARITY.md` is the feature matrix of the three apps (✅ done, ◐ partly done, with what differs or is missing in the cell, ❌ missing, `CLI` when only the command has it). When you add, finish, or remove a feature in any app, update its cell in the same change: ✅ when it matches the others, ◐ with the gap named when part of it is there. Add a row for a new feature, with every platform's cell filled in, then recount the Summary table (a cell's first symbol decides it) and fix "Headline gaps" and Appendix A if the change touches them. Judge the GUI: a call the bridge offers but no screen uses is still ❌.

# The Windows app

`windows/` is the native Windows port: WinUI 3 on the Windows App SDK, in C# (.NET 8), on the same Rust
core and the same SQLite file format. Compare all three apps in [FEATURE_PARITY.md](FEATURE_PARITY.md).

- `core/src/ffi.rs` is a small C ABI over `ProjectStore`: `ob_store_open`, `ob_store_call(handle, method, args_json)`, `ob_string_free`, `ob_store_close`, plus `ob_default_store_path`, `ob_guide`. Every call takes and returns JSON (`{"ok":…}` or `{"error":{"kind","message"}}`), so the bridge is one function and the rules stay in Rust. A new store method gets a case there and a Rust test.
- `windows/src/OpenBoard.Core/` (net8.0, no UI): `Native.cs` (LibraryImport and a SafeHandle), `ProjectStore.cs` (typed calls), `Models.cs`, and the ports of the Swift app's logic: `AppModel.cs` (state, presentations, every action), `Settings.cs` (a JSON file beside the store), `Markdown.cs` (the Live Preview styler and syntax colors), `PaletteCommands.cs`, `Backups.cs`, `SeedData.cs`, `AppIconArt.cs` (the 10 icon styles, drawn without SF Symbols). `windows/tests/OpenBoard.Core.Tests` (xunit) runs it against the real Rust DLL; it also runs on Linux.
- `windows/src/OpenBoard.App/` is the WinUI app, built in C# with no XAML files, so it type-checks anywhere (`cd windows && dotnet build -p:Platform=x64 -p:WindowsAppSDKSelfContained=false -p:RuntimeIdentifier=win-x64` fails only at the Windows-only packaging steps on Linux). Run every `dotnet` command from `windows/`: `windows/global.json` pins the SDK, and dotnet looks for it only in the current folder and its parents. It is unpackaged and self-contained. `MainWindow.cs` (Mica, a tall title bar with the menu bar and search box, the sidebar, the page card, the task panel) rebuilds views from the model a frame at a time; views that hold a focused text field don't rebuild under it. `Commands.cs` is the one table of commands: the menu bar and the keyboard accelerators come from it (macOS ⌘ is Ctrl, ⌥⌘ is Ctrl+Alt, ⌃1–9 is Alt+1–9). `Presenter.cs` shows the model's one open dialog. Colors are Fluent tokens per theme in `Ui.cs`; follow Windows controls and the system accent, never a macOS look.
- AutomationIds (`.Id("…")`) name everything the UI tests touch. `windows/tests/ui/run.ps1` drives the published app with the WinApp CLI (`winapp ui …`) in a light and a dark run against a seeded store in `%TEMP%` (`APP_STORE`, `APP_SEED=1`, `APP_SET=key=value,…`, `APP_PICK_FILE` instead of a file picker), checks the store through `openboard.exe`, and saves a screenshot of every screen.
- CI (`.github/workflows/windows.yml`) builds the core for x64 and ARM64, runs the Rust and C# tests, publishes `OpenBoard-windows-x64` and `-arm64`, runs the UI tests, and uploads the screenshots and zips; `.github/workflows/release.yml` attaches the zips to a `v*` tag's release after the DMG job creates it.
- WSL: do not install the Linux `openboard` binary inside WSL when using the Windows app — it writes to a separate `~/.local/share/OpenBoard/` store, and SQLite WAL mode is not safe across `/mnt/c/...`. Invoke the Windows `bin\openboard.exe` directly via WSL interop (e.g. `claude mcp add openboard -- /mnt/c/path/to/OpenBoard/bin/openboard.exe mcp`).

