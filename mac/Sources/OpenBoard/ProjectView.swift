import OpenBoardCore
import SwiftUI

/// A project: header with its tabs, then Overview, Board, Modules, or Labels.
struct ProjectView: View {
    @Bindable var model: AppModel
    let project: Project

    var body: some View {
        VStack(spacing: 0) {
            ProjectHeader(model: model, project: project)
            Divider()
            Group {
                switch model.projectTab {
                case .overview: OverviewView(model: model, project: project)
                case .workItems: WorkItemsView(model: model)
                case .sprint: SprintView(model: model, project: project)
                case .modules: ModulesView(model: model)
                case .labels: LabelsView(model: model)
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
        // One whole lane, and a header whose smallest actions still leave room for the title.
        .frame(minWidth: Board.minLaneWidth + 40)
    }
}

/// The project's title, its tab and chips, and the tab's actions on the right, always on one row, so the
/// page under it stays put when the task panel opens. With less room the actions shrink first
/// (`BoardActionsSize`), then the tab's name and the chips go, and the title is cut short last.
private struct ProjectHeader: View {
    @Bindable var model: AppModel
    let project: Project
    @AppStorage(SettingKey.swimlanes) private var swimlanes: SwimlaneGroup = .none
    @AppStorage(SettingKey.workLayout) private var layout: WorkLayout = .kanban
    @ViewState private var width: CGFloat = .infinity
    @ViewState private var titleWidth: CGFloat = 0
    @ViewState private var middleWidth: CGFloat = 0
    /// How wide the board's actions are at each size, learned as they show. Building every size to see
    /// which fits (`ViewThatFits`) made switching projects stall: each has all its menus.
    @ViewState private var actionWidths: [BoardActionsSize: CGFloat] = [:]
    /// Clears the traffic lights and the sidebar button while the sidebar is hidden.
    @Environment(\.pageLeadingRoom) private var leadingRoom
    private static let spacing: CGFloat = 14

    /// The actions shrink first, so the tab's name and the chips only go once they are one menu.
    private var actionsSize: BoardActionsSize {
        .largest(in: width - titleWidth - middleWidth - Self.spacing * 2, widths: actionWidths)
    }

    var body: some View {
        let size = actionsSize
        HStack(spacing: Self.spacing) {
            ProjectTitle(model: model, project: project)
                .layoutPriority(1)
            // The sidebar shows the open tab too, so its name gives way before the chips.
            ViewThatFits(in: .horizontal) {
                middle
                if hasChips { chips }
                Color.clear.frame(width: 0, height: 0)
            }
            Spacer(minLength: 0)
            TabActions(model: model, project: project, size: size)
                .fixedSize()
                .layoutPriority(2)
                .onGeometryChange(for: CGFloat.self) { $0.size.width } action: {
                    if model.projectTab == .workItems { actionWidths[size] = $0 }
                }
        }
        .background(alignment: .leading) { measures }
        .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { width = $0 }
        .onChange(of: layout) { actionWidths[.titles] = nil }
        .controlSize(.regular)
        .padding(.horizontal, 20)
        .padding(.leading, leadingRoom)
        .padding(.vertical, 10)
    }

    /// The title and the middle at full width, unseen, to know what they would take.
    private var measures: some View {
        ZStack(alignment: .leading) {
            HStack(spacing: 8) {
                Color.clear.frame(width: 24, height: 1)
                Text(project.name).font(.title3.weight(.semibold))
            }
            .fixedSize()
            .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { titleWidth = $0 }
            middle
                .fixedSize()
                .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { middleWidth = $0 }
        }
        .hidden()
        .accessibilityHidden(true)
    }

    private var middle: some View {
        HStack(spacing: Self.spacing) {
            tabName
            if hasChips { chips }
        }
    }

    private var tabName: some View {
        HStack(spacing: 14) {
            Image(systemName: "chevron.right")
                .font(.caption.weight(.semibold))
                .foregroundStyle(.tertiary)
            Label(model.projectTab.title, systemImage: model.projectTab.symbol)
                .font(.system(size: 13))
                .foregroundStyle(.secondary)
        }
        .fixedSize()
    }

    private var hasChips: Bool {
        model.projectTab == .workItems && (model.moduleFilter != nil || (layout == .kanban && swimlanes != .none))
    }

    /// What the board is narrowed to or grouped by.
    private var chips: some View {
        HStack(spacing: 14) {
            ActiveScopeChips(model: model)
            if layout == .kanban && swimlanes != .none {
                SwimlaneScopeChip(swimlanes: swimlanes) {
                    swimlanes = .none
                }
            }
        }
    }
}

/// How much room the board's actions take, from all their words to one menu beside Add work item.
enum BoardActionsSize: Int, CaseIterable {
    case titles, icons, filterMenu, menu

    /// The largest size that fits. One that hasn't shown yet has no width: it gets its turn to show, which
    /// measures it.
    static func largest(in room: CGFloat, widths: [BoardActionsSize: CGFloat]) -> BoardActionsSize {
        allCases.first { size in widths[size].map { $0 <= room } ?? true } ?? .menu
    }
}

/// The open tab's actions, on the right of the header: the board's layout, filters, display, and Add
/// work item; New Module; Edit Labels; Edit Project. (The project menu is a right-click on its name.)
private struct TabActions: View {
    @Bindable var model: AppModel
    let project: Project
    let size: BoardActionsSize
    @AppStorage(SettingKey.workLayout) private var layout: WorkLayout = .kanban

    var body: some View {
        switch model.projectTab {
        case .overview:
            HStack(spacing: 10) {
                OverviewStyleMenu()
                Button("Edit Project…") { model.projectBeingEdited = project }
                    .glassButton()
            }
        case .workItems:
            if size == .menu {
                HStack(spacing: 10) {
                    BoardOptionsMenu(model: model)
                    addButton(hasTitle: false)
                }
            } else {
                boardActions(hasTitles: size == .titles, hasFilterRow: size != .filterMenu)
            }
        case .sprint:
            SprintActions(model: model, project: project)
        case .modules:
            Button("New Module") { model.isCreatingModule = true }
                .glassButton(prominent: true)
        case .labels:
            Button("Edit Labels") { model.projectBeingEdited = project }
                .glassButton(prominent: true)
        }
    }

    private func boardActions(hasTitles: Bool, hasFilterRow: Bool) -> some View {
        HStack(spacing: 10) {
            Menu {
                Picker("Layout", selection: $layout) {
                    ForEach(WorkLayout.allCases) { Label($0.title, systemImage: $0.symbol).tag($0) }
                }
                .pickerStyle(.inline)
            } label: {
                if hasTitles {
                    Label(layout.title, systemImage: layout.symbol)
                } else {
                    Image(systemName: layout.symbol)
                }
            }
            .glassMenu(circle: !hasTitles)
            .help("Layout")
            .accessibilityLabel("Layout: \(layout.title)")
            FilterControls(model: model, style: hasFilterRow ? .row : .menu)
            DisplayMenu()
            addButton(hasTitle: hasTitles)
        }
    }

    private func addButton(hasTitle: Bool) -> some View {
        Button { model.beginNewTask() } label: {
            if hasTitle {
                Text("Add work item")
            } else {
                Image(systemName: "plus")
            }
        }
        .glassButton(prominent: true, circle: !hasTitle)
        .help("Add work item (⌘N)")
        .accessibilityLabel("Add work item")
    }
}

/// The work items as a board or a list; their controls sit in the project header (`TabActions`).
struct WorkItemsView: View {
    @Bindable var model: AppModel
    @AppStorage(SettingKey.workLayout) private var layout: WorkLayout = .kanban

    var body: some View {
        switch layout {
        case .kanban: BoardView(model: model)
        case .list: ListLayoutView(model: model)
        }
    }
}

/// Shows the module or label the work items are narrowed to, with a button to clear it.
private struct ActiveScopeChips: View {
    let model: AppModel

    var body: some View {
        if let id = model.moduleFilter, let module = model.modules.first(where: { $0.id == id }) {
            scope("shippingbox", module.name) { model.moduleFilter = nil }
        }
    }

    private func scope(_ symbol: String, _ name: String, clear: @escaping () -> Void) -> some View {
        HStack(spacing: 4) {
            Image(systemName: symbol)
            Text(name).lineLimit(1)
            Button(action: clear) {
                Image(systemName: "xmark.circle.fill")
            }
            .buttonStyle(.plain)
            .foregroundStyle(.secondary)
            .help("Show all work items")
        }
        .font(.caption.weight(.medium))
        .padding(.horizontal, 8)
        .padding(.vertical, 3)
        .background(Capsule().fill(.quaternary.opacity(0.7)))
    }
}

private struct SwimlaneScopeChip: View {
    let swimlanes: SwimlaneGroup
    let clear: () -> Void

    var body: some View {
        HStack(spacing: 4) {
            Text("Swimlanes: \(swimlanes.title)")
                .lineLimit(1)
            Button(action: clear) {
                Image(systemName: "xmark.circle.fill")
            }
            .buttonStyle(.plain)
            .foregroundStyle(.secondary)
            .help("Turn off swimlanes")
        }
        .font(.caption.weight(.medium))
        .padding(.horizontal, 8)
        .padding(.vertical, 3)
        .background(Capsule().fill(.quaternary.opacity(0.7)))
    }
}

/// The layout, filters, and display options in one menu, for a header with no room for their buttons.
private struct BoardOptionsMenu: View {
    @Bindable var model: AppModel
    @AppStorage(SettingKey.workLayout) private var layout: WorkLayout = .kanban

    var body: some View {
        Menu {
            Picker("Layout", selection: $layout) {
                ForEach(WorkLayout.allCases) { Label($0.title, systemImage: $0.symbol).tag($0) }
            }
            .pickerStyle(.inline)
            Section("Filters") {
                FilterControls(model: model, style: .menuItems)
            }
            Menu {
                DisplayOptions()
            } label: {
                Label("Display", systemImage: "slider.horizontal.3")
            }
        } label: {
            Image(systemName: "ellipsis")
                .foregroundStyle(model.hasActiveFilters ? Color.accentColor : Color.primary)
        }
        .glassMenu(circle: true)
        .help("Layout, filters, and display")
        .accessibilityLabel("Board options")
    }
}

/// The board's four filters: a row of icons, one menu when there is no room for them, or the items of
/// another menu.
private struct FilterControls: View {
    enum Style { case row, menu, menuItems }

    @Bindable var model: AppModel
    let style: Style

    private var isRow: Bool { style == .row }

    var body: some View {
        switch style {
        case .row:
            HStack(spacing: 0) {
                kinds
                separator
                priorities
                separator
                labels
                separator
                modules
            }
            .padding(.horizontal, 3)
            .liquidGlass(in: Capsule(), interactive: true)
            .accessibilityElement(children: .contain)
            .accessibilityLabel("Filters")
        case .menu:
            Menu {
                menuItems
            } label: {
                Image(systemName: "line.3.horizontal.decrease")
                    .foregroundStyle(model.hasActiveFilters ? Color.accentColor : Color.primary)
            }
            .glassMenu(circle: true)
            .help("Filters")
            .accessibilityLabel("Filters")
        case .menuItems:
            menuItems
        }
    }

    @ViewBuilder
    private var menuItems: some View {
        kinds
        priorities
        labels
        modules
    }

    private var kinds: some View {
        filter("Type", symbol: "square.grid.2x2", isActive: !model.kindFilter.isEmpty, clear: {
            model.kindFilter = []
        }) {
            ForEach(TaskKind.all, id: \.self) { kind in
                Toggle(kind.title, isOn: membership(\.kindFilter, kind))
            }
        }
    }

    private var priorities: some View {
        filter("Priority", symbol: "cellularbars", isActive: !model.priorityFilter.isEmpty, clear: {
            model.priorityFilter = []
        }) {
            ForEach(Priority.all, id: \.self) { priority in
                Toggle(priority.title, isOn: membership(\.priorityFilter, priority))
            }
        }
    }

    private var labels: some View {
        filter("Labels", symbol: "tag", isActive: !model.labelFilter.isEmpty, clear: {
            model.labelFilter = []
        }) {
            ForEach(model.labels, id: \.id) { label in
                Toggle(label.name, isOn: membership(\.labelFilter, label.id))
            }
        }
        .disabled(model.labels.isEmpty)
    }

    private var modules: some View {
        filter("Module", symbol: "shippingbox", isActive: model.moduleFilter != nil, clear: {
            model.moduleFilter = nil
        }) {
            Picker("Module", selection: $model.moduleFilter) {
                Text("Any").tag(String?.none)
                ForEach(model.modules, id: \.id) { Text($0.name).tag(Optional($0.id)) }
            }
            .pickerStyle(.inline)
        }
        .disabled(model.modules.isEmpty)
    }

    private var separator: some View {
        Divider().frame(height: 14)
    }

    @ViewBuilder
    private func filter<Options: View>(
        _ title: String, symbol: String, isActive: Bool, clear: @escaping () -> Void,
        @ViewBuilder options: @escaping () -> Options
    ) -> some View {
        let menu = Menu {
            options()
            Divider()
            Button("Clear filter", action: clear)
                .disabled(!isActive)
        } label: {
            if isRow {
                Image(systemName: symbol)
                    .font(.system(size: 13, weight: .medium))
                    .foregroundStyle(isActive ? Color.accentColor : Color.primary)
                    .frame(width: 30, height: 24)
                    .background(isActive ? Color.accentColor.opacity(0.15) : Color.clear, in: Capsule())
                    .frame(height: 28)
                    .contentShape(Rectangle())
            } else {
                Label(isActive ? "\(title) (on)" : title, systemImage: symbol)
            }
        }
        if isRow {
            menu
                .menuStyle(.button)
                .buttonStyle(.plain)
                .menuIndicator(.hidden)
                .accessibilityLabel("\(title) filter")
                .help("Filter by \(title.lowercased())")
        } else {
            menu
        }
    }

    private func membership<Value: Hashable>(_ keyPath: ReferenceWritableKeyPath<AppModel, Set<Value>>, _ value: Value) -> Binding<Bool> {
        Binding(
            get: { model[keyPath: keyPath].contains(value) },
            set: { isOn in
                if isOn { model[keyPath: keyPath].insert(value) } else { model[keyPath: keyPath].remove(value) }
            }
        )
    }
}

struct DisplayMenu: View {
    var body: some View {
        Menu {
            DisplayOptions()
        } label: {
            Image(systemName: "slider.horizontal.3")
        }
        .glassMenu(circle: true)
        .help("Display options")
    }
}

private struct DisplayOptions: View {
    @AppStorage(SettingKey.density) private var density: CardDensity = .comfortable
    @AppStorage(SettingKey.doneWindow) private var doneWindow: DoneWindow = .month
    @AppStorage(SettingKey.swimlanes) private var swimlanes: SwimlaneGroup = .none
    @AppStorage(SettingKey.showBacklogColumn) private var showsBacklog = true

    var body: some View {
        Section("Show on cards") {
            CardPropertyToggles()
        }
        Toggle("Backlog column", isOn: $showsBacklog)
        Picker("Swimlanes", selection: $swimlanes) {
            ForEach(SwimlaneGroup.allCases) { Text($0.title).tag($0) }
        }
        Picker("Density", selection: $density) {
            ForEach(CardDensity.allCases) { Text($0.title).tag($0) }
        }
        Picker("Done lanes show", selection: $doneWindow) {
            ForEach(DoneWindow.allCases) { Text($0.title).tag($0) }
        }
    }
}

/// The list layout: one section per lane, one row per work item.
struct ListLayoutView: View {
    @Bindable var model: AppModel
    @AppStorage(SettingKey.doneWindow) private var doneWindow: DoneWindow = .month

    var body: some View {
        List(selection: $model.selectedTaskID) {
            ForEach(model.lanes, id: \.id) { lane in
                let tasks = model.visibleTasks(in: lane, doneCutoff: doneWindow.cutoffMillis)
                Section {
                    ForEach(tasks, id: \.id) { task in
                        WorkItemRow(model: model, task: task)
                            .tag(task.id)
                            .contextMenu { TaskMenu(model: model, task: task) }
                    }
                } header: {
                    HStack(spacing: 8) {
                        StatusIcon(status: lane.status)
                        Text(lane.name)
                            .font(.system(size: 13, weight: .semibold))
                            .foregroundStyle(.primary)
                        Text("\(tasks.count)")
                            .font(.caption.weight(.semibold).monospacedDigit())
                            .foregroundStyle(.secondary)
                        Spacer()
                        Button {
                            model.beginNewTask(in: lane)
                        } label: {
                            Image(systemName: "plus")
                        }
                        .glassButton(circle: true)
                        .controlSize(.small)
                        .help("Add a work item to \(lane.name)")
                    }
                    .padding(.vertical, 4)
                }
            }
        }
        .listStyle(.inset)
        // The page card shows through, as behind the Kanban lanes; the list's own background is
        // the system's control color, much darker than the page in dark mode.
        .scrollContentBackground(.hidden)
        .background(UnpinnedListHeaders())
        .onDeleteCommand {
            if let task = model.selectedTask { model.requestDelete(task) }
        }
    }
}

struct WorkItemRow: View {
    let model: AppModel
    let task: TaskItem
    var showsProject = false
    /// For narrow cards: only the project icon and the due date next to the title.
    var isCompact = false

    var body: some View {
        if isCompact { compact } else { full }
    }

    private var compact: some View {
        HStack(spacing: 10) {
            KindIcon(kind: task.kind)
            Text(model.identifier(of: task))
                .font(.system(size: 12, weight: .medium).monospacedDigit())
                .foregroundStyle(.secondary)
                .frame(minWidth: 56, alignment: .leading)
            Text(task.title)
                .lineLimit(1)
                .foregroundStyle(task.status == .done ? .secondary : .primary)
            Spacer(minLength: 8)
            if task.priority == .urgent || task.priority == .high {
                PriorityIcon(priority: task.priority)
            }
            if let dueDate = task.dueDate {
                DueChip(dueDate: dueDate, isDone: task.status == .done)
            }
            if showsProject, let project = model.project(of: task) {
                ProjectTile(icon: project.icon, size: 16)
                    .help(project.name)
            }
        }
        .padding(.vertical, 3)
    }

    private var full: some View {
        HStack(spacing: 10) {
            KindIcon(kind: task.kind)
            Text(model.identifier(of: task))
                .font(.system(size: 12, weight: .medium).monospacedDigit())
                .foregroundStyle(.secondary)
                .frame(minWidth: 56, alignment: .leading)
            if model.renamingTaskID == task.id && !showsProject {
                TitleField(title: task.title, font: .body) { title in
                    if let title { model.renameTask(task, to: title) } else { model.renamingTaskID = nil }
                }
            } else {
                Text(task.title)
                    .lineLimit(1)
                    .foregroundStyle(task.status == .done ? .secondary : .primary)
                    .simultaneousGesture(TapGesture(count: 2).onEnded {
                        if !showsProject { model.renamingTaskID = task.id }
                    })
            }
            Spacer(minLength: 8)
            if showsProject, let project = model.project(of: task) {
                HStack(spacing: 4) {
                    ProjectTile(icon: project.icon, size: 14)
                    Text(project.name).lineLimit(1)
                }
                .font(.caption)
                .foregroundStyle(.secondary)
            }
            if let module = model.module(of: task) {
                Chip {
                    Image(systemName: "shippingbox")
                    Text(module.name).lineLimit(1)
                }
                .foregroundStyle(.secondary)
            }
            ForEach(model.labels(of: task).prefix(2), id: \.id) { LabelChip(label: $0) }
            if task.agentSession.holds {
                AgentChip(task: task)
            }
            if let dueDate = task.dueDate {
                DueChip(dueDate: dueDate, isDone: task.status == .done)
            }
            if task.priority != .noPriority {
                Chip { PriorityIcon(priority: task.priority) }
            }
        }
        .padding(.vertical, 3)
    }
}

struct ProgressBar: View {
    let fraction: Double
    var tint: Color = .accentColor

    var body: some View {
        GeometryReader { geometry in
            ZStack(alignment: .leading) {
                Capsule().fill(.quaternary.opacity(0.7))
                Capsule()
                    .fill(tint.gradient)
                    .frame(width: max(geometry.size.width * min(max(fraction, 0), 1), fraction > 0 ? 6 : 0))
            }
        }
        .frame(height: 6)
        .accessibilityValue("\(Int(fraction * 100)) percent")
    }
}

/// Done and total counts for a set of tasks.
struct TaskProgress {
    let done: Int
    let total: Int

    init(_ tasks: [TaskItem]) {
        done = tasks.filter { $0.status == .done }.count
        total = tasks.count
    }

    var fraction: Double {
        total == 0 ? 0 : Double(done) / Double(total)
    }

    var percent: String {
        "\(Int((fraction * 100).rounded()))%"
    }
}

/// The project's icon and name in the page breadcrumb. Rename (⌃⌘R, or a double-click) edits the name
/// in place; Return saves, Escape cancels. The icon opens the icon popover.
struct ProjectTitle: View {
    let model: AppModel
    let project: Project
    @ViewState private var name = ""
    @FocusState private var isFocused: Bool

    private var isRenaming: Bool {
        model.renamingProjectID == project.id
    }

    var body: some View {
        HStack(spacing: 8) {
            Button {
                model.iconEditorProjectID = project.id
            } label: {
                ProjectTile(icon: project.icon, size: 24)
            }
            .buttonStyle(.plain)
            .focusEffectDisabled()
            .help("Change Icon…")
            .appKitPopover(isPresented: isEditingIcon, arrowEdge: .bottom) {
                IconPicker(icon: saving(\.icon))
            }
            if isRenaming {
                TextField("Project name", text: $name)
                    .textFieldStyle(.plain)
                    .frame(minWidth: 140, maxWidth: 320)
                    .font(.title3.weight(.semibold))
                    .focused($isFocused)
                    .onSubmit(save)
                    .onExitCommand { model.renamingProjectID = nil }
                    .onChange(of: isFocused) { if !isFocused { save() } }
                    .task {
                        name = project.name
                        try? await Task.sleep(for: .milliseconds(60))
                        isFocused = true
                    }
            } else {
                Text(project.name)
                    .font(.title3.weight(.semibold))
                    .lineLimit(1)
                    .onTapGesture(count: 2) { model.beginRename(project) }
                    .help("Double-click to rename")
            }
        }
        .contextMenu { ProjectMenu(model: model, project: project) }
    }

    private var isEditingIcon: Binding<Bool> {
        Binding(
            get: { model.iconEditorProjectID == project.id },
            set: { if !$0 && model.iconEditorProjectID == project.id { model.iconEditorProjectID = nil } }
        )
    }

    /// Saves each pick right away, so the sidebar and bottom bar update while the popover is open.
    private func saving(_ keyPath: WritableKeyPath<Project, String>) -> Binding<String> {
        Binding(
            get: { model.project(withID: project.id)?[keyPath: keyPath] ?? project[keyPath: keyPath] },
            set: { value in
                guard var current = model.project(withID: project.id) else { return }
                current[keyPath: keyPath] = value
                model.updateProject(current)
            }
        )
    }

    private func save() {
        guard model.renamingProjectID == project.id else { return }
        model.renamingProjectID = nil
        let trimmed = name.trimmingCharacters(in: .whitespaces)
        if !trimmed.isEmpty && trimmed != project.name {
            model.renameProject(project, to: trimmed)
        }
    }
}
