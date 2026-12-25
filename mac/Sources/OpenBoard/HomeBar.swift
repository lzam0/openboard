import OpenBoardCore
import SwiftUI

/// Which work items Home shows. Kept while the app runs.
struct HomeFilter: Equatable {
    /// One project, or all of them.
    var projectID: String?
    var kinds: Set<TaskKind> = []
    var onlyImportant = false
    var onlyWithAgents = false
    var onlyBlocked = false

    /// Filters besides the project.
    var count: Int { kinds.count + [onlyImportant, onlyWithAgents, onlyBlocked].count(where: \.self) }
    var isActive: Bool { projectID != nil || count > 0 }

    func matches(_ task: TaskItem, blocked: Set<String>) -> Bool {
        (projectID == nil || task.projectId == projectID)
            && (kinds.isEmpty || kinds.contains(task.kind))
            && (!onlyImportant || task.priority == .urgent || task.priority == .high)
            && (!onlyWithAgents || task.agentSession.holds)
            && (!onlyBlocked || blocked.contains(task.id))
    }
}

/// A project's icon on a small field of its color, so it is known at a glance wherever its work shows.
struct ProjectBadge: View {
    let project: Project?
    var size: CGFloat = 22
    @Environment(\.self) private var environment

    var body: some View {
        let color = Palette.color(project?.color ?? "")
        let icon = project?.icon ?? ""
        let shape = RoundedRectangle(cornerRadius: size * 0.28, style: .continuous)
        Group {
            if ProjectIcons.isEmoji(icon) {
                Text(icon).font(.system(size: size * 0.58))
                    .frame(width: size, height: size)
                    .background(shape.fill(color.opacity(0.3)))
            } else {
                Image(systemName: icon.isEmpty ? "folder.fill" : icon)
                    .font(.system(size: size * 0.5, weight: .semibold))
                    .foregroundStyle(.white)
                    .frame(width: size, height: size)
                    .background(shape.fill(FieldColor(color, in: environment).base))
            }
        }
        .help(project?.name ?? "")
        .accessibilityHidden(true)
    }
}

/// The row on top of Home: every project to look at on its own, filters, a new work item, and the page's style.
struct HomeBar: View {
    @Bindable var model: AppModel
    @AppStorage(SettingKey.homeStyle) private var style: HomeStyle = .standard
    @AppStorage(SettingKey.homeShape) private var shape: HomeShape = .rounded
    @AppStorage(SettingKey.homeGroup) private var group: HomeGroup = .time
    /// Clears the traffic lights and the sidebar button while the sidebar is hidden.
    @Environment(\.pageLeadingRoom) private var leadingRoom

    var body: some View {
        HStack(spacing: 10) {
            ScrollView(.horizontal) {
                HStack(spacing: 6) {
                    HomeProjectChip(model: model, project: nil)
                    ForEach(model.projects, id: \.id) { HomeProjectChip(model: model, project: $0) }
                }
                .padding(.horizontal, 20)
            }
            .scrollIndicators(.never)
            .scrollBounceBehavior(.basedOnSize, axes: .horizontal)
            .mask {
                HStack(spacing: 0) {
                    Rectangle()
                    LinearGradient(colors: [.black, .clear], startPoint: .leading, endPoint: .trailing).frame(width: 18)
                }
            }
            // Outside the scroll view, so the chips never scroll in under the corner controls.
            .padding(.leading, leadingRoom)
            HStack(spacing: 10) {
                if style == .day {
                    Picker("Group by", selection: $group) {
                        ForEach(HomeGroup.allCases) { Text($0.title).tag($0) }
                    }
                    .pickerStyle(.segmented)
                    .labelsHidden()
                    .fixedSize()
                    .help("Group by when it is due, or by project")
                }
                filters
                add
                styles
            }
            .fixedSize()
        }
        .padding(.trailing, 20)
        .padding(.vertical, 10)
    }

    private var filters: some View {
        Menu {
            Section("Type") {
                ForEach(TaskKind.all, id: \.self) { kind in
                    Toggle(isOn: Binding(
                        get: { model.homeFilter.kinds.contains(kind) },
                        set: { if $0 { model.homeFilter.kinds.insert(kind) } else { model.homeFilter.kinds.remove(kind) } }
                    )) { Label(kind.title, systemImage: kind.symbol) }
                }
            }
            Section("Only") {
                Toggle("Urgent and High Priority", isOn: $model.homeFilter.onlyImportant)
                Toggle("With an Agent", isOn: $model.homeFilter.onlyWithAgents)
                Toggle("Blocked", isOn: $model.homeFilter.onlyBlocked)
            }
            if model.homeFilter.count > 0 {
                Button("Clear Filters") { model.homeFilter = HomeFilter(projectID: model.homeFilter.projectID) }
            }
        } label: {
            Image(systemName: model.homeFilter.count > 0 ? "line.3.horizontal.decrease.circle.fill" : "line.3.horizontal.decrease")
                .foregroundStyle(model.homeFilter.count > 0 ? AnyShapeStyle(.tint) : AnyShapeStyle(.primary))
        }
        .glassMenu(circle: true)
        .help(model.homeFilter.count > 0 ? "Filters are on" : "Filter by type, priority, agent, or blocked")
        .accessibilityLabel("Filters")
    }

