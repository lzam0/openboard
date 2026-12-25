#if TEST_TOOLS
import AppKit
import OpenBoardCore

/// The Sprint tab in snapshot runs, on the seeded store: the running sprint shows first and its board
/// holds only its work items, a new work item there joins it, the sheets open one at a time, the menu
/// shortcuts start and complete, and completing carries unfinished work into the next sprint. Logs
/// `SPRINT` lines and saves `sprint-new-*`, `sprint-complete-*`, and `sprint-empty-*` shots.
extension SnapshotRunner {
    static func checkSprints(model: AppModel, window: NSWindow, output: URL) async {
        guard let project = model.projects.first else { return }
        model.destination = .project(project.id)
        model.projectTab = .sprint
        try? await Task.sleep(for: .milliseconds(600))
        guard let sprint = model.shownSprint else {
            check(false, "SPRINT seeded project shows a sprint")
            return
        }
        check(sprint.name == "Sprint 1" && model.state(of: sprint) == .active,
              "SPRINT shows \(sprint.name) (\(model.state(of: sprint).title)) first")

        let report = model.sprintReport
        check(report?.cycle.id == sprint.id && report?.scope == UInt32(model.tasks(inSprint: sprint).count),
              "SPRINT report for \(report?.cycle.name ?? "-"): \(report?.summary ?? "none")")

        let inSprint = model.tasks(inSprint: sprint).map(\.id).sorted()
        let onBoard = model.tasks.filter(model.matchesFilters).map(\.id).sorted()
        check(!inSprint.isEmpty && onBoard == inSprint,
              "SPRINT board holds the sprint's \(inSprint.count) work items only (shows \(onBoard.count))")
        model.projectTab = .workItems
        let everything = model.tasks.filter(model.matchesFilters).count
        check(everything > inSprint.count, "SPRINT Board tab still shows all \(everything) work items")
        model.projectTab = .sprint

        // ⌘N on the Sprint tab starts the work item in the shown sprint.
        model.beginNewTask()
        try? await Task.sleep(for: .milliseconds(400))
        check(model.taskDraft?.cycleID == sprint.id, "SPRINT new work item starts in \(sprint.name)")
        model.taskDraft = nil

        // The New Sprint sheet, prefilled; ⌘K swaps it out like every sheet.
        for (mode, appearance) in modes {
            NSApp.appearance = NSAppearance(named: appearance)
            model.newSprint(in: project)
            try? await Task.sleep(for: .milliseconds(900))
            if let sheet = window.attachedSheet { capture(sheet, to: output.appending(path: "sprint-new-\(mode).png")) }
            if mode == "light" {
                let draft = model.cycleEdit?.cycle
                check(draft?.name == "Sprint 3", "SPRINT New Sprint suggests \(draft?.name ?? "-") \(draft?.startDate ?? "-")…\(draft?.endDate ?? "-")")
                model.isSearching = true
                try? await Task.sleep(for: .milliseconds(300))
                check(model.cycleEdit == nil, "SPRINT ⌘K closes the New Sprint sheet")
                model.isSearching = false
            }
            model.cycleEdit = nil
            try? await Task.sleep(for: .milliseconds(500))
        }

        // Start Sprint is off while one runs, and its key opens nothing else; Complete Sprint… opens the sheet.
        model.showSprint(sprint)
        press("b", [.command, .control], keyCode: 11)
        try? await Task.sleep(for: .milliseconds(400))
        check(model.state(of: model.shownSprint ?? sprint) == .active && !model.isPresentingSomething,
              "SPRINT ⌃⌘B leaves the running sprint running, nothing opens")
        for (mode, appearance) in modes {
            NSApp.appearance = NSAppearance(named: appearance)
            press("e", [.command, .control], keyCode: 14)
            try? await Task.sleep(for: .milliseconds(900))
            if mode == "light" {
                check(model.cycleBeingCompleted?.id == sprint.id && model.cycleEdit == nil, "SPRINT ⌃⌘E opens Complete Sprint")
            }
            if let sheet = window.attachedSheet { capture(sheet, to: output.appending(path: "sprint-complete-\(mode).png")) }
            model.cycleBeingCompleted = nil
            try? await Task.sleep(for: .milliseconds(500))
        }

        // Completing moves the unfinished work to Sprint 2 and shows it; Start Sprint then starts it.
        let unfinished = model.unfinishedCount(in: sprint)
        let completed = model.completeSprint(sprint, carry: .next)
        try? await Task.sleep(for: .milliseconds(400))
        let next = model.shownSprint
        check(completed && next?.name == "Sprint 2" && model.tasks(inSprint: next ?? sprint).count >= unfinished,
              "SPRINT complete moved \(unfinished) unfinished to \(next?.name ?? "-")")
        press("b", [.command, .control], keyCode: 11)
        try? await Task.sleep(for: .milliseconds(400))
        check(model.shownSprint.map(model.state(of:)) == .active, "SPRINT ⌃⌘B starts \(model.shownSprint?.name ?? "-") today")

        // A project with no sprints shows the empty state.
        if let empty = model.projects.first(where: { project in (try? model.store.cycles(projectId: project.id))?.isEmpty == true }) {
            model.destination = .project(empty.id)
            model.projectTab = .sprint
            for (mode, appearance) in modes {
                NSApp.appearance = NSAppearance(named: appearance)
                try? await Task.sleep(for: .milliseconds(700))
                capture(window, to: output.appending(path: "sprint-empty-\(mode).png"))
            }
            check(model.shownSprint == nil, "SPRINT \(empty.name) with no sprints shows the empty page")
        }
        model.projectTab = .workItems
    }
}
#endif
