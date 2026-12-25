//! Sprints, which the store calls cycles: their state, default dates, starting, completing, and
//! carrying unfinished work into the next one.
//!
//! Kept in its own module, apart from upstream's store, so the fork's sprint work stays separable. A
//! cycle's state follows its dates (planned before the start, active through the end, overdue after),
//! except that completing it is explicit and recorded in `completed_at`.

use rusqlite::Connection;
use serde::{Deserialize, Serialize};

use crate::db;
use crate::error::CoreError;
use crate::model::{Cycle, TaskItem, TaskStatus, required_text, validate_cycle_dates, validate_date};
use crate::store::{ProjectStore, write_task_edit};

/// How long a new sprint runs by default, in days: two weeks, Monday to Sunday.
pub const DEFAULT_SPRINT_DAYS: i64 = 14;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, uniffi::Enum)]
#[serde(rename_all = "snake_case")]
pub enum CycleState {
    /// It starts after today.
    Planned,
    /// Today is between its start and end dates.
    Active,
    /// Its end date has passed and nobody completed it.
    Overdue,
    /// Completed (`completed_at`), whatever its dates.
    Completed,
}

impl CycleState {
    pub fn as_str(self) -> &'static str {
        match self {
            CycleState::Planned => "planned",
            CycleState::Active => "active",
            CycleState::Overdue => "overdue",
            CycleState::Completed => "completed",
        }
    }
}

/// What a new sprint would be called and when it would run, for the CLI's defaults and the app's form.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, uniffi::Record)]
pub struct CycleDraft {
    pub name: String,
    pub start_date: String,
    pub end_date: String,
}

/// Where a sprint's unfinished work goes.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum CycleCarry {
    /// The next planned sprint; one is made with the default dates if there is none.
    Next,
    /// This sprint of the same project.
    Cycle { id: String },
    /// Out of every sprint. The tasks stay in their lanes.
    Backlog,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, uniffi::Record)]
pub struct CycleCompletion {
    pub completed: Cycle,
    /// The sprint the unfinished tasks went to, if any.
    pub target: Option<Cycle>,
    /// How many unfinished tasks moved.
    pub moved: u32,
}

#[uniffi::export]
impl ProjectStore {
    /// Today in this computer's time zone, `YYYY-MM-DD`: the day sprint states are judged by.
    pub fn local_today(&self) -> String {
        local_today()
    }

    pub fn cycle_state(&self, cycle: Cycle, today: String) -> CycleState {
        state(&cycle, &today)
    }

    /// The sprint to show first: the active one, else the overdue one that ended last, else the next
    /// planned one.
    pub fn current_cycle(&self, project_id: String, today: String) -> Result<Option<Cycle>, CoreError> {
        validate_date(&today)?;
        Ok(current(&db::cycles(&self.connection(), Some(&project_id))?, &today).cloned())
    }

    /// The first planned sprint after this one: where Complete Sprint sends unfinished work by default.
    pub fn next_cycle(&self, id: String, today: String) -> Result<Option<Cycle>, CoreError> {
        validate_date(&today)?;
        let connection = self.connection();
        let cycle = db::cycle(&connection, &id)?;
        Ok(next_after(&db::cycles(&connection, Some(&cycle.project_id))?, Some(&cycle), &today).cloned())
    }

    /// The name and dates a new sprint gets unless told otherwise: "Sprint N", two weeks, starting on
    /// the Monday on or after today, or the day after the last sprint ends if that is later.
    pub fn suggest_cycle(&self, project_id: String, today: String) -> Result<CycleDraft, CoreError> {
        validate_date(&today)?;
        suggest(&db::cycles(&self.connection(), Some(&project_id))?, &today)
    }

