#if TEST_TOOLS
// Only in builds with test tools (./build.sh); shipped builds (--dmg) leave it out.
import AppKit
import OpenBoardCore

/// With `APP_SNAPSHOT=<folder>`, photographs every page in light and dark mode, then quits.
enum SnapshotRunner {
    /// Checks that found a problem. A run with any exits with status 1, so `tools/snap.sh` fails.
    static var failures = 0
    static func runIfRequested(model: AppModel) async {
        guard let folder = ProcessInfo.processInfo.environment["APP_SNAPSHOT"] else { return }
        guard let store = ProcessInfo.processInfo.environment["APP_STORE"], Launch.isTemporary(store) else {
            log("SNAPSHOT refused: set APP_STORE to a path in /tmp")
            exit(1)
        }
        let output = URL(fileURLWithPath: folder, isDirectory: true)
        try? FileManager.default.createDirectory(at: output, withIntermediateDirectories: true)

        NSApp.activate()
        try? await Task.sleep(for: .milliseconds(800))
        guard let window = NSApp.windows.first(where: { $0.isVisible && $0.canBecomeMain }) else {
            log("SNAPSHOT no window")
            exit(1)
        }
        window.setContentSize(NSSize(width: 1500, height: 900))
        // Liquid Glass doesn't show in a cached window image, so the shots use solid cards.
        model.defaults.set(SurfaceStyle.solid.rawValue, forKey: SettingKey.cardStyle)
        window.makeKeyAndOrderFront(nil)

        try? await Task.sleep(for: .milliseconds(300))
        logLights(window, "at launch")
        if ProcessInfo.processInfo.environment["APP_DRAG_DROP_TEST"] == "1" {
            await checkDrops(model: model, window: window, output: output)
            NSApp.terminate(nil)
            return
        }
        if ProcessInfo.processInfo.environment["APP_DRAG_RETURN_TEST"] == "1" {
            await checkDragReturn(model: model, window: window, output: output)
            return
        }
        if ProcessInfo.processInfo.environment["APP_DRAG_RELEASE_TEST"] == "1" {
            await checkNativeDragRelease(model: model, window: window, output: output)
            return
        }
        if ProcessInfo.processInfo.environment["APP_SNAPSHOT_COMMIT"] == "1" {
            await captureCommitMetadata(model: model, window: window, output: output)
            NSApp.terminate(nil)
            return
        }
        if ProcessInfo.processInfo.environment["APP_SNAPSHOT_HISTORY"] == "1" {
            await captureHistoryActor(model: model, window: window, output: output)
            NSApp.terminate(nil)
            return
        }
        if ProcessInfo.processInfo.environment["APP_SNAPSHOT_TIP"] == "1" {
            await openSettings()
            await checkInfoTip(model: model, window: window, output: output)
            exit(failures == 0 ? 0 : 1)
        }
        if ProcessInfo.processInfo.environment["APP_SNAPSHOT_ATTACHMENTS"] == "1" {
            await captureAttachments(model: model, window: window, output: output)
            NSApp.terminate(nil)
            return
        }

        var pages = [SnapshotPage(name: "home", destination: .home)]
        if let project = model.projects.first {
            let destination = Destination.project(project.id)
            pages += [
                SnapshotPage(name: "overview", destination: destination, tab: .overview),
                SnapshotPage(name: "kanban", destination: destination),
                SnapshotPage(name: "kanban-inspector", destination: destination, selectsTask: true),
                SnapshotPage(name: "kanban-agent", destination: destination, selectsHeldTask: true),
                SnapshotPage(name: "kanban-dragging", destination: destination, dragsTask: true),
                SnapshotPage(name: "kanban-filtered", destination: destination, priorities: [.urgent, .high]),
                SnapshotPage(name: "list", destination: destination, layout: .list),
                SnapshotPage(name: "sprint", destination: destination, tab: .sprint),
                SnapshotPage(name: "sprint-inspector", destination: destination, tab: .sprint, selectsTask: true),
                SnapshotPage(name: "labels", destination: destination, tab: .labels),
                SnapshotPage(name: "modules", destination: destination, tab: .modules),
                SnapshotPage(name: "search", destination: destination, searches: true),
            ]
        }

        let boardOnly = ProcessInfo.processInfo.environment["APP_SNAPSHOT_BOARD_ONLY"] == "1"
        if boardOnly { pages = pages.filter { $0.name.hasPrefix("kanban") } }
        for page in pages {
            for (mode, appearance) in modes {
                NSApp.appearance = NSAppearance(named: appearance)
                show(page, in: model)
                if page.selectsHeldTask {
                    model.selectedTaskID = model.tasks.first { $0.agentSession.holds }?.id
                }
                try? await Task.sleep(for: .milliseconds(800))
                capture(window, to: output.appending(path: "\(page.name)-\(mode).png"))
            }
        }
        if boardOnly {
            model.clearFilters()
            model.dragging = nil
            model.selectedTaskID = nil
            await checkDrops(model: model, window: window, output: output)
            if model.defaults.choice(SettingKey.swimlanes, default: SwimlaneGroup.none) == .none {
                await checkVerticalDrag(model: model, window: window, output: output)
            }
            NSApp.terminate(nil)
            return
        }
        // Switching light and dark makes AppKit lay out the title bar again; the lights must stay put.
        logLights(window, "after light and dark")
        model.clearFilters()
        model.isSearching = false
        model.dragging = nil
        await checkSolidInterface(model: model, window: window, output: output)
        await captureSwipe(model: model, window: window, output: output)
        await checkMouseButtons(model: model)
        await checkNewProject(model: model, window: window, output: output)
        await checkSearch(model: model, window: window, output: output)
        model.defaults.set(WorkLayout.kanban.rawValue, forKey: SettingKey.workLayout)
        await checkDrops(model: model, window: window, output: output)
        await checkShortcuts(model: model, window: window)
        await checkProjectMenu(model: model, window: window, output: output)
        await checkOneAtATime(model: model, window: window)
        await checkProjectList(model: model, window: window, output: output)
        await checkReturnCreates(model: model, window: window)
        await captureLivePreview(model: model, window: window, output: output)
        await checkOpenInSheet(model: model, window: window, output: output)
        await checkSavedLongNotes(model: model, window: window)
        await checkPanelNotesFill(model: model, window: window, output: output)
        await checkItemLinks(model: model, window: window, output: output)
        await checkSprints(model: model, window: window, output: output)

        await setUpConnectors(model: model, window: window, output: output)
        if let project = model.projects.first {
            model.destination = .project(project.id)
            model.projectTab = .workItems
            await captureSheets(window: window, output: output) {
                model.beginNewTask()
            } dismiss: {
                model.taskDraft = nil
            } name: { "new-work-item-\($0)" }
            await captureSheets(window: window, output: output) {
                model.projectBeingEdited = project
            } dismiss: {
                model.projectBeingEdited = nil
            } name: { "project-settings-\($0)" }
            await checkLabelSettings(model: model, window: window, output: output)
        }

        await checkBackups(model: model)
        await checkSettingsSearch(model: model, window: window, output: output)
        await openSettings()
        if let settings = NSApp.windows.first(where: { $0 !== window && $0.isVisible && $0.canBecomeKey }) {
            for (mode, appearance) in modes {
                NSApp.appearance = NSAppearance(named: appearance)
                for tab in SettingsTab.allCases {
                    model.defaults.set(tab.rawValue, forKey: SettingKey.settingsTab)
                    try? await Task.sleep(for: .milliseconds(600))
                    capture(settings, to: output.appending(path: "settings-\(tab.rawValue)-\(mode).png"))
                }
                // The Inbox row folded open: its own file (typed or chosen), project, and lane.
                if model.connector(withID: "inbox") != nil {
                    model.revealedSetting = SettingEntry.connectorID("inbox", "file")
                    try? await Task.sleep(for: .milliseconds(900))
                    capture(settings, to: output.appending(path: "settings-connector-inbox-\(mode).png"))
                }
            }
            await checkInfoTip(model: model, window: window, output: output)
            await checkSettingsWindowSearch(model: model, settings: settings, output: output)
        } else {
            log("SNAPSHOT no settings window")
        }
        log("SNAPSHOT done \(output.path)")
        exit(failures == 0 ? 0 : 1)
    }

    private static func openSettings() async {
        let settingsItem = NSApp.mainMenu?.items.first?.submenu?.items.first { $0.keyEquivalent == "," }
        if let settingsItem, let action = settingsItem.action {
            NSApp.sendAction(action, to: settingsItem.target, from: settingsItem)
        }
        try? await Task.sleep(for: .milliseconds(900))
    }

    /// Settings > Appearance > Interface style: the pages drawn Solid, which must leave no Liquid Glass
    /// in the window. Logs an `INTERFACE` line per page with the glass layers it holds as Liquid Glass
    /// and as Solid (0, glass cards aside: they have their own setting), and saves
    /// `solid-<page>-light/dark.png`.
    private static func checkSolidInterface(model: AppModel, window: NSWindow, output: URL) async {
        guard let project = model.projects.first else { return }
        // Left as found, so a run started with `APP_SET=interfaceStyle=solid` takes its other shots solid.
        let interfaceBefore = model.defaults.string(forKey: SettingKey.interfaceStyle)
        let cardsBefore = model.defaults.string(forKey: SettingKey.cardStyle)
        let destination = Destination.project(project.id)
        let pages = [
            SnapshotPage(name: "home", destination: .home),
            SnapshotPage(name: "overview", destination: destination, tab: .overview),
            SnapshotPage(name: "kanban-inspector", destination: destination, selectsTask: true),
            SnapshotPage(name: "list", destination: destination, layout: .list),
            SnapshotPage(name: "sprint", destination: destination, tab: .sprint),
            SnapshotPage(name: "labels", destination: destination, tab: .labels),
            SnapshotPage(name: "modules", destination: destination, tab: .modules),
            SnapshotPage(name: "search", destination: destination, searches: true),
        ]
        NSApp.appearance = NSAppearance(named: .aqua)
        for page in pages {
            show(page, in: model)
            try? await Task.sleep(for: .milliseconds(800))
            var counts: [String] = []
            for style in [SurfaceStyle.glass, .solid] {
                model.defaults.set(style.rawValue, forKey: SettingKey.interfaceStyle)
                try? await Task.sleep(for: .milliseconds(600))
                counts.append("\(glassLayers(in: window)) as \(style.title)")
            }
            log("INTERFACE \(page.name): glass layers \(counts.joined(separator: ", "))")
            for (mode, appearance) in modes {
                NSApp.appearance = NSAppearance(named: appearance)
                try? await Task.sleep(for: .milliseconds(500))
                capture(window, to: output.appending(path: "solid-\(page.name)-\(mode).png"))
            }
            NSApp.appearance = NSAppearance(named: .aqua)
        }
        // Board cards keep their own setting: glass cards on a solid interface hold the glass layers
        // they add to a glass one, and nothing else is glass.
        show(SnapshotPage(name: "kanban", destination: destination), in: model)
        try? await Task.sleep(for: .milliseconds(800))
        func layers(cards: SurfaceStyle, interface: SurfaceStyle) async -> Int {
            model.defaults.set(cards.rawValue, forKey: SettingKey.cardStyle)
            model.defaults.set(interface.rawValue, forKey: SettingKey.interfaceStyle)
            try? await Task.sleep(for: .milliseconds(600))
            return glassLayers(in: window)
        }
        let allGlass = await layers(cards: .glass, interface: .glass)
        let glassInterface = await layers(cards: .solid, interface: .glass)
        let glassCards = await layers(cards: .glass, interface: .solid)
        log("INTERFACE glass cards on a solid interface: glass layers \(glassCards), glass cards add \(allGlass - glassInterface)")
        capture(window, to: output.appending(path: "solid-glass-cards-light.png"))
        model.defaults.set(cardsBefore, forKey: SettingKey.cardStyle)
        model.defaults.set(interfaceBefore, forKey: SettingKey.interfaceStyle)
        try? await Task.sleep(for: .milliseconds(400))
    }

