import AppKit
import OpenBoardCore
import SwiftUI

enum Destination: Hashable {
    case home
    case project(String)
}

enum ProjectTab: String, CaseIterable, Identifiable {
    case overview, workItems, sprint, modules, labels

    var id: Self { self }

    var title: String {
        switch self {
        case .overview: "Overview"
        case .workItems: "Board"
        case .sprint: "Sprint"
        case .modules: "Modules"
        case .labels: "Labels"
        }
    }
}

struct DraggedTask: Equatable {
    let taskID: String
    let height: CGFloat
    var sourceTargetKey: String? = nil
    var sourceSwimlaneKey: String? = nil
    var target: DropTarget?
    /// Released: the lifted card is gliding home and the real card waits, unseen, in its final spot.
    var isLanding = false
}

/// The lane (and optional swimlane row) under a dragged card, and where the card would land.
struct DropTarget: Equatable {
    let laneID: String
    let slot: Int
    var swimlaneKey: String? = nil

    var targetKey: String {
        swimlaneKey.map { "\(laneID)::\($0)" } ?? laneID
    }
}

/// What the work item sheet edits: a new work item before it exists, or an existing one opened from
/// the task panel (`editingTaskID`).
struct TaskDraft: Identifiable {
    let id = UUID()
    var projectID: String
    var laneID: String
    var title = ""
    var notes = ""
    var kind: TaskKind = .task
    var priority: Priority = .noPriority
    var labelIDs: Set<String> = []
    var dueDate: String?
    var commitID: String?
    var commitDate: String?
    var moduleID: String?
    var cycleID: String?
    /// The work item being edited; `nil` for a new one.
    var editingTaskID: String?
    /// The work item as it was when the sheet opened, so saving changes only what the sheet changed.
    var base: TaskItem?
}

extension TaskDraft {
    init(editing task: TaskItem) {
        self.init(
            projectID: task.projectId, laneID: task.laneId, title: task.title, notes: task.notes, kind: task.kind,
            priority: task.priority, labelIDs: Set(task.labelIds), dueDate: task.dueDate, commitID: task.commitId, commitDate: task.commitDate,
            moduleID: task.moduleId, cycleID: task.cycleId, editingTaskID: task.id, base: task
        )
    }
}

@Observable
final class AppModel {
    let store: ProjectStore
    let storePath: String
    let defaults: UserDefaults
    /// Installed connectors: their settings, and the scheduler that runs them while the app is open.
    let connectorHub: ConnectorHub
    /// Questions put off with Decide Later, by connector and text.
    @ObservationIgnored var putOffQuestions: Set<String> = []
    private(set) var connectors: [ConnectorInfo] = []
    /// False when `openboard connector serve` runs the connectors, so the app only shows them.
    private(set) var runsConnectors = false
    @ObservationIgnored private var seenConnectorGeneration: UInt64 = 0
    @ObservationIgnored private var signalSources: [any DispatchSourceSignal] = []

    private(set) var projects: [Project] = []
    /// Lanes of the selected project, backlog first.
    private(set) var lanes: [Lane] = []
    private(set) var labels: [TaskLabel] = []
    private(set) var modules: [Module] = []
    /// Sprints (cycles) of the selected project, by start date.
    private(set) var cycles: [Cycle] = []
    /// The sprint to show first: the running one, else the overdue one, else the next planned one.
    private(set) var currentCycleID: String?
    /// How the shown sprint is going (`cycle_report`), kept from the last reload.
    private(set) var sprintReport: CycleReport?
    /// Tasks of the selected project, or of every active project on Home.
    private(set) var tasks: [TaskItem] = []
    private var tasksByLane: [String: [TaskItem]] = [:]
    @ObservationIgnored private(set) var taskRevision: UInt64 = 0
    /// Bumped by every reload. Lookups for a project that isn't open read the store directly, which
    /// SwiftUI can't watch, so they read this too and their views redraw when the data changes.
    private(set) var storeRevision: UInt64 = 0
    /// Sidebar pins of every active project.
    private(set) var pinsByProject: [String: [Pin]] = [:]
    /// Open task IDs blocked by an unfinished, unarchived blocker.
    private(set) var blockedTaskIDs: Set<String> = []

