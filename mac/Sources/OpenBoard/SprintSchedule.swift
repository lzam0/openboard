import Charts
import OpenBoardCore
import SwiftUI

/// How the shown sprint is going, under its summary row: a burn-up by task count (scope, done, and the
/// even pace as a dashed line), the status against that pace with the projected finish, and when the
/// forecast falls short, the core's suggestions (`cycle_report`): work to move to the next sprint, to
/// unblock, to start now, and due work at risk. Nothing changes until a suggestion's button is used.
struct SprintSchedule: View {
    let model: AppModel
    let report: CycleReport
    @AppStorage("sprintScheduleShown") private var isShown = true

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 8) {
                Button {
                    isShown.toggle()
                } label: {
                    Image(systemName: isShown ? "chevron.down" : "chevron.right")
                        .font(.caption.weight(.semibold))
                        .frame(width: 12)
                }
                .buttonStyle(.plain)
                .foregroundStyle(.secondary)
                .help(isShown ? "Hide the schedule" : "Show the schedule")
                .accessibilityLabel(isShown ? "Hide the schedule" : "Show the schedule")
                Label(statusTitle, systemImage: report.status.symbol)
                    .font(.callout.weight(.semibold))
                    .foregroundStyle(report.status.tint)
                if !details.isEmpty {
                    Text(details).font(.callout).foregroundStyle(.secondary).lineLimit(1)
                }
                Spacer(minLength: 8)
                let moves = report.suggestions.filter { $0.kind == .move }
                if !moves.isEmpty, let sprint = model.shownSprint {
                    Button("Move \(moves.count) to \(model.sprint(after: sprint)?.name ?? "a New Sprint")") {
                        model.moveToNextSprint(moves.map(\.taskId), from: sprint)
                    }
                    .glassButton()
                    .controlSize(.small)
                    .help("Move the suggested work items to the next sprint")
                }
            }
            if isShown {
                HStack(alignment: .top, spacing: 20) {
                    BurnupChart(report: report)
                        .frame(width: 280, height: 110)
                    if report.suggestions.isEmpty {
                        Text(report.status == .notStarted
                            ? "The burn-up fills in once the sprint starts."
                            : "Nothing to change: the pace reaches the sprint's work.")
                            .font(.callout)
                            .foregroundStyle(.secondary)
                            .frame(maxWidth: .infinity, alignment: .leading)
                    } else {
                        SuggestionList(model: model, suggestions: report.suggestions)
                    }
                }
            }
        }
        .padding(.horizontal, 20)
        .padding(.bottom, 10)
    }

    private var statusTitle: String {
        let gap = Int(abs(report.expected - Double(report.done)).rounded())
        return switch report.status {
        case .notStarted: "Not started"
        case .behind: "Behind by \(gap)"
        case .onTrack: "On track"
        case .ahead: "Ahead by \(gap)"
        case .overdue: "Overdue with \(report.scope - report.done) open"
        case .completed: "Completed with \(report.done) of \(report.scope) done"
        }
    }

    private var details: String {
        var parts: [String] = []
        if [.behind, .onTrack, .ahead].contains(report.status) {
            if report.scope == report.done {
                parts.append("all done")
            } else if let finish = report.projectedFinish {
                parts.append("projected to finish \(SprintDates.short(finish))")
            }
            if report.shortfall > 0 { parts.append("\(report.shortfall) short at the end") }
        }
        if let velocity = report.velocity, report.status != .completed {
            parts.append(String(format: "%.1f a day", velocity))
        }
        return parts.joined(separator: " · ")
    }
}

/// Scope and done per day up to today, the even pace to the current scope (dashed), and a mark on today.
private struct BurnupChart: View {
    let report: CycleReport

