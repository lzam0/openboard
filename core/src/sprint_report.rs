//! How a sprint is going: a burn-up by task count, whether it is ahead of or behind the ideal pace,
//! where its pace says it will land, and, when that falls short, what could be moved, unblocked, or
//! started. Nothing here changes data: the suggestions are for a person (or agent) to act on.
//!
//! The burn-up is replayed from History. Every sprint move (`cycle`) and lane move (`status`) is kept
//! with the raw ids it set, so each task's membership and done-ness can be walked back from how it
//! is now, change by change. A task with no lane moves in History (imported, say) counts as done from
//! its `completed_at`.

use std::collections::{HashMap, HashSet};

use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::db;
use crate::error::CoreError;
use crate::model::{Cycle, Priority, TaskItem, TaskStatus, validate_date};
use crate::sprint::{self, CycleState, date_text, day_number, local_day};
use crate::store::ProjectStore;

/// How many completed sprints the pace is averaged over.
const HISTORY_SPRINTS: usize = 3;
/// Within this share of the scope (at least one task) of the ideal line counts as on track.
const ON_TRACK_SHARE: f64 = 0.1;
/// High and urgent work still unstarted with less than this share of the sprint left gets flagged.
const LATE_START_SHARE: f64 = 0.3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, uniffi::Enum)]
#[serde(rename_all = "snake_case")]
pub enum ScheduleStatus {
    /// The sprint starts after today.
    NotStarted,
    /// More than the margin below the ideal line.
    Behind,
    OnTrack,
    /// More than the margin above the ideal line.
    Ahead,
    /// Past its end date, not completed.
    Overdue,
    Completed,
}

impl ScheduleStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            ScheduleStatus::NotStarted => "not_started",
            ScheduleStatus::Behind => "behind",
            ScheduleStatus::OnTrack => "on_track",
            ScheduleStatus::Ahead => "ahead",
            ScheduleStatus::Overdue => "overdue",
            ScheduleStatus::Completed => "completed",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, uniffi::Enum)]
#[serde(rename_all = "snake_case")]
pub enum SuggestionKind {
    /// Low-value unstarted work to move to the next sprint, enough to close the forecast gap.
    Move,
    /// Work in the sprint waiting on unfinished items.
    Unblock,
    /// High or urgent work nobody has started, late in the sprint.
    StartNow,
    /// Work due by the sprint's end that the forecast doesn't reach.
    AtRisk,
}

impl SuggestionKind {
    pub fn as_str(self) -> &'static str {
        match self {
            SuggestionKind::Move => "move",
            SuggestionKind::Unblock => "unblock",
            SuggestionKind::StartNow => "start_now",
            SuggestionKind::AtRisk => "at_risk",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, uniffi::Record)]
pub struct SprintSuggestion {
    pub kind: SuggestionKind,
    pub task_id: String,
    /// `WEB-12`.
    pub task_key: String,
    pub title: String,
    pub reason: String,
}

/// One day of the burn-up. `scope` and `done` are empty for days still to come.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, uniffi::Record)]
pub struct BurnupDay {
    pub date: String,
    pub scope: Option<u32>,
    pub done: Option<u32>,
    /// Where `done` would be on an even pace to the current scope.
    pub ideal: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, uniffi::Record)]
pub struct CycleReport {
    pub cycle: Cycle,
    pub state: CycleState,
    pub status: ScheduleStatus,
    pub today: String,
    pub days_total: u32,
    /// Sprint days through today (all of them once it has ended).
    pub days_elapsed: u32,
    /// Sprint days after today.
    pub days_left: u32,
    /// Tasks in the sprint, done included (for a completed sprint: just before it was completed).
    pub scope: u32,
    pub done: u32,
    /// Where `done` should be by tonight on an even pace.
    pub expected: f64,
    /// Tasks finished per day; empty while there's too little to go on.
    pub velocity: Option<f64>,
    /// `done` plus the pace over the days left, today included.
    pub projected_done: Option<f64>,
    /// Tasks the forecast leaves unfinished at the end.
    pub shortfall: u32,
    /// The day the pace finishes the scope.
    pub projected_finish: Option<String>,
    /// One line: "Behind by 3 · projected to finish 2027-01-02 · 2 to move".
    pub summary: String,
    pub days: Vec<BurnupDay>,
    pub suggestions: Vec<SprintSuggestion>,
}