    var homeFilter = HomeFilter()

    var destination: Destination? = .home {
        didSet {
            guard destination != oldValue else { return }
            boardDrag.leaveProject(model: self)
            selectedTaskID = nil
            addingTaskInLaneID = nil
            clearFilters()
            sprintCycleID = nil
            if case .project(let id) = destination {
                defaults.set(id, forKey: SettingKey.lastProjectID)
                lastSpaceID = id
            }
            reloadTasks()
        }
    }
    var projectTab: ProjectTab = .workItems {
        didSet {
            guard projectTab != oldValue else { return }
            selectedTaskID = nil
            addingTaskInLaneID = nil
        }
    }
    var selectedTaskID: String? {
        didSet { if renamingTaskID != nil && renamingTaskID != selectedTaskID { renamingTaskID = nil } }
    }
    /// The task whose title is being edited in place on its card or row.
    var renamingTaskID: String?
    var addingTaskInLaneID: String?
    var dragging: DraggedTask?
    /// The task that was just dropped; its card skips the move animation for a moment.
    var settlingTaskID: String?
    @ObservationIgnored let boardDrag = BoardDrag()
    @ObservationIgnored lazy var boardMoveWriter = BoardMoveWriter(store: store)
    @ObservationIgnored let pager = SpacePager()
    /// The project the sidebar showed last, kept while Home is open.
    private var lastSpaceID: String?

    var priorityFilter: Set<Priority> = []
    var labelFilter: Set<String> = []
    var kindFilter: Set<TaskKind> = []
    var moduleFilter: String?
    /// The sprint the Sprint tab shows, picked by hand; `nil` shows the current one.
    var sprintCycleID: String? {
        didSet { if sprintCycleID != oldValue { refreshSprintReport() } }
    }

    var isSidebarVisible = true
    var isFullScreen = false
    /// In full screen, the center line of the traffic lights while the menu bar shows them.
    var fullScreenLightsY: CGFloat?

    // Things that open over the window: the search bar, sheets, popovers, and prompts. Only one is
    // open at a time: opening one closes the rest (see `opened`), so ⌘K over the New work item sheet,
    // or ⌘N over search, swaps one for the other.