    /// How many of the window's layers draw Liquid Glass. Glass is made of signed distance field layers
    /// (`SDFLayer`, `CASDFLayer`, ...), which nothing else in the window uses.
    private static func glassLayers(in window: NSWindow) -> Int {
        func count(_ layer: CALayer) -> Int {
            let name = String(describing: type(of: layer))
            return (name.contains("SDF") || name.contains("Glass") ? 1 : 0) + (layer.sublayers ?? []).reduce(0) { $0 + count($1) }
        }
        return (window.contentView?.superview?.layer).map(count) ?? 0
    }

    /// ⌘P opens the list of all projects; typing filters it and Return slides to the match. Logs
    /// `PROJECTLIST` lines and saves `project-list-light/dark.png`.
    private static func checkProjectList(model: AppModel, window: NSWindow, output: URL) async {
        guard let last = model.projects.last else { return }
        press("p", [.command])
        try? await Task.sleep(for: .milliseconds(900))
        let popover = NSApp.windows.first { "\(type(of: $0))".contains("Popover") && $0.isVisible }
        log("PROJECTLIST ⌘P -> open \(model.isShowingProjectList), popover on screen \(popover != nil)")
        if let popover {
            for (mode, appearance) in modes {
                NSApp.appearance = NSAppearance(named: appearance)
                try? await Task.sleep(for: .milliseconds(400))
                capture(popover, to: output.appending(path: "project-list-\(mode).png"))
            }
            NSApp.appearance = NSAppearance(named: .aqua)
            if let editor = popover.firstResponder as? NSTextView {
                editor.insertText(last.name, replacementRange: editor.selectedRange())
                try? await Task.sleep(for: .milliseconds(300))
                editor.doCommand(by: #selector(NSResponder.insertNewline(_:)))
            }
        }
        try? await Task.sleep(for: .milliseconds(1000))
        log("PROJECTLIST typed '\(last.name)', Return -> list open \(model.isShowingProjectList), sidebar on \(model.spaceProject?.name ?? "-")")
        model.isShowingProjectList = false
        if let first = model.projects.first { model.pager.show(first.id, model: model) }
        try? await Task.sleep(for: .milliseconds(800))
    }

    /// Opening one thing over the window closes the other: ⌘K and ⌘N swap, and a sheet gives way to
    /// another sheet. Logs `MODAL` lines with what's open, in the model and on screen.
    private static func checkOneAtATime(model: AppModel, window: NSWindow) async {
        if let project = model.projects.first {
            model.destination = .project(project.id)
            model.projectTab = .workItems
        }
        func state(_ step: String) {
            let open = [
                model.isSearching ? "search" : nil,
                model.taskDraft != nil ? "new work item" : nil,
                model.isManagingProjects ? "manage projects" : nil,
            ].compactMap(\.self)
            // The sheets differ in width (New work item is 640 points), which tells which one is up.
            let sheet = window.attachedSheet.map { "\(Int($0.frame.width)) wide" } ?? "none"
            log("MODAL \(step) -> open \(open), sheet on screen: \(sheet)")
        }
        let steps: [(String, String, NSEvent.ModifierFlags)] = [
            ("⌘K", "k", [.command]),
            ("then ⌘N", "n", [.command]),
            ("then ⌘K", "k", [.command]),
            ("then ⌥⌘P", "p", [.command, .option]),
            ("then ⌘N", "n", [.command]),
            ("then ⌥⌘P", "p", [.command, .option]),
        ]
        for (step, key, modifiers) in steps {
            press(key, modifiers)
            try? await Task.sleep(for: .milliseconds(900))
            state(step)
        }
        model.isManagingProjects = false
        model.taskDraft = nil
        model.isSearching = false
        try? await Task.sleep(for: .milliseconds(600))
    }

    /// The task panel's notes with the caret on one line: that line shows its Markdown, the others
    /// show formatted. Logs a `MARKDOWN` line and saves `notes-editing-light/dark.png`.
    private static func captureLivePreview(model: AppModel, window: NSWindow, output: URL) async {
        guard let project = model.projects.first,
              let task = model.tasks(forProject: project.id).first(where: { $0.notes.contains("Pick a photo") })
        else { return }
        model.destination = .project(project.id)
        model.projectTab = .workItems
        model.selectedTaskID = task.id
        try? await Task.sleep(for: .milliseconds(900))
        func editors(in view: NSView) -> [MarkdownTextView] {
            (view as? MarkdownTextView).map { [$0] } ?? view.subviews.flatMap(editors(in:))
        }
        // The panel's notes: the editor holding the task's notes.
        guard let content = window.contentView,
              let notes = editors(in: content).first(where: { $0.string == task.notes }) ?? editors(in: content).first
        else {
            log("MARKDOWN no notes editor")
            return
        }
        window.makeFirstResponder(notes)
        let line = (notes.string as NSString).range(of: "Pick a photo")
        notes.setSelectedRange(NSRange(location: NSMaxRange(line), length: 0))
        try? await Task.sleep(for: .milliseconds(400))
        let hidden = notes.textStorage.map { storage in
            (0..<storage.length).filter { storage.attribute(.markdownHidden, at: $0, effectiveRange: nil) != nil }.count
        } ?? 0
        log("MARKDOWN caret on 'Pick a photo' -> focused \(notes.isFocused), \((notes.string as NSString).length) characters, hidden elsewhere \(hidden), editors \(editors(in: content).count)")
        // ```java``` on one line reads as inline code: backticks hidden, the word in code type.
        let sample = NSTextStorage(string: "```java```")
        MarkdownStyler.style(sample, active: nil)
        let hiddenTicks = (0..<sample.length).filter { sample.attribute(.markdownHidden, at: $0, effectiveRange: nil) != nil }.count
        let wordFont = sample.attribute(.font, at: 3, effectiveRange: nil) as? NSFont
        log("MARKDOWN ```java``` -> hidden backticks \(hiddenTicks), word in code type \(wordFont?.isFixedPitch == true)")
        for (mode, appearance) in modes {
            NSApp.appearance = NSAppearance(named: appearance)
            try? await Task.sleep(for: .milliseconds(500))
            capture(window, to: output.appending(path: "notes-editing-\(mode).png"))
        }
        NSApp.appearance = NSAppearance(named: .aqua)
        window.makeFirstResponder(nil)
        model.selectedTaskID = nil
        try? await Task.sleep(for: .milliseconds(400))
    }

    /// Opens a work item in the large sheet, adds to its title, and saves with Return. Logs an `EDIT`
    /// line and saves `edit-work-item-light/dark.png`.
    private static func checkOpenInSheet(model: AppModel, window: NSWindow, output: URL) async {
        guard let project = model.projects.first,
              let task = model.tasks(forProject: project.id).first(where: { $0.notes.contains("Pick a photo") })
        else { return }
        model.destination = .project(project.id)
        model.projectTab = .workItems
        model.selectedTaskID = task.id
        try? await Task.sleep(for: .milliseconds(500))
        press("o", [.command])
        try? await Task.sleep(for: .milliseconds(900))
        guard let sheet = window.attachedSheet else {
            log("EDIT no sheet")
            return
        }
        for (mode, appearance) in modes {
            NSApp.appearance = NSAppearance(named: appearance)
            try? await Task.sleep(for: .milliseconds(500))
            capture(sheet, to: output.appending(path: "edit-work-item-\(mode).png"))
        }
        await checkLongNotesFit(sheet: sheet, output: output)
        NSApp.appearance = NSAppearance(named: .aqua)
        func key(_ characters: String, code: UInt16 = 0) {
            for type in [NSEvent.EventType.keyDown, .keyUp] {
                if let event = NSEvent.keyEvent(
                    with: type, location: .zero, modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime,
                    windowNumber: sheet.windowNumber, context: nil, characters: characters,
                    charactersIgnoringModifiers: characters, isARepeat: false, keyCode: code
                ) { sheet.sendEvent(event) }
            }
        }
        // The title is focused with its text selected: move to the end, then type.
        key(String(UnicodeScalar(NSDownArrowFunctionKey)!), code: 125)
        for character in " now" { key(String(character)) }
        key("\r", code: 36)
        try? await Task.sleep(for: .milliseconds(900))
        let saved = model.tasks.first { $0.id == task.id }?.title ?? ""
        log("EDIT ⌘O, typed, Return -> title '\(saved)', sheet open \(window.attachedSheet != nil)")
        model.selectedTaskID = nil
        try? await Task.sleep(for: .milliseconds(400))
    }

    /// Notes longer than the sheet's notes box scroll inside it instead of drawing over the title and
    /// the property buttons (#44). Injects 60 lines into the open sheet, logs a `NOTESFIT` line, and
    /// saves `edit-work-item-long-light/dark.png`; the notes are put back before the sheet is saved.
    private static func checkLongNotesFit(sheet: NSWindow, output: URL) async {
        guard let notes = notesEditor(in: sheet) else {
            fail("NOTESFIT no notes editor")
            return
        }
        let original = notes.string
        notes.string = longNotes
        notes.didChangeText()
        try? await Task.sleep(for: .milliseconds(700))
        for (mode, appearance) in modes {
            NSApp.appearance = NSAppearance(named: appearance)
            try? await Task.sleep(for: .milliseconds(500))
            capture(sheet, to: output.appending(path: "edit-work-item-long-\(mode).png"))
        }
        verifyNotesBox(in: sheet, step: "injects 60 lines")
        notes.string = original
        notes.didChangeText()
        try? await Task.sleep(for: .milliseconds(400))
    }

    /// The steps in #44: a work item that already has long notes, opened in the sheet. Then typing at
    /// the end keeps the caret in view, a click in the middle doesn't move the scroll, and deleting the
    /// notes shrinks the box back to its minimum height. Logs `NOTESFIT` lines; the notes are put back.
    private static func checkSavedLongNotes(model: AppModel, window: NSWindow) async {
        guard let project = model.projects.first, let task = model.tasks(forProject: project.id).first else { return }
        model.destination = .project(project.id)
        var long = task
        long.notes = longNotes
        model.save(long, from: task)
        try? await Task.sleep(for: .milliseconds(300))
        model.openInSheet(model.tasks.first { $0.id == task.id } ?? long)
        try? await Task.sleep(for: .milliseconds(900))
        guard let sheet = window.attachedSheet, let notes = notesEditor(in: sheet), let box = notes.enclosingScrollView else {
            fail("NOTESFIT saved long notes -> no sheet")
            return
        }
        verifyNotesBox(in: sheet, step: "opens saved long notes")

        sheet.makeFirstResponder(notes)
        notes.setSelectedRange(NSRange(location: (notes.string as NSString).length, length: 0))
        notes.scrollRangeToVisible(notes.selectedRange())
        notes.insertText("!", replacementRange: notes.selectedRange())
        for _ in 0..<3 { notes.insertNewline(nil) }
        try? await Task.sleep(for: .milliseconds(400))
        let caretShows = box.documentVisibleRect.intersects(caretRect(notes))
        check(caretShows, "NOTESFIT typing on the last line -> caret in view \(caretShows)")

        notes.scroll(NSPoint(x: 0, y: notes.frame.height / 2))
        try? await Task.sleep(for: .milliseconds(200))
        let origin = box.contentView.bounds.origin
        let visible = box.documentVisibleRect
        if let layout = notes.layoutManager, let container = notes.textContainer {
            let glyph = layout.glyphIndex(for: NSPoint(x: 4, y: visible.midY - notes.textContainerOrigin.y), in: container)
            notes.setSelectedRange(NSRange(location: layout.characterIndexForGlyph(at: glyph), length: 0))
        }
        try? await Task.sleep(for: .milliseconds(300))
        let still = box.contentView.bounds.origin == origin
        check(still, "NOTESFIT click in the middle while scrolled -> scroll kept \(still)")

        notes.string = (1...4).map { "Line \($0)" }.joined(separator: "\n")
        notes.didChangeText()
        try? await Task.sleep(for: .milliseconds(400))
        let short = box.frame.height
        notes.string = ""
        notes.didChangeText()
        try? await Task.sleep(for: .milliseconds(400))
        let empty = box.frame.height
        // The sheet passes minHeight 220, which the editor sizes itself to (a `.frame` around it
        // would center the text), so deleting down shrinks the box to that floor, not below it.
        let shrinks = short.rounded() == 220 && empty.rounded() == 220 && notes.string.isEmpty
        check(shrinks, "NOTESFIT delete down -> 4 lines \(Int(short)) tall, empty \(Int(empty)) tall with the placeholder")

        model.taskDraft = nil
        try? await Task.sleep(for: .milliseconds(400))
        model.save(task, from: long)
        try? await Task.sleep(for: .milliseconds(300))
    }

    /// The task panel's notes grow with their text: short ones keep 150 pt, longer ones grow, and
    /// long ones stop at the panel's bottom and scroll inside, where typing at their end keeps the
    /// caret in view. Logs `NOTESFILL` lines and saves `task-panel-notes-short/medium/long-light/dark.png`;
    /// the notes are put back.
    private static func checkPanelNotesFill(model: AppModel, window: NSWindow, output: URL) async {
        guard let project = model.projects.first, let task = model.tasks(forProject: project.id).first else { return }
        model.destination = .project(project.id)
        model.projectTab = .workItems
        let medium = (1...12).map { "- Line \($0) of a note" }.joined(separator: "\n")
        for (name, notes) in [("short", "A short note."), ("medium", medium), ("long", longNotes)] {
            var edited = task
            edited.notes = notes
            model.save(edited, from: model.tasks.first { $0.id == task.id } ?? task)
            model.selectedTaskID = task.id
            try? await Task.sleep(for: .milliseconds(900))
            guard let content = window.contentView, let editor = notesEditor(in: window), let box = editor.enclosingScrollView,
                  let panel = box.superview?.enclosingScrollView
            else {
                fail("NOTESFILL \(name) notes -> no notes editor")
                continue
            }
            let boxFrame = box.convert(box.bounds, to: content)
            let panelFrame = panel.convert(panel.bounds, to: content)
            // Flipped or not, the gap is measured between the two bottoms: the group's and the page's padding.
            let gap = content.isFlipped ? panelFrame.maxY - boxFrame.maxY : boxFrame.minY - panelFrame.minY
            let scrolls = editor.frame.height > box.contentSize.height + 20
            let tall = boxFrame.height.rounded()
            let sized = switch name {
            case "short": tall == 150 && !scrolls
            case "medium": tall > 150 && gap > 25 && !scrolls
            default: abs(gap - 24) <= 1 && scrolls
            }
            check(sized, """
                NOTESFILL \(name) notes -> box \(Int(boxFrame.height)) tall, \(Int(gap)) above the panel's bottom, \
                scrolls inside \(scrolls)
                """)
            if name == "long" {
                window.makeFirstResponder(editor)
                editor.setSelectedRange(NSRange(location: (editor.string as NSString).length, length: 0))
                editor.scrollRangeToVisible(editor.selectedRange())
                for _ in 0..<3 { editor.insertNewline(nil) }
                try? await Task.sleep(for: .milliseconds(400))
                let caretShows = box.documentVisibleRect.intersects(caretRect(editor))
                check(caretShows, "NOTESFILL typing on the last line -> caret in view \(caretShows)")
                window.makeFirstResponder(nil)
            }
            for (mode, appearance) in modes {
                NSApp.appearance = NSAppearance(named: appearance)
                try? await Task.sleep(for: .milliseconds(500))
                capture(window, to: output.appending(path: "task-panel-notes-\(name)-\(mode).png"))
            }
            NSApp.appearance = NSAppearance(named: .aqua)
        }
        model.selectedTaskID = nil
        try? await Task.sleep(for: .milliseconds(400))
        model.save(task, from: model.tasks.first { $0.id == task.id } ?? task)
        try? await Task.sleep(for: .milliseconds(300))
    }

    private static let longNotes = (1...60).map { "- Line \($0) of a long note" }.joined(separator: "\n")

    private static func notesEditor(in sheet: NSWindow) -> MarkdownTextView? {
        func editors(in view: NSView) -> [MarkdownTextView] {
            (view as? MarkdownTextView).map { [$0] } ?? view.subviews.flatMap(editors(in:))
        }
        return sheet.contentView.flatMap { editors(in: $0).first }
    }

    /// The notes box is capped at 460, scrolls with a scroller, sits inside the sheet, keeps clear of
    /// the title, and its text isn't wider than what the scroller leaves.
    private static func verifyNotesBox(in sheet: NSWindow, step: String) {
        guard let content = sheet.contentView, let notes = notesEditor(in: sheet), let box = notes.enclosingScrollView else {
            fail("NOTESFIT \(step) -> no notes editor")
            return
        }
        func views(in view: NSView) -> [NSView] { [view] + view.subviews.flatMap(views(in:)) }
        let frame = box.convert(box.bounds, to: content)
        let title = views(in: content).first { ($0 as? NSTextView).map { $0 !== notes && !$0.string.isEmpty } ?? false }
        let titleFrame = title.map { $0.convert($0.bounds, to: content) } ?? .zero
        let tall = Int(frame.height.rounded())
        let clear = !frame.intersects(titleFrame)
        let inside = content.bounds.contains(frame)
        let scrolls = box.hasVerticalScroller && notes.frame.height > box.contentSize.height + 20
        let fits = notes.frame.width <= box.contentSize.width + 0.5
        check(tall == 460 && clear && inside && scrolls && fits, """
            NOTESFIT \(step) -> notes box \(tall) tall, clear of the title \(clear), inside the sheet \(inside), \
            scroller \(box.hasVerticalScroller), scrolls \(scrolls), text within the scroller \(fits) \
            (\(box.scrollerStyle == .legacy ? "legacy" : "overlay") scrollers)
            """)
    }

    private static func caretRect(_ view: NSTextView) -> NSRect {
        guard let layout = view.layoutManager, let container = view.textContainer else { return .zero }
        let location = view.selectedRange().location
        var rect = location >= (view.string as NSString).length && !layout.extraLineFragmentRect.isEmpty
            ? layout.extraLineFragmentRect
            : layout.boundingRect(forGlyphRange: layout.glyphRange(forCharacterRange: NSRange(location: location, length: 1), actualCharacterRange: nil), in: container)
        rect.origin.x += view.textContainerOrigin.x
        rect.origin.y += view.textContainerOrigin.y
        return rect
    }

    static func check(_ passed: Bool, _ line: String) {
        if passed { log(line) } else { fail(line) }
    }

    private static func fail(_ line: String) {
        failures += 1
        log("FAIL " + line)
    }

    /// Types a title into the New work item sheet and presses Return: the work item is created and
    /// the sheet closes. Logs a `CREATE` line.
    private static func checkReturnCreates(model: AppModel, window: NSWindow) async {
        model.beginNewTask()
        try? await Task.sleep(for: .milliseconds(900))
        guard let sheet = window.attachedSheet else {
            log("CREATE no sheet")
            return
        }
        let title = "Typed in the sheet"
        func key(_ characters: String, code: UInt16 = 0) {
            for type in [NSEvent.EventType.keyDown, .keyUp] {
                if let event = NSEvent.keyEvent(
                    with: type, location: .zero, modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime,
                    windowNumber: sheet.windowNumber, context: nil, characters: characters,
                    charactersIgnoringModifiers: characters, isARepeat: false, keyCode: code
                ) { sheet.sendEvent(event) }
            }
        }
        for character in title { key(String(character)) }
        key("\r", code: 36)
        try? await Task.sleep(for: .milliseconds(900))
        let created = model.tasks.contains { $0.title == title }
        log("CREATE Return in the title -> created \(created), sheet open \(window.attachedSheet != nil)")
        if let task = model.tasks.first(where: { $0.title == title }) {
            model.taskPendingDeletion = nil
            model.deleteTask(task)
        }
        model.taskDraft = nil
        try? await Task.sleep(for: .milliseconds(400))
    }

    /// Finds a setting with ⌘K and presses Return: the Settings window opens on its pane with the row
    /// highlighted. Logs `SETTINGS` lines and saves `settings-reveal.png`.
    /// Project Settings' Save from Home: a rename shows in the sidebar's lookup at once (#53), and a
    /// refused key writes nothing, the renamed label included, and shows its error over the sheet.
    private static func checkLabelSettings(model: AppModel, window: NSWindow, output: URL) async {
        guard let project = model.projects.first, let other = model.projects.dropFirst().first,
              let label = model.labels(forProject: project.id).first
        else { return }
        let repository = try? model.store.projectRepository(projectId: project.id)
        model.destination = .home
        try? await Task.sleep(for: .milliseconds(300))
        var renamed = label
        renamed.name = label.name + " renamed"
        var clashing = project
        clashing.key = other.key
        let clash = model.saveProjectSettings(clashing, labels: [renamed], newLabelName: "Clash", newLabelColor: "blue", repository: repository)
        let afterClash = model.labels(forProject: project.id).map(\.name)
        log("LABELS clash saved \(clash) error \(model.errorMessage != nil) labels \(afterClash)")
        model.errorMessage = nil
        let saved = model.saveProjectSettings(project, labels: [renamed], newLabelName: "", newLabelColor: "blue", repository: repository)
        log("LABELS save from home \(saved) -> \(model.labels(forProject: project.id).first { $0.id == label.id }?.name ?? "-")")
        _ = model.saveProjectSettings(project, labels: [label], newLabelName: "", newLabelColor: "blue", repository: repository)

        model.projectBeingEdited = project
        try? await Task.sleep(for: .milliseconds(700))
        model.errorMessage = "Another project already uses the key \(other.key)."
        try? await Task.sleep(for: .milliseconds(700))
        let sheet = window.attachedSheet
        log("LABELS error over sheet -> \(sheet?.attachedSheet != nil)")
        model.errorMessage = nil
        model.projectBeingEdited = nil
        try? await Task.sleep(for: .milliseconds(500))
    }

    private static func checkSettingsSearch(model: AppModel, window: NSWindow, output: URL) async {
        NSApp.appearance = NSAppearance(named: .aqua)
        model.defaults.set(SettingsTab.general.rawValue, forKey: SettingKey.settingsTab)
        press("k", [.command])
        try? await Task.sleep(for: .milliseconds(600))
        model.searchQuery = "frame width"
        try? await Task.sleep(for: .milliseconds(400))
        (window.firstResponder as? NSTextView)?.doCommand(by: #selector(NSResponder.insertNewline(_:)))
        try? await Task.sleep(for: .milliseconds(900))
        let settings = NSApp.windows.first { $0 !== window && $0.isVisible && $0.canBecomeKey }
        log("SETTINGS ⌘K 'frame width', Return -> search open \(model.isSearching), settings window \(settings != nil), pane \(model.defaults.string(forKey: SettingKey.settingsTab) ?? "-"), revealed \(model.revealedSetting ?? "-")")
        if let settings { capture(settings, to: output.appending(path: "settings-reveal.png")) }
        try? await Task.sleep(for: .milliseconds(1500))
        log("SETTINGS highlight after 2.4 s -> revealed \(model.revealedSetting ?? "-")")
    }

    /// ⌘F in the Settings window, then typing and Return: the first match's pane opens, scrolled to its
    /// row. The window is made short first, so the Board pane has to scroll. Logs `SETTINGS` lines and
    /// saves `settings-search-light/dark.png` and `settings-search-reveal.png`.
    private static func checkSettingsWindowSearch(model: AppModel, settings: NSWindow, output: URL) async {
        let size = settings.contentRect(forFrameRect: settings.frame).size
        log("SETTINGS window \(Int(size.width)) x \(Int(size.height)), resizable \(settings.styleMask.contains(.resizable)), min \(Int(settings.contentMinSize.width)) x \(Int(settings.contentMinSize.height))")
        if let split = views(in: settings.contentView, of: NSSplitView.self).first, let sidebar = split.arrangedSubviews.first {
            let before = Int(sidebar.frame.width)
            split.setPosition(320, ofDividerAt: 0)
            try? await Task.sleep(for: .milliseconds(200))
            let wider = Int(sidebar.frame.width)
            split.setPosition(0, ofDividerAt: 0)
            try? await Task.sleep(for: .milliseconds(200))
            log("SETTINGS sidebar \(before) pt, dragged to 320 -> \(wider) pt, to 0 -> \(Int(sidebar.frame.width)) pt, collapsed \(split.isSubviewCollapsed(sidebar))")
        }
        settings.setContentSize(NSSize(width: size.width, height: 400))
        settings.makeKeyAndOrderFront(nil)
        model.defaults.set(SettingsTab.general.rawValue, forKey: SettingKey.settingsTab)
        NSApp.appearance = NSAppearance(named: .aqua)
        try? await Task.sleep(for: .milliseconds(500))
        if let event = NSEvent.keyEvent(
            with: .keyDown, location: .zero, modifierFlags: .command, timestamp: ProcessInfo.processInfo.systemUptime,
            windowNumber: settings.windowNumber, context: nil, characters: "f", charactersIgnoringModifiers: "f",
            isARepeat: false, keyCode: 3
        ) {
            NSApp.sendEvent(event)
        }
        try? await Task.sleep(for: .milliseconds(400))
        let searchField = views(in: settings.contentView, of: NSSearchField.self).first
        let focused = (settings.firstResponder as? NSTextView)?.delegate === searchField
        log("SETTINGS ⌘F in Settings -> search field \(searchField != nil), focused \(focused)")
        if !focused, let searchField { settings.makeFirstResponder(searchField) }
        guard let editor = settings.firstResponder as? NSTextView else {
            log("SETTINGS no search field editor")
            return
        }
        editor.insertText("done lanes", replacementRange: editor.selectedRange())
        try? await Task.sleep(for: .milliseconds(500))
        for (mode, appearance) in modes {
            NSApp.appearance = NSAppearance(named: appearance)
            try? await Task.sleep(for: .milliseconds(400))
            capture(settings, to: output.appending(path: "settings-search-\(mode).png"))
        }
        NSApp.appearance = NSAppearance(named: .aqua)
        editor.doCommand(by: #selector(NSResponder.insertNewline(_:)))
        try? await Task.sleep(for: .milliseconds(700))
        let form = views(in: settings.contentView, of: NSScrollView.self)
            .filter { !($0.documentView is NSTableView) }
            .max { ($0.documentView?.frame.height ?? 0) < ($1.documentView?.frame.height ?? 0) }
        let offset = form.map { Int($0.contentView.bounds.minY) } ?? -1
        let room = form.map { Int(($0.documentView?.frame.height ?? 0) - $0.contentView.bounds.height) } ?? -1
        log("SETTINGS typed 'done lanes', Return -> pane \(model.defaults.string(forKey: SettingKey.settingsTab) ?? "-"), scrolled \(offset) of \(room) pt")
        capture(settings, to: output.appending(path: "settings-search-reveal.png"))
        settings.setContentSize(size)
    }

    static func views<View: NSView>(in root: NSView?, of type: View.Type) -> [View] {
        guard let root else { return [] }
        return ((root as? View).map { [$0] } ?? []) + root.subviews.flatMap { views(in: $0, of: type) }
    }

    /// Opens ⌘K the way the menu does, logs what holds the keyboard, then searches a few queries.
    private static func checkSearch(model: AppModel, window: NSWindow, output: URL) async {
        NSApp.appearance = NSAppearance(named: .aqua)
        model.destination = .home
        try? await Task.sleep(for: .milliseconds(400))
        press("k", [.command])
        try? await Task.sleep(for: .milliseconds(600))
        log("SEARCH open: \(model.isSearching), first responder: \(window.firstResponder.map { "\(type(of: $0))" } ?? "none")")
        for (index, query) in ["about", "READ-3", "page about", "movers", "sprint", "launch content"].enumerated() {
            model.searchQuery = query
            try? await Task.sleep(for: .milliseconds(400))
            let found = model.searchAll(query)
            log("SEARCH '\(query)': projects \(found.projects.map(\.name)), tasks \(found.tasks.map { "\(model.identifier(of: $0)) \($0.title)" }), modules \(found.modules.map(\.name))")
            capture(window, to: output.appending(path: "search-\(index)-light.png"))
        }
        for query in ["dark mode", "backup", "compact", "frame wid", "settings", "accént"] {
            log("SETTINGS '\(query)' -> \(SettingEntry.matching(query).prefix(5).map(\.title))")
        }
        model.searchQuery = "frame"
        try? await Task.sleep(for: .milliseconds(400))
        capture(window, to: output.appending(path: "search-settings-light.png"))
        NSApp.appearance = NSAppearance(named: .darkAqua)
        model.searchQuery = "page"
        try? await Task.sleep(for: .milliseconds(500))
        capture(window, to: output.appending(path: "search-results-dark.png"))
        NSApp.appearance = NSAppearance(named: .aqua)
        model.isSearching = false
        try? await Task.sleep(for: .milliseconds(300))
    }

    /// Presses the navigation shortcuts through the main menu and logs what each one changed.
    private static func checkShortcuts(model: AppModel, window: NSWindow) async {
        guard model.projects.count > 2 else { return }
        model.destination = .project(model.projects[0].id)
        try? await Task.sleep(for: .milliseconds(500))
        let right = String(UnicodeScalar(UInt16(NSRightArrowFunctionKey)).map(Character.init) ?? " ")
        let left = String(UnicodeScalar(UInt16(NSLeftArrowFunctionKey)).map(Character.init) ?? " ")
        let name = { model.spaceProject?.name ?? "-" }
        press(right, [.command, .option], keyCode: 124)
        try? await Task.sleep(for: .milliseconds(800))
        log("SHORTCUT next project -> \(name())")
        press(left, [.command, .option], keyCode: 123)
        try? await Task.sleep(for: .milliseconds(800))
        log("SHORTCUT previous project -> \(name())")
        press("3", [.control])
        try? await Task.sleep(for: .milliseconds(800))
        log("SHORTCUT ⌃3 -> \(name())")
        press("n", [.command])
        try? await Task.sleep(for: .milliseconds(500))
        log("SHORTCUT new work item -> sheet \(model.taskDraft != nil)")
        model.taskDraft = nil
        try? await Task.sleep(for: .milliseconds(500))
        let before = sidebarWidth(model)
        press("s", [.command])
        try? await Task.sleep(for: .milliseconds(800))
        log("SHORTCUT toggle sidebar -> sidebar width \(before) -> \(sidebarWidth(model))")
        press("s", [.command])
        try? await Task.sleep(for: .milliseconds(800))
        log("SHORTCUT toggle sidebar again -> \(sidebarWidth(model))")
        model.destination = .home
        try? await Task.sleep(for: .milliseconds(500))
        model.destination = .project(model.projects[0].id)
        model.projectTab = .workItems
        try? await Task.sleep(for: .milliseconds(500))
        press("1", [.command])
        try? await Task.sleep(for: .milliseconds(400))
        log("SHORTCUT ⌘1 after Home -> \(model.projectTab)")
        model.selectedTaskID = model.tasks.first { $0.status == .todo }?.id
        try? await Task.sleep(for: .milliseconds(400))
        press("]", [.command])
        try? await Task.sleep(for: .milliseconds(400))
        log("SHORTCUT ⌘] with a task selected -> \(model.selectedTask.map { "\($0.status)" } ?? "-")")
        model.selectedTaskID = nil
    }

    /// Rename in place, the icon popover, and Manage Projects with an archived project, through the
    /// Project menu's shortcuts.
    private static func checkProjectMenu(model: AppModel, window: NSWindow, output: URL) async {
        guard model.projects.count > 2 else { return }
        NSApp.appearance = NSAppearance(named: .aqua)
        let first = model.projects[0]
        model.destination = .project(first.id)
        try? await Task.sleep(for: .milliseconds(600))
        press("r", [.control, .command])
        try? await Task.sleep(for: .milliseconds(500))
        log("PROJECTMENU ⌃⌘R -> renaming \(model.renamingProjectID == first.id)")
        capture(window, to: output.appending(path: "project-rename-light.png"))
        model.renamingProjectID = nil
        try? await Task.sleep(for: .milliseconds(300))
        press("i", [.control, .command])
        try? await Task.sleep(for: .milliseconds(700))
        log("PROJECTMENU ⌃⌘I -> icon popover \(model.iconEditorProjectID == first.id)")
        if let popover = NSApp.windows.first(where: { "\(type(of: $0))".contains("Popover") && $0.isVisible }) {
            capture(popover, to: output.appending(path: "project-icon-light.png"))
        }
        model.iconEditorProjectID = nil
        try? await Task.sleep(for: .milliseconds(400))

        let archived = model.projects[2]
        model.archiveProject(archived)
        try? await Task.sleep(for: .milliseconds(300))
        press("p", [.option, .command])
        try? await Task.sleep(for: .milliseconds(900))
        log("PROJECTMENU ⌥⌘P -> manage \(model.isManagingProjects), sidebar \(model.projects.map(\.name)), archived \(model.allProjects().filter(\.archived).map(\.name))")
        if let sheet = window.attachedSheet {
            capture(sheet, to: output.appending(path: "manage-projects-light.png"))
        } else {
            log("SNAPSHOT no manage projects sheet")
        }
        model.restoreProject(archived)
        try? await Task.sleep(for: .milliseconds(300))
        log("PROJECTMENU restore -> sidebar \(model.projects.map(\.name))")
        model.isManagingProjects = false
        try? await Task.sleep(for: .milliseconds(500))
        model.destination = .project(first.id)
        model.projectTab = .workItems
        log("PINS \(first.name) -> \(model.pinnedItems(forProject: first.id).map { "\($0.pin.kind)" })")
        model.defaults.set("modules", forKey: SettingKey.foldedSidebarSections)
        for (mode, appearance) in modes {
            NSApp.appearance = NSAppearance(named: appearance)
            try? await Task.sleep(for: .milliseconds(600))
            capture(window, to: output.appending(path: "sidebar-pins-dots-\(mode).png"))
        }
        model.defaults.set("", forKey: SettingKey.foldedSidebarSections)
        NSApp.appearance = NSAppearance(named: .aqua)
        await checkArcLayout(model: model, window: window, output: output)
        await checkHiddenSidebar(model: model, window: window, output: output)
        await checkAgentEdits(model: model)
        if let json = model.exportProjectJSON(first) {
            log("PROJECTMENU export one project -> \(json.components(separatedBy: "\"key\": ").count - 1) project key(s), \(json.count) bytes")
        }
    }

    /// With the sidebar hidden, the traffic lights and the sidebar button stay in the corner and the
    /// page's top row moves in to clear them. Logs `WINDOW` and `SIDEBARBUTTON` lines.
    private static func checkHiddenSidebar(model: AppModel, window: NSWindow, output: URL) async {
        guard let first = model.projects.first else { return }
        model.destination = .project(first.id)
        model.projectTab = .workItems
        model.selectedTaskID = nil
        model.isSidebarVisible = false
        for (page, destination) in [("board", Destination.project(first.id)), ("home", .home)] {
            model.destination = destination
            for (mode, appearance) in modes {
                NSApp.appearance = NSAppearance(named: appearance)
                try? await Task.sleep(for: .milliseconds(600))
                capture(window, to: output.appending(path: "sidebar-hidden-\(page)-\(mode).png"))
            }
        }
        NSApp.appearance = NSAppearance(named: .aqua)
        logLights(window, "sidebar hidden")
        if window.standardWindowButton(.closeButton)?.isHidden != false {
            log("FAIL the traffic lights hid with the sidebar")
        }
        model.toggleSidebar()
        try? await Task.sleep(for: .milliseconds(500))
        log("SIDEBARBUTTON toggle -> sidebar visible \(model.isSidebarVisible)")
        if !model.isSidebarVisible { log("FAIL the sidebar button didn't show the sidebar") }
        model.destination = .project(first.id)
    }

    /// Commands in ⌘K, renaming a task on its card, emoji icons, glass cards, the sidebar on the right,
    /// and the hidden sidebar peeking in.
    private static func checkArcLayout(model: AppModel, window: NSWindow, output: URL) async {
        guard let first = model.projects.first else { return }
        model.destination = .project(first.id)
        model.projectTab = .workItems
        try? await Task.sleep(for: .milliseconds(500))
        guard let task = model.tasks.first(where: { $0.status == .todo }) else { return }

        model.selectedTaskID = task.id
        model.isSearching = true
        model.searchQuery = "move in prog"
        try? await Task.sleep(for: .milliseconds(500))
        let found = PaletteCommand.available(in: model).filter { $0.matches(["move", "in", "prog"]) }
        log("COMMAND 'move in prog' -> \(found.map(\.title))")
        capture(window, to: output.appending(path: "command-bar-light.png"))
        model.isSearching = false
        found.first?.run(model)
        try? await Task.sleep(for: .milliseconds(400))
        log("COMMAND ran -> \(model.identifier(of: task)) now \(model.selectedTask.map { "\($0.status)" } ?? "-")")
        if let moved = model.selectedTask, let back = model.lanes.first(where: { $0.id == task.laneId }) {
            model.moveTask(moved.id, to: back, at: 0)
        }

        model.selectedTaskID = nil
        model.clickTitle(of: task)
        model.clickTitle(of: task)
        try? await Task.sleep(for: .milliseconds(500))
        log("RENAME click twice -> renaming \(model.renamingTaskID == task.id)")
        capture(window, to: output.appending(path: "task-rename-light.png"))
        model.renameTask(task, to: task.title + " (renamed)")
        try? await Task.sleep(for: .milliseconds(300))
        log("RENAME saved -> \(model.tasks.first { $0.id == task.id }?.title ?? "-")")
        log("HISTORY \(model.identifier(of: task)) -> \(model.history(of: task).map { "\($0.field): \($0.oldValue) -> \($0.newValue)" })")
        model.selectedTaskID = task.id
        try? await Task.sleep(for: .milliseconds(500))
        capture(window, to: output.appending(path: "task-panel-light.png"))
        model.renameTask(model.tasks.first { $0.id == task.id } ?? task, to: task.title)
        model.selectedTaskID = nil

        var emoji = first
        emoji.icon = "🚀"
        model.updateProject(emoji)
        model.defaults.set(SurfaceStyle.glass.rawValue, forKey: SettingKey.cardStyle)
        for (mode, appearance) in modes {
            NSApp.appearance = NSAppearance(named: appearance)
            try? await Task.sleep(for: .milliseconds(600))
            capture(window, to: output.appending(path: "glass-cards-\(mode).png"))
        }
        model.defaults.set(SurfaceStyle.solid.rawValue, forKey: SettingKey.cardStyle)
        model.updateProject(first)
        NSApp.appearance = NSAppearance(named: .aqua)
        model.isSidebarVisible = false
        try? await Task.sleep(for: .milliseconds(500))
        capture(window, to: output.appending(path: "sidebar-hidden-light.png"))
        model.isSidebarVisible = true
        try? await Task.sleep(for: .milliseconds(400))
    }

    /// Runs the bundled `openboard` command against this store, the way an agent would, and checks
    /// that the app shows the new task without being told.
    private static func checkAgentEdits(model: AppModel) async {
        guard let project = model.projects.first else { return }
        model.destination = .project(project.id)
        model.projectTab = .workItems
        try? await Task.sleep(for: .milliseconds(400))
        let cli = Bundle.main.bundleURL.appending(path: "Contents/Helpers/openboard")
        let process = Process()
        process.executableURL = cli
        process.arguments = ["--store", model.storePath, "add", project.key, "Added by an agent", "--status", "doing"]
        process.standardOutput = FileHandle.nullDevice
        do {
            try process.run()
            process.waitUntilExit()
        } catch {
            log("AGENT could not run \(cli.path): \(error.localizedDescription)")
            return
        }
        try? await Task.sleep(for: .milliseconds(1800))
        let shown = model.tasks.first { $0.title == "Added by an agent" }
        log("AGENT cli exit \(process.terminationStatus) -> app shows it: \(shown.map { "\(model.identifier(of: $0)) \($0.status)" } ?? "no")")
        guard let shown else { return }
        let cliActor = model.history(of: shown).first?.actor ?? "-"
        log("HISTORY cli actor -> \(cliActor)")
        if cliActor != "cli" { failures += 1 }

        // An agent claims it from its own process; a second agent is refused; the app releases it.
        let claim = { (agent: String) -> Int32 in
            let process = Process()
            process.executableURL = cli
            process.arguments = ["--store", model.storePath, "claim", model.identifier(of: shown), "--agent", agent]
            process.standardOutput = FileHandle.nullDevice
            process.standardError = FileHandle.nullDevice
            try? process.run()
            process.waitUntilExit()
            return process.terminationStatus
        }
        let first = claim("codex"), second = claim("claude")
        try? await Task.sleep(for: .milliseconds(1800))
        let held = model.tasks.first { $0.id == shown.id }
        log("AGENT claim exit \(first), second claim exit \(second) -> app shows \(held.map { "\($0.agent) \($0.agentSession)" } ?? "no")")
        if let held { model.releaseTask(held) }
        let released = model.tasks.first { $0.id == shown.id }
        log("AGENT release -> \(released.map { "\($0.agent) \($0.agentSession)" } ?? "no")")

        // Archive it, see it in the archive sheet, then restore it.
        model.selectedTaskID = shown.id
        try? await Task.sleep(for: .milliseconds(300))
        if let task = model.selectedTask { model.archiveTask(task) }
        try? await Task.sleep(for: .milliseconds(500))
        let archived = model.archivedTasks(forProject: project.id).contains { $0.id == shown.id }
        log("ARCHIVE menu -> off the board \(!model.tasks.contains { $0.id == shown.id }), in archive \(archived)")
        model.archiveProjectID = project.id
        try? await Task.sleep(for: .milliseconds(800))
        if let window = NSApp.windows.first(where: { $0.isVisible && $0.canBecomeMain }), let sheet = window.attachedSheet {
            capture(sheet, to: URL(fileURLWithPath: ProcessInfo.processInfo.environment["APP_SNAPSHOT"] ?? "/tmp")
                .appending(path: "archived-items-light.png"))
        } else {
            log("SNAPSHOT no archive sheet")
        }
        model.archiveProjectID = nil
        try? await Task.sleep(for: .milliseconds(400))
        model.restoreTask(shown)
        log("ARCHIVE restore -> back on the board \(model.tasks.contains { $0.id == shown.id })")
        model.deleteTask(shown)
    }

    /// Width of the sidebar, or 0 when it is hidden.
    private static func sidebarWidth(_ model: AppModel) -> Int {
        return model.isSidebarVisible ? Int(model.defaults.double(forKey: SettingKey.sidebarWidth)) : 0
    }

    /// Sends a key press through the main menu, as the keyboard would.
    static func press(_ key: String, _ modifiers: NSEvent.ModifierFlags, keyCode: UInt16 = 0) {
        // A real Shift key press carries the shifted character ("A" for ⇧⌘A).
        let typed = modifiers.contains(.shift) ? key.uppercased() : key
        // The app may not be frontmost while another app has focus; the visible main window still takes the key.
        guard let window = NSApp.keyWindow ?? NSApp.mainWindow ?? NSApp.windows.first(where: { $0.isVisible && $0.canBecomeMain }),
              let event = NSEvent.keyEvent(
                  with: .keyDown, location: .zero, modifierFlags: modifiers, timestamp: ProcessInfo.processInfo.systemUptime,
                  windowNumber: window.windowNumber, context: nil, characters: typed, charactersIgnoringModifiers: typed,
                  isARepeat: false, keyCode: keyCode
              )
        else { return }
        // AppKit updates menus before matching a real key press; SwiftUI refreshes its items then.
        func update(_ menu: NSMenu) {
            menu.delegate?.menuNeedsUpdate?(menu)
            menu.update()
            for item in menu.items { if let submenu = item.submenu { update(submenu) } }
        }
        NSApp.mainMenu.map(update)
        let handled = NSApp.mainMenu?.performKeyEquivalent(with: event) ?? false
        log("KEY \(modifiers.contains(.control) ? "⌃" : "")\(modifiers.contains(.option) ? "⌥" : "")\(modifiers.contains(.shift) ? "⇧" : "")\(modifiers.contains(.command) ? "⌘" : "")\(key): handled \(handled)")
    }

    /// Holds the sidebar halfway between the first two projects, so the shot shows both pages and the
    /// blended theme, then the second project after the slide settles.
    /// The "+" page past the last project, the New Project form with a theme, Cancel, and Create.
    private static func checkNewProject(model: AppModel, window: NSWindow, output: URL) async {
        guard let last = model.projects.last else { return }
        let pager = model.pager
        for (mode, appearance) in modes {
            NSApp.appearance = NSAppearance(named: appearance)
            model.destination = .project(last.id)
            try? await Task.sleep(for: .milliseconds(500))
            pager.pose(neighbor: SpacePager.draftID, side: 1, offset: -pager.width * 0.55)
            try? await Task.sleep(for: .milliseconds(400))
            capture(window, to: output.appending(path: "new-project-plus-\(mode).png"))
            pager.pose(neighbor: nil, side: 1, offset: 0)
            model.beginNewProject()
            try? await Task.sleep(for: .milliseconds(800))
            model.projectDraft?.name = "Garden Plans"
            model.projectDraft?.icon = "leaf"
            model.projectDraft?.color = "green"
            try? await Task.sleep(for: .milliseconds(300))
            capture(window, to: output.appending(path: "new-project-\(mode).png"))
            model.themeEditorProjectID = SpacePager.draftID
            try? await Task.sleep(for: .milliseconds(600))
            if var draft = model.projectDraft {
                draft.themeColors = ["#3FA34D", "#C9D84B"]
                draft.themeGrain = 30
                model.previewTheme(draft)
            }
            try? await Task.sleep(for: .milliseconds(500))
            capture(window, to: output.appending(path: "new-project-theme-\(mode).png"))
            model.themeEditorProjectID = nil
            try? await Task.sleep(for: .milliseconds(300))
            log("NEWPROJECT \(mode) key \(model.draftKey), page \(pager.currentID(model: model) ?? "-")")
            model.cancelNewProject()
            try? await Task.sleep(for: .milliseconds(900))
            log("NEWPROJECT \(mode) cancel -> draft \(model.projectDraft != nil), page \(model.spaceProject?.name ?? "-")")
        }
        NSApp.appearance = NSAppearance(named: .aqua)
        let before = model.projects.count
        model.beginNewProject()
        try? await Task.sleep(for: .milliseconds(800))
        model.projectDraft?.name = "Garden Plans"
        model.draftKeyEdited = true
        model.projectDraft?.key = "GRD"
        model.projectDraft?.themeColors = ["#3FA34D"]
        model.createDraftProject()
        try? await Task.sleep(for: .milliseconds(600))
        let made = model.spaceProject
        log("NEWPROJECT create -> projects \(before) -> \(model.projects.count), open \(made?.name ?? "-") \(made?.key ?? "-") \(made?.themeColors ?? []), draft \(model.projectDraft != nil)")
        capture(window, to: output.appending(path: "new-project-created-light.png"))
        if let made { model.deleteProject(made) }
        try? await Task.sleep(for: .milliseconds(400))
    }

    private static func captureSwipe(model: AppModel, window: NSWindow, output: URL) async {
        guard model.projects.count > 1 else { return }
        let pager = model.pager
        for (mode, appearance) in modes {
            NSApp.appearance = NSAppearance(named: appearance)
            model.destination = .project(model.projects[0].id)
            model.projectTab = .workItems
            try? await Task.sleep(for: .milliseconds(500))
            pager.pose(neighbor: model.projects[1].id, side: 1, offset: -pager.width * 0.5)
            try? await Task.sleep(for: .milliseconds(400))
            capture(window, to: output.appending(path: "swipe-halfway-\(mode).png"))
            pager.pose(neighbor: nil, side: 1, offset: 0)
            pager.show(model.projects[1].id, model: model)
            try? await Task.sleep(for: .milliseconds(110))
            capture(window, to: output.appending(path: "swipe-sliding-\(mode).png"))
            try? await Task.sleep(for: .milliseconds(800))
            capture(window, to: output.appending(path: "swipe-settled-\(mode).png"))
            if let project = model.spaceProject {
                model.editTheme(of: project)
                try? await Task.sleep(for: .milliseconds(900))
                capture(window, to: output.appending(path: "theme-editor-window-\(mode).png"))
                if let popover = NSApp.windows.first(where: { "\(type(of: $0))".contains("Popover") && $0.isVisible }) {
                    capture(popover, to: output.appending(path: "theme-editor-\(mode).png"))
                } else {
                    log("SNAPSHOT no theme editor popover")
                }
                model.themeEditorProjectID = nil
                try? await Task.sleep(for: .milliseconds(400))
            }
            if model.projects.count > 2 {
                pager.show(model.projects[2].id, model: model)
                try? await Task.sleep(for: .milliseconds(900))
                capture(window, to: output.appending(path: "swipe-third-\(mode).png"))
            }
        }
    }

    /// Sends the mouse's back and forward buttons to the pager and logs where each press ends up.
    private static func checkMouseButtons(model: AppModel) async {
        guard model.projects.count > 2 else { return }
        let ids = model.projects.map(\.id)
        let key = SettingKey.swipeBetweenProjects
        let saved = model.defaults.object(forKey: key)
        func press(_ button: Int64, inside: Bool = true) {
            guard let cg = CGEvent(mouseEventSource: nil, mouseType: .otherMouseDown, mouseCursorPosition: .zero, mouseButton: .center) else { return }
            cg.setIntegerValueField(.mouseEventButtonNumber, value: button)
            guard let sent = NSEvent(cgEvent: cg) else { return }
            _ = model.pager.handle(sent, inside: inside, model: model)
        }
        func check(_ name: String, from start: Int, expect: Int, _ action: () -> Void) async {
            model.destination = .project(ids[start])
            try? await Task.sleep(for: .milliseconds(500))
            action()
            try? await Task.sleep(for: .milliseconds(700))
            let got = model.spaceProject.flatMap { p in ids.firstIndex(of: p.id) }
            log("MOUSE \(name): expected \(model.projects[expect].key), got \(got.map { model.projects[$0].key } ?? "-"), draft \(model.projectDraft != nil)")
        }
        let last = ids.count - 1
        model.defaults.set(true, forKey: key)
        await check("forward", from: 0, expect: 1) { press(4) }
        await check("back", from: 1, expect: 0) { press(3) }
        await check("back on first", from: 0, expect: 0) { press(3) }
        await check("forward on last", from: last, expect: last) { press(4) }
        await check("two quick forwards", from: 0, expect: 2) { press(4); press(4) }
        await check("middle button", from: 1, expect: 1) { press(2) }
        await check("pointer outside", from: 1, expect: 1) { press(4, inside: false) }
        model.defaults.set(false, forKey: key)
        await check("setting off", from: 1, expect: 1) { press(4) }
        if let saved { model.defaults.set(saved, forKey: key) } else { model.defaults.removeObject(forKey: key) }
        model.destination = .project(ids[0])
        try? await Task.sleep(for: .milliseconds(500))
    }

    /// Drives drags through the board's drag controller and logs how far each landed card ends up from
    /// where the lifted card settled. More than a point shows as a jump on release.
    private static func checkDrops(model: AppModel, window: NSWindow, output: URL) async {
        guard let project = model.projects.first else { return }
        NSApp.appearance = NSAppearance(named: .aqua)
        model.destination = .project(project.id)
        model.projectTab = .workItems
        try? await Task.sleep(for: .milliseconds(800))
        guard let todo = model.lanes.first(where: { $0.status == .todo }),
              let doing = model.lanes.first(where: { $0.status == .doing })
        else { return }
        let savedSwimlanes = model.defaults.string(forKey: SettingKey.swimlanes)
        let activeSwimlanes = model.defaults.choice(SettingKey.swimlanes, default: SwimlaneGroup.none)
        if activeSwimlanes == .none {
            await checkDrop("across", from: todo, at: 0, to: doing, slot: 1, model: model, window: window, output: output)
            await checkDrop("within", from: todo, at: 0, to: todo, slot: 2, model: model, window: window, output: output)
            await checkDrop("cancel", from: todo, at: 1, to: nil, slot: 0, model: model, window: window, output: output)
            if model.modules.count >= 2 {
                model.defaults.set(SwimlaneGroup.module.rawValue, forKey: SettingKey.swimlanes)
                try? await Task.sleep(for: .milliseconds(500))
                let sourceKey = "module:\(model.modules[0].id)"
                let targetKey = "module:\(model.modules[1].id)"
                await checkDrop("swimlane-across", from: todo, at: 0, to: doing, slot: 0,
                                sourceSwimlaneKey: sourceKey, toSwimlaneKey: targetKey,
                                model: model, window: window, output: output)
                if let savedSwimlanes {
                    model.defaults.set(savedSwimlanes, forKey: SettingKey.swimlanes)
                } else {
                    model.defaults.removeObject(forKey: SettingKey.swimlanes)
                }
                try? await Task.sleep(for: .milliseconds(500))
            }
        } else if activeSwimlanes == .module, model.modules.count >= 2 {
            let m0 = "module:\(model.modules[0].id)"
            let m1 = "module:\(model.modules[1].id)"
            await checkDrop("across", from: todo, at: 0, to: doing, slot: 0,
                            sourceSwimlaneKey: m0, toSwimlaneKey: m1, model: model, window: window, output: output)
            await checkDrop("within", from: todo, at: 0, to: todo, slot: 1,
                            sourceSwimlaneKey: m0, toSwimlaneKey: m0, model: model, window: window, output: output)
            await checkDrop("cancel", from: todo, at: 0, to: nil, slot: 0,
                            sourceSwimlaneKey: m0, toSwimlaneKey: nil, model: model, window: window, output: output)
        }
    }

    private static func checkDrop(
        _ name: String, from source: Lane, at index: Int, to lane: Lane?, slot: Int,
        sourceSwimlaneKey: String? = nil, toSwimlaneKey: String? = nil,
        model: AppModel, window: NSWindow, output: URL
    ) async {
        let drag = model.boardDrag
        let cards: [TaskItem]
        if let sourceSwimlaneKey, sourceSwimlaneKey.hasPrefix("module:") {
            let moduleID = String(sourceSwimlaneKey.dropFirst("module:".count))
            cards = model.visibleTasks(in: source).filter { $0.moduleId == moduleID }
        } else {
            cards = model.visibleTasks(in: source)
        }
        let sourceTargetKey = sourceSwimlaneKey.map { "\(source.id)::\($0)" } ?? source.id
        guard cards.indices.contains(index),
              let start = drag.geometry.cellCards[sourceTargetKey]?[cards[index].id] ?? drag.geometry.cards[cards[index].id]
        else {
            log("DROP \(name): no card")
            return
        }
        let task = cards[index]
        let grab = CGPoint(x: start.midX, y: start.midY)
        func destination() -> CGPoint {
            let destKey = lane.map { l in toSwimlaneKey.map { "\(l.id)::\($0)" } ?? l.id }
            guard let lane, let destKey, let laneFrame = drag.geometry.lanes[destKey] else {
                return CGPoint(x: grab.x, y: window.frame.height + 200)
            }
            let others: [TaskItem]
            if let toSwimlaneKey, toSwimlaneKey.hasPrefix("module:") {
                let moduleID = String(toSwimlaneKey.dropFirst("module:".count))
                others = model.visibleTasks(in: lane).filter { $0.id != task.id && $0.moduleId == moduleID }
            } else {
                others = model.visibleTasks(in: lane).filter { $0.id != task.id }
            }
            let y = others.indices.contains(slot)
                ? ((drag.geometry.cellCards[destKey]?[others[slot].id] ?? drag.geometry.cards[others[slot].id])?.minY ?? laneFrame.midY) + 4
                : laneFrame.maxY - 24
            return CGPoint(x: laneFrame.midX, y: y)
        }
        for step in 1...12 {
            let end = destination()
            let t = CGFloat(step) / 12
            let point = CGPoint(x: grab.x + (end.x - grab.x) * t, y: grab.y + (end.y - grab.y) * t)
            drag.update(task, location: point, start: grab,
                        sourceTargetKey: sourceSwimlaneKey != nil ? sourceTargetKey : nil,
                        sourceSwimlaneKey: sourceSwimlaneKey, model: model)
            try? await Task.sleep(for: .milliseconds(40))
        }
        try? await Task.sleep(for: .milliseconds(400))
        drag.update(task, location: destination(), start: grab,
                    sourceTargetKey: sourceSwimlaneKey != nil ? sourceTargetKey : nil,
                    sourceSwimlaneKey: sourceSwimlaneKey, model: model)
        try? await Task.sleep(for: .milliseconds(100))
        capture(window, to: output.appending(path: "drop-\(name)-1-held.png"))
        drag.end(task, model: model)
        let landing = drag.pointer.landing
        try? await Task.sleep(for: .milliseconds(90))
        capture(window, to: output.appending(path: "drop-\(name)-2-gliding.png"))
        try? await Task.sleep(for: .milliseconds(700))
        capture(window, to: output.appending(path: "drop-\(name)-3-landed.png"))
        let landedKey = toSwimlaneKey.flatMap { key in lane.map { "\($0.id)::\(key)" } } ?? sourceTargetKey
        let landed = (drag.geometry.cellCards[landedKey]?[task.id] ?? drag.geometry.cards[task.id])?.origin
        let gap = landing.flatMap { landing in landed.map { hypot($0.x - landing.x, $0.y - landing.y) } }
        let moved = model.tasks.first { $0.id == task.id }
        let movedLane = moved.flatMap { m in model.lanes.first { $0.id == m.laneId } }
        log("DROP \(name): glide ended at \(landing.map { "\($0)" } ?? "-"), card at \(landed.map { "\($0)" } ?? "-"), "
            + "gap \(gap.map { String(format: "%.2f", $0) } ?? "-") pt, lane \(movedLane?.name ?? "-"), "
            + "module \(moved?.moduleId ?? "-"), still dragging: \(model.dragging != nil)")
    }

    /// Controller-driven layout regression; native gesture lifetime is checked separately.
    private static func checkDragReturn(model: AppModel, window: NSWindow, output: URL) async {
        func require(_ condition: @autoclosure () -> Bool, _ message: String) {
            guard condition() else { log("RETURN FAIL: \(message)"); exit(1) }
        }
        do {
            for onlyCard in [false, true] {
                // Own every fixture. Never delete tasks from a pre-existing lane.
                let project = try model.store.createProject(name: "Drag return fixture")
                let lanes = try model.store.lanes(projectId: project.id)
                guard let source = lanes.first(where: { $0.status == .todo }),
                      let other = lanes.first(where: { $0.status == .doing }) else {
                    log("RETURN FAIL: fixture lanes missing"); exit(1)
                }
                if !onlyCard { _ = try model.store.createTask(laneId: source.id, title: "First card", atTop: false) }
                let task = try model.store.createTask(laneId: source.id, title: "Returning card", atTop: false)
                _ = try model.store.createTask(laneId: other.id, title: "Other lane card", atTop: false)
                model.reload()
                model.destination = .project(project.id)
                model.projectTab = .workItems
                model.clearFilters()
                try await Task.sleep(for: .milliseconds(600))
                require(model.tasks(in: source).count == (onlyCard ? 1 : 2), "wrong fixture card count")
                let drag = model.boardDrag
                for pause in [40, 200, 400] {
                    guard let frame = drag.geometry.cards[task.id], let viewport = drag.geometry.viewports[other.id] else {
                        log("RETURN FAIL: source card or destination viewport missing"); exit(1)
                    }
                    let start = CGPoint(x: frame.midX, y: frame.midY)
                    let away = CGPoint(x: viewport.midX, y: max(viewport.minY + 80, start.y))
                    drag.update(task, location: CGPoint(x: start.x + 12, y: start.y), start: start, model: model)
                    try await Task.sleep(for: .milliseconds(80))
                    for _ in 0..<3 {
                        drag.update(task, location: away, start: start, model: model)
                        require(model.dragging?.target?.laneID == other.id, "never targeted other lane")
                        try await Task.sleep(for: .milliseconds(pause))
                        drag.update(task, location: start, start: start, model: model)
                        try await Task.sleep(for: .milliseconds(pause))
                    }
                    let expectedSlot = onlyCard ? 0 : 1
                    require(model.dragging?.target == DropTarget(laneID: source.id, slot: expectedSlot), "not returning to final slot")
                    require(drag.geometry.placeholders[source.id]?.slot == expectedSlot, "return placeholder not measured")
                    let commits = drag.testCommittedDrops
                    drag.testLandingOrigin = nil
                    drag.end(task, model: model)
                    try await Task.sleep(for: .milliseconds(800))
                    let saved = try model.store.tasks(projectId: project.id).filter { $0.laneId == source.id && $0.archivedAt == nil }
                    require(drag.testCommittedDrops == commits + 1, "drop was cancelled or write failed")
                    require(model.errorMessage == nil, "store reported an error")
                    require(saved.count == (onlyCard ? 1 : 2) && saved.last?.id == task.id, "persisted count/order mismatch")
                    require(model.dragging == nil && drag.pointer.task == nil, "drag did not finish")
                    guard let landing = drag.testLandingOrigin, let landed = drag.geometry.cards[task.id]?.origin else {
                        log("RETURN FAIL: missing landing geometry"); exit(1)
                    }
                    let gap = hypot(landing.x - landed.x, landing.y - landed.y)
                    log("RETURN only=\(onlyCard) pause=\(pause) measured=true visited=true slot=\(expectedSlot) committed=true cleared=true gap=\(String(format: "%.2f", gap)) pt")
                    require(gap <= 1, "landing gap exceeds 1 pt")
                }
                if onlyCard {
                    for (mode, appearance) in modes {
                        NSApp.appearance = NSAppearance(named: appearance)
                        try await Task.sleep(for: .milliseconds(300))
                        capture(window, to: output.appending(path: "return-\(mode).png"))
                    }
                }
            }
            log("RETURN PASS: all six layout round trips")
            exit(0)
        } catch {
            log("RETURN FAIL: \(error)")
            exit(1)
        }
    }

    /// Exercise actual mouse delivery: controller-only tests cannot detect a recycled gesture owner.
    private static func checkNativeDragRelease(model: AppModel, window: NSWindow, output: URL) async {
        guard let project = model.projects.first else { exit(1) }
        model.destination = .project(project.id)
        model.projectTab = .workItems
        model.clearFilters()
        guard let lane = model.lanes.first(where: { $0.status == .todo }) else { exit(1) }
        var added: [String] = []
        for index in 0..<45 {
            if let task = try? model.store.createTask(laneId: lane.id, title: "Release regression card \(index)", atTop: false) {
                added.append(task.id)
            }
        }
        model.reloadTasks()
        try? await Task.sleep(for: .milliseconds(800))
        let drag = model.boardDrag
        guard let task = model.tasks(in: lane).first, let frame = drag.geometry.cards[task.id],
              let viewport = drag.geometry.viewports[lane.id], let content = window.contentView else { exit(1) }
        let start = CGPoint(x: frame.midX, y: frame.midY)
        let edge = CGPoint(x: viewport.midX, y: viewport.maxY - 8)
        func post(_ type: NSEvent.EventType, _ point: CGPoint) {
            let location = CGPoint(x: drag.testBoardFrame.minX + point.x,
                                   y: content.bounds.height - drag.testBoardFrame.minY - point.y)
            guard let event = NSEvent.mouseEvent(with: type, location: location, modifierFlags: [],
                timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: window.windowNumber,
                context: nil, eventNumber: 0, clickCount: 1, pressure: type == .leftMouseUp ? 0 : 1) else { return }
            window.sendEvent(event)
        }
        window.makeKeyAndOrderFront(nil)
        log("RELEASE start=\(start) frame=\(frame) key=\(window.isKeyWindow)")
        post(.leftMouseDown, start)
        for step in 1...20 {
            let t = CGFloat(step) / 20
            post(.leftMouseDragged, CGPoint(x: start.x + (edge.x - start.x) * t,
                                           y: start.y + (edge.y - start.y) * t))
            try? await Task.sleep(for: .milliseconds(30))
        }
        log("RELEASE began=\(drag.pointer.task != nil) board=\(drag.testBoardFrame)")
        for _ in 0..<35 {
            post(.leftMouseDragged, edge)
            try? await Task.sleep(for: .milliseconds(40))
        }
        let sourceMeasured = drag.geometry.cards[task.id] != nil
        let targetBeforeMotion = model.dragging?.target
        let shifted = CGPoint(x: edge.x, y: viewport.midY)
        post(.leftMouseDragged, shifted)
        try? await Task.sleep(for: .milliseconds(120))
        let followsAfterRecycling = hypot(drag.pointer.location.x - shifted.x, drag.pointer.location.y - shifted.y) < 1
        let target = model.dragging?.target
        let shuffledAfterRecycling = target != targetBeforeMotion
        let endCalls = drag.testEndCalls
        capture(window, to: output.appending(path: "release-before.png"))
        post(.leftMouseUp, shifted)
        try? await Task.sleep(for: .milliseconds(800))
        capture(window, to: output.appending(path: "release-after.png"))
        let saved = (try? model.store.tasks(projectId: project.id)) ?? []
        let savedIndex = saved.filter { $0.laneId == lane.id && $0.archivedAt == nil }.firstIndex { $0.id == task.id }
        let persisted = savedIndex == target?.slot && savedIndex != nil
        log("RELEASE sourceMeasured=\(sourceMeasured) follows=\(followsAfterRecycling) shuffled=\(shuffledAfterRecycling) persisted=\(persisted) target=\(String(describing: target)) endCalls=\(drag.testEndCalls - endCalls) dragging=\(model.dragging != nil) landing=\(String(describing: drag.pointer.landing))")
        guard !sourceMeasured, followsAfterRecycling, shuffledAfterRecycling, persisted,
              model.dragging == nil, drag.pointer.task == nil else { exit(1) }
        // Restore the short synthetic lane for the ordinary drop checks.
        for id in added { try? model.store.deleteTask(id: id) }
        model.reloadTasks()
        _ = drag.scrollLaneBy[lane.id]?(-100_000)
        try? await Task.sleep(for: .milliseconds(500))
        await checkDrops(model: model, window: window, output: output)
        exit(model.dragging == nil && drag.pointer.task == nil ? 0 : 1)
    }

    /// Long lanes must scroll with a stationary pointer at either edge, using current frames.
    private static func checkVerticalDrag(model: AppModel, window: NSWindow, output: URL) async {
        guard let lane = model.lanes.first(where: { $0.status == .todo }) else { return }
        for index in 0..<45 {
            _ = try? model.store.createTask(laneId: lane.id,
                title: index.isMultiple(of: 3) ? "A longer regression card that wraps onto another line \(index)" : "Scroll card \(index)",
                atTop: false)
        }
        model.reloadTasks()
        try? await Task.sleep(for: .milliseconds(700))
        let drag = model.boardDrag
        guard let task = model.tasks(in: lane).first, let frame = drag.geometry.cards[task.id],
              let viewport = drag.geometry.viewports[lane.id] else {
            log("VERTICAL missing geometry")
            exit(1)
        }
        func firstVisible() -> Int {
            model.tasks(in: lane).enumerated().first { _, task in
                task.id != drag.pointer.task?.id && (drag.geometry.cards[task.id].map { $0.intersects(viewport) && $0.height > 0 } ?? false)
            }?.offset ?? -1
        }
        let start = CGPoint(x: frame.midX, y: frame.midY)
        drag.update(task, location: CGPoint(x: viewport.midX, y: viewport.maxY - 4), start: start, model: model)
        try? await Task.sleep(for: .milliseconds(1200))
        let down = firstVisible()
        capture(window, to: output.appending(path: "vertical-bottom.png"))
        drag.update(task, location: CGPoint(x: viewport.midX, y: viewport.minY + 4), start: start, model: model)
        try? await Task.sleep(for: .milliseconds(1200))
        let up = firstVisible()
        capture(window, to: output.appending(path: "vertical-top.png"))
        drag.abandon(task, model: model)
        try? await Task.sleep(for: .milliseconds(400))
        log("VERTICAL first visible after down \(down), after up \(up), still dragging \(model.dragging != nil)")
        guard down > 1, up >= 0, up < down, model.dragging == nil else { exit(1) }
    }

    static let modes: [(String, NSAppearance.Name)] = [("light", .aqua), ("dark", .darkAqua)]

    private struct SnapshotPage {
        let name: String
        let destination: Destination
        var tab: ProjectTab = .workItems
        var layout: WorkLayout = .kanban
        var selectsTask = false
        /// Selects the task an agent holds, to show who has it in the task panel.
        var selectsHeldTask = false
        var dragsTask = false
        var searches = false
        var priorities: Set<Priority> = []
    }

    private static func show(_ page: SnapshotPage, in model: AppModel) {
        model.defaults.set(page.layout.rawValue, forKey: SettingKey.workLayout)
        model.destination = page.destination
        model.projectTab = page.tab
        model.priorityFilter = page.priorities
        model.isSearching = page.searches
        model.selectedTaskID = page.selectsTask ? firstInProgressTask(in: model)?.id : nil
        model.dragging = page.dragsTask ? sampleDrag(in: model) : nil
    }

    private static func captureSheets(
        window: NSWindow,
        output: URL,
        present: () -> Void,
        dismiss: () -> Void,
        name: (String) -> String
    ) async {
        for (mode, appearance) in modes {
            NSApp.appearance = NSAppearance(named: appearance)
            present()
            try? await Task.sleep(for: .milliseconds(900))
            if let sheet = window.attachedSheet {
                capture(sheet, to: output.appending(path: "\(name(mode)).png"))
            }
            dismiss()
            try? await Task.sleep(for: .milliseconds(500))
        }
    }

    /// A to-do card lifted over the first in-progress lane, so the shot shows both outlines.
    private static func sampleDrag(in model: AppModel) -> DraggedTask? {
        guard let lane = model.lanes.first(where: { $0.status == .doing }),
              let task = model.tasks.first(where: { $0.status == .todo && $0.projectId == lane.projectId })
        else { return nil }
        return DraggedTask(taskID: task.id, height: 96, target: DropTarget(laneID: lane.id, slot: 1))
    }

    private static func captureCommitMetadata(model: AppModel, window: NSWindow, output: URL) async {
        guard let project = model.projects.first, var task = model.tasks.first else { return }
        model.destination = .project(project.id)
        model.projectTab = .workItems
        guard let repository = ProcessInfo.processInfo.environment["APP_COMMIT_REPOSITORY"],
              let id = ProcessInfo.processInfo.environment["APP_COMMIT_ID"] else { return }
        do { try model.store.setProjectRepository(projectId: project.id, path: repository) }
        catch { log("COMMIT repository failed: \(error)"); return }
        await captureSheets(window: window, output: output) {
            model.projectBeingEdited = project
        } dismiss: {
            model.projectBeingEdited = nil
        } name: { "commit-settings-\($0)" }
        let original = task
        task.commitId = id
        task.commitDate = nil
        model.save(task, from: original)
        model.setStatus(.done, of: task)
        model.selectedTaskID = task.id
        for visible in [true, false] {
            model.defaults.set(visible, forKey: SettingKey.showCommitDate)
            for (mode, appearance) in modes {
                NSApp.appearance = NSAppearance(named: appearance)
                try? await Task.sleep(for: .milliseconds(800))
                capture(window, to: output.appending(path: "commit-\(visible ? "shown" : "hidden")-\(mode).png"))
            }
        }
        model.defaults.set(true, forKey: SettingKey.showCommitDate)
        let clipboard = NSPasteboard.withUniqueName()
        CommitIDPresentation.copy(id, to: clipboard)
        log("COMMIT copied full hash=\(clipboard.string(forType: .string) == id)")
        clipboard.releaseGlobally()
        func commitField(in view: NSView) -> NSTextField? {
            if let field = view as? NSTextField, field.placeholderString == "Add commit…" { return field }
            return view.subviews.lazy.compactMap { commitField(in: $0) }.first
        }
        if let root = window.contentView, let field = commitField(in: root) {
            log("COMMIT short display=\(field.stringValue == String(id.prefix(7)))")
            log("COMMIT click-to-copy field=\(!field.isEditable)")
            field.isEditable = true
            field.isSelectable = true
            window.makeFirstResponder(field)
            log("COMMIT editing full hash=\(field.currentEditor()?.string == id)")
            window.makeFirstResponder(nil)
            field.isEditable = false
            field.isSelectable = false
        }
        if let saved = model.tasks.first(where: { $0.id == task.id }) {
            log("COMMIT hidden date retained=\(saved.commitDate != nil), completed=\(saved.completedAt != nil)")
            var draft = TaskDraft(editing: saved)
            draft.commitID = id
            log("COMMIT sheet save=\(model.apply(draft))")
            draft.editingTaskID = nil
            draft.commitID = "invalid"
            let before = model.tasks.count
            let accepted = model.create(draft)
            log("COMMIT invalid create rejected=\(!accepted && model.tasks.count == before)")
            model.errorMessage = nil
            model.openInSheet(model.tasks.first(where: { $0.id == task.id }) ?? saved)
            try? await Task.sleep(for: .milliseconds(800))
            if let sheet = window.attachedSheet {
                capture(sheet, to: output.appending(path: "commit-sheet-dark.png"))
            }
            model.taskDraft = nil
            try? await Task.sleep(for: .milliseconds(300))
            model.defaults.set(CommitDestination.openboard.rawValue, forKey: SettingKey.commitDestination)
            model.openCommit(projectID: project.id, id: id)
            try? await Task.sleep(for: .milliseconds(800))
            log("COMMIT viewer resolved=\(model.commitBeingViewed?.id == id)")
            if let sheet = window.attachedSheet {
                capture(sheet, to: output.appending(path: "commit-viewer-dark.png"))
            }
            model.commitBeingViewed = nil
            try? await Task.sleep(for: .milliseconds(300))
        }
    }

    private static func checkItemLinks(model: AppModel, window: NSWindow, output: URL) async {
        guard let project = model.projects.first else { return }
        model.destination = .project(project.id)
        model.projectTab = .workItems
        guard let blocked = firstInProgressTask(in: model),
              let blocker = model.tasks.first(where: { $0.id != blocked.id && $0.status == .todo }),
              let related = model.tasks.first(where: { $0.id != blocked.id && $0.id != blocker.id && $0.status == .backlog })
        else {
            log("LINKS missing sample tasks")
            failures += 1
            return
        }

        let created = model.createItemLink(sourceItemID: blocker.id, kind: .blocks, targetItemID: blocked.id, targetRef: nil)
            && model.createItemLink(sourceItemID: blocked.id, kind: .relates, targetItemID: related.id, targetRef: nil)
            && model.createItemLink(sourceItemID: blocked.id, kind: .evidence, targetItemID: nil,
                                    targetRef: "https://github.com/igorsyrbu/openboard/issues/28")
        if !created || !model.isBlocked(blocked.id) || model.links(for: blocked.id).count != 3 {
            log("LINKS create or blocked state failed (created=\(created), blocked=\(model.isBlocked(blocked.id)), count=\(model.links(for: blocked.id).count))")
            failures += 1
        }

        await captureSheets(window: window, output: output) {
            model.taskAddingLink = blocked
        } dismiss: {
            model.taskAddingLink = nil
        } name: { "add-link-\($0)" }

        let interfaceBefore = model.defaults.string(forKey: SettingKey.interfaceStyle)
        model.defaults.set(SurfaceStyle.solid.rawValue, forKey: SettingKey.interfaceStyle)
        model.selectedTaskID = blocked.id
        for (mode, appearance) in modes {
            NSApp.appearance = NSAppearance(named: appearance)
            try? await Task.sleep(for: .milliseconds(800))
            capture(window, to: output.appending(path: "item-links-\(mode).png"))
        }
        NSApp.appearance = NSAppearance(named: .aqua)
        if let interfaceBefore {
            model.defaults.set(interfaceBefore, forKey: SettingKey.interfaceStyle)
        } else {
            model.defaults.removeObject(forKey: SettingKey.interfaceStyle)
        }

        model.setStatus(.done, of: blocker)
        let unblockedAfterDone = !model.isBlocked(blocked.id)
        if !unblockedAfterDone {
            log("LINKS moving blocker to done did not clear blocked status")
            failures += 1
        }
        model.setStatus(blocker.status, of: blocker)
        for link in model.links(for: blocked.id) {
            model.deleteItemLink(id: link.id)
        }
        model.selectedTaskID = nil
        let cleaned = model.links(for: blocked.id).isEmpty && !model.isBlocked(blocked.id)
        if !cleaned { failures += 1 }
        log("LINKS blocked=true unblockedAfterDone=\(unblockedAfterDone) cleaned=\(cleaned)")
    }

    private static func captureHistoryActor(model: AppModel, window: NSWindow, output: URL) async {
        guard let project = model.projects.first,
              let task = model.tasks.first(where: { $0.projectId == project.id && $0.status == .doing })
                ?? model.tasks.first(where: { $0.projectId == project.id })
        else { return }
        model.destination = .project(project.id)
        model.projectTab = .workItems
        try? await Task.sleep(for: .milliseconds(400))

        let id = model.identifier(of: task)
        // 1. App edit -> actor == ""
        model.setPriority(.low, of: task)

        // 2. CLI edit with custom OPENBOARD_ACTOR -> actor == "claude-code"
        let cli = Bundle.main.bundleURL.appending(path: "Contents/Helpers/openboard")
        func runCLI(_ args: [String], actor: String?) {
            let process = Process()
            process.executableURL = cli
            process.arguments = ["--store", model.storePath] + args
            var env = ProcessInfo.processInfo.environment
            if let actor { env["OPENBOARD_ACTOR"] = actor } else { env.removeValue(forKey: "OPENBOARD_ACTOR") }
            process.environment = env
            process.standardOutput = FileHandle.nullDevice
            process.standardError = FileHandle.nullDevice
            try? process.run()
            process.waitUntilExit()
        }
        runCLI(["edit", id, "--priority", "high"], actor: "claude-code")
        runCLI(["edit", id, "--add-label", "Bug"], actor: nil)
        try? await Task.sleep(for: .milliseconds(1600))

        model.selectedTaskID = task.id
        try? await Task.sleep(for: .milliseconds(500))

        NotificationCenter.default.post(name: Notification.Name("OpenBoardTestSelectHistoryTab"), object: nil)
        try? await Task.sleep(for: .milliseconds(400))
        let actors = model.history(of: task).map { "\($0.field):\($0.actor.isEmpty ? "you" : $0.actor)" }
        log("HISTORYACTOR entries=\(actors)")
        if !actors.contains(where: { $0.hasSuffix(":claude-code") }) || !actors.contains(where: { $0.hasSuffix(":cli") }) {
            failures += 1
        }
        for (mode, appearance) in modes {
            NSApp.appearance = NSAppearance(named: appearance)
            try? await Task.sleep(for: .milliseconds(700))
            capture(window, to: output.appending(path: "history-\(mode).png"))
        }
    }

    private static func captureAttachments(model: AppModel, window: NSWindow, output: URL) async {
        guard let project = model.projects.first else {
            log("ATTACHMENTS missing sample project")
            failures += 1
            return
        }
        model.destination = .project(project.id)
        model.projectTab = .workItems
        guard let task = firstInProgressTask(in: model) ?? model.tasks.first(where: { $0.projectId == project.id }) else {
            log("ATTACHMENTS missing sample task")
            failures += 1
            return
        }

        let tempDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("openboard-snap-attach-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: tempDir) }
        try? FileManager.default.createDirectory(at: tempDir, withIntermediateDirectories: true)

        // Create a real PNG image (for thumbnail preview), a long-named doc, and a file that goes missing.
        let imageURL = tempDir.appendingPathComponent("homepage-hero-preview.png")
        let image = NSImage(size: NSSize(width: 96, height: 96))
        image.lockFocus()
        NSColor.systemIndigo.setFill()
        NSBezierPath(rect: NSRect(x: 0, y: 0, width: 96, height: 96)).fill()
        NSColor.systemPink.setFill()
        NSBezierPath(ovalIn: NSRect(x: 18, y: 18, width: 60, height: 60)).fill()
        image.unlockFocus()
        if let tiff = image.tiffRepresentation,
           let rep = NSBitmapImageRep(data: tiff),
           let png = rep.representation(using: .png, properties: [:])
        {
            try? png.write(to: imageURL)
        }

        let longDocURL = tempDir.appendingPathComponent("quarterly-design-review-feedback-notes-final-v2.txt")
        try? Data(repeating: 0x61, count: 4096).write(to: longDocURL)

        let missingURL = tempDir.appendingPathComponent("old-wireframe.pdf")
        try? Data("%PDF-1.4".utf8).write(to: missingURL)

        let interfaceBefore = model.defaults.string(forKey: SettingKey.interfaceStyle)
        model.defaults.set(SurfaceStyle.solid.rawValue, forKey: SettingKey.interfaceStyle)
        model.selectedTaskID = task.id

        for (mode, appearance) in modes {
            NSApp.appearance = NSAppearance(named: appearance)
            try? await Task.sleep(for: .milliseconds(600))
            capture(window, to: output.appending(path: "attachments-empty-\(mode).png"))
        }

        model.attachFiles(from: [imageURL, longDocURL, missingURL], to: task.id)
        let added = model.attachments(for: task.id)
        if added.count != 3 {
            log("ATTACHMENTS expected 3 attachments, got \(added.count)")
            failures += 1
        }
        if let missingAttachment = added.first(where: { $0.filename == "old-wireframe.pdf" }),
           case .available(let storedURL) = model.attachmentLocation(id: missingAttachment.id)
        {
            try? FileManager.default.removeItem(at: storedURL)
        }

        for (mode, appearance) in modes {
            NSApp.appearance = NSAppearance(named: appearance)
            try? await Task.sleep(for: .milliseconds(900))
            capture(window, to: output.appending(path: "attachments-filled-\(mode).png"))
        }

        let states = model.attachments(for: task.id).map { item -> String in
            let state: String = switch model.attachmentLocation(id: item.id) {
            case .available: "available"
            case .missing: "missing"
            case .unavailable(let message): "unavailable(\(message))"
            }
            return "\(item.filename)=\(state)"
        }
        log("ATTACHMENTS states: \(states.joined(separator: ", "))")

        for item in model.attachments(for: task.id) {
            model.removeAttachment(item)
        }
        let cleaned = model.attachments(for: task.id).isEmpty
        if !cleaned { failures += 1 }
        log("ATTACHMENTS cleaned=\(cleaned)")

        NSApp.appearance = NSAppearance(named: .aqua)
        if let interfaceBefore {
            model.defaults.set(interfaceBefore, forKey: SettingKey.interfaceStyle)
        } else {
            model.defaults.removeObject(forKey: SettingKey.interfaceStyle)
        }
        model.selectedTaskID = nil
    }

    private static func firstInProgressTask(in model: AppModel) -> TaskItem? {
        model.tasks.first { $0.status == .doing } ?? model.tasks.first
    }

    static func capture(_ window: NSWindow, to url: URL) {
        guard let view = window.contentView?.superview ?? window.contentView,
              let bitmap = view.bitmapImageRepForCachingDisplay(in: view.bounds)
        else { return }
        view.cacheDisplay(in: view.bounds, to: bitmap)
        do {
            try bitmap.representation(using: .png, properties: [:])?.write(to: url)
            log("SNAPSHOT \(url.path)")
        } catch {
            log("SNAPSHOT failed \(url.path): \(error.localizedDescription)")
        }
    }

    /// Logs `WINDOW` with where the traffic lights sit: the close button's center from the window's
    /// top left, and the sidebar button's center, which should share its line.
    static func logLights(_ window: NSWindow, _ step: String) {
        guard let close = window.standardWindowButton(.closeButton), let superview = close.superview else { return }
        let frame = superview.convert(close.frame, to: nil)
        let height = window.frame.height
        var chain: [String] = []
        var view: NSView? = close
        while let current = view { chain.append("\(type(of: current)) \(Int(current.frame.minY)),\(Int(current.frame.height))\(current.isFlipped ? "f" : "")"); view = current.superview }
        log("WINDOW chain \(chain.joined(separator: " < "))")
        log("WINDOW \(step): close button center x \(Int(frame.midX)) y \(Int(height - frame.midY)) from the top left, hidden \(close.isHidden), toolbar \(window.toolbar != nil) style \(window.toolbarStyle.rawValue) restorable \(window.isRestorable)")
    }

    static func log(_ line: String) {
        FileHandle.standardError.write(Data((line + "\n").utf8))
    }
}
#endif