#[uniffi::export]
impl ProjectStore {
    /// The sprint's burn-up, status, forecast, and suggestions as of `today` (`YYYY-MM-DD`).
    pub fn cycle_report(&self, id: String, today: String) -> Result<CycleReport, CoreError> {
        validate_date(&today)?;
        report(&self.connection(), &id, &today)
    }
}

/// In the sprint, and done, after some point in a task's life.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Standing {
    member: bool,
    done: bool,
}

/// A task's standing over time: what it was before its first change, then after each one.
struct Timeline {
    created_day: i64,
    first: Standing,
    /// (time in ms, local day, standing from then on), oldest first.
    after: Vec<(i64, i64, Standing)>,
}

impl Timeline {
    /// At the end of a local day; `None` before the task existed.
    fn on(&self, day: i64) -> Option<Standing> {
        (day >= self.created_day).then(|| self.last(|(_, d, _)| *d <= day))
    }

    /// Just before a moment.
    fn before(&self, at: i64) -> Standing {
        self.last(|(time, _, _)| *time < at)
    }

    fn last(&self, keep: impl Fn(&(i64, i64, Standing)) -> bool) -> Standing {
        self.after.iter().rev().find(|entry| keep(entry)).map_or(self.first, |(_, _, standing)| *standing)
    }
}

/// What one History entry changed, as the value it had before.
enum Before {
    /// The sprint id before; `None` when it was in none.
    Cycle(Option<String>),
    Done(bool),
}

struct Entry {
    task_id: String,
    at: i64,
    before: Option<Before>,
}