    var isSearching = false {
        didSet {
            if isSearching { opened(.search) } else { searchQuery = "" }
        }
    }
    var searchQuery = ""
    /// The setting ⌘K opened the Settings window at (a `SettingEntry` id). The window shows its pane,
    /// highlights the row, and clears this after a moment.
    var revealedSetting: String?
    var taskDraft: TaskDraft? {
        didSet { if taskDraft != nil { opened(.newTask) } }
    }
    var taskAddingLink: TaskItem? {
        didSet { if taskAddingLink != nil { opened(.addLink) } }
    }
    /// The project being set up on the sidebar's New Project page. Saved only by Create.
    var projectDraft: Project?
    /// Whether the key on the New Project page was typed rather than suggested from the name.
    var draftKeyEdited = false
    /// The project whose theme editor is open beside the sidebar.
    var themeEditorProjectID: String? {
        didSet { if themeEditorProjectID != nil { opened(.themeEditor) } }
    }
    /// The project whose name is being edited in place in the sidebar.
    var renamingProjectID: String?
    /// The project whose icon popover is open beside the sidebar.
    var iconEditorProjectID: String? {
        didSet { if iconEditorProjectID != nil { opened(.iconEditor) } }
    }
    var isManagingProjects = false {
        didSet { if isManagingProjects { opened(.manageProjects) } }
    }
    /// The list of all projects, a popover over the sidebar's bottom bar.
    var isShowingProjectList = false {
        didSet { if isShowingProjectList { opened(.projectList) } }
    }
    /// The project whose archived work items are listed in a sheet.
    var archiveProjectID: String? {
        didSet { if archiveProjectID != nil { opened(.archive) } }
    }
    var commitBeingViewed: ViewedCommit? {
        didSet { if commitBeingViewed != nil { opened(.commit) } }
    }
    var projectBeingEdited: Project? {
        didSet { if projectBeingEdited != nil { opened(.projectSettings) } }
    }
    var projectPendingDeletion: Project? {
        didSet { if projectPendingDeletion != nil { opened(.projectDeletion) } }
    }
    var laneBeingRenamed: Lane? {
        didSet { if laneBeingRenamed != nil { opened(.laneRename) } }
    }
    var lanePendingDeletion: Lane? {
        didSet { if lanePendingDeletion != nil { opened(.laneDeletion) } }
    }
    var taskPendingDeletion: TaskItem? {
        didSet { if taskPendingDeletion != nil { opened(.taskDeletion) } }
    }
    /// A connector whose last run asked a question, shown over the window until it's answered or
    /// put off (`AppModel+Connectors.swift`).
    var connectorAsking: ConnectorInfo? {
        didSet { if connectorAsking != nil { opened(.connectorQuestion) } }
    }
    var moduleBeingEdited: Module? {
        didSet { if moduleBeingEdited != nil { opened(.moduleEditor) } }
    }
    var isCreatingModule = false {
        didSet { if isCreatingModule { opened(.newModule) } }
    }
    /// A sprint being created or edited (`AppModel+Cycles.swift`).
    var cycleEdit: CycleEdit? {
        didSet { if cycleEdit != nil { opened(.cycleEditor) } }
    }
    /// The sprint whose Complete Sprint sheet is open.
    var cycleBeingCompleted: Cycle? {
        didSet { if cycleBeingCompleted != nil { opened(.cycleCompletion) } }
    }
    var cyclePendingDeletion: Cycle? {
        didSet { if cyclePendingDeletion != nil { opened(.cycleDeletion) } }
    }
    var errorMessage: String?

    init(store: ProjectStore, storePath: String, defaults: UserDefaults) {
        self.store = store
        self.storePath = storePath
        self.defaults = defaults
        connectorHub = ConnectorHub(store: store, storePath: storePath)
        projects = attempt { try store.projects(includeArchived: false) } ?? []
        lastSpaceID = defaults.string(forKey: SettingKey.lastProjectID)
        if defaults.choice(SettingKey.launchPage, default: LaunchPage.lastProject) == .lastProject,
           let lastProject = defaults.string(forKey: SettingKey.lastProjectID),
           projects.contains(where: { $0.id == lastProject }) {
            destination = .project(lastProject)
        }
        reload()
        reloadConnectors()
        runsConnectors = connectorHub.start()
        // Connectors are programs of their own: stop them with the app, `always` ones included.
        let hub = connectorHub
        NotificationCenter.default.addObserver(
            forName: NSApplication.willTerminateNotification, object: nil, queue: nil
        ) { _ in hub.stop() }
        // `kill`, logout, or Ctrl-C end the app without that notice: stop them on those signals too.
        for number in [SIGTERM, SIGINT, SIGHUP] {
            signal(number, SIG_IGN)
            let source = DispatchSource.makeSignalSource(signal: number, queue: .main)
            source.setEventHandler {
                hub.stop()
                exit(0)
            }
            source.resume()
            signalSources.append(source)
        }
        watchOutsideChanges()
    }

    /// Reads the connectors again: their settings, last runs, and what is running now.
    func reloadConnectors() {
        seenConnectorGeneration = connectorHub.generation()
        connectors = attempt { try connectorHub.list() } ?? connectors
        offerConnectorQuestion()
        SettingEntry.connectorEntries = connectors.flatMap { connector in
            [SettingEntry(id: SettingEntry.connectorID(connector.id, ""), pane: .connectors, title: connector.name,
                          keywords: "connector sync integration " + connector.id)]
                + connector.settings.map { field in
                    SettingEntry(id: SettingEntry.connectorID(connector.id, field.key), pane: .connectors,
                                 title: field.label, section: connector.name, keywords: connector.id + " " + field.key)
                }
        }
    }

