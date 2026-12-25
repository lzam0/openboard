import OpenBoardCore
import SwiftUI

/// The Sprint tab: the shown sprint's dates, goal, and progress, then its work items on the board. The
/// board is the Board tab's own (`WorkItemsView`), narrowed by `AppModel.matchesFilters` to the sprint, so
/// dragging, adding, and the task panel work as they do there.
struct SprintView: View {
    @Bindable var model: AppModel
    let project: Project

    var body: some View {
        if let sprint = model.shownSprint {
            VStack(spacing: 0) {
                SprintSummary(model: model, sprint: sprint)
                if let report = model.sprintReport, report.cycle.id == sprint.id, report.scope > 0 {
                    SprintSchedule(model: model, report: report)
                }
                Divider()
                WorkItemsView(model: model)
            }
        } else {
            ContentUnavailableView {
                Label("No Sprints Yet", systemImage: ProjectTab.sprint.symbol)
            } description: {
                Text("Plan a sprint: a set of work items to finish in two weeks, starting on a Monday.")
            } actions: {
                Button("New Sprint") { model.newSprint(in: project) }
                    .glassButton(prominent: true)
            }
        }
    }
}

/// One row over the sprint's board: which sprint, its state, dates, goal, and how much is done.
private struct SprintSummary: View {
    let model: AppModel
    let sprint: Cycle

    var body: some View {
        let state = model.state(of: sprint)
        let items = model.tasks(inSprint: sprint)
        let done = items.filter { $0.status == .done }.count
        HStack(spacing: 14) {
            SprintPicker(model: model, sprint: sprint)
            Label(state.title, systemImage: state.symbol)
                .font(.caption.weight(.medium))
                .foregroundStyle(state.tint)
                .padding(.horizontal, 8)
                .padding(.vertical, 3)
                .background(Capsule().fill(state.tint.opacity(0.14)))
                .fixedSize()
            Text(SprintDates.summary(of: sprint, state: state))
                .font(.callout)
                .foregroundStyle(.secondary)
                .lineLimit(1)
                .fixedSize()
            if !sprint.goal.isEmpty {
                Text(sprint.goal)
                    .font(.callout)
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
                    .truncationMode(.tail)
                    .help("Goal: \(sprint.goal)")
            }
            Spacer(minLength: 8)
            HStack(spacing: 8) {
                Text("\(done) of \(items.count) done")
                    .font(.callout.monospacedDigit())
                    .foregroundStyle(.secondary)
                ProgressView(value: Double(done), total: Double(max(items.count, 1)))
                    .progressViewStyle(.linear)
                    .frame(width: 110)
                    .accessibilityLabel("Sprint progress")
            }
            .fixedSize()
        }
        .padding(.horizontal, 20)
        .padding(.vertical, 8)
    }
}

/// The shown sprint's name as a menu of the project's sprints, completed ones last.
private struct SprintPicker: View {
    let model: AppModel
    let sprint: Cycle

    var body: some View {
        let grouped = Dictionary(grouping: model.cycles) { model.state(of: $0) }
        Menu {
            ForEach([CycleState.active, .overdue, .planned], id: \.self) { state in
                if let cycles = grouped[state], !cycles.isEmpty {
                    Section(state.title) {
                        ForEach(cycles) { cycle in row(cycle) }
                    }
                }
            }
            if let completed = grouped[.completed], !completed.isEmpty {
                Menu("Completed") {
                    ForEach(completed.reversed()) { cycle in row(cycle) }
                }
            }
        } label: {
            Text(sprint.name).font(.headline)
        }
        .glassMenu()
        .fixedSize()
        .help("Show another sprint")
    }

    private func row(_ cycle: Cycle) -> some View {
        Button {
            model.showSprint(cycle)
        } label: {
            if cycle.id == sprint.id {
                Label(cycle.name, systemImage: "checkmark")
            } else {
                Text("\(cycle.name)  \(SprintDates.range(of: cycle))")
            }
        }
    }
}

/// The Sprint tab's actions in the project header: Start or Complete, New Sprint, and the sprint's menu.
struct SprintActions: View {
    let model: AppModel
    let project: Project

    var body: some View {
        HStack(spacing: 10) {
            if let sprint = model.shownSprint {
                Menu {
                    Button("Edit Sprint…") { model.editSprint(sprint) }
                    if sprint.completedAt != nil {
                        Button("Reopen Sprint") { model.reopenSprint(sprint) }
                    }
                    Divider()
                    Button("Delete Sprint…", role: .destructive) { model.cyclePendingDeletion = sprint }
                } label: {
                    Image(systemName: "ellipsis")
                }
                .glassMenu(circle: true)
                .help("Sprint options")
                .accessibilityLabel("Sprint options")
                Button("New Sprint") { model.newSprint(in: project) }
                    .glassButton()
                switch model.state(of: sprint) {
                case .planned:
                    Button("Start Sprint") { model.startSprint(sprint) }
                        .glassButton(prominent: true)
                case .active, .overdue:
                    Button("Complete Sprint…") { model.cycleBeingCompleted = sprint }
                        .glassButton(prominent: true)
                case .completed:
                    EmptyView()
                }
                Button { model.beginNewTask() } label: { Image(systemName: "plus") }
                    .glassButton(circle: true)
                    .help("Add work item to \(sprint.name) (⌘N)")
                    .accessibilityLabel("Add work item")
            } else {
                Button("New Sprint") { model.newSprint(in: project) }
                    .glassButton(prominent: true)
            }
        }
    }
}

