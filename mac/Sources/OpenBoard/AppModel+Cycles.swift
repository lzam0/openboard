import Foundation
import OpenBoardCore

/// A sprint in the New Sprint or Edit Sprint sheet.
struct CycleEdit: Identifiable {
    let id = UUID()
    var cycle: Cycle
    let isNew: Bool
}

extension Cycle: Identifiable {}

/// Sprints (the store's cycles): the Sprint tab, its sheets, and the sprint a work item is in. The rules
/// (state, default dates, one running sprint, carrying unfinished work) live in `core/src/sprint.rs`.
extension AppModel {
    /// The sprint the Sprint tab shows: the one picked, else the current one.
    var shownSprint: Cycle? {
        let id = sprintCycleID ?? currentCycleID
        return cycles.first { $0.id == id }
    }

    var shownSprintID: String? { shownSprint?.id }

    func state(of cycle: Cycle) -> CycleState {
        store.cycleState(cycle: cycle, today: Day.today)
    }

    func tasks(inSprint cycle: Cycle) -> [TaskItem] {
        tasks.filter { $0.cycleId == cycle.id }
    }

    /// Sprints a work item can join: the open project's, or another project's read from the store.
    func cycles(forProject projectID: String) -> [Cycle] {
        if projectID == selectedProject?.id { return cycles }
        _ = storeRevision
        return attempt { try store.cycles(projectId: projectID) } ?? []
    }

    func showSprint(_ cycle: Cycle) {
        sprintCycleID = cycle.id == currentCycleID ? nil : cycle.id
        projectTab = .sprint
    }

    /// Opens New Sprint for `project`, prefilled with the next name and two weeks from a Monday.
    func newSprint(in project: Project) {
        bringForward(project)
        destination = .project(project.id)
        guard let draft = attempt({ try store.suggestCycle(projectId: project.id, today: Day.today) }) else { return }
        let cycle = Cycle(
            id: "", projectId: project.id, name: draft.name, startDate: draft.startDate, endDate: draft.endDate,
            sortOrder: 0, goal: "", completedAt: nil
        )
        cycleEdit = CycleEdit(cycle: cycle, isNew: true)
    }

    func editSprint(_ cycle: Cycle) {
        cycleEdit = CycleEdit(cycle: cycle, isNew: false)
    }

    /// Saves the sheet's sprint. A new one opens on the Sprint tab. Returns `false` when the store refuses.
    @discardableResult
    func saveSprint(_ edit: CycleEdit) -> Bool {
        let cycle = edit.cycle
        let saved: Cycle?
        if edit.isNew {
            saved = attempt {
                let created = try store.createCycle(
                    projectId: cycle.projectId, name: cycle.name, startDate: cycle.startDate, endDate: cycle.endDate
                )
                guard !cycle.goal.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { return created }
                var withGoal = created
                withGoal.goal = cycle.goal
                return try store.updateCycle(cycle: withGoal)
            }
        } else {
            saved = attempt { try store.updateCycle(cycle: cycle) }
        }
        reloadTasks()
        guard let saved else { return false }
        if edit.isNew { showSprint(saved) }
        return true
    }

    func startSprint(_ cycle: Cycle) {
        attempt { _ = try store.startCycle(id: cycle.id, today: Day.today) }
        reloadTasks()
        showSprint(cycle)
    }

    /// Completes the sprint and moves its unfinished work as `carry` says, then shows where it went.
    @discardableResult
    func completeSprint(_ cycle: Cycle, carry: CycleCarry) -> Bool {
        guard let done = attempt({ try store.completeCycle(id: cycle.id, carry: carry, today: Day.today) }) else {
            return false
        }
        reloadTasks()
        if let target = done.target { showSprint(target) } else { sprintCycleID = nil }
        return true
    }

    func reopenSprint(_ cycle: Cycle) {
        attempt { _ = try store.reopenCycle(id: cycle.id) }
        reloadTasks()
    }

    func deleteSprint(_ cycle: Cycle) {
        attempt { try store.deleteCycle(id: cycle.id) }
        reloadTasks()
        reloadPins()
    }

    /// Unfinished work items of a sprint: what Complete Sprint moves.
    func unfinishedCount(in cycle: Cycle) -> Int {
        tasks(inSprint: cycle).filter { $0.status != .done }.count
    }

    /// The first planned sprint after `cycle`, where Complete Sprint sends its unfinished work by default.
    func sprint(after cycle: Cycle) -> Cycle? {
        attempt { try store.nextCycle(id: cycle.id, today: Day.today) } ?? nil
    }

    /// Moves work items out of `cycle` into the next planned sprint, made with the default dates when
    /// there is none: what the report's Move suggestions offer. Returns the sprint they went to.
    @discardableResult
    func moveToNextSprint(_ taskIDs: [String], from cycle: Cycle) -> Cycle? {
        let target = sprint(after: cycle) ?? attempt {
            let draft = try store.suggestCycle(projectId: cycle.projectId, today: Day.today)
            return try store.createCycle(
                projectId: cycle.projectId, name: draft.name, startDate: draft.startDate, endDate: draft.endDate
            )
        }
        guard let target else { return nil }
        for id in taskIDs {
            guard let task = tasks.first(where: { $0.id == id }), task.cycleId == cycle.id else { continue }
            var moved = task
            moved.cycleId = target.id
            save(moved, from: task)
        }
        reloadTasks()
        return target
    }
}

extension CycleState {
    var title: String {
        switch self {
        case .planned: "Planned"
        case .active: "Active"
        case .overdue: "Overdue"
        case .completed: "Completed"
        }
    }

    var symbol: String {
        switch self {
        case .planned: "calendar"
        case .active: "play.circle.fill"
        case .overdue: "exclamationmark.circle.fill"
        case .completed: "checkmark.circle.fill"
        }
    }
}