pub(crate) fn report(connection: &Connection, id: &str, today: &str) -> Result<CycleReport, CoreError> {
    let cycle = db::cycle(connection, id)?;
    let project = db::project(connection, &cycle.project_id)?;
    let tasks = db::tasks_in_project(connection, &cycle.project_id)?;
    let lanes: HashMap<String, TaskStatus> =
        db::lanes(connection, &cycle.project_id)?.into_iter().map(|lane| (lane.id, lane.status)).collect();
    let timelines = timelines(connection, &cycle, &tasks, &lanes)?;

    let state = sprint::state(&cycle, today);
    let start = day_number(&cycle.start_date)?;
    let end = day_number(&cycle.end_date)?;
    let today_number = day_number(today)?;
    let completed = cycle.completed_at.map(local_day);
    let days_total = (end - start + 1).max(1);
    // The last day with a measurement: the day it was completed, else today.
    let until = completed.unwrap_or(today_number);
    let count = |day: i64| {
        let standings = timelines.values().filter_map(|timeline| match (completed, cycle.completed_at) {
            (Some(last), Some(at)) if day == last => (day >= timeline.created_day).then(|| timeline.before(at)),
            _ => timeline.on(day),
        });
        standings.filter(|s| s.member).fold((0u32, 0u32), |(scope, done), s| (scope + 1, done + u32::from(s.done)))
    };
    let (scope, done) = if until >= start {
        count(until)
    } else {
        let mine = tasks.iter().filter(|task| task.cycle_id.as_deref() == Some(id));
        mine.fold((0, 0), |(scope, done), task| (scope + 1, done + u32::from(task.status == TaskStatus::Done)))
    };

    let days_elapsed = (until.min(end) - start + 1).clamp(0, days_total);
    let days_left = if state == CycleState::Completed { 0 } else { (end - today_number).clamp(0, days_total) };
    let expected = f64::from(scope) * days_elapsed as f64 / days_total as f64;
    let days = (start..=end.max(until))
        .map(|day| {
            let measured = (day <= until).then(|| count(day));
            let ideal = f64::from(scope) * ((day - start + 1) as f64 / days_total as f64).min(1.0);
            BurnupDay { date: date_text(day), scope: measured.map(|m| m.0), done: measured.map(|m| m.1), ideal }
        })
        .collect();

    let velocity = match state {
        CycleState::Planned | CycleState::Completed => None,
        _ => {
            let before = count(start - 1).1;
            let current = f64::from(done.saturating_sub(before)) / days_elapsed.max(1) as f64;
            pace(connection, &cycle, &tasks)?.map_or((days_elapsed >= 2).then_some(current), |history| {
                Some(if days_elapsed >= 3 {
                    let share = days_elapsed as f64 / days_total as f64;
                    history * (1.0 - share) + current * share
                } else {
                    history
                })
            })
        }
    };
    let remaining = scope - done;
    // Today is still a working day, as it is for the projected finish.
    let working_days = if state == CycleState::Active { days_left + 1 } else { 0 };
    let projected_done = velocity.map(|v| (f64::from(done) + v * working_days as f64).min(f64::from(scope)));
    let shortfall = match state {
        CycleState::Overdue => remaining,
        CycleState::Active => projected_done.map_or(0, |p| (f64::from(scope) - p - 1e-9).ceil().max(0.0) as u32),
        _ => 0,
    };
    let projected_finish = match velocity {
        Some(v) if remaining > 0 && v > 0.0 => {
            Some(date_text(today_number + (f64::from(remaining) / v).ceil() as i64 - 1).max(today.to_string()))
        }
        _ => None,
    };
    let margin = (f64::from(scope) * ON_TRACK_SHARE).ceil().max(1.0);
    let status = match state {
        CycleState::Planned => ScheduleStatus::NotStarted,
        CycleState::Completed => ScheduleStatus::Completed,
        CycleState::Overdue => ScheduleStatus::Overdue,
        CycleState::Active if f64::from(done) < expected - margin => ScheduleStatus::Behind,
        CycleState::Active if f64::from(done) > expected + margin => ScheduleStatus::Ahead,
        CycleState::Active => ScheduleStatus::OnTrack,
    };

    let suggestions = if shortfall > 0 {
        let share_left = days_left as f64 / days_total as f64;
        suggest(connection, &cycle, &project.key, &tasks, shortfall, share_left)?
    } else {
        Vec::new()
    };
    let summary = summary(status, done, expected, remaining, &projected_finish, shortfall, &suggestions);
    Ok(CycleReport {
        cycle,
        state,
        status,
        today: today.into(),
        days_total: days_total as u32,
        days_elapsed: days_elapsed as u32,
        days_left: days_left as u32,
        scope,
        done,
        expected,
        velocity,
        projected_done,
        shortfall,
        projected_finish,
        summary,
        days,
        suggestions,
    })
}

/// Each task's standing over time with respect to this sprint, walked back from how it is now.
fn timelines(
    connection: &Connection,
    cycle: &Cycle,
    tasks: &[TaskItem],
    lanes: &HashMap<String, TaskStatus>,
) -> Result<HashMap<String, Timeline>, CoreError> {
    let mut entries: HashMap<String, Vec<Entry>> = HashMap::new();
    for entry in history(connection, &cycle.project_id, lanes)? {
        entries.entry(entry.task_id.clone()).or_default().push(entry);
    }
    let mut timelines = HashMap::new();
    for task in tasks {
        let mut own = entries.remove(&task.id).unwrap_or_default();
        let knows_done = own.iter().any(|entry| matches!(entry.before, Some(Before::Done(_))));
        if !knows_done && let (TaskStatus::Done, Some(at)) = (task.status, task.completed_at) {
            own.push(Entry { task_id: task.id.clone(), at, before: Some(Before::Done(false)) });
            own.sort_by_key(|entry| entry.at);
        }
        let mut standing = Standing {
            member: task.cycle_id.as_deref() == Some(cycle.id.as_str()),
            done: task.status == TaskStatus::Done,
        };
        let mut after = Vec::with_capacity(own.len());
        for entry in own.iter().rev() {
            after.push((entry.at, local_day(entry.at), standing));
            match &entry.before {
                Some(Before::Cycle(id)) => standing.member = id.as_deref() == Some(cycle.id.as_str()),
                Some(Before::Done(done)) => standing.done = *done,
                None => {}
            }
        }
        after.reverse();
        timelines.insert(task.id.clone(), Timeline { created_day: local_day(task.created_at), first: standing, after });
    }
    Ok(timelines)
}

