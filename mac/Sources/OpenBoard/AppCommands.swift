import OpenBoardCore
import SwiftUI

private struct ModuleArchiveTarget: FocusedValueKey {
    typealias Value = Module
}

extension FocusedValues {
    var moduleArchiveTarget: Module? {
        get { self[ModuleArchiveTarget.self] }
        set { self[ModuleArchiveTarget.self] = newValue }
    }
}

struct AppCommands: Commands {
    let model: AppModel?
    @FocusedValue(\.moduleArchiveTarget) private var focusedModule
    // SwiftUI re-reads these when AppKit updates the menus, which it does before matching a key
    // press, so they are current whenever a shortcut fires.

    private var selectedTask: TaskItem? {
        model?.selectedTask
    }

    private var hasProject: Bool {
        model?.selectedProject != nil
    }

    private var hasSpace: Bool {
        model?.spaceProject != nil
    }

    /// The sprint the Sprint tab shows (or would show) in the open project.
    private var shownSprint: Cycle? {
        hasProject ? model?.shownSprint : nil
    }

    private var shownSprintState: CycleState? {
        shownSprint.flatMap { model?.state(of: $0) }
    }

    var body: some Commands {
        CommandGroup(replacing: .newItem) {
            Button("New Work Item…") { model?.beginNewTask() }
                .keyboardShortcut("n")
                .disabled(model == nil)
            Button("New Project…") { model?.beginNewProject() }
                .keyboardShortcut("n", modifiers: [.command, .shift])
                .disabled(model == nil)
        }

        CommandMenu("Project") {
            Button("Change Icon…") { withSpace { $0.changeIcon(of: $1) } }
                .keyboardShortcut("i", modifiers: [.command, .control])
                .disabled(!hasSpace)
            Button("Rename") { withSpace { $0.beginRename($1) } }
                .keyboardShortcut("r", modifiers: [.command, .control])
                .disabled(!hasSpace)
            Button("Edit Theme…") { withSpace { $0.editTheme(of: $1) } }
                .keyboardShortcut("t", modifiers: [.command, .shift])
                .disabled(!hasSpace)
            Button("Project Settings…") { withSpace { $0.projectBeingEdited = $1 } }
                .keyboardShortcut(",", modifiers: [.command, .option])
                .disabled(!hasSpace)
            Divider()
            Button("New Module…") { withSpace { $0.newModule(in: $1) } }
                .keyboardShortcut("m", modifiers: [.command, .control])
                .disabled(!hasSpace)
            Button("New Sprint…") { withSpace { $0.newSprint(in: $1) } }
                .keyboardShortcut("s", modifiers: [.command, .control])
                .disabled(!hasSpace)
            Button("Start Sprint") { if let model, let sprint = shownSprint { model.startSprint(sprint) } }
                .keyboardShortcut("b", modifiers: [.command, .control])
                .disabled(shownSprintState != .planned)
            Button("Complete Sprint…") { if let sprint = shownSprint { model?.cycleBeingCompleted = sprint } }
                .keyboardShortcut("e", modifiers: [.command, .control])
                .disabled(shownSprintState != .active && shownSprintState != .overdue)
            Button(focusedModule?.archived == true ? "Unarchive Module" : "Archive Module") {
                if let focusedModule { model?.setModuleArchived(focusedModule, archived: !focusedModule.archived) }
            }
            .keyboardShortcut("a", modifiers: [.command, .option, .shift])
            .disabled(focusedModule == nil)
            Divider()
            Button("Export Project…") { withSpace { DataTransfer.exportProject($1, from: $0) } }
                .keyboardShortcut("e", modifiers: [.command, .option])
                .disabled(!hasSpace)
            Button("Archived Work Items…") { withSpace { $0.archiveProjectID = $1.id } }
                .disabled(!hasSpace)
            Button("Manage Projects…") { model?.isManagingProjects = true }
                .keyboardShortcut("p", modifiers: [.command, .option])
                .disabled(model == nil)
            Divider()
            Button("Archive Project") { withSpace { $0.archiveProject($1) } }
                .keyboardShortcut("a", modifiers: [.command, .control])
                .disabled(!hasSpace)
            Button("Delete Project…") { withSpace { $0.projectPendingDeletion = $1 } }
                .disabled(!hasSpace)
        }

        CommandGroup(replacing: .importExport) {
            Button("Import…") {
                if let model { DataTransfer.importFile(into: model) }
            }
            .keyboardShortcut("i", modifiers: [.command, .shift])
            .disabled(model == nil)
            Button("Export…") {
                if let model { DataTransfer.exportFile(from: model) }
            }
            .keyboardShortcut("e", modifiers: [.command, .shift])
            .disabled(model == nil)
            Divider()
            Button("Run All Connectors") { model?.runAllConnectors() }
                .keyboardShortcut("r", modifiers: [.command, .option])
                .disabled(model?.runsConnectors != true || model?.connectors.isEmpty != false)
            Button("Show Connectors") { model?.showConnectors() }
                .keyboardShortcut("k", modifiers: [.command, .shift])
                .disabled(model == nil)
        }

        CommandGroup(replacing: .sidebar) {
            Button("Search…") { model?.isSearching = true }
                .keyboardShortcut("k")
                .disabled(model == nil)
            Divider()
            Button("Home") { model?.destination = .home }
                .keyboardShortcut("0")
                .disabled(model == nil)
            ForEach(Array(ProjectTab.allCases.enumerated()), id: \.element) { index, tab in
                Button(tab.title) { model?.projectTab = tab }
                    .keyboardShortcut(KeyEquivalent(Character("\(index + 1)")))
                    .disabled(!hasProject)
            }
            Divider()
            Button("Next Project") {
                if let model { model.pager.showAdjacent(1, model: model) }
            }
            .keyboardShortcut(.rightArrow, modifiers: [.command, .option])
            .disabled(!hasSpace)
            Button("Previous Project") {
                if let model { model.pager.showAdjacent(-1, model: model) }
            }
            .keyboardShortcut(.leftArrow, modifiers: [.command, .option])
            .disabled(!hasSpace)
            Button("All Projects…") { model?.showProjectList() }
                .keyboardShortcut("p")
                .disabled(model?.projects.isEmpty ?? true)
            Menu("Go to Project") {
                ForEach(Array((model?.projects ?? []).prefix(9).enumerated()), id: \.element.id) { index, project in
                    Button(project.name) {
                        if let model { model.pager.show(project.id, model: model) }
                    }
                    .keyboardShortcut(KeyEquivalent(Character("\(index + 1)")), modifiers: .control)
                }
            }
            .disabled(model?.projects.isEmpty ?? true)
            Divider()
            Button(model?.defaults.bool(forKey: SettingKey.showCommitDate) == false ? "Show Commit Date" : "Hide Commit Date") {
                guard let model else { return }
                model.defaults.set(!model.defaults.bool(forKey: SettingKey.showCommitDate), forKey: SettingKey.showCommitDate)
            }
            .keyboardShortcut("d", modifiers: [.command, .option])
            .disabled(model == nil)
            Button(model?.showsPageFrame == false ? "Show Page Frame" : "Hide Page Frame") { model?.showsPageFrame.toggle() }
                .keyboardShortcut("f", modifiers: [.command, .option])
                .disabled(model == nil)
            Button(model?.isSidebarVisible == false ? "Show Sidebar" : "Hide Sidebar") { model?.toggleSidebar() }
                .keyboardShortcut("s", modifiers: .command)
                .disabled(model == nil)
            let backlogIsFolded = model.flatMap { model in model.backlogLane.map(model.isFolded) } ?? false
            Button(backlogIsFolded ? "Unfold Backlog" : "Fold Backlog") {
                if let model, let lane = model.backlogLane { model.setFolded(!model.isFolded(lane), lanes: [lane]) }
            }
            .keyboardShortcut("b", modifiers: [.command, .option])
            .disabled(!hasProject || model?.backlogLane == nil)
            Button("Unfold All Lanes") {
                if let model { model.setFolded(false, lanes: model.lanes) }
            }
            .keyboardShortcut("b", modifiers: [.command, .option, .shift])
            .disabled(!hasProject)
            Menu("Project Overview") {
                ForEach(Array(OverviewStyle.allCases.enumerated()), id: \.element) { index, style in
                    Button {
                        model?.defaults.set(style.rawValue, forKey: SettingKey.overviewStyle)
                        model?.projectTab = .overview
                    } label: {
                        if model?.defaults.choice(SettingKey.overviewStyle, default: OverviewStyle.standard) == style {
                            Label(style.title, systemImage: "checkmark")
                        } else {
                            Text(style.title)
                        }
                    }
                    .keyboardShortcut(KeyEquivalent(Character("\(index + 1)")), modifiers: [.option, .command])
                }
            }
            .disabled(!hasProject)
            Menu("Home Page") {
                ForEach(Array(HomeStyle.allCases.enumerated()), id: \.element) { index, style in
                    Button {
                        model?.defaults.set(style.rawValue, forKey: SettingKey.homeStyle)
                        model?.destination = .home
                    } label: {
                        if model?.defaults.choice(SettingKey.homeStyle, default: HomeStyle.standard) == style {
                            Label(style.title, systemImage: "checkmark")
                        } else {
                            Text(style.title)
                        }
                    }
                    .keyboardShortcut(KeyEquivalent(Character("\(index + 1)")), modifiers: [.control, .command])
                }
            }
            .disabled(model == nil)
            Menu("Swimlanes") {
                ForEach(Array(SwimlaneGroup.allCases.enumerated()), id: \.element) { index, group in
                    let selected = model?.defaults.choice(SettingKey.swimlanes, default: SwimlaneGroup.none) == group
                    Button {
                        model?.defaults.set(group.rawValue, forKey: SettingKey.swimlanes)
                    } label: {
                        if selected {
                            Label(group.title, systemImage: "checkmark")
                        } else {
                            Text(group.title)
                        }
                    }
                    .keyboardShortcut(KeyEquivalent(Character("\(index + 1)")), modifiers: [.control, .option])
                }
            }
            .disabled(model == nil)
            Divider()
        }

        CommandMenu("Task") {
            Button("Open Commit") {
                if let task = selectedTask, let id = task.commitId { model?.openCommit(projectID: task.projectId, id: id) }
            }
            .keyboardShortcut("o", modifiers: [.command, .option])
            .disabled(selectedTask?.commitId == nil || model?.taskDraft != nil)
            Button("Copy Full Commit ID") {
                if let id = selectedTask?.commitId { CommitIDPresentation.copy(id) }
            }
            .keyboardShortcut("c", modifiers: [.command, .option])
            .disabled(selectedTask?.commitId == nil || model?.taskDraft != nil)
            Button("Open…") { if let model, let selectedTask { model.openInSheet(selectedTask) } }
                .keyboardShortcut("o")
                .disabled(selectedTask == nil)
            Button("Rename") { if let model, let selectedTask { model.renamingTaskID = selectedTask.id } }
                .keyboardShortcut("r", modifiers: [.command, .shift])
                .disabled(selectedTask == nil)
            Button("Add Link…") { if let model, let selectedTask { model.taskAddingLink = selectedTask } }
                .keyboardShortcut("l")
                .disabled(selectedTask == nil)
            Button("Attach File…") { if let model, let selectedTask { model.chooseAttachments(for: selectedTask) } }
                .keyboardShortcut("a", modifiers: [.command, .shift])
                .disabled(selectedTask == nil)
            Divider()
            Button("Move to Next Lane") { moveSelectedTask(by: 1) }
                .keyboardShortcut("]")
                .disabled(!canMoveSelectedTask(by: 1))
            Button("Move to Previous Lane") { moveSelectedTask(by: -1) }
                .keyboardShortcut("[")
                .disabled(!canMoveSelectedTask(by: -1))
            Button("Mark as Done") {
                if let model, let selectedTask { model.setStatus(.done, of: selectedTask) }
            }
            .keyboardShortcut(.return, modifiers: .command)
            .disabled(selectedTask == nil || selectedTask?.status == .done)
            Divider()
            Button("Release from Agent") {
                if let model, let selectedTask { model.releaseTask(selectedTask) }
            }
            .keyboardShortcut("l", modifiers: [.command, .option])
            .disabled(selectedTask?.agentSession.holds != true)
            Button("Archive Task") {
                if let model, let selectedTask { model.archiveTask(selectedTask) }
            }
            .disabled(selectedTask == nil)
            Button("Delete Task…") {
                if let model, let selectedTask { model.requestDelete(selectedTask) }
            }
            .disabled(selectedTask == nil)
        }
    }

    /// Runs `action` on the project the sidebar shows.
    private func withSpace(_ action: (AppModel, Project) -> Void) {
        if let model, let project = model.spaceProject { action(model, project) }
    }

    private func canMoveSelectedTask(by offset: Int) -> Bool {
        guard let model, let selectedTask else { return false }
        return model.canMove(selectedTask, byLanes: offset)
    }

    private func moveSelectedTask(by offset: Int) {
        if let model, let selectedTask { model.move(selectedTask, byLanes: offset) }
    }
}