    @ObservationIgnored private var seenDataVersion: Int64 = 0

    /// The `openboard` command and agents write to the same store. Once a second, if another connection
    /// committed since the last look, reload, unless a card is being dragged or a title edited; those
    /// pick the change up on the next tick.
    private func watchOutsideChanges() {
        seenDataVersion = (try? store.dataVersion()) ?? 0
        Task { [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(for: .seconds(1))
                guard let self else { return }
                if self.connectorHub.generation() != self.seenConnectorGeneration { self.reloadConnectors() }
                // Do not wait on the store mutex while a drop is animating/persisting.
                guard self.dragging == nil, self.renamingTaskID == nil, self.projectDraft == nil else { continue }
                guard let version = try? self.store.dataVersion(), version != self.seenDataVersion else { continue }
                self.seenDataVersion = version
                self.reload()
            }
        }
    }

    var selectedProject: Project? {
        guard case .project(let id) = destination else { return nil }
        return projects.first { $0.id == id }
    }

    /// The project whose page the sidebar shows, like the current Space in Arc. Home keeps the last one.
    var spaceID: String? {
        if case .project(let id) = destination { return id }
        if let lastSpaceID, projects.contains(where: { $0.id == lastSpaceID }) { return lastSpaceID }
        return projects.first?.id
    }

    var spaceProject: Project? {
        spaceID.flatMap(project(withID:))
    }

    /// The task panel shows beside the page while a work item is selected on the Board tab.
    var showsInspector: Bool {
        guard case .project = destination else { return selectedTask != nil }
        return (projectTab == .workItems || projectTab == .overview) && selectedTask != nil
    }

    func history(of task: TaskItem) -> [TaskChange] {
        (try? store.taskHistory(taskId: task.id)) ?? []
    }

    var selectedTask: TaskItem? {
        tasks.first { $0.id == selectedTaskID }
    }

    var backlogLane: Lane? {
        lanes.first { $0.status == .backlog }
    }

    var boardLanes: [Lane] {
        lanes.filter { $0.status != .backlog }
    }

    func tasks(in lane: Lane) -> [TaskItem] {
        tasksByLane[lane.id] ?? []
    }

    /// The lane's tasks that pass the filters; Done lanes also hide tasks finished before `doneCutoff`.
    func visibleTasks(in lane: Lane, doneCutoff: Int64? = nil) -> [TaskItem] {
        tasks(in: lane).filter { task in
            guard matchesFilters(task) else { return false }
            guard lane.status == .done, let doneCutoff, let completedAt = task.completedAt else { return true }
            return completedAt >= doneCutoff
        }
    }

    func project(of task: TaskItem) -> Project? {
        projects.first { $0.id == task.projectId }
    }

    func project(withID id: String) -> Project? {
        if id == SpacePager.draftID { return projectDraft }
        return projects.first { $0.id == id }
    }

    func identifier(of task: TaskItem) -> String {
        "\(project(of: task)?.key ?? "")-\(task.number)"
    }

    func lanes(forProject projectID: String) -> [Lane] {
        if projectID == selectedProject?.id { return lanes }
        _ = storeRevision
        return attempt { try store.lanes(projectId: projectID) } ?? []
    }

    func labels(forProject projectID: String) -> [TaskLabel] {
        if projectID == selectedProject?.id { return labels }
        _ = storeRevision
        return attempt { try store.labels(projectId: projectID) } ?? []
    }


    func tasks(forProject projectID: String) -> [TaskItem] {
        if projectID == selectedProject?.id { return tasks }
        _ = storeRevision
        return attempt { try store.tasks(projectId: projectID) } ?? []
    }