/// The project's kept sprint and lane moves, oldest first. An entry whose raw value can't be read
/// (one from before raw values were kept, or a lane since deleted) changes nothing.
fn history(
    connection: &Connection,
    project_id: &str,
    lanes: &HashMap<String, TaskStatus>,
) -> Result<Vec<Entry>, CoreError> {
    let mut statement = connection.prepare(
        "SELECT c.task_id, c.at, c.field, c.old_raw FROM task_change c JOIN task t ON t.id = c.task_id
          WHERE t.project_id = ?1 AND c.field IN ('cycle', 'status') AND c.outcome IN ('', 'applied')
          ORDER BY c.at, c.seq",
    )?;
    let rows = statement.query_map([project_id], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?, row.get::<_, String>(2)?, row.get::<_, String>(3)?))
    })?;
    let mut entries = Vec::new();
    for row in rows {
        let (task_id, at, field, old_raw) = row?;
        let raw: Option<Value> = serde_json::from_str(&old_raw).ok();
        let before = match (field.as_str(), raw) {
            ("cycle", Some(Value::String(id))) => Some(Before::Cycle(Some(id))),
            ("cycle", Some(Value::Null)) => Some(Before::Cycle(None)),
            ("status", Some(Value::String(lane))) => {
                lanes.get(&lane).map(|status| Before::Done(*status == TaskStatus::Done))
            }
            _ => None,
        };
        entries.push(Entry { task_id, at, before });
    }
    Ok(entries)
}

/// Tasks finished per day over the project's last completed sprints, counting what stayed in each.
fn pace(connection: &Connection, cycle: &Cycle, tasks: &[TaskItem]) -> Result<Option<f64>, CoreError> {
    let mut finished: Vec<Cycle> = db::cycles(connection, Some(&cycle.project_id))?
        .into_iter()
        .filter(|other| other.id != cycle.id && other.completed_at.is_some())
        .collect();
    finished.sort_by_key(|other| std::cmp::Reverse(other.completed_at));
    let rates: Vec<f64> = finished
        .iter()
        .take(HISTORY_SPRINTS)
        .filter_map(|other| {
            let days = day_number(&other.end_date).ok()? - day_number(&other.start_date).ok()? + 1;
            let done = tasks
                .iter()
                .filter(|task| task.cycle_id.as_deref() == Some(other.id.as_str()) && task.status == TaskStatus::Done)
                .count();
            (days > 0).then_some(done as f64 / days as f64)
        })
        .collect();
    Ok((!rates.is_empty()).then(|| rates.iter().sum::<f64>() / rates.len() as f64))
}

