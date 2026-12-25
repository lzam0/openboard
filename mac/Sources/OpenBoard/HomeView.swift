import OpenBoardCore
import SwiftUI

/// The work of every project on one page, in the style chosen in Settings › Appearance, the View menu, or
/// the button in the corner.
struct HomeView: View {
    let model: AppModel
    @AppStorage(SettingKey.homeStyle) private var style: HomeStyle = .standard
    @AppStorage(SettingKey.homeShape) private var shape: HomeShape = .rounded

    var body: some View {
        if model.projects.isEmpty {
            ContentUnavailableView {
                Label("No Projects Yet", systemImage: "square.stack.3d.up")
            } description: {
                Text("Create a project to start planning, or import data with File > Import.")
            } actions: {
                Button("New Project") { model.beginNewProject() }
                    .glassButton(prominent: true)
            }
        } else {
            VStack(spacing: 0) {
                if style != .cards {
                    HomeBar(model: model)
                    Divider()
                }
                Group {
                    switch style {
                    case .day: HomeDayPage(model: model, agenda: HomeAgenda(model))
                    case .week: HomeWeekPage(model: model, agenda: HomeAgenda(model))
                    case .focus: HomeFocusPage(model: model, agenda: HomeAgenda(model))
                    case .cards: HomeCardsPage(model: model)
                    }
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
            .overlay(alignment: .topTrailing) {
                if style == .cards { HomeStyleMenu(style: $style, shape: $shape).padding(16) }
            }
            .finishesTasks(model)
        }
    }
}

/// Across all projects: what is overdue, what is due this week, what is in progress, and each project's progress.
private struct HomeCardsPage: View {
    let model: AppModel
    /// Set while the sidebar is hidden: the greeting then moves down, clear of the traffic lights and the
    /// sidebar button.
    @Environment(\.pageLeadingRoom) private var leadingRoom

    private var open: [TaskItem] {
        model.tasks.filter { $0.status != .done }
    }

    private var overdue: [TaskItem] {
        open.filter { $0.dueDate.map(Day.isOverdue) ?? false }.sorted { ($0.dueDate ?? "") < ($1.dueDate ?? "") }
    }

    private var dueThisWeek: [TaskItem] {
        let horizon = Day.endOfWeek()
        return open
            .filter { task in task.dueDate.map { !Day.isOverdue($0) && $0 <= horizon } ?? false }
            .sorted { ($0.dueDate ?? "") < ($1.dueDate ?? "") }
    }

    private var inProgress: [TaskItem] {
        open.filter { $0.status == .doing }
    }

    private var greeting: String {
        switch Calendar.current.component(.hour, from: .now) {
        case 5..<12: "Good morning"
        case 12..<18: "Good afternoon"
        default: "Good evening"
        }
    }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 20) {
                VStack(alignment: .leading, spacing: 4) {
                    Text(greeting).font(.largeTitle.weight(.semibold))
                    Text(Date.now.formatted(date: .complete, time: .omitted))
                        .foregroundStyle(.secondary)
                }
                HStack(alignment: .top, spacing: 16) {
                    TaskListCard(model: model, title: "Overdue", symbol: "exclamationmark.circle",
                                 tasks: Array(overdue.prefix(8)), empty: "Nothing overdue.", showsProject: true)
                    TaskListCard(model: model, title: "Due this week", symbol: "calendar",
                                 tasks: Array(dueThisWeek.prefix(8)), empty: "Nothing due this week.",
                                 showsProject: true)
                }
                TaskListCard(model: model, title: "In progress", symbol: "circle.lefthalf.filled",
                             tasks: Array(inProgress.prefix(10)), empty: "Nothing in progress.", showsProject: true,
                             isCompact: false)
                Card(title: "Projects", symbol: "square.stack.3d.up") {
                    LazyVGrid(columns: [GridItem(.adaptive(minimum: 240), spacing: 12)], spacing: 12) {
                        ForEach(model.projects, id: \.id) { project in
                            ProjectProgressTile(model: model, project: project)
                        }
                    }
                }
            }
            .padding(28)
            .padding(.top, leadingRoom > 0 ? 24 : 0)
            .frame(maxWidth: 1100, alignment: .leading)
        }
    }
}

private struct ProjectProgressTile: View {
    let model: AppModel
    let project: Project

    var body: some View {
        let tasks = model.tasks.filter { $0.projectId == project.id }
        let progress = TaskProgress(tasks)
        Button {
            model.destination = .project(project.id)
        } label: {
            VStack(alignment: .leading, spacing: 10) {
                HStack(spacing: 8) {
                    ProjectTile(icon: project.icon, size: 24)
                    Text(project.name).font(.callout.weight(.semibold)).lineLimit(1)
                    Spacer()
                    Text(project.key).font(.caption2.weight(.semibold).monospaced()).foregroundStyle(.tertiary)
                }
                ProgressBar(fraction: progress.fraction, tint: Palette.color(project.color))
                HStack {
                    Text("\(progress.total - progress.done) open")
                    Spacer()
                    Text(progress.percent)
                }
                .font(.caption)
                .foregroundStyle(.secondary)
            }
            .padding(12)
            .liquidGlass(in: RoundedRectangle(cornerRadius: 14, style: .continuous), interactive: true)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
    }
}