    func pins(forProject projectID: String) -> [Pin] {
        pinsByProject[projectID] ?? []
    }

    func pin(_ kind: PinKind, _ itemID: String) {
        attempt { try store.pinItem(kind: kind, itemId: itemID) }
        reloadPins()
    }

    func unpin(_ kind: PinKind, _ itemID: String) {
        attempt { try store.unpinItem(kind: kind, itemId: itemID) }
        reloadPins()
    }

    func movePin(_ pinID: String, to index: Int) {
        attempt { try store.movePin(id: pinID, index: UInt32(max(0, index))) }
        reloadPins()
    }

    /// Deleting a task or module drops its pin in the store, so this runs after every reload.
    func reloadPins() {
        var loaded: [String: [Pin]] = [:]
        for project in projects {
            let pins = (try? store.pins(projectId: project.id)) ?? []
            if !pins.isEmpty { loaded[project.id] = pins }
        }
        if loaded != pinsByProject { pinsByProject = loaded }
    }

    func modules(forProject projectID: String) -> [Module] {
        if projectID == selectedProject?.id { return modules }
        _ = storeRevision
        return attempt { try store.modules(projectId: projectID) } ?? []
    }

    func labels(of task: TaskItem) -> [TaskLabel] {
        let available = labels(forProject: task.projectId)
        return task.labelIds.compactMap { id in available.first { $0.id == id } }
    }

    func module(of task: TaskItem) -> Module? {
        task.moduleId.flatMap { id in modules(forProject: task.projectId).first { $0.id == id } }
    }

    func tasks(withLabel label: TaskLabel) -> [TaskItem] {
        tasks.filter { $0.labelIds.contains(label.id) }
    }

    func tasks(inModule module: Module) -> [TaskItem] {
        tasks.filter { $0.moduleId == module.id }
    }

    func reload() {
        projects = attempt { try store.projects(includeArchived: false) } ?? []
        reloadPins()
        if case .project(let id) = destination, !projects.contains(where: { $0.id == id }) {
            destination = .home
        }
        if let id = homeFilter.projectID, !projects.contains(where: { $0.id == id }) { homeFilter.projectID = nil }
        reloadTasks()
    }

    /// Reads the shown sprint's report again: after a reload or when another sprint is picked.
    func refreshSprintReport() {
        let id = sprintCycleID ?? currentCycleID
        sprintReport = id.flatMap { id in attempt { try store.cycleReport(id: id, today: Day.today) } }
    }

    func reloadTasks() {
        taskRevision &+= 1
        storeRevision &+= 1
        switch destination {
        case .project(let id):
            lanes = attempt { try store.lanes(projectId: id) } ?? []
            labels = attempt { try store.labels(projectId: id) } ?? []
            modules = attempt { try store.modules(projectId: id) } ?? []
            cycles = attempt { try store.cycles(projectId: id) } ?? []
            currentCycleID = (attempt { try store.currentCycle(projectId: id, today: Day.today) } ?? nil)?.id
            tasks = attempt { try store.tasks(projectId: id) } ?? []
            blockedTaskIDs = Set(attempt { try store.blockedTaskIds(projectId: id) } ?? [])
        case .home, nil:
            lanes = []
            labels = []
            modules = []
            cycles = []
            currentCycleID = nil
            tasks = projects.flatMap { project in attempt { try store.tasks(projectId: project.id) } ?? [] }
            blockedTaskIDs = Set(attempt { try store.blockedTaskIds(projectId: nil) } ?? [])
        }
        labelFilter = labelFilter.filter { id in labels.contains { $0.id == id } }
        if let moduleFilter, !modules.contains(where: { $0.id == moduleFilter }) { self.moduleFilter = nil }
        if let sprintCycleID, !cycles.contains(where: { $0.id == sprintCycleID }) { self.sprintCycleID = nil }
        refreshSprintReport()
        tasksByLane = Dictionary(grouping: tasks, by: \.laneId)
        if let selectedTaskID, !tasks.contains(where: { $0.id == selectedTaskID }) {
            self.selectedTaskID = nil
        }
    }