    @ViewBuilder
    private var add: some View {
        if let id = model.homeFilter.projectID ?? (model.projects.count == 1 ? model.projects.first?.id : nil) {
            Button { model.beginNewTask(inProject: id) } label: { Image(systemName: "plus") }
                .glassButton(circle: true)
                .help("New Work Item")
                .accessibilityLabel("New Work Item")
        } else {
            Menu {
                Section("New Work Item In") {
                    ForEach(model.projects, id: \.id) { project in
                        Button(project.name) { model.beginNewTask(inProject: project.id) }
                    }
                }
            } label: {
                Image(systemName: "plus")
            }
            .glassMenu(circle: true)
            .help("New Work Item")
            .accessibilityLabel("New Work Item")
        }
    }

    private var styles: some View {
        HomeStyleMenu(style: $style, shape: $shape)
    }
}

struct HomeStyleMenu: View {
    @Binding var style: HomeStyle
    @Binding var shape: HomeShape

    var body: some View {
        Menu {
            Picker("Home page", selection: $style) {
                ForEach(HomeStyle.allCases) { Label($0.title, systemImage: $0.symbol).tag($0) }
            }
            .pickerStyle(.inline)
            if style == .week || style == .focus {
                Picker("Shapes", selection: $shape) {
                    ForEach(HomeShape.allCases) { Label($0.title, systemImage: $0.symbol).tag($0) }
                }
                .pickerStyle(.inline)
            }
        } label: {
            Image(systemName: style.symbol)
        }
        .glassMenu(circle: true)
        .help("Home page style")
        .accessibilityLabel("Home page style: \(style.title)")
    }
}

/// A project on the bar, or all of them: a click shows only its work, and another click everything again.
private struct HomeProjectChip: View {
    let model: AppModel
    let project: Project?
    @Environment(\.self) private var environment
    @ViewState private var isHovered = false