fn suggest(
    connection: &Connection,
    cycle: &Cycle,
    key: &str,
    tasks: &[TaskItem],
    shortfall: u32,
    share_left: f64,
) -> Result<Vec<SprintSuggestion>, CoreError> {
    let open: Vec<&TaskItem> = tasks
        .iter()
        .filter(|task| task.cycle_id.as_deref() == Some(cycle.id.as_str()) && task.status != TaskStatus::Done)
        .collect();
    let open_ids: HashSet<&str> = open.iter().map(|task| task.id.as_str()).collect();
    let by_id: HashMap<&str, &TaskItem> = tasks.iter().map(|task| (task.id.as_str(), task)).collect();
    let task_key = |task: &TaskItem| format!("{key}-{}", task.number);
    let lane_order: HashMap<String, i64> =
        db::lanes(connection, &cycle.project_id)?.into_iter().map(|lane| (lane.id, lane.sort_order)).collect();
    // (blocker, blocked) between unfinished tasks of this project.
    let links: Vec<(String, String)> = {
        let mut statement = connection.prepare(
            "SELECT l.source_item, l.target_item FROM item_link l JOIN task b ON b.id = l.source_item
              JOIN task t ON t.id = l.target_item
              WHERE l.kind = 'blocks' AND b.status != 'done' AND b.archived_at IS NULL
                AND t.status != 'done' AND t.archived_at IS NULL AND t.project_id = ?1",
        )?;
        let rows = statement.query_map([&cycle.project_id], |row| Ok((row.get(0)?, row.get(1)?)))?;
        rows.collect::<Result<_, _>>()?
    };
    let blocks_sprint_work = |id: &str| links.iter().any(|(from, to)| from == id && open_ids.contains(to.as_str()));
    let unstarted = |task: &TaskItem| matches!(task.status, TaskStatus::Backlog | TaskStatus::Todo);
    let due_in_sprint = |task: &TaskItem| task.due_date.as_deref().is_some_and(|due| due <= cycle.end_date.as_str());
    let mut out = Vec::new();
    let mut push = |kind, task: &TaskItem, reason: String| {
        out.push(SprintSuggestion {
            kind,
            task_id: task.id.clone(),
            task_key: task_key(task),
            title: task.title.clone(),
            reason,
        })
    };

    // Lowest value first: priority, then work due after the sprint (or never) before work due in it,
    // then whatever sits last on the board. High and urgent work is never offered to move.
    let important = |task: &TaskItem| matches!(task.priority, Priority::High | Priority::Urgent);
    let mut movable: Vec<&TaskItem> = open
        .iter()
        .copied()
        .filter(|task| unstarted(task) && !important(task) && task.agent.is_empty() && !blocks_sprint_work(&task.id))
        .collect();
    movable.sort_by_key(|task| {
        let lane = lane_order.get(&task.lane_id).copied().unwrap_or_default();
        (rank(task.priority), due_in_sprint(task), std::cmp::Reverse((lane, task.sort_order)))
    });
    movable.truncate(shortfall as usize);
    let moving: HashSet<&str> = movable.iter().map(|task| task.id.as_str()).collect();
    for task in &movable {
        let due = match task.due_date.as_deref() {
            None => "no due date".to_string(),
            Some(due) if !due_in_sprint(task) => format!("due {due}, after the sprint"),
            Some(due) => format!("due {due}"),
        };
        push(SuggestionKind::Move, task, format!("Not started, {} priority, {due}", priority_word(task.priority)));
    }

    for task in &open {
        let blockers: Vec<String> = links
            .iter()
            .filter(|(_, to)| to == &task.id)
            .filter_map(|(from, _)| by_id.get(from.as_str()).map(|blocker| task_key(blocker)))
            .collect();
        if !blockers.is_empty() {
            push(SuggestionKind::Unblock, task, format!("Waiting on {}", blockers.join(", ")));
        }
    }

    if share_left < LATE_START_SHARE {
        for task in open.iter().filter(|task| unstarted(task)) {
            if important(task) {
                let reason = format!("{} priority and not started", capitalized(priority_word(task.priority)));
                push(SuggestionKind::StartNow, task, reason);
            }
        }
    }

    for task in open.iter().filter(|task| due_in_sprint(task) && !moving.contains(task.id.as_str())) {
        let due = task.due_date.clone().unwrap_or_default();
        push(SuggestionKind::AtRisk, task, format!("Due {due}; the forecast misses {shortfall} of this sprint's work"));
    }
    Ok(out)
}