    /// Opens a task from anywhere (Home, search): its project's work items, with the task in the inspector.
    func open(_ task: TaskItem) {
        destination = .project(task.projectId)
        projectTab = .workItems
        clearFilters()
        selectedTaskID = task.id
    }

    // MARK: Filters

    var hasActiveFilters: Bool {
        !priorityFilter.isEmpty || !labelFilter.isEmpty || !kindFilter.isEmpty || moduleFilter != nil
    }

    func clearFilters() {
        priorityFilter = []
        labelFilter = []
        kindFilter = []
        moduleFilter = nil
    }

    func matchesFilters(_ task: TaskItem) -> Bool {
        if !priorityFilter.isEmpty, !priorityFilter.contains(task.priority) { return false }
        if !labelFilter.isEmpty, labelFilter.isDisjoint(with: task.labelIds) { return false }
        if !kindFilter.isEmpty, !kindFilter.contains(task.kind) { return false }
        if let moduleFilter, task.moduleId != moduleFilter { return false }
        // The Sprint tab's board holds the shown sprint's work items only.
        if projectTab == .sprint, task.cycleId == nil || task.cycleId != shownSprintID { return false }
        return true
    }

    /// Shows the work items of one module or label.
    func showWorkItems(module: Module? = nil, label: TaskLabel? = nil) {
        clearFilters()
        moduleFilter = module?.id
        if let label { labelFilter = [label.id] }
        projectTab = .workItems
    }

    // MARK: Search

    func search(_ query: String) -> [TaskItem] {
        searchAll(query).tasks
    }

    /// Projects, work items, and modules across every active project. See `search.rs`.
    func searchAll(_ query: String) -> SearchResults {
        attempt { try store.search(query: query, limit: 40) }
            ?? SearchResults(projects: [], tasks: [], modules: [])
    }

    // MARK: Local updates
    // The loaded arrays are only written here and in `reload`, so the board's lane index stays in step.

    /// Shows a changed project (a theme preview) without saving it.
    func replaceLocally(_ project: Project) {
        guard let index = projects.firstIndex(where: { $0.id == project.id }) else { return }
        projects[index] = project
    }

    /// Takes the project order the store returned after a move.
    func replaceProjectsLocally(_ projects: [Project]) {
        self.projects = projects
    }

    /// Takes a saved task back from the store.
    func replaceLocally(_ task: TaskItem, at index: Int) {
        let statusChanged = tasks[index].status != task.status
        taskRevision &+= 1
        tasks[index] = task
        tasksByLane = Dictionary(grouping: tasks, by: \.laneId)
        if statusChanged {
            reloadBlockedTaskIDs()
        }
    }

    private func reloadBlockedTaskIDs() {
        let projectID = if case .project(let id) = destination { id } else { String?.none }
        blockedTaskIDs = Set(attempt { try store.blockedTaskIds(projectId: projectID) } ?? [])
    }