    var body: some View {
        let days = Array(report.days.enumerated())
        let today = report.days.firstIndex { $0.date == report.today }
        Chart {
            ForEach(days, id: \.offset) { index, day in
                LineMark(x: .value("Day", index), y: .value("Tasks", day.ideal), series: .value("Line", "Even pace"))
                    .lineStyle(StrokeStyle(lineWidth: 1, dash: [3, 3]))
                    .foregroundStyle(.secondary)
                if let scope = day.scope {
                    LineMark(x: .value("Day", index), y: .value("Tasks", scope), series: .value("Line", "Scope"))
                        .interpolationMethod(.stepEnd)
                        .foregroundStyle(.gray)
                }
                if let done = day.done {
                    AreaMark(x: .value("Day", index), y: .value("Tasks", done))
                        .interpolationMethod(.stepEnd)
                        .foregroundStyle(report.status.tint.opacity(0.18))
                    LineMark(x: .value("Day", index), y: .value("Tasks", done), series: .value("Line", "Done"))
                        .interpolationMethod(.stepEnd)
                        .foregroundStyle(report.status.tint)
                }
            }
            if let today, report.status != .completed {
                RuleMark(x: .value("Day", today))
                    .lineStyle(StrokeStyle(lineWidth: 1))
                    .foregroundStyle(.secondary.opacity(0.6))
            }
        }
        .chartXScale(domain: 0...max(report.days.count - 1, 1))
        .chartXAxis {
            AxisMarks(values: [0, max(report.days.count - 1, 0)]) { value in
                let index = value.as(Int.self) ?? 0
                AxisValueLabel(anchor: index == 0 ? .topLeading : .topTrailing) {
                    if report.days.indices.contains(index) {
                        Text(SprintDates.short(report.days[index].date))
                    }
                }
            }
        }
        .chartYAxis { AxisMarks(position: .leading, values: .automatic(desiredCount: 3)) }
        .accessibilityLabel("Burn-up: \(report.done) of \(report.scope) done")
    }
}

/// The report's suggestions, a few at a time; a row opens its work item, and a Move row can move it.
private struct SuggestionList: View {
    let model: AppModel
    let suggestions: [SprintSuggestion]
    private let shown = 4

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            ForEach(Array(suggestions.prefix(shown).enumerated()), id: \.offset) { _, suggestion in
                HStack(spacing: 8) {
                    Image(systemName: suggestion.kind.symbol)
                        .foregroundStyle(suggestion.kind.tint)
                        .frame(width: 16)
                        .help(suggestion.kind.title)
                    Text(suggestion.taskKey)
                        .font(.callout.monospacedDigit())
                        .foregroundStyle(.secondary)
                    Text(suggestion.title).font(.callout).lineLimit(1)
                    Text(suggestion.reason).font(.caption).foregroundStyle(.secondary).lineLimit(1)
                    Spacer(minLength: 4)
                    if suggestion.kind == .move, let sprint = model.shownSprint {
                        Button("Move") { model.moveToNextSprint([suggestion.taskId], from: sprint) }
                            .glassButton()
                            .controlSize(.mini)
                            .help("Move it to the next sprint")
                    }
                }
                .contentShape(Rectangle())
                .onTapGesture { model.selectedTaskID = suggestion.taskId }
                .accessibilityElement(children: .combine)
                .accessibilityLabel("\(suggestion.kind.title): \(suggestion.taskKey) \(suggestion.title), \(suggestion.reason)")
            }
            if suggestions.count > shown {
                Text("and \(suggestions.count - shown) more")
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .help(suggestions.dropFirst(shown).map { "\($0.taskKey) \($0.title): \($0.reason)" }.joined(separator: "\n"))
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

extension ScheduleStatus {
    var symbol: String {
        switch self {
        case .notStarted: "calendar"
        case .behind: "tortoise"
        case .onTrack: "checkmark.circle"
        case .ahead: "hare"
        case .overdue: "exclamationmark.circle"
        case .completed: "flag.checkered"
        }
    }

    var tint: Color {
        switch self {
        case .behind: .orange
        case .onTrack, .ahead: .green
        case .overdue: .red
        case .notStarted, .completed: .secondary
        }
    }
}

extension SuggestionKind {
    var title: String {
        switch self {
        case .move: "Move to the next sprint"
        case .unblock: "Unblock or move"
        case .startNow: "Start now"
        case .atRisk: "At risk"
        }
    }

    var symbol: String {
        switch self {
        case .move: "arrow.right.circle"
        case .unblock: "lock"
        case .startNow: "play.circle"
        case .atRisk: "exclamationmark.triangle"
        }
    }

    var tint: Color {
        switch self {
        case .move: .accentColor
        case .unblock, .atRisk: .orange
        case .startNow: .green
        }
    }
}