fn summary(
    status: ScheduleStatus,
    done: u32,
    expected: f64,
    remaining: u32,
    finish: &Option<String>,
    shortfall: u32,
    suggestions: &[SprintSuggestion],
) -> String {
    let gap = (expected - f64::from(done)).abs().round() as u32;
    let mut parts = vec![match status {
        ScheduleStatus::NotStarted => "Not started".to_string(),
        ScheduleStatus::Behind => format!("Behind by {gap}"),
        ScheduleStatus::OnTrack => "On track".to_string(),
        ScheduleStatus::Ahead => format!("Ahead by {gap}"),
        ScheduleStatus::Overdue => format!("Overdue with {remaining} open"),
        ScheduleStatus::Completed => format!("Completed with {done} done"),
    }];
    if matches!(status, ScheduleStatus::Behind | ScheduleStatus::OnTrack | ScheduleStatus::Ahead) {
        match finish {
            _ if remaining == 0 => parts.push("all done".into()),
            Some(day) => parts.push(format!("projected to finish {day}")),
            None => {}
        }
    }
    if shortfall > 0 && status != ScheduleStatus::Overdue {
        parts.push(format!("{shortfall} short at the end"));
    }
    let moves = suggestions.iter().filter(|s| s.kind == SuggestionKind::Move).count();
    if moves > 0 {
        parts.push(format!("{moves} to move"));
    }
    parts.join(" · ")
}

fn rank(priority: Priority) -> u8 {
    match priority {
        Priority::NoPriority => 0,
        Priority::Low => 1,
        Priority::Medium => 2,
        Priority::High => 3,
        Priority::Urgent => 4,
    }
}

fn priority_word(priority: Priority) -> &'static str {
    match priority {
        Priority::NoPriority => "no",
        Priority::Low => "low",
        Priority::Medium => "medium",
        Priority::High => "high",
        Priority::Urgent => "urgent",
    }
}