    /// Publish only the fields owned by a move. Preserve any title/label edits made while the
    /// write was in flight, and leave a different project's currently loaded board alone.
    func acceptBoardMove(_ result: BoardMoveResult, ifUnchangedSince revision: UInt64) {
        // A concurrent edit or navigation may have changed ordering after this write began.
        // Only that exceptional path needs an authoritative reload, after the worker has finished.
        guard taskRevision == revision, let destination = result.destination else { reloadTasks(); return }
        let saved = result.task
        guard let taskIndex = tasks.firstIndex(where: { $0.id == saved.id }) else { return }
        taskRevision &+= 1
        var moved = tasks[taskIndex]
        let statusChanged = moved.status != saved.status
        moved.laneId = saved.laneId
        moved.status = saved.status
        moved.completedAt = saved.completedAt
        if let change = result.swimlaneChange {
            switch change {
            case .module: moved.moduleId = saved.moduleId
            case .priority: moved.priority = saved.priority
            case .label: moved.labelIds = saved.labelIds
            }
        }
        let ranks = Dictionary(uniqueKeysWithValues: destination.map { ($0.id, $0.sortOrder) })
        tasks[taskIndex] = moved
        for i in tasks.indices {
            if let rank = ranks[tasks[i].id] { tasks[i].sortOrder = rank }
        }
        tasks.sort { $0.sortOrder < $1.sortOrder }
        tasksByLane = Dictionary(grouping: tasks, by: \.laneId)
        if let blockedIDs = result.blockedIDs {
            blockedTaskIDs = blockedIDs
        } else if statusChanged {
            reloadBlockedTaskIDs()
        }
    }

    // MARK: One thing open at a time

    enum Presentation {
        case commit, search, newTask, addLink, themeEditor, iconEditor, manageProjects, archive, projectSettings
        case projectDeletion, laneRename, laneDeletion, taskDeletion, moduleEditor, newModule, projectList
        case connectorQuestion, cycleEditor, cycleCompletion, cycleDeletion
    }

    @ObservationIgnored private var isClosingPresentations = false

    /// Closes everything that's open over the window except `kept`, which just opened. (An error
    /// alert isn't closed: it reports something that already happened.)
    private func opened(_ kept: Presentation) {
        guard !isClosingPresentations else { return }
        isClosingPresentations = true
        defer { isClosingPresentations = false }
        if kept != .commit { commitBeingViewed = nil }
        if kept != .search { isSearching = false }
        if kept != .newTask { taskDraft = nil }
        if kept != .addLink { taskAddingLink = nil }
        if kept != .themeEditor { themeEditorProjectID = nil }
        if kept != .iconEditor { iconEditorProjectID = nil }
        if kept != .manageProjects { isManagingProjects = false }
        if kept != .archive { archiveProjectID = nil }
        if kept != .projectSettings { projectBeingEdited = nil }
        if kept != .projectDeletion { projectPendingDeletion = nil }
        if kept != .laneRename { laneBeingRenamed = nil }
        if kept != .laneDeletion { lanePendingDeletion = nil }
        if kept != .taskDeletion { taskPendingDeletion = nil }
        if kept != .moduleEditor { moduleBeingEdited = nil }
        if kept != .newModule { isCreatingModule = false }
        if kept != .projectList { isShowingProjectList = false }
        if kept != .connectorQuestion { connectorAsking = nil }
        if kept != .cycleEditor { cycleEdit = nil }
        if kept != .cycleCompletion { cycleBeingCompleted = nil }
        if kept != .cycleDeletion { cyclePendingDeletion = nil }
    }

    /// Something is open over the window (a sheet, a prompt, search), so a question waits its turn
    /// rather than closing it.
    var isPresentingSomething: Bool {
        commitBeingViewed != nil || isSearching || taskDraft != nil || themeEditorProjectID != nil
            || iconEditorProjectID != nil || isManagingProjects || archiveProjectID != nil || projectBeingEdited != nil
            || projectPendingDeletion != nil || laneBeingRenamed != nil || lanePendingDeletion != nil
            || taskPendingDeletion != nil || moduleBeingEdited != nil || isCreatingModule || isShowingProjectList
            || connectorAsking != nil || errorMessage != nil
            || cycleEdit != nil || cycleBeingCompleted != nil || cyclePendingDeletion != nil
    }

    /// Runs a store call. A failure is shown to the user (`errorMessage`) and returns nil, so callers
    /// only handle success. Internal, not private: the `AppModel+…` files use it too.
    @discardableResult
    func attempt<T>(_ operation: () throws -> T) -> T? {
        do {
            return try operation()
        } catch {
            errorMessage = error.userMessage
            return nil
        }
    }
}