    /// Starts a planned sprint today: its start date moves to today, its end date stays. A running
    /// sprint is returned as it is. Refused for a completed or overdue sprint, and while another
    /// sprint of the project is running.
    pub fn start_cycle(&self, id: String, today: String) -> Result<Cycle, CoreError> {
        validate_date(&today)?;
        let mut handle = self.connection();
        let transaction = db::write(&mut handle)?;
        let cycle = db::cycle(&transaction, &id)?;
        match state(&cycle, &today) {
            CycleState::Active => return Ok(cycle),
            CycleState::Completed => {
                return Err(CoreError::invalid(format!("{} is completed. Reopen it to work in it again.", cycle.name)));
            }
            CycleState::Overdue => {
                return Err(CoreError::invalid(format!(
                    "{} ended on {}. Move its end date to start it again.",
                    cycle.name, cycle.end_date
                )));
            }
            CycleState::Planned => {}
        }
        let others = db::cycles(&transaction, Some(&cycle.project_id))?;
        if let Some(running) =
            others.iter().find(|other| other.id != cycle.id && state(other, &today) == CycleState::Active)
        {
            return Err(CoreError::invalid(format!(
                "{} is running until {}. Complete it first.",
                running.name, running.end_date
            )));
        }
        let started = Cycle { start_date: today, ..cycle };
        db::upsert_cycle(&transaction, &started)?;
        transaction.commit()?;
        Ok(started)
    }

    /// Completes a sprint now and moves its unfinished tasks (not done, not archived) as `carry` says.
    /// Each moved task records the change in its History.
    pub fn complete_cycle(&self, id: String, carry: CycleCarry, today: String) -> Result<CycleCompletion, CoreError> {
        validate_date(&today)?;
        let actor = self.current_actor();
        let mut handle = self.connection();
        let transaction = db::write(&mut handle)?;
        let cycle = db::cycle(&transaction, &id)?;
        if cycle.completed_at.is_some() {
            return Err(CoreError::invalid(format!("{} is already completed.", cycle.name)));
        }
        let unfinished = unfinished_tasks(&transaction, &cycle)?;
        let target = match carry {
            CycleCarry::Backlog => None,
            CycleCarry::Cycle { id } => Some(carry_target(&transaction, &cycle, &id)?),
            CycleCarry::Next => {
                let cycles = db::cycles(&transaction, Some(&cycle.project_id))?;
                match next_after(&cycles, Some(&cycle), &today) {
                    Some(next) => Some(next.clone()),
                    None if unfinished.is_empty() => None,
                    None => {
                        let draft = suggest(&cycles, &today)?;
                        Some(insert_cycle(&transaction, &cycle.project_id, draft)?)
                    }
                }
            }
        };
        let to = target.as_ref().map(|target| target.id.clone());
        let moved = move_tasks(&transaction, &unfinished, &to, &actor)?;
        let completed = Cycle { completed_at: Some(db::now_millis()), ..cycle };
        db::upsert_cycle(&transaction, &completed)?;
        transaction.commit()?;
        Ok(CycleCompletion { completed, target, moved })
    }

    /// Takes back a completion: the sprint follows its dates again. Its tasks stay where they went.
    pub fn reopen_cycle(&self, id: String) -> Result<Cycle, CoreError> {
        let mut handle = self.connection();
        let transaction = db::write(&mut handle)?;
        let cycle = db::cycle(&transaction, &id)?;
        if cycle.completed_at.is_none() {
            return Ok(cycle);
        }
        let reopened = Cycle { completed_at: None, ..cycle };
        db::upsert_cycle(&transaction, &reopened)?;
        transaction.commit()?;
        Ok(reopened)
    }

    /// Moves a sprint's unfinished tasks into sprint `to_id` (same project), or out of every sprint
    /// when `to_id` is `None`, without completing it. Returns how many moved.
    pub fn carry_unfinished(&self, from_id: String, to_id: Option<String>) -> Result<u32, CoreError> {
        let actor = self.current_actor();
        let mut handle = self.connection();
        let transaction = db::write(&mut handle)?;
        let from = db::cycle(&transaction, &from_id)?;
        let to = match to_id {
            Some(id) => Some(carry_target(&transaction, &from, &id)?.id),
            None => None,
        };
        let moved = move_tasks(&transaction, &unfinished_tasks(&transaction, &from)?, &to, &actor)?;
        transaction.commit()?;
        Ok(moved)
    }
}