    var body: some View {
        let isSelected = model.homeFilter.projectID == project?.id
        let open = model.tasks.filter { $0.status != .done && (project == nil || $0.projectId == project?.id) }
        let late = open.count { $0.dueDate.map(Day.isOverdue) ?? false }
        Button {
            withAnimation(.snappy(duration: 0.25)) { model.homeFilter.projectID = isSelected ? nil : project?.id }
        } label: {
            HStack(spacing: 7) {
                if let project { ProjectBadge(project: project, size: 20) }
                Text(project?.name ?? "All projects").fontWeight(isSelected ? .semibold : .medium).lineLimit(1)
                Text("\(open.count)").monospacedDigit().opacity(0.7)
                if late > 0, project != nil {
                    Text("\(late) late").foregroundStyle(isSelected ? .white : .red)
                }
            }
            .font(.system(size: 13))
            .foregroundStyle(isSelected && project != nil ? .white : .primary)
            .padding(.leading, project == nil ? 12 : 5)
            .padding(.trailing, 12)
            .frame(height: 30)
            .background {
                let shape = RoundedRectangle(cornerRadius: 9, style: .continuous)
                if isSelected {
                    shape.fill(project.map { AnyShapeStyle(FieldColor(Palette.color($0.color), in: environment).base) } ?? AnyShapeStyle(.quaternary))
                } else {
                    shape.fill(.quaternary.opacity(isHovered ? 0.6 : 0))
                }
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .focusEffectDisabled()
        .onHover { isHovered = $0 }
        .help(project.map { "Show only \($0.name)" } ?? "Show every project")
        .accessibilityLabel(project.map { "Show only \($0.name)" } ?? "Show every project")
        .accessibilityAddTraits(isSelected ? .isSelected : [])
        .contextMenu {
            if let project {
                Button("Open \(project.name)") { model.destination = .project(project.id) }
                Button("New Work Item…") { model.beginNewTask(inProject: project.id) }
            }
        }
    }
}

/// A line to write down the next thing without leaving Home: what, in which project, and when.
struct HomeQuickAdd: View {
    let model: AppModel
    @ViewState private var title = ""
    @ViewState private var pickedProjectID: String?
    @ViewState private var due: Due = .none
    @FocusState private var isFocused: Bool

    enum Due: CaseIterable {
        case none, today, tomorrow, nextWeek

        var title: String {
            switch self {
            case .none: "No date"
            case .today: "Today"
            case .tomorrow: "Tomorrow"
            case .nextWeek: "In a week"
            }
        }

        var day: String? {
            switch self {
            case .none: nil
            case .today: Day.today
            case .tomorrow: Day.string(daysFromToday: 1)
            case .nextWeek: Day.string(daysFromToday: 7)
            }
        }
    }

    private var project: Project? {
        let id = model.homeFilter.projectID ?? pickedProjectID ?? model.spaceProject?.id
        return id.flatMap(model.project(withID:)) ?? model.projects.first
    }

    var body: some View {
        HStack(spacing: 12) {
            Image(systemName: "plus")
                .font(.system(size: 13, weight: .semibold)).foregroundStyle(.secondary)
                .frame(width: 17)
            TextField("Add something to do", text: $title)
                .textFieldStyle(.plain)
                .font(.system(size: 15))
                .focused($isFocused)
                .onSubmit(add)
                .onExitCommand { title = ""; isFocused = false }
            if isFocused || !title.isEmpty {
                Menu {
                    ForEach(Due.allCases, id: \.self) { choice in Button(choice.title) { due = choice } }
                } label: {
                    Text(due.title)
                }
                .menuStyle(.button).buttonStyle(.plain).fixedSize()
                .accessibilityLabel("When: \(due.title)")
                Menu {
                    ForEach(model.projects, id: \.id) { project in Button(project.name) { pickedProjectID = project.id } }
                } label: {
                    HStack(spacing: 6) {
                        ProjectBadge(project: project, size: 18)
                        Text(project?.name ?? "").lineLimit(1)
                    }
                }
                .menuStyle(.button).buttonStyle(.plain).fixedSize()
                .disabled(model.homeFilter.projectID != nil)
                .accessibilityLabel("Project: \(project?.name ?? "")")
                Button("Add", action: add)
                    .glassButton(prominent: true)
                    .controlSize(.small)
                    .disabled(title.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
            }
        }
        .font(.system(size: 13))
        .padding(.horizontal, 10)
        .frame(minHeight: 40)
        .background(RoundedRectangle(cornerRadius: 9, style: .continuous).fill(.quaternary.opacity(isFocused ? 0.55 : 0)))
        .padding(.horizontal, -10)
        .contentShape(Rectangle())
        .onTapGesture { isFocused = true }
        .animation(.easeOut(duration: 0.12), value: isFocused)
    }

    private func add() {
        guard let project, model.quickAdd(title, toProject: project.id, due: due.day) else { return }
        title = ""
        isFocused = true
    }
}

extension AppModel {
    /// A new work item in the To Do lane of a project, from a page that shows all of them.
    @discardableResult
    func quickAdd(_ title: String, toProject projectID: String, due: String?) -> Bool {
        let title = title.trimmingCharacters(in: .whitespacesAndNewlines)
        let lanes = lanes(forProject: projectID)
        guard !title.isEmpty, let lane = lanes.first(where: { $0.status == .todo }) ?? lanes.first else { return false }
        var draft = TaskDraft(projectID: projectID, laneID: lane.id)
        draft.title = title
        draft.dueDate = due
        return create(draft)
    }

    func beginNewTask(inProject projectID: String) {
        let lanes = lanes(forProject: projectID)
        beginNewTask(in: lanes.first { $0.status == .todo } ?? lanes.first)
    }

    func setDue(_ day: String?, of task: TaskItem) {
        var edited = task
        edited.dueDate = day
        withAnimation(.snappy(duration: 0.28)) { save(edited, from: task) }
    }

    /// Opens the item in the panel beside the page, so Home stays where it is. The same item again closes it.
    func openBeside(_ task: TaskItem) {
        selectedTaskID = selectedTaskID == task.id ? nil : task.id
    }
}

/// When a row's item is due, or who holds it. Under the pointer it is a menu to move the date; a menu for every
/// row would make the page slow to open.
struct DueNote: View {
    let model: AppModel
    let task: TaskItem
    let note: String?
    let color: Color
    let isActive: Bool

    var body: some View {
        if isActive {
            Menu {
                Section("Due") {
                    Button("Today") { model.setDue(Day.today, of: task) }
                    Button("Tomorrow") { model.setDue(Day.string(daysFromToday: 1), of: task) }
                    Button("In a Week") { model.setDue(Day.string(daysFromToday: 7), of: task) }
                    if task.dueDate != nil { Button("No Date") { model.setDue(nil, of: task) } }
                }
            } label: {
                HStack(spacing: 5) {
                    if let note { Text(note).lineLimit(1) }
                    Image(systemName: "calendar").font(.system(size: 12))
                }
                .foregroundStyle(note == nil ? .secondary : color)
                .contentShape(Rectangle())
            }
            .menuStyle(.button).buttonStyle(.plain).menuIndicator(.hidden).fixedSize()
            .help("Change the due date")
            .accessibilityLabel("Change the due date")
        } else if let note {
            Text(note).foregroundStyle(color).lineLimit(1)
        }
    }
}