/// How sprint dates read: "Dec 28 – Jan 10", and how far along it is.
enum SprintDates {
    static func range(of cycle: Cycle) -> String {
        "\(short(cycle.startDate)) – \(short(cycle.endDate))"
    }

    static func summary(of cycle: Cycle, state: CycleState) -> String {
        let range = range(of: cycle)
        switch state {
        case .planned:
            let days = daysBetween(Day.today, cycle.startDate)
            return "\(range) · starts \(days == 1 ? "tomorrow" : "in \(days) days")"
        case .active:
            let days = daysBetween(Day.today, cycle.endDate)
            return "\(range) · \(days == 0 ? "last day" : days == 1 ? "1 day left" : "\(days) days left")"
        case .overdue:
            return "\(range) · ended \(Day.label(for: cycle.endDate))"
        case .completed:
            return range
        }
    }

    static func short(_ day: String) -> String {
        guard let date = Day.date(from: day) else { return day }
        return date.formatted(.dateTime.month(.abbreviated).day())
    }

    private static func daysBetween(_ from: String, _ to: String) -> Int {
        guard let start = Day.date(from: from), let end = Day.date(from: to) else { return 0 }
        return Calendar.current.dateComponents([.day], from: start, to: end).day ?? 0
    }
}

extension CycleState {
    var tint: Color {
        switch self {
        case .planned: .secondary
        case .active: .blue
        case .overdue: .orange
        case .completed: .green
        }
    }
}

/// New Sprint and Edit Sprint: name, dates, and goal.
struct CycleEditor: View {
    let model: AppModel
    @ViewState var edit: CycleEdit
    @Environment(\.dismiss) private var dismiss

    init(model: AppModel, edit: CycleEdit) {
        self.model = model
        _edit = State(initialValue: edit)
    }

    private var canSave: Bool {
        !edit.cycle.name.trimmingCharacters(in: .whitespaces).isEmpty && edit.cycle.startDate <= edit.cycle.endDate
    }

    var body: some View {
        VStack(spacing: 0) {
            Form {
                TextField("Name", text: $edit.cycle.name, prompt: Text("Sprint 1"))
                LabeledContent("Starts") { GlassDatePicker(day: day(\.startDate)) }
                LabeledContent("Ends") { GlassDatePicker(day: day(\.endDate)) }
                TextField("Goal", text: $edit.cycle.goal, prompt: Text("What this sprint should deliver"), axis: .vertical)
                    .lineLimit(2...4)
                if edit.cycle.startDate > edit.cycle.endDate {
                    Text("A sprint ends on or after the day it starts.")
                        .font(.callout)
                        .foregroundStyle(.red)
                }
            }
            .formStyle(.grouped)
            SheetButtons(isNew: edit.isNew, canSave: canSave) {
                if model.saveSprint(edit) { dismiss() }
            }
        }
        .frame(width: 420)
        .fixedSize(horizontal: false, vertical: true)
    }

    /// A sprint always has both dates, so clearing one in the picker keeps it.
    private func day(_ keyPath: WritableKeyPath<Cycle, String>) -> Binding<String?> {
        Binding(get: { edit.cycle[keyPath: keyPath] }, set: { if let day = $0 { edit.cycle[keyPath: keyPath] = day } })
    }
}

/// Complete Sprint: where the unfinished work items go.
struct CompleteCycleSheet: View {
    let model: AppModel
    let sprint: Cycle
    @ViewState private var destination = "next"
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        let items = model.tasks(inSprint: sprint)
        let unfinished = items.filter { $0.status != .done }.count
        let next = model.sprint(after: sprint)
        let others = model.cycles.filter { $0.id != sprint.id && $0.completedAt == nil && $0.id != next?.id }
        VStack(spacing: 0) {
            Form {
                Section {
                    Text("\(items.count - unfinished) of \(items.count) work items are done.")
                    if unfinished > 0 {
                        Picker("Move the \(unfinished) unfinished to", selection: $destination) {
                            Text(next.map { "\($0.name) (next sprint)" } ?? "A new sprint").tag("next")
                            ForEach(others) { Text($0.name).tag($0.id) }
                            Text("No sprint (they stay in their lanes)").tag("backlog")
                        }
                        .pickerStyle(.radioGroup)
                    }
                } header: {
                    Text("Complete \(sprint.name)")
                }
            }
            .formStyle(.grouped)
            HStack {
                Spacer()
                Button("Cancel", role: .cancel) { dismiss() }
                    .keyboardShortcut(.cancelAction)
                    .glassButton()
                Button("Complete Sprint") {
                    if model.completeSprint(sprint, carry: carry) { dismiss() }
                }
                .keyboardShortcut(.defaultAction)
                .glassButton(prominent: true)
            }
            .padding(16)
        }
        .frame(width: 440)
        .fixedSize(horizontal: false, vertical: true)
    }

    private var carry: CycleCarry {
        switch destination {
        case "next": .next
        case "backlog": .backlog
        default: .cycle(id: destination)
        }
    }
}