/// A new cycle with checked name and dates, at the end of the project's order.
pub(crate) fn insert_cycle(connection: &Connection, project_id: &str, draft: CycleDraft) -> Result<Cycle, CoreError> {
    let name = required_text(&draft.name, "Cycle name")?;
    validate_cycle_dates(&draft.start_date, &draft.end_date)?;
    if !db::project_exists(connection, project_id)? {
        return Err(CoreError::not_found(project_id));
    }
    check_free_name(connection, project_id, "", &name)?;
    let cycle = Cycle {
        id: db::new_id(),
        sort_order: db::next_order(connection, "cycle", project_id)?,
        project_id: project_id.to_string(),
        name,
        start_date: draft.start_date,
        end_date: draft.end_date,
        goal: String::new(),
        completed_at: None,
    };
    db::upsert_cycle(connection, &cycle)?;
    Ok(cycle)
}

/// Sprint names are unique in a project, ignoring case, so `--cycle "Sprint 2"` names one sprint.
pub(crate) fn check_free_name(
    connection: &Connection,
    project_id: &str,
    id: &str,
    name: &str,
) -> Result<(), CoreError> {
    let taken = db::cycles(connection, Some(project_id))?
        .into_iter()
        .any(|cycle| cycle.id != id && cycle.name.eq_ignore_ascii_case(name.trim()));
    if taken {
        return Err(CoreError::invalid(format!("Sprint '{}' already exists in this project.", name.trim())));
    }
    Ok(())
}

fn carry_target(connection: &Connection, from: &Cycle, id: &str) -> Result<Cycle, CoreError> {
    let target = db::cycle(connection, id)?;
    if target.project_id != from.project_id {
        return Err(CoreError::invalid("Tasks can only move to a sprint of their own project."));
    }
    if target.id == from.id {
        return Err(CoreError::invalid(format!("The tasks are already in {}.", from.name)));
    }
    if target.completed_at.is_some() {
        return Err(CoreError::invalid(format!("{} is completed. Pick a sprint that isn't.", target.name)));
    }
    Ok(target)
}

fn unfinished_tasks(connection: &Connection, cycle: &Cycle) -> Result<Vec<TaskItem>, CoreError> {
    Ok(db::tasks_in_project(connection, &cycle.project_id)?
        .into_iter()
        .filter(|task| task.cycle_id.as_deref() == Some(cycle.id.as_str()) && task.status != TaskStatus::Done)
        .filter(|task| task.archived_at.is_none())
        .collect())
}

fn move_tasks(connection: &Connection, tasks: &[TaskItem], to: &Option<String>, actor: &str) -> Result<u32, CoreError> {
    for task in tasks {
        write_task_edit(connection, task, TaskItem { cycle_id: to.clone(), ..task.clone() }, false, actor)?;
    }
    Ok(tasks.len() as u32)
}

pub(crate) fn state(cycle: &Cycle, today: &str) -> CycleState {
    if cycle.completed_at.is_some() {
        CycleState::Completed
    } else if today < cycle.start_date.as_str() {
        CycleState::Planned
    } else if today <= cycle.end_date.as_str() {
        CycleState::Active
    } else {
        CycleState::Overdue
    }
}

/// See `ProjectStore::current_cycle`.
pub(crate) fn current<'a>(cycles: &'a [Cycle], today: &str) -> Option<&'a Cycle> {
    let in_state = |wanted: CycleState| cycles.iter().filter(move |cycle| state(cycle, today) == wanted);
    in_state(CycleState::Active)
        .min_by(|a, b| a.start_date.cmp(&b.start_date))
        .or_else(|| in_state(CycleState::Overdue).max_by(|a, b| a.end_date.cmp(&b.end_date)))
        .or_else(|| in_state(CycleState::Planned).min_by(|a, b| a.start_date.cmp(&b.start_date)))
}