fn capitalized(word: &str) -> String {
    let mut chars = word.chars();
    chars.next().map(|first| first.to_uppercase().chain(chars).collect()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Lane, LinkKind, Project};
    use crate::store::IN_MEMORY;
    use serde_json::json;
    use std::sync::Arc;

    fn sprint_store() -> (Arc<ProjectStore>, Project, Lane, Lane) {
        let store = ProjectStore::open(IN_MEMORY.into()).unwrap();
        let project = store.create_project("VolleyFirst".into()).unwrap();
        let lanes = store.lanes(project.id.clone()).unwrap();
        let todo = lanes.iter().find(|lane| lane.status == TaskStatus::Todo).unwrap().clone();
        let done = lanes.iter().find(|lane| lane.status == TaskStatus::Done).unwrap().clone();
        (store, project, todo, done)
    }

    /// Noon of a date in ms: the same local day in any zone within twelve hours of UTC.
    fn noon(date: &str) -> i64 {
        day_number(date).unwrap() * 86_400_000 + 12 * 3_600_000
    }

    fn last_seq(store: &ProjectStore) -> i64 {
        store.connection().query_row("SELECT COALESCE(MAX(seq), 0) FROM task_change", [], |row| row.get(0)).unwrap()
    }

    /// Dates the History entries written after `seq` (and the tasks' creation) to a day.
    fn happened_on(store: &ProjectStore, seq: i64, date: &str) {
        store
            .connection()
            .execute("UPDATE task_change SET at = ?1 WHERE seq > ?2", rusqlite::params![noon(date), seq])
            .unwrap();
    }

    fn add(store: &ProjectStore, lane: &Lane, title: &str, cycle: &Cycle, on: &str) -> TaskItem {
        let seq = last_seq(store);
        let task = store.create_task(lane.id.clone(), title.into(), false).unwrap();
        let task = store.update_task(TaskItem { cycle_id: Some(cycle.id.clone()), ..task }).unwrap();
        store
            .connection()
            .execute("UPDATE task SET created_at = ?1 WHERE id = ?2", rusqlite::params![noon(on), task.id])
            .unwrap();
        happened_on(store, seq, on);
        task
    }

    fn finish(store: &ProjectStore, task: &TaskItem, done: &Lane, on: &str) {
        let seq = last_seq(store);
        store.move_task(task.id.clone(), done.id.clone(), 0).unwrap();
        happened_on(store, seq, on);
    }

    #[test]
    fn the_burnup_replays_history_and_a_slow_sprint_gets_suggestions() {
        let (store, project, todo, done) = sprint_store();
        let sprint = store
            .create_cycle(project.id.clone(), "Sprint 1".into(), "2027-01-04".into(), "2027-01-17".into())
            .unwrap();
        let mut tasks: Vec<TaskItem> =
            (0..10).map(|n| add(&store, &todo, &format!("Task {n}"), &sprint, "2027-01-03")).collect();
        tasks.push(add(&store, &todo, "Late addition", &sprint, "2027-01-09"));
        finish(&store, &tasks[0], &done, "2027-01-05");
        finish(&store, &tasks[1], &done, "2027-01-05");
        finish(&store, &tasks[2], &done, "2027-01-08");
        let urgent = store
            .update_task(TaskItem {
                priority: Priority::Urgent,
                due_date: Some("2027-01-12".into()),
                ..tasks[3].clone()
            })
            .unwrap();
        store.update_task(TaskItem { priority: Priority::High, ..tasks[4].clone() }).unwrap();
        store.create_item_link(tasks[5].id.clone(), LinkKind::Blocks, Some(tasks[6].id.clone()), None).unwrap();
        // A task outside the sprint never counts.
        store.create_task(todo.id.clone(), "Elsewhere".into(), false).unwrap();

        let report = store.cycle_report(sprint.id.clone(), "2027-01-10".into()).unwrap();
        let day = |date: &str| report.days.iter().find(|day| day.date == date).unwrap();
        assert_eq!(report.days.len(), 14);
        assert_eq!((day("2027-01-04").scope, day("2027-01-04").done), (Some(10), Some(0)));
        assert_eq!(day("2027-01-05").done, Some(2));
        assert_eq!((day("2027-01-08").scope, day("2027-01-08").done), (Some(10), Some(3)));
        assert_eq!(day("2027-01-09").scope, Some(11), "added work raises the scope line");
        assert_eq!((day("2027-01-11").scope, day("2027-01-11").done), (None, None), "the future is empty");
        assert!((day("2027-01-17").ideal - 11.0).abs() < 1e-9);

        assert_eq!((report.scope, report.done, report.days_elapsed, report.days_left), (11, 3, 7, 7));
        assert!((report.expected - 5.5).abs() < 1e-9);
        assert_eq!(report.status, ScheduleStatus::Behind);
        let velocity = report.velocity.unwrap();
        assert!((velocity - 3.0 / 7.0).abs() < 1e-9, "{velocity}");
        assert_eq!(report.shortfall, 5, "3 done + 3.4 more at this pace leaves 5 of 11");
        assert_eq!(report.projected_finish.as_deref(), Some("2027-01-28"));
        assert_eq!(report.summary, "Behind by 3 · projected to finish 2027-01-28 · 5 short at the end · 5 to move");

        let of = |kind: SuggestionKind| -> Vec<String> {
            report.suggestions.iter().filter(|s| s.kind == kind).map(|s| s.title.clone()).collect()
        };
        // The five without priority go; the urgent, the high, and the blocker stay.
        assert_eq!(of(SuggestionKind::Move), ["Late addition", "Task 9", "Task 8", "Task 7", "Task 6"]);
        assert_eq!(of(SuggestionKind::Unblock), ["Task 6"]);
        assert_eq!(of(SuggestionKind::AtRisk), ["Task 3"]);
        assert!(of(SuggestionKind::StartNow).is_empty(), "half the sprint is left");
        let unblock = report.suggestions.iter().find(|s| s.kind == SuggestionKind::Unblock).unwrap();
        assert_eq!(unblock.reason, format!("Waiting on {}-6", project.key));

        // Late in the sprint, unstarted high and urgent work is flagged too.
        let late = store.cycle_report(sprint.id.clone(), "2027-01-15".into()).unwrap();
        let start_now: Vec<&str> =
            late.suggestions.iter().filter(|s| s.kind == SuggestionKind::StartNow).map(|s| s.title.as_str()).collect();
        assert_eq!(start_now, ["Task 3", "Task 4"]);
        assert_eq!(urgent.priority, Priority::Urgent);

        // The command gives the same, with names people read.
        let answer =
            crate::agent::call(&store, "cycle_report", &json!({ "project": project.key, "today": "2027-01-10" }))
                .unwrap();
        assert_eq!(
            (&answer["name"], &answer["status"], &answer["remaining"]),
            (&json!("Sprint 1"), &json!("behind"), &json!(8))
        );
        assert_eq!(answer["burnup"].as_array().unwrap().len(), 14);
        assert_eq!(answer["suggestions"][0]["task"], format!("{}-11", project.key));
        assert_eq!(answer["velocity"], json!(0.43));
    }

    #[test]
    fn past_sprints_set_the_pace_and_a_completed_one_keeps_its_scope() {
        let (store, project, todo, done) = sprint_store();
        let first = store
            .create_cycle(project.id.clone(), "Sprint 1".into(), "2026-12-14".into(), "2026-12-27".into())
            .unwrap();
        let second = store
            .create_cycle(project.id.clone(), "Sprint 2".into(), "2026-12-28".into(), "2027-01-10".into())
            .unwrap();
        for n in 0..7 {
            let task = add(&store, &todo, &format!("Done {n}"), &first, "2026-12-13");
            finish(&store, &task, &done, "2026-12-20");
        }
        add(&store, &todo, "Carried", &first, "2026-12-13");
        let seq = last_seq(&store);
        store.complete_cycle(first.id.clone(), crate::sprint::CycleCarry::Next, "2026-12-27".into()).unwrap();
        happened_on(&store, seq, "2026-12-27");
        store
            .connection()
            .execute(
                "UPDATE cycle SET completed_at = ?1 WHERE id = ?2",
                rusqlite::params![noon("2026-12-27"), first.id],
            )
            .unwrap();
        let rest: Vec<TaskItem> =
            (0..9).map(|n| add(&store, &todo, &format!("Next {n}"), &second, "2026-12-27")).collect();
        finish(&store, &rest[0], &done, "2026-12-30");

        let past = store.cycle_report(first.id.clone(), "2027-01-01".into()).unwrap();
        assert_eq!(
            (past.status, past.scope, past.done),
            (ScheduleStatus::Completed, 8, 7),
            "counted just before completing"
        );
        assert_eq!((past.velocity, past.shortfall, past.suggestions.len()), (None, 0, 0));
        assert_eq!(past.summary, "Completed with 7 done");

        // Five days in: half a task a day before, a fifth now, weighted by the share gone.
        let now = store.cycle_report(second.id.clone(), "2027-01-01".into()).unwrap();
        assert_eq!((now.scope, now.done, now.days_elapsed), (10, 1, 5));
        let expected = 0.5 * (9.0 / 14.0) + 0.2 * (5.0 / 14.0);
        assert!((now.velocity.unwrap() - expected).abs() < 1e-9, "{:?}", now.velocity);

        // Before it starts there is nothing to judge; after its end it is overdue with all of it short.
        let early = store.cycle_report(second.id.clone(), "2026-12-26".into()).unwrap();
        assert_eq!((early.status, early.velocity, early.days_elapsed), (ScheduleStatus::NotStarted, None, 0));
        let late = store.cycle_report(second.id.clone(), "2027-01-12".into()).unwrap();
        assert_eq!((late.status, late.shortfall), (ScheduleStatus::Overdue, 9));
        assert_eq!(late.summary, "Overdue with 9 open · 9 to move");
        assert_eq!(late.days.len(), 16, "the days past the end still show");
    }
}