/// The first planned sprint that starts after `after` does (after today when there's no `after`).
pub(crate) fn next_after<'a>(cycles: &'a [Cycle], after: Option<&Cycle>, today: &str) -> Option<&'a Cycle> {
    let from = after.map(|cycle| cycle.start_date.as_str()).unwrap_or(today);
    cycles
        .iter()
        .filter(|cycle| cycle.completed_at.is_none() && after.is_none_or(|after| after.id != cycle.id))
        .filter(|cycle| cycle.start_date.as_str() > from && cycle.start_date.as_str() > today)
        .min_by(|a, b| a.start_date.cmp(&b.start_date))
}

/// See `ProjectStore::suggest_cycle`.
pub(crate) fn suggest(cycles: &[Cycle], today: &str) -> Result<CycleDraft, CoreError> {
    let today_number = day_number(today)?;
    let monday = today_number + (1 - weekday(today_number)).rem_euclid(7);
    let after_last = cycles.iter().filter_map(|cycle| day_number(&cycle.end_date).ok()).max().map(|end| end + 1);
    let start = after_last.map_or(monday, |after| after.max(monday));
    let taken = |name: &str| cycles.iter().any(|cycle| cycle.name.eq_ignore_ascii_case(name));
    let name = (cycles.len() + 1..).map(|n| format!("Sprint {n}")).find(|name| !taken(name)).unwrap_or_default();
    Ok(CycleDraft { name, start_date: date_text(start), end_date: date_text(start + DEFAULT_SPRINT_DAYS - 1) })
}

/// Days since 1970-01-01 of a `YYYY-MM-DD` date.
pub(crate) fn day_number(date: &str) -> Result<i64, CoreError> {
    validate_date(date)?;
    let year: i64 = date[0..4].parse().unwrap_or_default();
    let month: i64 = date[5..7].parse().unwrap_or_default();
    let day: i64 = date[8..10].parse().unwrap_or_default();
    // Howard Hinnant's days-from-civil.
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let yoe = year.rem_euclid(400);
    let doy = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Ok(era * 146_097 + doe - 719_468)
}

/// The `YYYY-MM-DD` date of a day number.
pub(crate) fn date_text(days: i64) -> String {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

/// 0 for Sunday through 6 for Saturday.
fn weekday(days: i64) -> i64 {
    (days + 4).rem_euclid(7)
}

pub(crate) fn local_today() -> String {
    date_text(local_day(db::now_millis()))
}

/// The local day number of a moment in ms.
pub(crate) fn local_day(at: i64) -> i64 {
    let seconds = at.div_euclid(1000);
    let utc_days = seconds.div_euclid(86_400);
    let local = crate::connector::schedule::local_fields(seconds);
    // The local day is at most one off the UTC day; step to whichever neighbour has its month and day.
    [utc_days, utc_days - 1, utc_days + 1]
        .into_iter()
        .find(|days| {
            let date = date_text(*days);
            date[5..7].parse() == Ok(local.month) && date[8..10].parse() == Ok(local.day)
        })
        .unwrap_or(utc_days)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cycle(name: &str, start: &str, end: &str) -> Cycle {
        Cycle {
            id: name.into(),
            project_id: "p".into(),
            name: name.into(),
            start_date: start.into(),
            end_date: end.into(),
            sort_order: 0,
            goal: String::new(),
            completed_at: None,
        }
    }

    #[test]
    fn dates_round_trip_and_know_their_weekday() {
        for date in ["1970-01-01", "2000-02-29", "2026-12-24", "2027-01-04", "2100-03-01"] {
            assert_eq!(date_text(day_number(date).unwrap()), date);
        }
        assert_eq!(day_number("1970-01-02").unwrap(), 1);
        assert_eq!(weekday(day_number("2026-12-28").unwrap()), 1, "2026-12-28 is a Monday");
        assert!(day_number("2026-02-30").is_err());
        let today = local_today();
        assert!(validate_date(&today).is_ok(), "{today}");
    }

    #[test]
    fn state_follows_the_dates_until_completed() {
        let sprint = cycle("S", "2026-12-14", "2026-12-27");
        assert_eq!(state(&sprint, "2026-12-13"), CycleState::Planned);
        assert_eq!(state(&sprint, "2026-12-14"), CycleState::Active);
        assert_eq!(state(&sprint, "2026-12-27"), CycleState::Active);
        assert_eq!(state(&sprint, "2026-12-28"), CycleState::Overdue);
        let done = Cycle { completed_at: Some(1), ..sprint };
        assert_eq!(state(&done, "2026-12-20"), CycleState::Completed);
    }

    #[test]
    fn suggestions_run_two_weeks_from_a_monday_after_the_last_sprint() {
        // Thursday 2026-12-24 with no sprints: the next Monday.
        let first = suggest(&[], "2026-12-24").unwrap();
        assert_eq!(
            first,
            CycleDraft { name: "Sprint 1".into(), start_date: "2026-12-28".into(), end_date: "2027-01-10".into() }
        );
        // A Monday is its own Monday.
        assert_eq!(suggest(&[], "2026-12-28").unwrap().start_date, "2026-12-28");
        // After a sprint that runs past next Monday, the day after it ends.
        let running = [cycle("Sprint 1", "2026-12-14", "2027-01-03")];
        let second = suggest(&running, "2026-12-24").unwrap();
        assert_eq!(
            (second.name.as_str(), second.start_date.as_str(), second.end_date.as_str()),
            ("Sprint 2", "2027-01-04", "2027-01-17")
        );
        // A taken name is skipped.
        let named = [cycle("sprint 2", "2026-01-05", "2026-01-18")];
        assert_eq!(suggest(&named, "2026-12-24").unwrap().name, "Sprint 3");
    }

    use crate::model::{Lane, Project};
    use crate::store::IN_MEMORY;
    use std::sync::Arc;

    fn sprint_store() -> (Arc<ProjectStore>, Project, Lane, Lane) {
        let store = ProjectStore::open(IN_MEMORY.into()).unwrap();
        let project = store.create_project("VolleyFirst".into()).unwrap();
        let lanes = store.lanes(project.id.clone()).unwrap();
        let todo = lanes.iter().find(|lane| lane.status == TaskStatus::Todo).unwrap().clone();
        let done = lanes.iter().find(|lane| lane.status == TaskStatus::Done).unwrap().clone();
        (store, project, todo, done)
    }

    fn task_in(store: &ProjectStore, lane: &Lane, title: &str, cycle: &Cycle) -> TaskItem {
        let task = store.create_task(lane.id.clone(), title.into(), false).unwrap();
        store.update_task(TaskItem { cycle_id: Some(cycle.id.clone()), ..task }).unwrap()
    }

    #[test]
    fn a_planned_sprint_starts_today_and_only_one_runs_at_a_time() {
        let (store, project, _, _) = sprint_store();
        let one = store
            .create_cycle(project.id.clone(), "Sprint 1".into(), "2026-12-28".into(), "2027-01-10".into())
            .unwrap();
        let two = store
            .create_cycle(project.id.clone(), "Sprint 2".into(), "2027-01-11".into(), "2027-01-24".into())
            .unwrap();

        let started = store.start_cycle(one.id.clone(), "2026-12-24".into()).unwrap();
        assert_eq!((started.start_date.as_str(), started.end_date.as_str()), ("2026-12-24", "2027-01-10"));
        assert_eq!(store.start_cycle(one.id.clone(), "2026-12-25".into()).unwrap(), started, "running: unchanged");
        let refused = store.start_cycle(two.id.clone(), "2026-12-25".into()).unwrap_err();
        assert!(refused.to_string().contains("Sprint 1 is running"), "{refused}");
        let late = store.start_cycle(one.id.clone(), "2027-01-11".into()).unwrap_err();
        assert!(late.to_string().contains("ended on 2027-01-10"), "{late}");
        assert_eq!(store.current_cycle(project.id.clone(), "2026-12-25".into()).unwrap(), Some(started));
    }

    #[test]
    fn completing_carries_unfinished_work_and_records_it() {
        let (store, project, todo, done_lane) = sprint_store();
        let one = store
            .create_cycle(project.id.clone(), "Sprint 1".into(), "2026-12-14".into(), "2026-12-27".into())
            .unwrap();
        let clash = store.create_cycle(project.id.clone(), "sprint 1".into(), "2027-01-11".into(), "2027-01-24".into());
        assert!(clash.unwrap_err().to_string().contains("already exists"));
        let open = task_in(&store, &todo, "Serve drills", &one);
        let finished = task_in(&store, &todo, "Court booking", &one);
        store.move_task(finished.id.clone(), done_lane.id.clone(), 0).unwrap();
        let archived = task_in(&store, &todo, "Old idea", &one);
        store.archive_task(archived.id.clone()).unwrap();

        // No next sprint: one is made with the default dates.
        let completion = store.complete_cycle(one.id.clone(), CycleCarry::Next, "2026-12-27".into()).unwrap();
        assert!(completion.completed.completed_at.is_some());
        assert_eq!(completion.moved, 1);
        let next = completion.target.clone().unwrap();
        assert_eq!(
            (next.name.as_str(), next.start_date.as_str(), next.end_date.as_str()),
            ("Sprint 2", "2026-12-28", "2027-01-10")
        );
        assert_eq!(store.next_cycle(one.id.clone(), "2026-12-27".into()).unwrap(), Some(next.clone()));
        let renamed = store.update_cycle(Cycle { name: "SPRINT 1".into(), ..next.clone() });
        assert!(renamed.unwrap_err().to_string().contains("already exists"), "renames can't clash either");
        let tasks = store.tasks(project.id.clone()).unwrap();
        let cycle_of = |id: &str| tasks.iter().find(|task| task.id == id).unwrap().cycle_id.clone();
        assert_eq!(cycle_of(&open.id), Some(next.id.clone()));
        assert_eq!(cycle_of(&finished.id), Some(one.id.clone()), "done work stays in its sprint");
        let history = store.task_history(open.id.clone()).unwrap();
        let moved = history.iter().find(|change| change.field == "cycle" && change.new_value == "Sprint 2").unwrap();
        assert_eq!(moved.old_value, "Sprint 1");

        let again = store.complete_cycle(one.id.clone(), CycleCarry::Next, "2026-12-27".into()).unwrap_err();
        assert!(again.to_string().contains("already completed"), "{again}");
        assert_eq!(store.cycle_state(completion.completed.clone(), "2026-12-20".into()), CycleState::Completed);
        assert_eq!(store.reopen_cycle(one.id.clone()).unwrap().completed_at, None);

        // To the backlog: out of every sprint, same lane.
        let back = store.complete_cycle(next.id.clone(), CycleCarry::Backlog, "2027-01-10".into()).unwrap();
        assert_eq!((back.moved, back.target), (1, None));
        let task = store.tasks(project.id.clone()).unwrap().into_iter().find(|task| task.id == open.id).unwrap();
        assert_eq!((task.cycle_id, task.lane_id), (None, todo.id.clone()));
    }

    #[test]
    fn carrying_moves_only_within_the_project_to_an_open_sprint() {
        let (store, project, todo, _) = sprint_store();
        let other = store.create_project("Other".into()).unwrap();
        let one = store
            .create_cycle(project.id.clone(), "Sprint 1".into(), "2026-12-14".into(), "2026-12-27".into())
            .unwrap();
        let two = store
            .create_cycle(project.id.clone(), "Sprint 2".into(), "2026-12-28".into(), "2027-01-10".into())
            .unwrap();
        let foreign = store.create_cycle(other.id, "Theirs".into(), "2026-12-28".into(), "2027-01-10".into()).unwrap();
        task_in(&store, &todo, "A", &one);
        task_in(&store, &todo, "B", &one);

        assert!(store.carry_unfinished(one.id.clone(), Some(foreign.id)).is_err());
        assert!(store.carry_unfinished(one.id.clone(), Some(one.id.clone())).is_err());
        assert_eq!(store.carry_unfinished(one.id.clone(), Some(two.id.clone())).unwrap(), 2);
        assert_eq!(store.carry_unfinished(one.id.clone(), Some(two.id.clone())).unwrap(), 0);
        let done = store.complete_cycle(one.id.clone(), CycleCarry::Next, "2026-12-27".into()).unwrap();
        assert_eq!((done.moved, done.target), (0, Some(two.clone())), "the planned sprint, not a new one");
        assert!(store.carry_unfinished(two.id, Some(one.id)).is_err(), "completed sprints take no work");
    }

    #[test]
    fn search_finds_tasks_by_their_sprint() {
        let (store, project, todo, _) = sprint_store();
        let sprint =
            store.create_cycle(project.id.clone(), "Tryouts".into(), "2026-12-28".into(), "2027-01-10".into()).unwrap();
        let task = task_in(&store, &todo, "Book the gym", &sprint);
        store.create_task(todo.id.clone(), "Unrelated".into(), false).unwrap();
        let found = store.search("tryouts".into(), 10).unwrap().tasks;
        assert_eq!(found.iter().map(|task| task.id.clone()).collect::<Vec<_>>(), vec![task.id]);
    }

    #[test]
    fn goals_save_and_survive_export_and_reopening() {
        let path = std::env::temp_dir().join(format!("openboard-sprint-{}.sqlite", uuid::Uuid::new_v4()));
        let path = path.to_string_lossy().to_string();
        let store = ProjectStore::open(path.clone()).unwrap();
        let project = store.create_project("VolleyFirst".into()).unwrap();
        let sprint = store
            .create_cycle(project.id.clone(), "Sprint 1".into(), "2026-12-28".into(), "2027-01-10".into())
            .unwrap();
        let saved = store.update_cycle(Cycle { goal: "  Ship the beta  ".into(), ..sprint }).unwrap();
        assert_eq!(saved.goal, "Ship the beta");
        drop(store);

        // The schema version stays upstream's, and opening again adds nothing twice.
        let reopened = ProjectStore::open(path.clone()).unwrap();
        let version: i64 = reopened.connection().query_row("PRAGMA user_version", [], |row| row.get(0)).unwrap();
        assert_eq!(version as usize, db::MIGRATIONS.len());
        assert_eq!(reopened.cycles(project.id.clone()).unwrap(), vec![saved.clone()]);
        let export = reopened.export_json().unwrap();
        assert!(export.contains("Ship the beta"), "export carries the goal");
        drop(reopened);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn current_prefers_running_then_overdue_then_planned() {
        let old = cycle("Old", "2026-11-02", "2026-11-15");
        let late = cycle("Late", "2026-11-30", "2026-12-13");
        let now = cycle("Now", "2026-12-14", "2026-12-27");
        let later = cycle("Later", "2026-12-28", "2027-01-10");
        let all = [old.clone(), late.clone(), now.clone(), later.clone()];
        assert_eq!(current(&all, "2026-12-20").map(|c| c.name.as_str()), Some("Now"));
        assert_eq!(next_after(&all, Some(&now), "2026-12-20").map(|c| c.name.as_str()), Some("Later"));
        let without_now = [old, late, later.clone()];
        assert_eq!(current(&without_now, "2026-12-20").map(|c| c.name.as_str()), Some("Late"));
        assert_eq!(current(&[later], "2026-12-20").map(|c| c.name.as_str()), Some("Later"));
        assert_eq!(current(&[], "2026-12-20"), None);
    }
}
