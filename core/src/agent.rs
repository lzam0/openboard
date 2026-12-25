//! What agents use: the `openboard` command and its MCP server (`openboard mcp`) both call `call`
//! with a tool name and JSON arguments, and get JSON back. Everything goes through `ProjectStore`, so
//! agents follow the same rules as the app and every edit lands in the task's history.
//!
//! Agents name things the way people see them: projects by key (`WEB`), tasks by id (`WEB-12`), lanes
//! by name or status ("In Progress", "doing"), labels and modules by name.

use std::collections::HashSet;
use std::sync::Arc;

use serde_json::{Map, Value, json};

use crate::error::CoreError;
use crate::model::{
    AgentSession, Attachment, Cycle, ItemLink, Lane, LinkKind, Module, OutsideLink, Priority, Project, TaskItem,
    TaskKind, TaskLabel, TaskStatus, normalize_agent,
};
use crate::sprint::{self, CycleCarry};
use crate::store::ProjectStore;
use crate::transfer::ImportMode;

const AGENTS_MD: &str = include_str!("../../AGENTS.md");
/// Where the guide ends in `AGENTS.md`; what follows is for people and agents changing OpenBoard's code.
const GUIDE_END: &str = "<!-- The app's built-in guide";

/// The guide for agents, shown by `openboard help` and sent to MCP clients when they connect: the
/// first part of `AGENTS.md`, up to its marker line.
pub fn guide() -> &'static str {
    AGENTS_MD.split(GUIDE_END).next().unwrap_or(AGENTS_MD).trim_end()
}

/// One tool: its name, what it does, and its JSON Schema, for `tools/list`.
pub struct Tool {
    pub name: &'static str,
    pub description: &'static str,
    pub schema: fn() -> Value,
}

/// The tools MCP clients see. Deleting is left out on purpose: agents archive, which the user can undo
/// in the app. The command has `delete` with `--yes`.
pub const TOOLS: &[Tool] = &[
    Tool {
        name: "set_project_repository",
        description: "Link a project's local Git working tree. Empty path unlinks; resolved task commits remain intact. Paths are local and not exported.",
        schema: || json!({"type":"object", "properties":{"project":{"type":"string"}, "path":{"type":"string"}}, "required":["project","path"]}),
    },
    Tool {
        name: "list_projects",
        description: "List the projects with their keys (WEB in WEB-12), task counts, lanes, labels, and modules.",
        schema: || json!({ "type": "object", "properties": {} }),
    },
    Tool {
        name: "list_tasks",
        description: "List a project's work items, optionally only one status or lane, label, module, sprint, agent, or agent session. Done items are left out unless include_done is true or a sprint is named.",
        schema: || {
            json!({
                "type": "object",
                "properties": {
                    "project": { "type": "string", "description": "Project key, like WEB" },
                    "status": { "type": "string", "description": "Lane name or status: backlog, todo, doing, done" },
                    "label": { "type": "string" },
                    "module": { "type": "string" },
                    "cycle": { "type": "string", "description": "Only this sprint's items, done ones included: a name, current, or next" },
                    "agent": { "type": "string", "description": "Only items this agent holds or held last, like claude" },
                    "session": { "type": "string", "enum": ["working", "blocked", "idle"], "description": "Only items in this agent session (agent_session works too)" },
                    "include_done": { "type": "boolean" },
                    "archived": { "type": "boolean", "description": "List the archived work items instead" },
                    "blocked": { "type": "boolean", "description": "List only open items blocked by an unfinished item" }
                },
                "required": ["project"]
            })
        },
    },
    Tool {
        name: "next_task",
        description: "Return the top open work item in To Do, ordered by priority (urgent first), earliest due date, and board position. Pass project to limit to one project, or omit to pick across all projects.",
        schema: || {
            json!({
                "type": "object",
                "properties": {
                    "project": { "type": "string", "description": "Optional project key, like WEB" },
                    "label": { "type": "string" },
                    "module": { "type": "string" },
                    "cycle": { "type": "string", "description": "Only this sprint: a name, current, or next" }
                }
            })
        },
    },
    Tool {
        name: "get_task",
        description: "Get one work item by id (WEB-12), with its notes and its change history.",
        schema: || json!({ "type": "object", "properties": { "id": { "type": "string" } }, "required": ["id"] }),
    },
    Tool {
        name: "search_tasks",
        description: "Search work items in every project. Every word must match the title, notes, id, labels, module, or project.",
        schema: || {
            json!({
                "type": "object",
                "properties": { "query": { "type": "string" }, "limit": { "type": "integer" } },
                "required": ["query"]
            })
        },
    },
    Tool {
        name: "create_task",
        description: "Create a work item. Lands in the first To Do lane unless status names another lane.",
        schema: || {
            json!({
                "type": "object",
                "properties": {
                    "project": { "type": "string", "description": "Project key, like WEB" },
                    "title": { "type": "string" },
                    "notes": { "type": "string" },
                    "status": { "type": "string", "description": "Lane name or status: backlog, todo, doing, done" },
                    "priority": { "type": "string", "enum": ["none", "low", "medium", "high", "urgent"] },
                    "type": { "type": "string", "enum": ["task", "bug", "feature", "improvement"] },
                    "due": { "type": "string", "description": "YYYY-MM-DD" },
                    "commit_id": { "type": "string", "description": "Abbreviated/full hexadecimal Git object ID; empty clears" },
                    "labels": { "type": "array", "items": { "type": "string" } },
                    "module": { "type": "string" },
                    "cycle": { "type": "string", "description": "Sprint name, current, or next" },
                    "top": { "type": "boolean", "description": "Put it at the top of the lane" }
                },
                "required": ["project", "title"]
            })
        },
    },
    Tool {
        name: "create_tasks",
        description: "Create multiple work items in one project in a single call. Each entry accepts the same fields as create_task (title, notes, status, priority, type, due, labels, module, cycle, top).",
        schema: || {
            json!({
                "type": "object",
                "properties": {
                    "project": { "type": "string", "description": "Project key, like WEB" },
                    "tasks": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "title": { "type": "string" },
                                "notes": { "type": "string" },
                                "status": { "type": "string" },
                                "priority": { "type": "string", "enum": ["none", "low", "medium", "high", "urgent"] },
                                "type": { "type": "string", "enum": ["task", "bug", "feature", "improvement"] },
                                "due": { "type": "string" },
                                "labels": { "type": "array", "items": { "type": "string" } },
                                "module": { "type": "string" },
                                "cycle": { "type": "string" },
                                "top": { "type": "boolean" }
                            },
                            "required": ["title"]
                        }
                    }
                },
                "required": ["project", "tasks"]
            })
        },
    },
    Tool {
        name: "create_label",
        description: "Create a label in a project (default color: blue). Returns the label if created.",
        schema: || {
            json!({
                "type": "object",
                "properties": {
                    "project": { "type": "string", "description": "Project key, like WEB" },
                    "name": { "type": "string" },
                    "color": {
                        "type": "string",
                        "enum": ["indigo", "blue", "teal", "green", "yellow", "orange", "red", "pink", "purple", "gray"],
                        "description": "Palette color token (default: blue)"
                    }
                },
                "required": ["project", "name"]
            })
        },
    },
    Tool {
        name: "create_module",
        description: "Create a module in a project.",
        schema: || {
            json!({
                "type": "object",
                "properties": {
                    "project": { "type": "string", "description": "Project key, like WEB" },
                    "name": { "type": "string" },
                    "description": { "type": "string" }
                },
                "required": ["project", "name"]
            })
        },
    },
    Tool {
        name: "list_cycles",
        description: "List a project's sprints (cycles) with dates, state (planned, active, overdue, completed), goal, and task counts. Completed sprints are left out unless include_completed is true. `current` marks the one to work in.",
        schema: || {
            json!({
                "type": "object",
                "properties": {
                    "project": { "type": "string", "description": "Project key, like WEB" },
                    "include_completed": { "type": "boolean" }
                },
                "required": ["project"]
            })
        },
    },
    Tool {
        name: "create_cycle",
        description: "Create a sprint. Without a name it is Sprint N; without dates it runs two weeks from the Monday on or after today, or from the day after the last sprint ends. A start alone keeps the two weeks.",
        schema: || {
            json!({
                "type": "object",
                "properties": {
                    "project": { "type": "string", "description": "Project key, like WEB" },
                    "name": { "type": "string" },
                    "start": { "type": "string", "description": "YYYY-MM-DD" },
                    "end": { "type": "string", "description": "YYYY-MM-DD, on or after start" },
                    "goal": { "type": "string" }
                },
                "required": ["project"]
            })
        },
    },
    Tool {
        name: "update_cycle",
        description: "Rename a sprint or change its dates or goal. Only the fields given change.",
        schema: || {
            json!({
                "type": "object",
                "properties": {
                    "project": { "type": "string", "description": "Project key, like WEB" },
                    "cycle": { "type": "string", "description": "Sprint name, current, or next" },
                    "name": { "type": "string" },
                    "start": { "type": "string", "description": "YYYY-MM-DD" },
                    "end": { "type": "string", "description": "YYYY-MM-DD" },
                    "goal": { "type": "string" }
                },
                "required": ["project", "cycle"]
            })
        },
    },
    Tool {
        name: "start_cycle",
        description: "Start a planned sprint today (its start date moves to today). Without cycle, the next planned one. Refused while another sprint of the project is running.",
        schema: || {
            json!({
                "type": "object",
                "properties": {
                    "project": { "type": "string", "description": "Project key, like WEB" },
                    "cycle": { "type": "string", "description": "Sprint name or next" }
                },
                "required": ["project"]
            })
        },
    },
    Tool {
        name: "complete_cycle",
        description: "Complete a sprint (the current one unless cycle is given) and move its unfinished work: to the next planned sprint (default; one is made if there is none), a named sprint, or backlog (out of every sprint, same lane).",
        schema: || {
            json!({
                "type": "object",
                "properties": {
                    "project": { "type": "string", "description": "Project key, like WEB" },
                    "cycle": { "type": "string", "description": "Sprint name, or current" },
                    "to": { "type": "string", "description": "next, backlog, or a sprint name" }
                },
                "required": ["project"]
            })
        },
    },
    Tool {
        name: "carry_cycle",
        description: "Move a sprint's unfinished work items to another sprint (next, or a name) or out of every sprint (backlog), without completing it.",
        schema: || {
            json!({
                "type": "object",
                "properties": {
                    "project": { "type": "string", "description": "Project key, like WEB" },
                    "cycle": { "type": "string", "description": "The sprint to move work out of" },
                    "to": { "type": "string", "description": "next, backlog, or a sprint name" }
                },
                "required": ["project", "cycle", "to"]
            })
        },
    },
    Tool {
        name: "cycle_report",
        description: "How a sprint is going (the current one unless cycle is given): a burn-up by task count, status (not_started, behind, on_track, ahead, overdue, completed) against an even pace, the pace and where it lands, and when it falls short, suggestions: work to move to the next sprint, to unblock, to start now, and due work at risk. Changes nothing.",
        schema: || {
            json!({
                "type": "object",
                "properties": {
                    "project": { "type": "string", "description": "Project key, like WEB" },
                    "cycle": { "type": "string", "description": "Sprint name, current, or next" },
                    "today": { "type": "string", "description": "YYYY-MM-DD; defaults to this computer's date" }
                },
                "required": ["project"]
            })
        },
    },
    Tool {
        name: "update_task",
        description: "Change a work item. Only the fields given change. due or module set to an empty string clears them. labels replaces all labels; add_labels and remove_labels change some. append_notes adds a paragraph to the notes.",
        schema: || {
            json!({
                "type": "object",
                "properties": {
                    "id": { "type": "string", "description": "Task id, like WEB-12" },
                    "title": { "type": "string" },
                    "notes": { "type": "string" },
                    "append_notes": { "type": "string" },
                    "status": { "type": "string", "description": "Lane name or status: backlog, todo, doing, done" },
                    "priority": { "type": "string", "enum": ["none", "low", "medium", "high", "urgent"] },
                    "type": { "type": "string", "enum": ["task", "bug", "feature", "improvement"] },
                    "due": { "type": "string", "description": "YYYY-MM-DD, or empty to clear" },
                    "commit_id": { "type": "string", "description": "Abbreviated/full hexadecimal Git object ID; empty clears" },
                    "labels": { "type": "array", "items": { "type": "string" } },
                    "add_labels": { "type": "array", "items": { "type": "string" } },
                    "remove_labels": { "type": "array", "items": { "type": "string" } },
                    "module": { "type": "string", "description": "Module name, or empty to clear" },
                    "cycle": { "type": "string", "description": "Sprint name, current, or next; empty takes it out of its sprint" },
                    "agent_session": { "type": "string", "enum": ["working", "blocked"], "description": "For an item you hold: blocked when you're stuck, working when you go on. Needs agent" },
                    "agent": { "type": "string", "description": "Your agent name, with agent_session" },
                    "claim": { "type": "string", "description": "The claim key claim_task gave you, with agent_session: refused for another agent's claim or another session's" }
                },
                "required": ["id"]
            })
        },
    },
    Tool {
        name: "claim_task",
        description: "Claim a work item before working on it, so no other agent takes it: it moves to In Progress and holds your agent name. Refused while another agent holds it (working or blocked), unless force is true for a claim an agent left behind. Two sessions with the same name are kept apart: the answer's claim is a key for this session only. Keep it and pass it to release_task and to update_task with agent_session; passing it here again resumes your claim (back to working in In Progress), while a claim without it is refused like another agent's.",
        schema: || {
            json!({
                "type": "object",
                "properties": {
                    "id": { "type": "string", "description": "Task id, like WEB-12" },
                    "agent": { "type": "string", "description": "Your agent name, like claude or codex" },
                    "claim": { "type": "string", "description": "Your claim key from an earlier claim_task, to resume it; leave out for a new claim" },
                    "force": { "type": "boolean", "description": "Take it over from another agent" }
                },
                "required": ["id", "agent"]
            })
        },
    },
    Tool {
        name: "release_task",
        description: "Hand a work item back without finishing it, so another agent can claim it. It stays in its lane. Moving an item to done releases it too.",
        schema: || {
            json!({
                "type": "object",
                "properties": {
                    "id": { "type": "string", "description": "Task id, like WEB-12" },
                    "agent": { "type": "string", "description": "Your agent name: refused if another agent holds the item" },
                    "claim": { "type": "string", "description": "The claim key claim_task gave you: refused for another session's claim" }
                },
                "required": ["id", "agent", "claim"]
            })
        },
    },
    Tool {
        name: "archive_task",
        description: "Archive a work item: it leaves the board, lists, and search but is kept, with its history, until restored. Use this instead of deleting duplicates or dropped work.",
        schema: || json!({ "type": "object", "properties": { "id": { "type": "string" } }, "required": ["id"] }),
    },
    Tool {
        name: "restore_task",
        description: "Bring an archived work item back to the board, in the lane it left.",
        schema: || json!({ "type": "object", "properties": { "id": { "type": "string" } }, "required": ["id"] }),
    },
    Tool {
        name: "link_task",
        description: "Link a work item to another item (blocks, relates) or to an evidence URL or file path (evidence).",
        schema: || {
            json!({
                "type": "object",
                "properties": {
                    "id": { "type": "string", "description": "Source task id, like WEB-12" },
                    "kind": { "type": "string", "enum": ["blocks", "relates", "evidence"] },
                    "target": { "type": "string", "description": "Target task id (for blocks/relates) or URL/path (for evidence)" }
                },
                "required": ["id", "kind", "target"]
            })
        },
    },
    Tool {
        name: "unlink_task",
        description: "Remove a link from a work item by its link id.",
        schema: || {
            json!({
                "type": "object",
                "properties": {
                    "id": { "type": "string", "description": "Task id, like WEB-12" },
                    "link_id": { "type": "string", "description": "Link id from get_task" }
                },
                "required": ["id", "link_id"]
            })
        },
    },
    Tool {
        name: "list_attachments",
        description: "List a work item's local file attachments, including each file's resolved path and whether it exists on disk.",
        schema: || {
            json!({
                "type": "object",
                "properties": {
                    "id": { "type": "string", "description": "Task id, like WEB-12" }
                },
                "required": ["id"]
            })
        },
    },
    Tool {
        name: "add_attachment",
        description: "Copy a local file (up to 100 MB) into OpenBoard's attachments directory and attach it to a work item.",
        schema: || {
            json!({
                "type": "object",
                "properties": {
                    "id": { "type": "string", "description": "Task id, like WEB-12" },
                    "path": { "type": "string", "description": "Path to the local file to attach" },
                    "filename": { "type": "string", "description": "Optional display filename (defaults to the file's basename)" }
                },
                "required": ["id", "path"]
            })
        },
    },
    Tool {
        name: "remove_attachment",
        description: "Remove an attachment from a work item by its attachment id and delete its stored copy. Refuses if the attachment belongs to a different work item.",
        schema: || {
            json!({
                "type": "object",
                "properties": {
                    "id": { "type": "string", "description": "Task id, like WEB-12" },
                    "attachment_id": { "type": "string", "description": "Attachment id from list_attachments or get_task" }
                },
                "required": ["id", "attachment_id"]
            })
        },
    },
    Tool {
        name: "get_history",
        description: "History of a work item (WEB-12) or of a project's lanes, labels, modules, and pins (WEB), newest first. Each entry has a `change` id for restore_change. `actor` keeps one actor's entries.",
        schema: || json!({"type":"object", "properties":{"id":{"type":"string"}, "actor":{"type":"string"}}, "required":["id"]}),
    },
    Tool {
        name: "restore_change",
        description: "Set back the value a History entry set (its `change` id, t12 or e12), as a new edit that every device takes. Brings back an item deleted on another device too.",
        schema: || json!({"type":"object", "properties":{"change":{"type":"string"}}, "required":["change"]}),
    },
];

/// `openboard batch`: many tool calls in one process and one transaction, so a connector's 500
/// changes are one write. Each call is `{"tool": "update_task", "args": {…}}`. A string argument
/// `"$2.id"` is field `id` of call 2's answer (calls count from 1), so a call can use what an
/// earlier one made. The first call that fails undoes them all and names its place; nothing is
/// saved. Deletes, export, and import aren't batched.
pub fn run_batch(store: &Arc<ProjectStore>, calls: &[Value]) -> Result<Vec<Value>, CoreError> {
    run_batch_checked(store, calls, &|_, _| Ok(()))
}

/// A tool call's check before it runs (a connector's permissions).
pub type CallCheck<'a> = &'a dyn Fn(&str, &Value) -> Result<(), CoreError>;

/// `run_batch`, with each call checked by `check` before it runs.
pub fn run_batch_checked(
    store: &Arc<ProjectStore>,
    calls: &[Value],
    check: CallCheck,
) -> Result<Vec<Value>, CoreError> {
    store.connection().execute_batch("BEGIN IMMEDIATE")?;
    let mut answers: Vec<Value> = Vec::with_capacity(calls.len());
    for (index, call_line) in calls.iter().enumerate() {
        let answer = batch_call(store, call_line, &answers, check);
        match answer {
            Ok(answer) => answers.push(answer),
            Err(error) => {
                let _ = store.connection().execute_batch("ROLLBACK");
                let tool = call_line.get("tool").and_then(Value::as_str).unwrap_or("?");
                return Err(CoreError::invalid(format!("Call {} ({tool}): {error} Nothing was saved.", index + 1)));
            }
        }
    }
    if let Err(error) = store.connection().execute_batch("COMMIT") {
        let _ = store.connection().execute_batch("ROLLBACK");
        return Err(error.into());
    }
    Ok(answers)
}

fn batch_call(
    store: &Arc<ProjectStore>,
    line: &Value,
    answers: &[Value],
    check: CallCheck,
) -> Result<Value, CoreError> {
    let tool = line
        .get("tool")
        .and_then(Value::as_str)
        .ok_or_else(|| CoreError::invalid("Each line is {\"tool\": …, \"args\": {…}}."))?;
    if ["delete_task", "delete_cycle", "remove_attachment", "export_data", "import_data", "import_file"].contains(&tool)
    {
        return Err(CoreError::invalid(format!(
            "'{tool}' isn't batched: archive instead of deleting, and detach, export, or import on their own."
        )));
    }
    let mut args = line.get("args").cloned().unwrap_or_else(|| json!({}));
    if !args.is_object() {
        return Err(CoreError::invalid("'args' is an object."));
    }
    fill_references(&mut args, answers)?;
    check(tool, &args)?;
    call(store, tool, &args)
}

/// Replaces each string `"$N.field"` (or `"$N.a.b"`) with that field of call N's answer.
fn fill_references(value: &mut Value, answers: &[Value]) -> Result<(), CoreError> {
    match value {
        Value::Array(items) => items.iter_mut().try_for_each(|item| fill_references(item, answers)),
        Value::Object(map) => map.values_mut().try_for_each(|item| fill_references(item, answers)),
        Value::String(text) => {
            let Some((number, path)) = text.strip_prefix('$').and_then(|rest| rest.split_once('.')) else {
                return Ok(());
            };
            let Ok(number) = number.parse::<usize>() else { return Ok(()) };
            let answer = number
                .checked_sub(1)
                .and_then(|index| answers.get(index))
                .ok_or_else(|| CoreError::invalid(format!("'{text}' names a call that hasn't run before this one.")))?;
            let found = path.split('.').try_fold(answer, |found, key| found.get(key));
            *value =
                found.cloned().ok_or_else(|| CoreError::invalid(format!("Call {number}'s answer has no {path}.")))?;
            Ok(())
        }
        _ => Ok(()),
    }
}

/// Runs one tool. `delete_task` is here too, for the command; MCP clients don't see it.
pub fn call(store: &Arc<ProjectStore>, tool: &str, args: &Value) -> Result<Value, CoreError> {
    let args = Args(args.as_object().cloned().unwrap_or_default());
    match tool {
        "set_project_repository" => {
            let project = project_by_key(store, &args.required("project")?)?;
            let path = args.text("path").ok_or_else(|| CoreError::invalid("path is required (empty unlinks)"))?;
            store.set_project_repository(project.id.clone(), Some(path))?;
            Ok(json!({"project":project.key, "repository":store.project_repository(project.id)?}))
        }
        "list_projects" => list_projects(store),
        "list_tasks" => list_tasks(store, &args),
        "next_task" => next_task(store, &args),
        "get_task" => get_task(store, &args),
        "search_tasks" => search_tasks(store, &args),
        "create_task" => create_task(store, &args),
        "create_tasks" => create_tasks(store, &args),
        "create_label" => create_label(store, &args),
        "create_module" => create_module(store, &args),
        "list_cycles" => list_cycles(store, &args),
        "create_cycle" => create_cycle(store, &args),
        "update_cycle" => update_cycle(store, &args),
        "start_cycle" => start_cycle(store, &args),
        "complete_cycle" => complete_cycle(store, &args),
        "carry_cycle" => carry_cycle(store, &args),
        "cycle_report" => cycle_report(store, &args),
        "delete_cycle" => delete_cycle(store, &args),
        "update_task" => update_task(store, &args),
        "claim_task" => claim_task(store, &args),
        "release_task" => release_task(store, &args),
        "archive_task" => archive_task(store, &args),
        "restore_task" => restore_task(store, &args),
        "link_task" => link_task(store, &args),
        "unlink_task" => unlink_task(store, &args),
        "list_attachments" => list_attachments(store, &args),
        "add_attachment" => add_attachment(store, &args),
        "remove_attachment" => remove_attachment(store, &args),
        "import_file" => import_file(store, &args),
        "get_history" => get_history(store, &args),
        // Connector links are on the command only until connectors get permissions; agents see
        // them read-only in `get_task`.
        "connect_task" => connect_task(store, &args),
        "connector_state" => connector_state(store, &args),
        // For sync connectors, on the command only: see `discard`.
        "discard_changes" => {
            let after = match args.0.get("after") {
                Some(Value::String(text)) => text.trim().parse::<i64>().ok(),
                Some(other) => other.as_i64(),
                None => None,
            }
            .filter(|after| *after >= 0)
            .ok_or_else(|| CoreError::invalid("--after takes a change number (`seq`), 0 or more."))?;
            Ok(serde_json::to_value(store.discard_changes(after)?).unwrap_or_default())
        }
        // Projects, lanes, and edits of labels and modules: for connectors and people, on the
        // command and in batches; not MCP tools yet.
        "create_project" => create_project(store, &args),
        "update_project" => update_project(store, &args),
        "create_lane" => create_lane(store, &args),
        "update_lane" => update_lane(store, &args),
        "update_label" => update_label(store, &args),
        "update_module" => update_module(store, &args),
        "list_connections" => list_connections(store, &args),
        "set_connection_state" => set_connection_state(store, &args),
        "disconnect_task" => {
            let (context, task) = find_task(store, &args.required("id")?)?;
            let connector = args.required("connector")?;
            store.disconnect_task(task.id, connector.clone())?;
            Ok(json!({ "disconnected": format!("{}-{}", context.project.key, task.number), "connector": connector }))
        }
        "restore_change" => {
            let change = args.required("change")?;
            store.restore_change(change.clone())?;
            Ok(json!({ "restored": change }))
        }
        "delete_task" => delete_task(store, &args),
        "export_data" => export_data(store, &args),
        "import_data" => import_data(store, &args),
        other => Err(CoreError::invalid(format!("Unknown tool '{other}'."))),
    }
}

struct Args(Map<String, Value>);

impl Args {
    fn text(&self, key: &str) -> Option<String> {
        match self.0.get(key)? {
            Value::String(text) => Some(text.clone()),
            Value::Null => Some(String::new()),
            other => Some(other.to_string()),
        }
    }

    fn required(&self, key: &str) -> Result<String, CoreError> {
        self.text(key)
            .filter(|text| !text.trim().is_empty())
            .ok_or_else(|| CoreError::invalid(format!("'{key}' is required.")))
    }

    /// A name given as a JSON string. Missing or null is `None`; any other type, or a blank string,
    /// is refused, so `agent: true` or `agent: ""` never stands for an agent.
    fn name(&self, key: &str) -> Result<Option<String>, CoreError> {
        match self.0.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(text)) if !text.trim().is_empty() => Ok(Some(text.clone())),
            Some(_) => Err(CoreError::invalid(format!("'{key}' takes a name, like claude."))),
        }
    }

    fn flag(&self, key: &str) -> bool {
        self.0.get(key).and_then(Value::as_bool).unwrap_or(false)
    }

    fn list(&self, key: &str) -> Option<Vec<String>> {
        match self.0.get(key)? {
            Value::Array(items) => Some(items.iter().filter_map(|item| item.as_str().map(str::to_string)).collect()),
            Value::String(text) => {
                Some(text.split(',').map(|part| part.trim().to_string()).filter(|p| !p.is_empty()).collect())
            }
            _ => None,
        }
    }
}

/// A project with what's needed to read its tasks.
struct Context {
    project: Project,
    lanes: Vec<Lane>,
    labels: Vec<TaskLabel>,
    modules: Vec<Module>,
    cycles: Vec<Cycle>,
}

impl Context {
    fn load(store: &ProjectStore, project: Project) -> Result<Self, CoreError> {
        Ok(Context {
            lanes: store.lanes(project.id.clone())?,
            labels: store.labels(project.id.clone())?,
            modules: store.modules(project.id.clone())?,
            cycles: store.cycles(project.id.clone())?,
            project,
        })
    }

    fn task_json(&self, task: &TaskItem, full: bool) -> Value {
        let lane = self.lanes.iter().find(|lane| lane.id == task.lane_id);
        let mut value = json!({
            "id": format!("{}-{}", self.project.key, task.number),
            "title": task.title,
            "status": lane.map(|lane| lane.status.as_str()).unwrap_or(task.status.as_str()),
            "lane": lane.map(|lane| lane.name.as_str()).unwrap_or(""),
            "type": task.kind.as_str(),
            "priority": task.priority.as_str(),
            "due": task.due_date,
            "commit_id": task.commit_id,
            "commit_date": task.commit_date,
            "labels": task.label_ids.iter()
                .filter_map(|id| self.labels.iter().find(|label| &label.id == id).map(|label| label.name.clone()))
                .collect::<Vec<_>>(),
            "module": task.module_id.as_ref()
                .and_then(|id| self.modules.iter().find(|module| &module.id == id).map(|module| module.name.clone())),
        });
        if let Some(cycle) = task.cycle_id.as_ref().and_then(|id| self.cycles.iter().find(|cycle| &cycle.id == id)) {
            value["cycle"] = json!(cycle.name);
        }
        if task.archived_at.is_some() {
            value["archived"] = json!(true);
        }
        if !task.agent.is_empty() {
            value["agent"] = json!(task.agent);
        }
        if task.agent_session != AgentSession::None {
            value["agent_session"] = json!(task.agent_session.as_str());
        }
        if full {
            value["project"] = json!(self.project.name);
            value["notes"] = json!(task.notes);
            value["created_at"] = json!(task.created_at);
            value["completed_at"] = json!(task.completed_at);
        } else if !task.notes.is_empty() {
            value["has_notes"] = json!(true);
        }
        value
    }

    /// A lane by name ("In Progress") or status word ("doing", "to do", "done").
    fn lane(&self, wanted: &str) -> Result<&Lane, CoreError> {
        let wanted = wanted.trim().to_lowercase();
        if let Some(lane) = self.lanes.iter().find(|lane| lane.name.to_lowercase() == wanted) {
            return Ok(lane);
        }
        status_word(&wanted).and_then(|status| self.lanes.iter().find(|lane| lane.status == status)).ok_or_else(|| {
            let names: Vec<&str> = self.lanes.iter().map(|lane| lane.name.as_str()).collect();
            CoreError::invalid(format!("No lane '{wanted}' in {}. Lanes: {}.", self.project.key, names.join(", ")))
        })
    }

    /// For filtering: the lane with this name, or every lane with this status ("doing" is In Progress
    /// and Review).
    fn lanes_matching(&self, wanted: &str) -> Result<Vec<String>, CoreError> {
        let lane = self.lane(wanted)?;
        if lane.name.eq_ignore_ascii_case(wanted.trim()) {
            return Ok(vec![lane.id.clone()]);
        }
        Ok(self.lanes.iter().filter(|other| other.status == lane.status).map(|other| other.id.clone()).collect())
    }

    fn label_ids(&self, names: &[String]) -> Result<Vec<String>, CoreError> {
        names
            .iter()
            .map(|name| {
                self.labels
                    .iter()
                    .find(|label| label.name.eq_ignore_ascii_case(name.trim()))
                    .map(|label| label.id.clone())
                    .ok_or_else(|| {
                        let known: Vec<&str> = self.labels.iter().map(|label| label.name.as_str()).collect();
                        CoreError::invalid(format!(
                            "No label '{name}' in {}. Labels: {}.",
                            self.project.key,
                            if known.is_empty() { "none yet".to_string() } else { known.join(", ") }
                        ))
                    })
            })
            .collect()
    }

    fn module_id(&self, name: &str) -> Result<Option<String>, CoreError> {
        if name.trim().is_empty() {
            return Ok(None);
        }
        self.modules
            .iter()
            .find(|module| module.name.eq_ignore_ascii_case(name.trim()))
            .map(|module| Some(module.id.clone()))
            .ok_or_else(|| {
                let known: Vec<&str> = self.modules.iter().map(|module| module.name.as_str()).collect();
                CoreError::invalid(format!(
                    "No module '{name}' in {}. Modules: {}.",
                    self.project.key,
                    if known.is_empty() { "none yet".to_string() } else { known.join(", ") }
                ))
            })
    }
}

impl Context {
    /// A sprint by name, or `current` (the running one, see `sprint::current`) or `next` (the first
    /// planned one after it). Empty is none.
    fn cycle_id(&self, name: &str, today: &str) -> Result<Option<String>, CoreError> {
        Ok(match name.trim() {
            "" => None,
            _ => Some(self.cycle(name, today)?.id.clone()),
        })
    }

    fn cycle(&self, name: &str, today: &str) -> Result<&Cycle, CoreError> {
        let wanted = name.trim();
        let found = match wanted.to_lowercase().as_str() {
            "current" => sprint::current(&self.cycles, today),
            "next" => sprint::next_after(&self.cycles, sprint::current(&self.cycles, today), today),
            _ => self.cycles.iter().find(|cycle| cycle.name.eq_ignore_ascii_case(wanted)),
        };
        found.ok_or_else(|| {
            let known: Vec<&str> = self.cycles.iter().map(|cycle| cycle.name.as_str()).collect();
            let known = if known.is_empty() {
                format!("none yet; add one with `openboard cycle-add {}`", self.project.key)
            } else {
                known.join(", ")
            };
            CoreError::invalid(format!("No sprint '{wanted}' in {}. Sprints: {known}.", self.project.key))
        })
    }

    fn cycle_json(&self, cycle: &Cycle, today: &str, tasks: &[TaskItem]) -> Value {
        let mine: Vec<&TaskItem> =
            tasks.iter().filter(|task| task.cycle_id.as_deref() == Some(cycle.id.as_str())).collect();
        let done = mine.iter().filter(|task| task.status == TaskStatus::Done).count();
        let mut value = json!({
            "name": cycle.name,
            "project": self.project.key,
            "start": cycle.start_date,
            "end": cycle.end_date,
            "state": sprint::state(cycle, today).as_str(),
            "goal": cycle.goal,
            "open_tasks": mine.len() - done,
            "done_tasks": done,
        });
        if sprint::current(&self.cycles, today).is_some_and(|current| current.id == cycle.id) {
            value["current"] = json!(true);
        }
        if let Some(at) = cycle.completed_at {
            value["completed_at"] = json!(at);
        }
        value
    }
}

/// `today` from the arguments (for scripts and tests), or this computer's date.
fn today(args: &Args) -> Result<String, CoreError> {
    match args.text("today").filter(|text| !text.trim().is_empty()) {
        Some(date) => {
            crate::model::validate_date(date.trim())?;
            Ok(date.trim().to_string())
        }
        None => Ok(sprint::local_today()),
    }
}

fn project_by_key(store: &ProjectStore, key: &str) -> Result<Project, CoreError> {
    let projects = store.projects(true)?;
    projects
        .iter()
        .find(|project| project.key.eq_ignore_ascii_case(key.trim()))
        .or_else(|| projects.iter().find(|project| project.name.eq_ignore_ascii_case(key.trim())))
        .cloned()
        .ok_or_else(|| {
            let keys: Vec<String> =
                projects.iter().filter(|p| !p.archived).map(|p| format!("{} ({})", p.key, p.name)).collect();
            let known = if keys.is_empty() { "none yet; create one in the app".to_string() } else { keys.join(", ") };
            CoreError::invalid(format!("No project '{key}'. Projects: {known}."))
        })
}

/// `WEB-12` → the project's context and the task.
fn find_task(store: &ProjectStore, id: &str) -> Result<(Context, TaskItem), CoreError> {
    let id = id.trim();
    let (key, number) = id
        .rsplit_once('-')
        .and_then(|(key, number)| number.parse::<i64>().ok().map(|number| (key, number)))
        .ok_or_else(|| CoreError::invalid(format!("'{id}' is not a task id. Ids look like WEB-12.")))?;
    let context = Context::load(store, project_by_key(store, key)?)?;
    let task = crate::db::task_by_number(&store.connection(), &context.project.id, number)?
        .ok_or_else(|| CoreError::invalid(format!("No task {id}.")))?;
    Ok((context, task))
}

fn parse_priority(text: &str) -> Result<Priority, CoreError> {
    let text = text.trim().to_lowercase();
    let text = if text == "no priority" || text.is_empty() { "none".to_string() } else { text };
    Priority::parse(&text)
        .ok_or_else(|| CoreError::invalid(format!("Priority '{text}' is not one of none, low, medium, high, urgent.")))
}

fn parse_kind(text: &str) -> Result<TaskKind, CoreError> {
    let text = text.trim().to_lowercase();
    TaskKind::parse(&text)
        .ok_or_else(|| CoreError::invalid(format!("Type '{text}' is not one of task, bug, feature, improvement.")))
}

fn list_projects(store: &ProjectStore) -> Result<Value, CoreError> {
    let mut projects = Vec::new();
    for project in store.projects(false)? {
        projects.push(project_json(store, project)?);
    }
    Ok(json!(projects))
}

fn project_json(store: &ProjectStore, project: Project) -> Result<Value, CoreError> {
    let context = Context::load(store, project)?;
    let tasks = store.tasks(context.project.id.clone())?;
    let open = tasks.iter().filter(|task| task.status != TaskStatus::Done).count();
    Ok(json!({
        "key": context.project.key,
        "name": context.project.name,
        "icon": context.project.icon,
        "color": context.project.color,
        "repository": store.project_repository(context.project.id.clone())?,
        "open_tasks": open,
        "done_tasks": tasks.len() - open,
        "lanes": context.lanes.iter().map(|lane| json!({ "name": lane.name, "status": lane.status.as_str() })).collect::<Vec<_>>(),
        "labels": context.labels.iter().map(|label| label.name.clone()).collect::<Vec<_>>(),
        "modules": context.modules.iter().map(|module| module.name.clone()).collect::<Vec<_>>(),
        "cycles": context.cycles.iter().filter(|cycle| cycle.completed_at.is_none()).map(|cycle| cycle.name.clone()).collect::<Vec<_>>(),
    }))
}

/// Runs `write` as one transaction (or inside the batch's), so an edit of several fields saves all
/// of them or none.
fn together<T>(store: &ProjectStore, write: impl FnOnce() -> Result<T, CoreError>) -> Result<T, CoreError> {
    let top = store.connection().is_autocommit();
    if top {
        store.connection().execute_batch("BEGIN IMMEDIATE")?;
    }
    let result = write();
    if top {
        let end = if result.is_ok() { "COMMIT" } else { "ROLLBACK" };
        if let Err(error) = store.connection().execute_batch(end) {
            let _ = store.connection().execute_batch("ROLLBACK");
            return Err(error.into());
        }
    }
    result
}

/// A board lane's type from a word people use: `todo`, `doing`, `in progress`, `done`.
fn status_word(word: &str) -> Option<TaskStatus> {
    match word.trim().to_lowercase().replace(['-', '_'], " ").as_str() {
        "backlog" => Some(TaskStatus::Backlog),
        "todo" | "to do" => Some(TaskStatus::Todo),
        "doing" | "in progress" | "started" => Some(TaskStatus::Doing),
        "done" | "complete" | "completed" | "closed" => Some(TaskStatus::Done),
        _ => None,
    }
}

fn board_status(word: &str) -> Result<TaskStatus, CoreError> {
    match status_word(word) {
        Some(TaskStatus::Backlog) => {
            Err(CoreError::invalid("A project has one backlog; new lanes are todo, doing, or done."))
        }
        Some(status) => Ok(status),
        None => Err(CoreError::invalid(format!("'{word}' is not a lane type: use todo, doing, or done."))),
    }
}

fn project_color(color: Option<String>) -> Result<String, CoreError> {
    let color = color.unwrap_or_default().trim().to_lowercase();
    if !color.is_empty() && !crate::model::PROJECT_COLORS.contains(&color.as_str()) {
        return Err(CoreError::invalid(format!(
            "Unknown project color '{color}'. Use one of: {}.",
            crate::model::PROJECT_COLORS.join(", ")
        )));
    }
    Ok(color)
}

fn create_project(store: &ProjectStore, args: &Args) -> Result<Value, CoreError> {
    let draft = crate::model::NewProject {
        key: args.text("key").unwrap_or_default(),
        icon: args.text("icon").unwrap_or_default(),
        color: project_color(args.text("color"))?,
        ..crate::model::NewProject::named(args.required("name")?)
    };
    project_json(store, store.create_project_from(draft)?)
}

fn update_project(store: &ProjectStore, args: &Args) -> Result<Value, CoreError> {
    let saved = project_by_key(store, &args.required("project")?)?;
    let project = Project {
        name: args.text("name").unwrap_or_else(|| saved.name.clone()),
        key: args.text("key").unwrap_or_else(|| saved.key.clone()),
        icon: args.text("icon").unwrap_or_else(|| saved.icon.clone()),
        notes: args.text("notes").unwrap_or_else(|| saved.notes.clone()),
        color: project_color(args.text("color"))?,
        ..saved
    };
    project_json(store, store.update_project(project)?)
}

/// A lane by its name, for editing it: a status word isn't enough here.
fn named_lane<'a>(context: &'a Context, name: &str) -> Result<&'a Lane, CoreError> {
    context.lanes.iter().find(|lane| lane.name.eq_ignore_ascii_case(name.trim())).ok_or_else(|| {
        let names: Vec<&str> = context.lanes.iter().map(|lane| lane.name.as_str()).collect();
        CoreError::invalid(format!("No lane '{name}' in {}. Lanes: {}.", context.project.key, names.join(", ")))
    })
}

fn free_name<'a>(names: impl Iterator<Item = &'a str>, name: &str, what: &str, key: &str) -> Result<(), CoreError> {
    let mut names = names;
    if names.any(|other| other.eq_ignore_ascii_case(name.trim())) {
        return Err(CoreError::invalid(format!("{what} '{}' already exists in {key}.", name.trim())));
    }
    Ok(())
}

/// The board position, counting from 0 after the backlog.
fn lane_index(args: &Args) -> Result<Option<u32>, CoreError> {
    args.text("index")
        .filter(|text| !text.trim().is_empty())
        .map(|text| text.trim().parse::<u32>().map_err(|_| CoreError::invalid("--index takes a position, 0 or more.")))
        .transpose()
}

fn create_lane(store: &ProjectStore, args: &Args) -> Result<Value, CoreError> {
    let context = Context::load(store, project_by_key(store, &args.required("project")?)?)?;
    let name = args.required("name")?;
    free_name(context.lanes.iter().map(|lane| lane.name.as_str()), &name, "Lane", &context.project.key)?;
    let status = board_status(&args.required("status")?)?;
    let index = lane_index(args)?;
    together(store, || {
        let lane = store.create_lane(context.project.id.clone(), name, status)?;
        if let Some(index) = index {
            store.move_lane(lane.id, index)?;
        }
        Ok(())
    })?;
    project_json(store, context.project)
}

fn update_lane(store: &ProjectStore, args: &Args) -> Result<Value, CoreError> {
    let context = Context::load(store, project_by_key(store, &args.required("project")?)?)?;
    let lane = named_lane(&context, &args.required("lane")?)?.clone();
    let name = args.text("name").filter(|name| !name.trim().eq_ignore_ascii_case(&lane.name));
    if let Some(name) = &name {
        let others = context.lanes.iter().filter(|other| other.id != lane.id).map(|other| other.name.as_str());
        free_name(others, name, "Lane", &context.project.key)?;
    }
    let status =
        args.text("status").filter(|word| !word.trim().is_empty()).map(|word| board_status(&word)).transpose()?;
    let index = lane_index(args)?;
    together(store, || {
        if let Some(name) = name {
            store.rename_lane(lane.id.clone(), name)?;
        }
        if let Some(status) = status.filter(|status| *status != lane.status) {
            store.set_lane_status(lane.id.clone(), status)?;
        }
        if let Some(index) = index {
            store.move_lane(lane.id.clone(), index)?;
        }
        Ok(())
    })?;
    project_json(store, context.project)
}

fn update_label(store: &ProjectStore, args: &Args) -> Result<Value, CoreError> {
    let context = Context::load(store, project_by_key(store, &args.required("project")?)?)?;
    let wanted = args.required("label")?;
    let id = context.label_ids(std::slice::from_ref(&wanted))?.remove(0);
    let label = context.labels.iter().find(|label| label.id == id).cloned().ok_or_else(|| CoreError::not_found(&id))?;
    let name = args.text("name").unwrap_or_else(|| label.name.clone());
    let others = context.labels.iter().filter(|other| other.id != label.id).map(|other| other.name.as_str());
    free_name(others, &name, "Label", &context.project.key)?;
    let color = match args.text("color").map(|color| color.trim().to_lowercase()).filter(|color| !color.is_empty()) {
        Some(color) if !LABEL_COLORS.contains(&color.as_str()) => {
            return Err(CoreError::invalid(format!(
                "Unknown label color '{color}'. Use one of: {}.",
                LABEL_COLORS.join(", ")
            )));
        }
        Some(color) => color,
        None => label.color.clone(),
    };
    let saved = store.update_label(TaskLabel { name, color, ..label })?;
    Ok(json!({ "id": saved.id, "project": context.project.key, "name": saved.name, "color": saved.color }))
}

fn update_module(store: &ProjectStore, args: &Args) -> Result<Value, CoreError> {
    let context = Context::load(store, project_by_key(store, &args.required("project")?)?)?;
    let id =
        context.module_id(&args.required("module")?)?.ok_or_else(|| CoreError::invalid("'module' is required."))?;
    let module =
        context.modules.iter().find(|module| module.id == id).cloned().ok_or_else(|| CoreError::not_found(&id))?;
    let name = args.text("name").unwrap_or_else(|| module.name.clone());
    let others = context.modules.iter().filter(|other| other.id != module.id).map(|other| other.name.as_str());
    free_name(others, &name, "Module", &context.project.key)?;
    let description = args.text("description").unwrap_or_else(|| module.description.clone());
    let saved = store.update_module(Module { name, description, ..module })?;
    Ok(json!({ "id": saved.id, "project": context.project.key, "name": saved.name, "description": saved.description }))
}

fn list_tasks(store: &ProjectStore, args: &Args) -> Result<Value, CoreError> {
    let context = Context::load(store, project_by_key(store, &args.required("project")?)?)?;
    let lanes = args.text("status").filter(|s| !s.is_empty()).map(|s| context.lanes_matching(&s)).transpose()?;
    // The command sends `labels` (from --label); MCP sends `label`.
    let label_names = args.text("label").filter(|s| !s.is_empty()).map(|s| vec![s]).or_else(|| args.list("labels"));
    let label = label_names.filter(|names| !names.is_empty()).map(|names| context.label_ids(&names)).transpose()?;
    let module = args.text("module").filter(|s| !s.is_empty()).map(|s| context.module_id(&s)).transpose()?.flatten();
    let cycle = match args.text("cycle").filter(|s| !s.trim().is_empty()) {
        Some(name) => Some(context.cycle(&name, &today(args)?)?.id.clone()),
        None => None,
    };
    let agent = args.name("agent")?.map(|s| normalize_agent(&s)).transpose()?;
    let session = args
        .text("session")
        .or_else(|| args.text("agent_session"))
        .filter(|s| !s.is_empty())
        .map(|s| parse_session(&s))
        .transpose()?;
    let held = |task: &&TaskItem| {
        agent.as_ref().is_none_or(|agent| &task.agent == agent)
            && session.is_none_or(|session| task.agent_session == session)
    };
    let include_done = args.flag("include_done")
        || cycle.is_some()
        || lanes.as_ref().is_some_and(|ids| {
            context.lanes.iter().any(|lane| ids.contains(&lane.id) && lane.status == TaskStatus::Done)
        });
    if args.flag("archived") {
        let archived = store.archived_tasks(context.project.id.clone())?;
        return Ok(json!(archived.iter().filter(held).map(|task| context.task_json(task, false)).collect::<Vec<_>>()));
    }
    // Board order: lane by lane, then each lane's order.
    let mut tasks = store.tasks(context.project.id.clone())?;
    let blocked_ids: HashSet<String> = store.blocked_task_ids(Some(context.project.id.clone()))?.into_iter().collect();
    let only_blocked = args.flag("blocked");
    tasks.sort_by_key(|task| {
        (context.lanes.iter().position(|lane| lane.id == task.lane_id).unwrap_or(usize::MAX), task.sort_order)
    });
    let listed: Vec<Value> = tasks
        .iter()
        .filter(|task| include_done || task.status != TaskStatus::Done)
        .filter(|task| !only_blocked || blocked_ids.contains(&task.id))
        .filter(|task| lanes.as_ref().is_none_or(|ids| ids.contains(&task.lane_id)))
        .filter(|task| label.as_ref().is_none_or(|ids| ids.iter().all(|id| task.label_ids.contains(id))))
        .filter(|task| module.as_ref().is_none_or(|id| task.module_id.as_ref() == Some(id)))
        .filter(|task| cycle.as_ref().is_none_or(|id| task.cycle_id.as_ref() == Some(id)))
        .filter(held)
        .map(|task| {
            let mut item = context.task_json(task, false);
            if blocked_ids.contains(&task.id) {
                item["blocked"] = json!(true);
            }
            item
        })
        .collect();
    Ok(json!(listed))
}

fn get_task(store: &ProjectStore, args: &Args) -> Result<Value, CoreError> {
    let (context, task) = find_task(store, &args.required("id")?)?;
    let mut value = context.task_json(&task, true);
    let blocked_ids: HashSet<String> = store.blocked_task_ids(Some(context.project.id.clone()))?.into_iter().collect();
    if blocked_ids.contains(&task.id) {
        value["blocked"] = json!(true);
    }
    let links = store.item_links(Some(task.id.clone()))?;
    value["links"] =
        json!(links.iter().map(|link| format_link_json(store, &task.id, link)).collect::<Result<Vec<_>, _>>()?);
    let outside = store.outside_links(Some(task.id.clone()), None)?;
    if !outside.is_empty() {
        value["outside_links"] = json!(
            outside
                .iter()
                .map(|link| json!({ "connector": link.connector, "outside_id": link.outside_id, "url": link.url }))
                .collect::<Vec<_>>()
        );
    }
    let attachments = store.attachments(task.id.clone())?;
    value["attachments"] =
        json!(attachments.iter().map(|attachment| format_attachment_json(store, attachment)).collect::<Vec<_>>());
    value["history"] = json!(task_history(store, &task, None)?);
    Ok(value)
}

/// A task's History as agents see it. `change` (`t12`) is what `restore_change` takes.
fn task_history(store: &ProjectStore, task: &TaskItem, actor: Option<&str>) -> Result<Vec<Value>, CoreError> {
    Ok(store
        .task_history(task.id.clone())?
        .into_iter()
        .filter(|change| actor.is_none_or(|actor| change.actor == actor))
        .map(|change| {
            let mut entry = json!({
                "change": format!("t{}", change.seq),
                "at": change.at,
                "field": change.field,
                "from": change.old_value,
                "to": change.new_value,
                "actor": change.actor,
            });
            // Only changes from another device have one: `older` ones weren't applied.
            if !change.outcome.is_empty() {
                entry["outcome"] = json!(change.outcome);
            }
            entry
        })
        .collect())
}

/// `WEB-12`: the task's History. `WEB`: the History of the project itself and its lanes, labels,
/// cycles, modules, and pins, deletes included (`e12` ids).
fn get_history(store: &ProjectStore, args: &Args) -> Result<Value, CoreError> {
    let id = args.required("id")?;
    let actor = args.text("actor").filter(|actor| !actor.is_empty());
    if id.contains('-') {
        let (context, task) = find_task(store, &id)?;
        let name = format!("{}-{}", context.project.key, task.number);
        return Ok(json!({ "id": name, "history": task_history(store, &task, actor.as_deref())? }));
    }
    let project = project_by_key(store, &id)?;
    let entries = crate::db::item_changes(&store.connection(), &project.id)?
        .into_iter()
        .filter(|entry| actor.as_deref().is_none_or(|actor| entry["actor"] == actor))
        .collect::<Vec<_>>();
    Ok(json!({ "project": project.key, "history": entries }))
}

fn search_tasks(store: &ProjectStore, args: &Args) -> Result<Value, CoreError> {
    let limit = args.0.get("limit").and_then(Value::as_u64).unwrap_or(20).min(100) as u32;
    let found = store.search(args.required("query")?, limit)?;
    let projects = store.projects(false)?;
    let mut results = Vec::new();
    for task in found.tasks {
        if let Some(project) = projects.iter().find(|project| project.id == task.project_id) {
            results.push(Context::load(store, project.clone())?.task_json(&task, false));
        }
    }
    Ok(json!(results))
}

struct PreparedTask {
    lane_id: String,
    title: String,
    notes: String,
    priority: Option<Priority>,
    kind: Option<TaskKind>,
    due_date: Option<String>,
    commit_id: Option<String>,
    commit_date: Option<String>,
    module_id: Option<String>,
    cycle_id: Option<String>,
    labels: Option<Vec<String>>,
    top: bool,
}

fn prepare_task(store: &ProjectStore, context: &Context, args: &Args) -> Result<PreparedTask, CoreError> {
    let title = crate::model::required_text(&args.required("title")?, "Task title")?;
    let lane = match args.text("status").filter(|s| !s.is_empty()) {
        Some(status) => context.lane(&status)?.clone(),
        None => context.lane("todo").or_else(|_| context.lane("backlog"))?.clone(),
    };
    // Check everything before creating, so a bad label leaves no half-made task behind.
    let labels = args.list("labels").map(|names| context.label_ids(&names)).transpose()?;
    let module_id = args.text("module").map(|name| context.module_id(&name)).transpose()?.flatten();
    let cycle_id = match args.text("cycle") {
        Some(name) => context.cycle_id(&name, &today(args)?)?,
        None => None,
    };
    let priority = args.text("priority").map(|p| parse_priority(&p)).transpose()?;
    let kind = args.text("type").map(|k| parse_kind(&k)).transpose()?;
    let due_date = args.text("due").filter(|d| !d.trim().is_empty());
    if let Some(due) = &due_date {
        crate::model::validate_date(due)?;
    }

    let commit_id = args.text("commit_id").map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
    if args.0.contains_key("commit_date") {
        return Err(CoreError::invalid("Commit date is read-only and resolved from Git."));
    }
    let resolved = commit_id.map(|id| store.resolve_commit(context.project.id.clone(), id)).transpose()?;
    let commit_id = resolved.as_ref().map(|c| c.id.clone());
    let commit_date = resolved.map(|c| c.timestamp);
    Ok(PreparedTask {
        lane_id: lane.id,
        title,
        notes: args.text("notes").unwrap_or_default(),
        priority,
        kind,
        due_date,
        commit_id,
        commit_date,
        module_id,
        cycle_id,
        labels,
        top: args.flag("top"),
    })
}

fn execute_prepared_task(store: &ProjectStore, context: &Context, prepared: PreparedTask) -> Result<Value, CoreError> {
    let created = store.create_task(prepared.lane_id, prepared.title, prepared.top)?;
    let task = TaskItem {
        notes: prepared.notes,
        priority: prepared.priority.unwrap_or(created.priority),
        kind: prepared.kind.unwrap_or(created.kind),
        due_date: prepared.due_date,
        commit_id: prepared.commit_id,
        commit_date: prepared.commit_date,
        module_id: prepared.module_id,
        cycle_id: prepared.cycle_id,
        ..created.clone()
    };
    let mut task = if task != created { store.update_task(task)? } else { task };
    if let Some(labels) = prepared.labels.filter(|labels| !labels.is_empty()) {
        task = store.set_task_labels(task.id.clone(), labels)?;
    }
    Ok(context.task_json(&task, true))
}

fn create_task(store: &ProjectStore, args: &Args) -> Result<Value, CoreError> {
    let context = Context::load(store, project_by_key(store, &args.required("project")?)?)?;
    let prepared = prepare_task(store, &context, args)?;
    execute_prepared_task(store, &context, prepared)
}

fn update_task(store: &ProjectStore, args: &Args) -> Result<Value, CoreError> {
    let (context, saved) = find_task(store, &args.required("id")?)?;
    let mut task = saved.clone();
    if let Some(title) = args.text("title") {
        task.title = title;
    }
    if let Some(notes) = args.text("notes") {
        task.notes = notes;
    }
    if let Some(more) = args.text("append_notes").filter(|text| !text.trim().is_empty()) {
        task.notes = if task.notes.trim().is_empty() { more } else { format!("{}\n\n{}", task.notes.trim_end(), more) };
    }
    if let Some(priority) = args.text("priority") {
        task.priority = parse_priority(&priority)?;
    }
    if let Some(kind) = args.text("type") {
        task.kind = parse_kind(&kind)?;
    }
    if let Some(due) = args.text("due") {
        task.due_date = if due.trim().is_empty() { None } else { Some(due.trim().to_string()) };
    }
    if let Some(value) = args.text("commit_id") {
        task.commit_id = Some(value.trim().to_string()).filter(|v| !v.is_empty());
    }
    if args.0.contains_key("commit_date") {
        return Err(CoreError::invalid("Commit date is read-only and resolved from Git."));
    }
    if let Some(module) = args.text("module") {
        task.module_id = context.module_id(&module)?;
    }
    if let Some(cycle) = args.text("cycle") {
        task.cycle_id = context.cycle_id(&cycle, &today(args)?)?;
    }
    let mut labels = task.label_ids.clone();
    if let Some(names) = args.list("labels") {
        labels = context.label_ids(&names)?;
    }
    for id in args.list("add_labels").map(|names| context.label_ids(&names)).transpose()?.unwrap_or_default() {
        if !labels.contains(&id) {
            labels.push(id);
        }
    }
    let removed = args.list("remove_labels").map(|names| context.label_ids(&names)).transpose()?.unwrap_or_default();
    labels.retain(|id| !removed.contains(id));
    let lane =
        args.text("status").filter(|s| !s.is_empty()).map(|status| context.lane(&status).cloned()).transpose()?;
    let session = args.text("agent_session").filter(|s| !s.is_empty()).map(|s| parse_session(&s)).transpose()?;
    if let Some(session) = session {
        if !session.holds() {
            return Err(CoreError::invalid(
                "agent_session takes working or blocked. Use release_task to hand an item back.",
            ));
        }
        if !saved.agent_session.holds() {
            return Err(CoreError::invalid("No agent holds this item. Claim it first with claim_task."));
        }
    }
    let agent = args.name("agent")?;
    let claim = args.name("claim")?;
    if session.is_some() && (agent.is_none() || claim.is_none()) {
        return Err(CoreError::invalid(
            "agent_session needs agent and claim: your agent name and the claim key claim_task gave you.",
        ));
    }

    if task != saved {
        task = store.update_task(task)?;
    }
    let mut sorted_old = saved.label_ids.clone();
    sorted_old.sort();
    let mut sorted_new = labels.clone();
    sorted_new.sort();
    if sorted_old != sorted_new {
        task = store.set_task_labels(task.id.clone(), labels)?;
    }
    if let Some(session) = session {
        task = store.set_agent_session(task.id.clone(), session, agent, claim)?;
    }
    if let Some(lane) = lane.filter(|lane| lane.id != task.lane_id) {
        task = store.move_task(task.id.clone(), lane.id, 0)?;
    }
    Ok(context.task_json(&task, true))
}

fn claim_task(store: &ProjectStore, args: &Args) -> Result<Value, CoreError> {
    let (context, task) = find_task(store, &args.required("id")?)?;
    let agent = args.name("agent")?.ok_or_else(|| CoreError::invalid("'agent' is required."))?;
    let claimed = store.claim_task(task.id, agent, args.name("claim")?, args.flag("force"))?;
    // The key goes only to the session that claimed: lists and get_task never show it.
    let mut value = context.task_json(&claimed, true);
    value["claim"] = json!(claimed.agent_claim);
    Ok(value)
}

fn release_task(store: &ProjectStore, args: &Args) -> Result<Value, CoreError> {
    let (context, task) = find_task(store, &args.required("id")?)?;
    let released = store.release_task(task.id, args.name("agent")?, args.name("claim")?)?;
    Ok(context.task_json(&released, true))
}

fn parse_session(text: &str) -> Result<AgentSession, CoreError> {
    match AgentSession::parse(&text.trim().to_lowercase()) {
        Some(session) if session != AgentSession::None => Ok(session),
        _ => Err(CoreError::invalid(format!("'{text}' is not an agent session. Use working, blocked, or idle."))),
    }
}

const LABEL_COLORS: [&str; 10] =
    ["indigo", "blue", "teal", "green", "yellow", "orange", "red", "pink", "purple", "gray"];

fn create_tasks(store: &ProjectStore, args: &Args) -> Result<Value, CoreError> {
    let context = Context::load(store, project_by_key(store, &args.required("project")?)?)?;
    let items = args
        .0
        .get("tasks")
        .and_then(Value::as_array)
        .filter(|list| !list.is_empty())
        .ok_or_else(|| CoreError::invalid("'tasks' must be a non-empty array."))?;
    // Validate every item before writing anything, so a failure never leaves partial duplicates on retry.
    let mut prepared = Vec::with_capacity(items.len());
    for (index, item) in items.iter().enumerate() {
        let map = item
            .as_object()
            .cloned()
            .ok_or_else(|| CoreError::invalid(format!("tasks[{index}]: must be an object.")))?;
        let task = prepare_task(store, &context, &Args(map))
            .map_err(|err| CoreError::invalid(format!("tasks[{index}]: {err}")))?;
        prepared.push(task);
    }
    let mut created = Vec::with_capacity(prepared.len());
    for task in prepared {
        created.push(execute_prepared_task(store, &context, task)?);
    }
    Ok(json!(created))
}

fn create_label(store: &ProjectStore, args: &Args) -> Result<Value, CoreError> {
    let project = project_by_key(store, &args.required("project")?)?;
    let name = crate::model::required_text(&args.required("name")?, "Label name")?;
    let existing = store.labels(project.id.clone())?;
    if existing.iter().any(|label| label.name.eq_ignore_ascii_case(&name)) {
        return Err(CoreError::invalid(format!("Label '{name}' already exists in {}.", project.key)));
    }
    let raw_color = args.text("color").unwrap_or_else(|| "blue".to_string());
    let color = if raw_color.trim().is_empty() { "blue".to_string() } else { raw_color.trim().to_lowercase() };
    if !LABEL_COLORS.contains(&color.as_str()) {
        return Err(CoreError::invalid(format!(
            "Unknown label color '{raw_color}'. Use one of: {}.",
            LABEL_COLORS.join(", ")
        )));
    }
    let label = store.create_label(project.id, name, color)?;
    Ok(json!({ "id": label.id, "project": project.key, "name": label.name, "color": label.color }))
}

fn create_module(store: &ProjectStore, args: &Args) -> Result<Value, CoreError> {
    let project = project_by_key(store, &args.required("project")?)?;
    let name = crate::model::required_text(&args.required("name")?, "Module name")?;
    let existing = store.modules(project.id.clone())?;
    if existing.iter().any(|module| module.name.eq_ignore_ascii_case(&name)) {
        return Err(CoreError::invalid(format!("Module '{name}' already exists in {}.", project.key)));
    }
    let description = args.text("description").unwrap_or_default();
    let module = store.create_module(project.id, name, description)?;
    Ok(json!({ "id": module.id, "project": project.key, "name": module.name, "description": module.description }))
}

// MARK: Sprints (cycles)

fn cycle_context(store: &ProjectStore, args: &Args) -> Result<(Context, String), CoreError> {
    Ok((Context::load(store, project_by_key(store, &args.required("project")?)?)?, today(args)?))
}

fn cycle_answer(store: &ProjectStore, project: Project, cycle_id: &str, today: &str) -> Result<Value, CoreError> {
    let context = Context::load(store, project)?;
    let cycle =
        context.cycles.iter().find(|cycle| cycle.id == cycle_id).ok_or_else(|| CoreError::not_found(cycle_id))?;
    Ok(context.cycle_json(cycle, today, &store.tasks(context.project.id.clone())?))
}

fn list_cycles(store: &ProjectStore, args: &Args) -> Result<Value, CoreError> {
    let (context, today) = cycle_context(store, args)?;
    let tasks = store.tasks(context.project.id.clone())?;
    let all = args.flag("include_completed");
    Ok(json!(
        context
            .cycles
            .iter()
            .filter(|cycle| all || cycle.completed_at.is_none())
            .map(|cycle| context.cycle_json(cycle, &today, &tasks))
            .collect::<Vec<_>>()
    ))
}

fn create_cycle(store: &ProjectStore, args: &Args) -> Result<Value, CoreError> {
    let (context, today) = cycle_context(store, args)?;
    let suggested = sprint::suggest(&context.cycles, &today)?;
    let name = args.text("name").filter(|name| !name.trim().is_empty()).unwrap_or(suggested.name);
    free_name(context.cycles.iter().map(|cycle| cycle.name.as_str()), &name, "Sprint", &context.project.key)?;
    let start = args.text("start").filter(|date| !date.trim().is_empty());
    let end = args.text("end").filter(|date| !date.trim().is_empty());
    let (start, end) = match (start, end) {
        (Some(start), Some(end)) => (start, end),
        // A start alone keeps the default length.
        (Some(start), None) => {
            let end = sprint::date_text(sprint::day_number(start.trim())? + sprint::DEFAULT_SPRINT_DAYS - 1);
            (start, end)
        }
        (None, Some(end)) => (suggested.start_date, end),
        (None, None) => (suggested.start_date, suggested.end_date),
    };
    let goal = args.text("goal").unwrap_or_default();
    let cycle = together(store, || {
        let cycle = store.create_cycle(context.project.id.clone(), name, start.trim().into(), end.trim().into())?;
        if goal.trim().is_empty() { Ok(cycle) } else { store.update_cycle(Cycle { goal, ..cycle }) }
    })?;
    cycle_answer(store, context.project, &cycle.id, &today)
}

fn update_cycle(store: &ProjectStore, args: &Args) -> Result<Value, CoreError> {
    let (context, today) = cycle_context(store, args)?;
    let cycle = context.cycle(&args.required("cycle")?, &today)?.clone();
    let name = args.text("name").filter(|name| !name.trim().is_empty()).unwrap_or_else(|| cycle.name.clone());
    let others = context.cycles.iter().filter(|other| other.id != cycle.id).map(|other| other.name.as_str());
    free_name(others, &name, "Sprint", &context.project.key)?;
    let edited = Cycle {
        name,
        start_date: args
            .text("start")
            .filter(|d| !d.trim().is_empty())
            .map_or(cycle.start_date.clone(), |d| d.trim().into()),
        end_date: args.text("end").filter(|d| !d.trim().is_empty()).map_or(cycle.end_date.clone(), |d| d.trim().into()),
        goal: args.text("goal").unwrap_or_else(|| cycle.goal.clone()),
        ..cycle
    };
    let saved = store.update_cycle(edited)?;
    cycle_answer(store, context.project, &saved.id, &today)
}

fn start_cycle(store: &ProjectStore, args: &Args) -> Result<Value, CoreError> {
    let (context, today) = cycle_context(store, args)?;
    let wanted = args.text("cycle").filter(|name| !name.trim().is_empty());
    let cycle = match wanted {
        Some(name) => context.cycle(&name, &today)?,
        // The running sprint, else the next planned one.
        None => sprint::current(&context.cycles, &today)
            .filter(|cycle| sprint::state(cycle, &today) != sprint::CycleState::Overdue)
            .or_else(|| sprint::next_after(&context.cycles, None, &today))
            .ok_or_else(|| {
                CoreError::invalid(format!(
                    "{} has no planned sprint. Add one with `openboard cycle-add {}`.",
                    context.project.key, context.project.key
                ))
            })?,
    };
    let started = store.start_cycle(cycle.id.clone(), today.clone())?;
    cycle_answer(store, context.project, &started.id, &today)
}

/// `cycle_report`: the report with names people see (`WEB-12`, sprint names) and rounded numbers.
fn cycle_report(store: &ProjectStore, args: &Args) -> Result<Value, CoreError> {
    let (context, today) = cycle_context(store, args)?;
    let cycle =
        context.cycle(&args.text("cycle").filter(|s| !s.trim().is_empty()).unwrap_or("current".into()), &today)?;
    let report = store.cycle_report(cycle.id.clone(), today)?;
    let round = |value: f64, places: i32| (value * 10f64.powi(places)).round() / 10f64.powi(places);
    Ok(json!({
        "name": report.cycle.name,
        "project": context.project.key,
        "start": report.cycle.start_date,
        "end": report.cycle.end_date,
        "goal": report.cycle.goal,
        "state": report.state.as_str(),
        "status": report.status.as_str(),
        "summary": report.summary,
        "today": report.today,
        "days_total": report.days_total,
        "days_elapsed": report.days_elapsed,
        "days_left": report.days_left,
        "scope": report.scope,
        "done": report.done,
        "remaining": report.scope - report.done,
        "expected": round(report.expected, 1),
        "velocity": report.velocity.map(|v| round(v, 2)),
        "projected_done": report.projected_done.map(|p| round(p, 1)),
        "shortfall": report.shortfall,
        "projected_finish": report.projected_finish,
        "burnup": report.days.iter().map(|day| json!({
            "date": day.date, "scope": day.scope, "done": day.done, "ideal": round(day.ideal, 1),
        })).collect::<Vec<_>>(),
        "suggestions": report.suggestions.iter().map(|s| json!({
            "kind": s.kind.as_str(), "task": s.task_key, "title": s.title, "reason": s.reason,
        })).collect::<Vec<_>>(),
    }))
}

/// `next`, `backlog` (or `none`), or a sprint's name.
fn carry_from(context: &Context, to: &str, today: &str) -> Result<CycleCarry, CoreError> {
    Ok(match to.trim().to_lowercase().as_str() {
        "" | "next" => CycleCarry::Next,
        "backlog" | "none" => CycleCarry::Backlog,
        _ => CycleCarry::Cycle { id: context.cycle(to, today)?.id.clone() },
    })
}

fn complete_cycle(store: &ProjectStore, args: &Args) -> Result<Value, CoreError> {
    let (context, today) = cycle_context(store, args)?;
    let cycle =
        context.cycle(&args.text("cycle").filter(|s| !s.trim().is_empty()).unwrap_or("current".into()), &today)?;
    let carry = carry_from(&context, &args.text("to").unwrap_or_default(), &today)?;
    let completion = store.complete_cycle(cycle.id.clone(), carry, today.clone())?;
    let mut value = cycle_answer(store, context.project.clone(), &completion.completed.id, &today)?;
    value["moved_tasks"] = json!(completion.moved);
    value["moved_to"] = match &completion.target {
        Some(target) => json!(target.name),
        None if completion.moved > 0 => json!("backlog"),
        None => Value::Null,
    };
    Ok(value)
}

fn carry_cycle(store: &ProjectStore, args: &Args) -> Result<Value, CoreError> {
    let (context, today) = cycle_context(store, args)?;
    let from = context.cycle(&args.required("cycle")?, &today)?;
    let to = match carry_from(&context, &args.required("to")?, &today)? {
        CycleCarry::Backlog => None,
        CycleCarry::Cycle { id } => Some(id),
        CycleCarry::Next => Some(
            sprint::next_after(&context.cycles, Some(from), &today)
                .ok_or_else(|| CoreError::invalid(format!("No planned sprint after {}. Add one first.", from.name)))?
                .id
                .clone(),
        ),
    };
    let target = to.as_ref().and_then(|id| context.cycles.iter().find(|cycle| &cycle.id == id)).map(|c| c.name.clone());
    let moved = store.carry_unfinished(from.id.clone(), to)?;
    Ok(json!({ "from": from.name, "to": target.unwrap_or_else(|| "backlog".into()), "moved_tasks": moved }))
}

fn delete_cycle(store: &ProjectStore, args: &Args) -> Result<Value, CoreError> {
    let (context, today) = cycle_context(store, args)?;
    let cycle = context.cycle(&args.required("cycle")?, &today)?;
    store.delete_cycle(cycle.id.clone())?;
    Ok(json!({ "deleted": cycle.name, "project": context.project.key }))
}

fn next_task(store: &ProjectStore, args: &Args) -> Result<Value, CoreError> {
    let single_project = projects_single(args);
    let projects = match args.text("project").filter(|text| !text.trim().is_empty()) {
        Some(wanted) => vec![project_by_key(store, &wanted)?],
        None => store.projects(false)?,
    };
    let label_filter = args.text("label").filter(|text| !text.trim().is_empty());
    let module_filter = args.text("module").filter(|text| !text.trim().is_empty());
    let cycle_filter = args.text("cycle").filter(|text| !text.trim().is_empty());
    let today = today(args)?;

    let priority_rank = |priority: Priority| match priority {
        Priority::Urgent => 0_u8,
        Priority::High => 1,
        Priority::Medium => 2,
        Priority::Low => 3,
        _ => 4,
    };

    type RankKey = (u8, u8, String, i64, i64);
    let mut best: Option<(RankKey, Value)> = None;
    for project in projects {
        let context = Context::load(store, project)?;
        let label_id = match (&label_filter, single_project) {
            (Some(name), true) => context.label_ids(std::slice::from_ref(name))?.into_iter().next(),
            (Some(name), false) => {
                context.labels.iter().find(|l| l.name.eq_ignore_ascii_case(name.trim())).map(|l| l.id.clone())
            }
            (None, _) => None,
        };
        if label_filter.is_some() && label_id.is_none() {
            continue;
        }
        let module_id = match (&module_filter, single_project) {
            (Some(name), true) => context.module_id(name)?,
            (Some(name), false) => {
                context.modules.iter().find(|m| m.name.eq_ignore_ascii_case(name.trim())).map(|m| m.id.clone())
            }
            (None, _) => None,
        };
        if module_filter.is_some() && module_id.is_none() {
            continue;
        }
        let cycle_id = match (&cycle_filter, single_project) {
            (Some(name), true) => Some(context.cycle(name, &today)?.id.clone()),
            (Some(name), false) => context.cycle(name, &today).ok().map(|cycle| cycle.id.clone()),
            (None, _) => None,
        };
        if cycle_filter.is_some() && cycle_id.is_none() {
            continue;
        }
        let todo_lane_ids: Vec<&str> =
            context.lanes.iter().filter(|lane| lane.status == TaskStatus::Todo).map(|lane| lane.id.as_str()).collect();
        for task in store.tasks(context.project.id.clone())? {
            if task.archived_at.is_some() || !todo_lane_ids.contains(&task.lane_id.as_str()) {
                continue;
            }
            if let Some(ref id) = label_id
                && !task.label_ids.contains(id)
            {
                continue;
            }
            if let Some(ref id) = module_id
                && task.module_id.as_ref() != Some(id)
            {
                continue;
            }
            if let Some(ref id) = cycle_id
                && task.cycle_id.as_ref() != Some(id)
            {
                continue;
            }
            let due_missing = u8::from(task.due_date.is_none());
            let due_key = task.due_date.clone().unwrap_or_default();
            let key = (priority_rank(task.priority), due_missing, due_key, task.sort_order, task.created_at);
            if best.as_ref().is_none_or(|(best_key, _)| key < *best_key) {
                best = Some((key, context.task_json(&task, true)));
            }
        }
    }
    Ok(best.map(|(_, value)| value).unwrap_or(Value::Null))
}

fn projects_single(args: &Args) -> bool {
    args.text("project").is_some_and(|text| !text.trim().is_empty())
}

fn archive_task(store: &ProjectStore, args: &Args) -> Result<Value, CoreError> {
    let (context, task) = find_task(store, &args.required("id")?)?;
    Ok(context.task_json(&store.archive_task(task.id)?, true))
}

fn restore_task(store: &ProjectStore, args: &Args) -> Result<Value, CoreError> {
    let (context, task) = find_task(store, &args.required("id")?)?;
    Ok(context.task_json(&store.restore_task(task.id)?, true))
}

fn format_link_json(store: &ProjectStore, perspective_task_id: &str, link: &ItemLink) -> Result<Value, CoreError> {
    let outgoing = link.source_item == perspective_task_id;
    let target = match link.kind {
        LinkKind::Blocks | LinkKind::Relates => {
            let other_id = if outgoing { link.target_item.as_deref().unwrap_or("") } else { &link.source_item };
            task_key_by_id(store, other_id)?
        }
        LinkKind::Evidence => link.target_ref.clone().unwrap_or_default(),
    };
    let relation = match (link.kind, outgoing) {
        (LinkKind::Blocks, true) => "blocks",
        (LinkKind::Blocks, false) => "blocked_by",
        (LinkKind::Relates, _) => "relates",
        (LinkKind::Evidence, _) => "evidence",
    };
    Ok(json!({
        "id": link.id,
        "kind": link.kind.as_str(),
        "relation": relation,
        "target": target,
        "created_at": link.created_at,
    }))
}

fn task_key_by_id(store: &ProjectStore, task_id: &str) -> Result<String, CoreError> {
    let connection = store.connection();
    let Ok(task) = crate::db::task(&connection, task_id) else { return Ok(task_id.to_string()) };
    Ok(format!("{}-{}", crate::db::project(&connection, &task.project_id)?.key, task.number))
}

fn connection_json(store: &ProjectStore, link: &OutsideLink) -> Result<Value, CoreError> {
    Ok(json!({
        "id": task_key_by_id(store, &link.task_id)?,
        "connector": link.connector,
        "outside_id": link.outside_id,
        "url": link.url,
        "agreed": serde_json::from_str::<Value>(&link.agreed).unwrap_or(Value::Null),
        "updated_at": link.updated_at,
    }))
}

/// Reads or changes what a connector keeps on this device. `set` is an object, or `KEY=VALUE`
/// texts from the command, where a value that isn't JSON is taken as text. Answers with the state.
fn connector_state(store: &ProjectStore, args: &Args) -> Result<Value, CoreError> {
    let connector = args.required("connector")?;
    let mut set = std::collections::HashMap::new();
    let text_value = |value: &str| match serde_json::from_str::<Value>(value) {
        Ok(_) => value.to_string(),
        Err(_) => Value::String(value.to_string()).to_string(),
    };
    match args.0.get("set") {
        None | Some(Value::Null) => {}
        Some(Value::Object(map)) => set.extend(map.iter().map(|(key, value)| (key.clone(), value.to_string()))),
        Some(Value::Array(items)) => {
            for item in items {
                let pair = item
                    .as_str()
                    .and_then(|text| text.split_once('='))
                    .ok_or_else(|| CoreError::invalid(format!("--set takes KEY=VALUE, not {item}.")))?;
                set.insert(pair.0.trim().to_string(), text_value(pair.1));
            }
        }
        Some(_) => return Err(CoreError::invalid("'set' is an object of keys and values.")),
    }
    if let Some(position) = args.0.get("position").filter(|value| !value.is_null()) {
        let seq = match position {
            Value::String(text) => text.trim().parse::<i64>().ok(),
            other => other.as_i64(),
        };
        let seq = seq.ok_or_else(|| CoreError::invalid("'position' is a change number (`seq`), 0 or more."))?;
        set.insert("position".into(), seq.to_string());
    }
    let unset = args.list("unset").unwrap_or_default();
    let clear = args.flag("clear");
    let state = if set.is_empty() && unset.is_empty() && !clear {
        store.connector_state(connector.clone())?
    } else {
        store.set_connector_state(connector.clone(), set, unset, clear)?
    };
    let mut values: Map<String, Value> =
        state.into_iter().map(|(key, value)| (key, serde_json::from_str(&value).unwrap_or(Value::Null))).collect();
    let position = values.remove("position").unwrap_or(json!(0));
    Ok(json!({ "connector": normalize_agent(&connector)?, "position": position, "values": values }))
}

fn connect_task(store: &ProjectStore, args: &Args) -> Result<Value, CoreError> {
    let (_, task) = find_task(store, &args.required("id")?)?;
    let url = args.text("url").unwrap_or_default();
    let link = store.connect_task(task.id, args.required("connector")?, args.required("outside_id")?, url)?;
    connection_json(store, &link)
}

fn list_connections(store: &ProjectStore, args: &Args) -> Result<Value, CoreError> {
    let connector = args.text("connector").filter(|name| !name.trim().is_empty());
    let links = match (args.text("outside_id").filter(|id| !id.trim().is_empty()), args.text("id")) {
        (Some(outside_id), _) => {
            let connector = connector.ok_or_else(|| CoreError::invalid("'outside_id' needs 'connector'."))?;
            store.outside_link(connector, outside_id)?.into_iter().collect()
        }
        (None, Some(id)) if !id.trim().is_empty() => {
            store.outside_links(Some(find_task(store, &id)?.1.id), connector)?
        }
        (None, _) => store.outside_links(None, connector)?,
    };
    Ok(json!(links.iter().map(|link| connection_json(store, link)).collect::<Result<Vec<_>, _>>()?))
}

fn set_connection_state(store: &ProjectStore, args: &Args) -> Result<Value, CoreError> {
    let (_, task) = find_task(store, &args.required("id")?)?;
    let agreed = args.text("agreed").ok_or_else(|| CoreError::invalid("'agreed' is required (empty clears)."))?;
    let link = store.set_outside_state(task.id, args.required("connector")?, agreed)?;
    connection_json(store, &link)
}

fn link_task(store: &ProjectStore, args: &Args) -> Result<Value, CoreError> {
    let (_, source) = find_task(store, &args.required("id")?)?;
    let kind_str = args.required("kind")?.trim().to_lowercase();
    let kind = LinkKind::parse(&kind_str).ok_or_else(|| {
        CoreError::invalid(format!("Link kind '{kind_str}' is not one of blocks, relates, evidence."))
    })?;
    let target_arg = args.required("target")?;
    let link = match kind {
        LinkKind::Blocks | LinkKind::Relates => {
            let (_, target) = find_task(store, &target_arg)?;
            store.create_item_link(source.id.clone(), kind, Some(target.id), None)?
        }
        LinkKind::Evidence => store.create_item_link(source.id.clone(), kind, None, Some(target_arg))?,
    };
    format_link_json(store, &source.id, &link)
}

fn unlink_task(store: &ProjectStore, args: &Args) -> Result<Value, CoreError> {
    let (_, task) = find_task(store, &args.required("id")?)?;
    let link_id = args.required("link_id")?;
    let links = store.item_links(Some(task.id.clone()))?;
    if !links.iter().any(|l| l.id == link_id) {
        return Err(CoreError::not_found(&link_id));
    }
    store.delete_item_link(link_id.clone())?;
    Ok(json!({ "unlinked": link_id }))
}

fn format_attachment_json(store: &ProjectStore, attachment: &Attachment) -> Value {
    let path = store.attachment_path(attachment.id.clone()).ok();
    let exists = path.as_deref().is_some_and(|p| std::fs::symlink_metadata(p).is_ok_and(|meta| meta.is_file()));
    json!({
        "id": attachment.id,
        "filename": attachment.filename,
        "mime_type": attachment.mime_type,
        "size_bytes": attachment.size_bytes,
        "created_at": attachment.created_at,
        "path": path,
        "exists": exists,
    })
}

fn list_attachments(store: &ProjectStore, args: &Args) -> Result<Value, CoreError> {
    let (_, task) = find_task(store, &args.required("id")?)?;
    let attachments = store.attachments(task.id)?;
    Ok(json!(attachments.iter().map(|attachment| format_attachment_json(store, attachment)).collect::<Vec<_>>()))
}

fn add_attachment(store: &ProjectStore, args: &Args) -> Result<Value, CoreError> {
    let (_, task) = find_task(store, &args.required("id")?)?;
    let path = args.required("path")?;
    let filename = match args.0.get("filename") {
        None | Some(Value::Null) => None,
        Some(Value::String(text)) => Some(text.clone()),
        Some(_) => return Err(CoreError::invalid("'filename' must be a string.")),
    };
    let attachment = store.add_attachment(task.id, path, filename)?;
    Ok(format_attachment_json(store, &attachment))
}

fn remove_attachment(store: &ProjectStore, args: &Args) -> Result<Value, CoreError> {
    let (_, task) = find_task(store, &args.required("id")?)?;
    let attachment_id = args.required("attachment_id")?;
    let attachments = store.attachments(task.id)?;
    if !attachments.iter().any(|attachment| attachment.id == attachment_id) {
        return Err(CoreError::not_found(&attachment_id));
    }
    store.remove_attachment(attachment_id.clone())?;
    Ok(json!({ "detached": attachment_id }))
}

fn import_file(store: &ProjectStore, args: &Args) -> Result<Value, CoreError> {
    let project = project_by_key(store, &args.required("project")?)?;
    let path = args.required("path")?;
    let content =
        std::fs::read_to_string(&path).map_err(|err| CoreError::invalid(format!("Could not read '{path}': {err}")))?;
    let imported = store.import_external(project.id, content)?;
    Ok(json!({ "project": project.key, "imported": imported }))
}

fn delete_task(store: &ProjectStore, args: &Args) -> Result<Value, CoreError> {
    let (context, task) = find_task(store, &args.required("id")?)?;
    let id = format!("{}-{}", context.project.key, task.number);
    store.delete_task(task.id)?;
    Ok(json!({ "deleted": id }))
}

/// The command's `export`: the whole store, or one project, in the export file format. Written to
/// `file` when given, otherwise returned as the answer.
fn export_data(store: &ProjectStore, args: &Args) -> Result<Value, CoreError> {
    let json = match args.text("project").filter(|key| !key.is_empty()) {
        Some(key) => store.export_project_json(project_by_key(store, &key)?.id)?,
        None => store.export_json()?,
    };
    let exported: Value = serde_json::from_str(&json).map_err(|error| CoreError::invalid(error.to_string()))?;
    let Some(file) = args.text("file").filter(|file| !file.is_empty()) else { return Ok(exported) };
    std::fs::write(&file, json)?;
    let count = |key: &str| exported[key].as_array().map_or(0, Vec::len);
    Ok(json!({ "exported": file, "projects": count("projects"), "tasks": count("tasks") }))
}

/// The command's `import`: adds an export file's items, overwriting those with the same id, or with
/// `replace` deletes everything first.
fn import_data(store: &ProjectStore, args: &Args) -> Result<Value, CoreError> {
    let file = args.required("file")?;
    let json = std::fs::read_to_string(&file)?;
    let replace = args.0.get("replace").and_then(Value::as_bool).unwrap_or(false);
    let mode = if replace { ImportMode::Replace } else { ImportMode::Merge };
    let summary = store.import_json(json, mode)?;
    let files = store.restore_attachments(file.clone()).map_err(|error| CoreError::Storage {
        message: format!("The items were imported, but some attached files couldn't be brought back: {error}"),
    })?;
    Ok(json!({
        "imported": file,
        "mode": if replace { "replace" } else { "merge" },
        "projects": summary.projects,
        "tasks": summary.tasks,
        "attachments_restored": files.copied,
        "attachments_missing": files.missing,
    }))
}

// MARK: MCP

/// Answers one MCP (JSON-RPC 2.0) message. Notifications get no answer.
pub fn handle_mcp(store: &Arc<ProjectStore>, message: &Value) -> Option<Value> {
    let id = message.get("id").cloned();
    let method = message.get("method").and_then(Value::as_str).unwrap_or("");
    let params = message.get("params").cloned().unwrap_or(Value::Null);
    let result = match method {
        "initialize" => {
            let client = params
                .get("clientInfo")
                .and_then(|info| info.get("name"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .unwrap_or("mcp");
            store.set_actor(client);
            Ok(json!({
                "protocolVersion": params.get("protocolVersion").and_then(Value::as_str).unwrap_or("2025-06-18"),
                "capabilities": { "tools": {} },
                "serverInfo": { "name": "openboard", "version": env!("CARGO_PKG_VERSION") },
                "instructions": guide(),
            }))
        }
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({
            "tools": TOOLS.iter().map(|tool| json!({
                "name": tool.name,
                "description": tool.description,
                "inputSchema": (tool.schema)(),
            })).collect::<Vec<_>>()
        })),
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
            // Tool errors are answers the agent can read and fix, not protocol errors.
            let (text, is_error) = if let Some(tool) = TOOLS.iter().find(|tool| tool.name == name) {
                match missing_argument(tool, &args).map_or_else(|| call(store, name, &args), Err) {
                    Ok(value) => (serde_json::to_string_pretty(&value).unwrap_or_default(), false),
                    Err(error) => (error.to_string(), true),
                }
            } else {
                (format!("Unknown tool '{name}'."), true)
            };
            Ok(json!({ "content": [{ "type": "text", "text": text }], "isError": is_error }))
        }
        _ if id.is_none() => return None,
        _ => Err(json!({ "code": -32601, "message": format!("Method not found: {method}") })),
    };
    let id = id?;
    Some(match result {
        Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
        Err(error) => json!({ "jsonrpc": "2.0", "id": id, "error": error }),
    })
}

/// The first argument the tool's schema requires that the call leaves out, as an error. The command
/// line skips this check: there a person may release a claim without naming its agent.
fn missing_argument(tool: &Tool, args: &Value) -> Option<CoreError> {
    let schema = (tool.schema)();
    let required = schema.get("required").and_then(Value::as_array)?;
    required.iter().filter_map(Value::as_str).find_map(|key| {
        let given = args.get(key).is_some_and(|value| !value.is_null() && value.as_str() != Some(""));
        (!given).then(|| CoreError::invalid(format!("'{key}' is required.")))
    })
}

// MARK: Command line

/// What a command line asks for.
#[derive(Debug, PartialEq)]
pub enum Command {
    Help,
    Mcp,
    Tool(&'static str, Value),
    /// The change feed as JSON lines, from after `since`, without what `skip_device` made; `follow`
    /// keeps printing new ones. With `connector`, it starts from that connector's saved position
    /// (unless `since` is given) and leaves out what the connector wrote itself.
    Changes {
        since: Option<i64>,
        follow: bool,
        skip_device: String,
        connector: String,
    },
    /// Change lines from another device or a connector, read from stdin.
    Apply,
    /// Tool calls as JSON lines on stdin, run in one transaction.
    Batch,
    /// `openboard connector …`, its words as given.
    Connector(Vec<String>),
    /// Delete needs `--yes`; without it the command explains instead.
    Refused(String),
}

/// An argument that is an option name (`--force`), not a value. Values like `--- notes` or `-1` pass.
fn looks_like_option(value: &str) -> bool {
    value.strip_prefix("--").is_some_and(|name| {
        name.starts_with(|c: char| c.is_ascii_lowercase()) && name.chars().all(|c| c.is_ascii_lowercase() || c == '-')
    })
}

/// Turns `openboard edit WEB-12 --title X --add-label Bug` into a tool and its arguments. `--store`
/// is taken out before this.
pub fn parse_command(args: &[String]) -> Result<Command, CoreError> {
    let Some((command, rest)) = args.split_first() else { return Ok(Command::Help) };
    if command == "connector" {
        return Ok(Command::Connector(rest.to_vec()));
    }
    let mut positional = Vec::new();
    let mut options = Map::new();
    let mut index = 0;
    while index < rest.len() {
        let arg = &rest[index];
        if let Some(name) = arg.strip_prefix("--") {
            let key = name.replace('-', "_");
            match key.as_str() {
                "all" | "top" | "yes" | "archived" | "force" | "replace" | "follow" | "blocked" | "clear" => {
                    options.insert(key, json!(true));
                }
                "no_due" => {
                    options.insert("due".into(), json!(""));
                }
                "no_commit_id" => {
                    options.insert("commit_id".into(), json!(""));
                }
                "no_module" => {
                    options.insert("module".into(), json!(""));
                }
                "no_cycle" => {
                    options.insert("cycle".into(), json!(""));
                }
                _ => {
                    let value = rest
                        .get(index + 1)
                        .filter(|value| !looks_like_option(value))
                        .ok_or_else(|| CoreError::invalid(format!("--{name} needs a value.")))?;
                    index += 1;
                    let key = match key.as_str() {
                        "label" => "labels".to_string(),
                        "add_label" => "add_labels".to_string(),
                        "remove_label" => "remove_labels".to_string(),
                        _ => key,
                    };
                    if key == "set" || key == "unset" {
                        let list = options.entry(key).or_insert_with(|| json!([]));
                        if let Some(items) = list.as_array_mut() {
                            items.push(json!(value));
                        }
                    } else if key.ends_with("labels") {
                        let list = options.entry(key).or_insert_with(|| json!([]));
                        if let Some(items) = list.as_array_mut() {
                            items.extend(value.split(',').map(|part| json!(part.trim())));
                        }
                    } else if key == "limit" {
                        options.insert(
                            key,
                            json!(value.parse::<u64>().map_err(|_| CoreError::invalid("--limit takes a number."))?),
                        );
                    } else {
                        options.insert(key, json!(value));
                    }
                }
            }
        } else {
            positional.push(arg.clone());
        }
        index += 1;
    }
    let need = |count: usize, usage: &str| -> Result<(), CoreError> {
        if positional.len() < count { Err(CoreError::invalid(format!("Usage: openboard {usage}"))) } else { Ok(()) }
    };
    // Commands on one item take exactly its id, so a stray word (`--force false`) is refused instead
    // of dropped.
    let exactly = |count: usize, usage: &str| -> Result<(), CoreError> {
        need(count, usage)?;
        match positional.get(count) {
            Some(extra) => Err(CoreError::invalid(format!("Unexpected '{extra}'. Usage: openboard {usage}"))),
            None => Ok(()),
        }
    };
    let tool = match command.as_str() {
        "help" | "--help" | "-h" => return Ok(Command::Help),
        "mcp" => return Ok(Command::Mcp),
        "projects" => "list_projects",
        "repository" => {
            need(2, "repository <PROJECT> <ABSOLUTE_PATH> (empty path unlinks)")?;
            options.insert("project".into(), json!(positional[0]));
            options.insert("path".into(), json!(positional[1]));
            "set_project_repository"
        }
        "import-file" => {
            need(2, "import-file <PROJECT> <PATH>")?;
            options.insert("project".into(), json!(positional[0]));
            options.insert("path".into(), json!(positional[1..].join(" ")));
            "import_file"
        }
        "tasks" => {
            need(1, "tasks <PROJECT> [--status S] [--label L] [--module M] [--agent A] [--session S] [--all]")?;
            options.insert("project".into(), json!(positional[0]));
            if options.remove("all").is_some() {
                options.insert("include_done".into(), json!(true));
            }
            "list_tasks"
        }
        "next" => {
            if let Some(project) = positional.first() {
                options.insert("project".into(), json!(project));
            }
            if let Some(Value::Array(labels)) = options.remove("labels")
                && let Some(first) = labels.into_iter().next()
            {
                options.insert("label".into(), first);
            }
            "next_task"
        }
        "show" => {
            exactly(1, "show <ID>")?;
            options.insert("id".into(), json!(positional[0]));
            "get_task"
        }
        "history" => {
            exactly(1, "history <ID OR PROJECT> [--actor NAME]")?;
            options.insert("id".into(), json!(positional[0]));
            "get_history"
        }
        "restore-change" => {
            exactly(1, "restore-change <CHANGE>")?;
            options.insert("change".into(), json!(positional[0]));
            "restore_change"
        }
        "search" => {
            need(1, "search <WORDS> [--limit N]")?;
            options.insert("query".into(), json!(positional.join(" ")));
            "search_tasks"
        }
        "add" => {
            need(
                2,
                "add <PROJECT> <TITLE> [--notes …] [--status …] [--priority …] [--type …] [--due …] [--label …] [--module …]",
            )?;
            options.insert("project".into(), json!(positional[0]));
            options.insert("title".into(), json!(positional[1..].join(" ")));
            "create_task"
        }
        "label-add" => {
            need(2, "label-add <PROJECT> <NAME> [--color blue]")?;
            options.insert("project".into(), json!(positional[0]));
            options.insert("name".into(), json!(positional[1..].join(" ")));
            "create_label"
        }
        "module-add" => {
            need(2, "module-add <PROJECT> <NAME> [--description …]")?;
            options.insert("project".into(), json!(positional[0]));
            options.insert("name".into(), json!(positional[1..].join(" ")));
            "create_module"
        }
        "project-add" => {
            need(1, "project-add <NAME> [--key WEB] [--icon …] [--color blue]")?;
            options.insert("name".into(), json!(positional.join(" ")));
            "create_project"
        }
        "project-edit" => {
            exactly(1, "project-edit <PROJECT> [--name …] [--key …] [--icon …] [--color …] [--notes …]")?;
            options.insert("project".into(), json!(positional[0]));
            "update_project"
        }
        "lane-add" => {
            need(2, "lane-add <PROJECT> <NAME> --status todo|doing|done [--index N]")?;
            options.insert("project".into(), json!(positional[0]));
            options.insert("name".into(), json!(positional[1..].join(" ")));
            "create_lane"
        }
        "lane-edit" => {
            exactly(2, "lane-edit <PROJECT> <LANE> [--name …] [--status todo|doing|done] [--index N]")?;
            options.insert("project".into(), json!(positional[0]));
            options.insert("lane".into(), json!(positional[1]));
            "update_lane"
        }
        "label-edit" => {
            exactly(2, "label-edit <PROJECT> <LABEL> [--name …] [--color …]")?;
            options.insert("project".into(), json!(positional[0]));
            options.insert("label".into(), json!(positional[1]));
            "update_label"
        }
        "module-edit" => {
            exactly(2, "module-edit <PROJECT> <MODULE> [--name …] [--description …]")?;
            options.insert("project".into(), json!(positional[0]));
            options.insert("module".into(), json!(positional[1]));
            "update_module"
        }
        "cycles" => {
            exactly(1, "cycles <PROJECT> [--all]")?;
            options.insert("project".into(), json!(positional[0]));
            if options.remove("all").is_some() {
                options.insert("include_completed".into(), json!(true));
            }
            "list_cycles"
        }
        "cycle-add" => {
            need(1, "cycle-add <PROJECT> [NAME] [--start YYYY-MM-DD] [--end YYYY-MM-DD] [--goal …]")?;
            options.insert("project".into(), json!(positional[0]));
            if positional.len() > 1 {
                options.insert("name".into(), json!(positional[1..].join(" ")));
            }
            "create_cycle"
        }
        "cycle-edit" => {
            exactly(2, "cycle-edit <PROJECT> <SPRINT> [--name …] [--start …] [--end …] [--goal …]")?;
            options.insert("project".into(), json!(positional[0]));
            options.insert("cycle".into(), json!(positional[1]));
            "update_cycle"
        }
        "cycle-report" => {
            need(1, "cycle-report <PROJECT> [SPRINT] [--today YYYY-MM-DD]")?;
            options.insert("project".into(), json!(positional[0]));
            if positional.len() > 1 {
                options.insert("cycle".into(), json!(positional[1..].join(" ")));
            }
            "cycle_report"
        }
        "cycle-start" | "cycle-complete" => {
            need(
                1,
                &format!(
                    "{command} <PROJECT> [SPRINT]{}",
                    if command == "cycle-complete" { " [--to next|backlog|SPRINT]" } else { "" }
                ),
            )?;
            options.insert("project".into(), json!(positional[0]));
            if positional.len() > 1 {
                options.insert("cycle".into(), json!(positional[1..].join(" ")));
            }
            if command == "cycle-start" { "start_cycle" } else { "complete_cycle" }
        }
        "cycle-carry" => {
            exactly(3, "cycle-carry <PROJECT> <FROM SPRINT> <next|backlog|SPRINT>")?;
            options.insert("project".into(), json!(positional[0]));
            options.insert("cycle".into(), json!(positional[1]));
            options.insert("to".into(), json!(positional[2]));
            "carry_cycle"
        }
        "cycle-delete" => {
            exactly(2, "cycle-delete <PROJECT> <SPRINT> --yes")?;
            if options.remove("yes").is_none() {
                return Ok(Command::Refused(format!(
                    "Deleting sprint {} can't be undone (its tasks stay, out of any sprint). Run `openboard cycle-delete {} \"{}\" --yes` to confirm.",
                    positional[1], positional[0], positional[1]
                )));
            }
            options.insert("project".into(), json!(positional[0]));
            options.insert("cycle".into(), json!(positional[1]));
            "delete_cycle"
        }
        "edit" => {
            need(1, "edit <ID> [--title …] [--notes …] [--append-notes …] [--status …] [--priority …] [--label …] …")?;
            options.insert("id".into(), json!(positional[0]));
            "update_task"
        }
        "move" => {
            need(2, "move <ID> <LANE OR STATUS>")?;
            options.insert("id".into(), json!(positional[0]));
            options.insert("status".into(), json!(positional[1..].join(" ")));
            "update_task"
        }
        "done" => {
            exactly(1, "done <ID>")?;
            options.insert("id".into(), json!(positional[0]));
            options.insert("status".into(), json!("done"));
            "update_task"
        }
        "claim" => {
            exactly(1, "claim <ID> --agent <NAME> [--claim <KEY>] [--force]")?;
            options.insert("id".into(), json!(positional[0]));
            "claim_task"
        }
        "release" => {
            exactly(1, "release <ID> [--agent <NAME> --claim <KEY>]")?;
            options.insert("id".into(), json!(positional[0]));
            "release_task"
        }
        "archive" | "restore" => {
            exactly(1, &format!("{command} <ID>"))?;
            options.insert("id".into(), json!(positional[0]));
            if command == "archive" { "archive_task" } else { "restore_task" }
        }
        "link" => {
            need(3, "link <ID> <blocks|relates|evidence> <TARGET>")?;
            options.insert("id".into(), json!(positional[0]));
            options.insert("kind".into(), json!(positional[1]));
            options.insert("target".into(), json!(positional[2..].join(" ")));
            "link_task"
        }
        "unlink" => {
            need(2, "unlink <ID> <LINK_ID>")?;
            options.insert("id".into(), json!(positional[0]));
            options.insert("link_id".into(), json!(positional[1]));
            "unlink_task"
        }
        "attach" => {
            need(2, "attach <ID> <PATH> [--name FILENAME]")?;
            options.insert("id".into(), json!(positional[0]));
            options.insert("path".into(), json!(positional[1..].join(" ")));
            if let Some(name) = options.remove("name") {
                options.insert("filename".into(), name);
            }
            "add_attachment"
        }
        "attachments" => {
            exactly(1, "attachments <ID>")?;
            options.insert("id".into(), json!(positional[0]));
            "list_attachments"
        }
        "detach" => {
            exactly(2, "detach <ID> <ATTACHMENT_ID>")?;
            options.insert("id".into(), json!(positional[0]));
            options.insert("attachment_id".into(), json!(positional[1]));
            "remove_attachment"
        }
        "connect" => {
            exactly(3, "connect <ID> <CONNECTOR> <OUTSIDE_ID> [--url URL]")?;
            options.insert("id".into(), json!(positional[0]));
            options.insert("connector".into(), json!(positional[1]));
            options.insert("outside_id".into(), json!(positional[2]));
            "connect_task"
        }
        "connections" => {
            if positional.len() > 1 {
                return Err(CoreError::invalid(format!(
                    "Unexpected '{}'. Usage: openboard connections [<ID>] [--connector NAME] [--outside-id ID]",
                    positional[1]
                )));
            }
            if let Some(id) = positional.first() {
                options.insert("id".into(), json!(id));
            }
            "list_connections"
        }
        "connect-state" => {
            exactly(3, "connect-state <ID> <CONNECTOR> <JSON OBJECT> (empty clears)")?;
            options.insert("id".into(), json!(positional[0]));
            options.insert("connector".into(), json!(positional[1]));
            options.insert("agreed".into(), json!(positional[2]));
            "set_connection_state"
        }
        "disconnect" => {
            exactly(2, "disconnect <ID> <CONNECTOR>")?;
            options.insert("id".into(), json!(positional[0]));
            options.insert("connector".into(), json!(positional[1]));
            "disconnect_task"
        }
        "delete" => {
            exactly(1, "delete <ID> --yes")?;
            if options.remove("yes").is_none() {
                return Ok(Command::Refused(format!(
                    "Deleting {} can't be undone. Run `openboard delete {} --yes` to confirm.",
                    positional[0], positional[0]
                )));
            }
            options.insert("id".into(), json!(positional[0]));
            "delete_task"
        }
        "changes" => {
            exactly(0, "changes [--since SEQ] [--follow] [--skip-device ID] [--connector NAME]")?;
            let since = match options.get("since").and_then(Value::as_str) {
                Some(text) => Some(
                    text.parse::<i64>()
                        .ok()
                        .filter(|seq| *seq >= 0)
                        .ok_or_else(|| CoreError::invalid("--since takes a change number (`seq`), 0 or more."))?,
                ),
                None => None,
            };
            let connector = match options.remove("connector") {
                Some(Value::String(name)) => normalize_agent(&name)?,
                _ => String::new(),
            };
            let follow = options.remove("follow").is_some();
            options.remove("since");
            let skip_device = match options.remove("skip_device") {
                Some(Value::String(device)) if crate::clock::is_device_id(&device) => device,
                Some(_) => return Err(CoreError::invalid("--skip-device takes a device id (16 hex characters).")),
                None => String::new(),
            };
            if let Some(other) = options.keys().next() {
                return Err(CoreError::invalid(format!(
                    "Unexpected --{}. Usage: openboard changes [--since SEQ] [--follow] [--skip-device ID] [--connector NAME]",
                    other.replace('_', "-")
                )));
            }
            return Ok(Command::Changes { since, follow, skip_device, connector });
        }
        "apply" => {
            exactly(0, "apply < CHANGES (JSON lines from `openboard changes` on another device)")?;
            if let Some(other) = options.keys().next() {
                return Err(CoreError::invalid(format!(
                    "Unexpected --{}. Usage: openboard apply < CHANGES",
                    other.replace('_', "-")
                )));
            }
            return Ok(Command::Apply);
        }
        "discard-changes" => {
            exactly(0, "discard-changes --after SEQ")?;
            "discard_changes"
        }
        "connector-state" => {
            exactly(1, "connector-state <CONNECTOR> [--position SEQ] [--set KEY=VALUE]… [--unset KEY]… [--clear]")?;
            options.insert("connector".into(), json!(positional[0]));
            "connector_state"
        }
        "batch" => {
            exactly(0, "batch < CALLS (JSON lines: {\"tool\": \"update_task\", \"args\": {…}})")?;
            if let Some(other) = options.keys().next() {
                return Err(CoreError::invalid(format!(
                    "Unexpected --{}. Usage: openboard batch < CALLS",
                    other.replace('_', "-")
                )));
            }
            return Ok(Command::Batch);
        }
        "export" => {
            if let Some(extra) = positional.get(1) {
                return Err(CoreError::invalid(format!(
                    "Unexpected '{extra}'. Usage: openboard export [FILE] [--project PROJECT]"
                )));
            }
            if let Some(file) = positional.first() {
                options.insert("file".into(), json!(file));
            }
            "export_data"
        }
        "import" => {
            exactly(1, "import <FILE> [--replace --yes]")?;
            if options.get("replace").is_some() && options.remove("yes").is_none() {
                return Ok(Command::Refused(format!(
                    "--replace deletes everything in the store before loading {}, and can't be undone. \
                     Run `openboard import {} --replace --yes` to confirm, or leave out --replace to add to it.",
                    positional[0], positional[0]
                )));
            }
            options.insert("file".into(), json!(positional[0]));
            "import_data"
        }
        other => return Err(CoreError::invalid(format!("Unknown command '{other}'. Run `openboard help`."))),
    };
    Ok(Command::Tool(tool, Value::Object(options)))
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_built_in_guide_stops_before_the_notes_for_code_changes() {
        let guide = super::guide();
        assert!(guide.starts_with("# Working with OpenBoard tasks"));
        assert!(guide.contains("## Where the data is"));
        assert!(!guide.contains("Working on OpenBoard's code"));
        assert!(!guide.contains("<!--"));
    }

    use super::*;
    use crate::store::IN_MEMORY;

    fn store() -> Arc<ProjectStore> {
        let store = ProjectStore::open(IN_MEMORY.into()).unwrap();
        let project = store.create_project("Website".into()).unwrap();
        let project = store.update_project(Project { key: "WEB".into(), ..project }).unwrap();
        store.create_label(project.id.clone(), "Bug".into(), "red".into()).unwrap();
        store.create_label(project.id.clone(), "Design".into(), "pink".into()).unwrap();
        store.create_module(project.id.clone(), "Launch".into(), String::new()).unwrap();
        store
    }

    fn run(store: &Arc<ProjectStore>, tool: &str, args: Value) -> Result<Value, CoreError> {
        call(store, tool, &args)
    }

    #[test]
    fn a_batch_saves_every_call_or_none() {
        let store = store();
        let calls = [
            json!({ "tool": "create_task", "args": { "project": "WEB", "title": "From GitHub", "labels": ["Bug"] } }),
            json!({ "tool": "connect_task", "args": { "id": "$1.id", "connector": "github", "outside_id": "o/r#1" } }),
            json!({ "tool": "update_task", "args": { "id": "$1.id", "priority": "high" } }),
            json!({ "tool": "get_task", "args": { "id": "$1.id" } }),
        ];
        let answers = run_batch(&store, &calls).unwrap();
        assert_eq!(answers.len(), 4);
        assert_eq!(answers[0]["id"], "WEB-1");
        // A later call sees what earlier ones wrote, inside the one transaction.
        assert_eq!(
            (&answers[3]["priority"], &answers[3]["outside_links"][0]["outside_id"]),
            (&json!("high"), &json!("o/r#1"))
        );
        assert_eq!(store.outside_links(None, None).unwrap().len(), 1);

        // The second call fails: the first is undone too, and the store takes writes again.
        let calls = [
            json!({ "tool": "create_task", "args": { "project": "WEB", "title": "Second" } }),
            json!({ "tool": "connect_task", "args": { "id": "$1.id", "connector": "github", "outside_id": "o/r#1" } }),
        ];
        let error = run_batch(&store, &calls).unwrap_err().to_string();
        assert!(error.contains("Call 2 (connect_task)") && error.contains("Nothing was saved"), "{error}");
        let open = run(&store, "list_tasks", json!({ "project": "WEB" })).unwrap();
        assert_eq!(open.as_array().unwrap().len(), 1);
        run(&store, "create_task", json!({ "project": "WEB", "title": "After" })).unwrap();

        for (calls, expected) in [
            (vec![json!({ "tool": "delete_task", "args": { "id": "WEB-1" } })], "isn't batched"),
            (vec![json!({ "args": {} })], "Each line"),
            (vec![json!({ "tool": "get_task", "args": { "id": "$2.id" } })], "hasn't run"),
            (
                vec![json!({ "tool": "list_projects" }), json!({ "tool": "get_task", "args": { "id": "$1.nope" } })],
                "no nope",
            ),
        ] {
            let error = run_batch(&store, &calls).unwrap_err().to_string();
            assert!(error.contains(expected), "{error}");
        }
        assert!(run_batch(&store, &[]).unwrap().is_empty());
        assert_eq!(parse_command(&argv("batch")).unwrap(), Command::Batch);
        assert!(parse_command(&argv("batch|--yes")).is_err());
    }

    #[test]
    fn a_connector_keeps_its_place_and_values_and_saves_them_with_its_writes() {
        let store = store();
        let empty = run(&store, "connector_state", json!({ "connector": "github" })).unwrap();
        assert_eq!(empty, json!({ "connector": "github", "position": 0, "values": {} }));
        let args =
            json!({ "connector": "GitHub", "position": "7", "set": ["cursor=abc", "count=3", "page={\"next\":2}"] });
        let state = run(&store, "connector_state", args).unwrap();
        assert_eq!(
            state,
            json!({ "connector": "github", "position": 7,
            "values": { "cursor": "abc", "count": 3, "page": { "next": 2 } } })
        );
        let state =
            run(&store, "connector_state", json!({ "connector": "github", "unset": ["count", "page"] })).unwrap();
        assert_eq!(state["values"], json!({ "cursor": "abc" }));
        for bad in [
            json!({ "position": -1 }),
            json!({ "position": "x" }),
            json!({ "set": ["novalue"] }),
            json!({ "set": ["=1"] }),
        ] {
            let mut args = bad.clone();
            args["connector"] = json!("github");
            assert!(run(&store, "connector_state", args).is_err(), "{bad}");
        }
        assert!(run(&store, "connector_state", json!({ "connector": "bad name" })).is_err());
        assert!(
            store
                .set_connector_state(
                    "github".into(),
                    [("big".into(), format!("\"{}\"", "x".repeat(70_000)))].into(),
                    vec![],
                    false
                )
                .is_err()
        );

        // The position goes with the writes of the same batch, or stays with them.
        let calls = [
            json!({ "tool": "create_task", "args": { "project": "WEB", "title": "Imported" } }),
            json!({ "tool": "connector_state", "args": { "connector": "github", "position": 99, "set": { "cursor": "def" } } }),
            json!({ "tool": "connect_task", "args": { "id": "$1.id", "connector": "github", "outside_id": "" } }),
        ];
        assert!(run_batch(&store, &calls).is_err());
        let state = run(&store, "connector_state", json!({ "connector": "github" })).unwrap();
        assert_eq!((&state["position"], &state["values"]["cursor"]), (&json!(7), &json!("abc")));
        run_batch(&store, &calls[..2]).unwrap();
        let state = run(&store, "connector_state", json!({ "connector": "github" })).unwrap();
        assert_eq!((&state["position"], &state["values"]["cursor"]), (&json!(99), &json!("def")));
        assert!(!TOOLS.iter().any(|tool| tool.name == "connector_state"), "for the command only");

        let Command::Tool(tool, args) =
            parse_command(&argv("connector-state|github|--position|5|--set|a=1|--set|b=x,y|--unset|c|--clear"))
                .unwrap()
        else {
            panic!()
        };
        assert_eq!(tool, "connector_state");
        assert_eq!(
            args,
            json!({ "connector": "github", "position": "5", "set": ["a=1", "b=x,y"], "unset": ["c"], "clear": true })
        );
        run(&store, "connector_state", json!({ "connector": "github", "clear": true })).unwrap();
        assert_eq!(run(&store, "connector_state", json!({ "connector": "github" })).unwrap()["position"], 0);
    }

    #[test]
    fn a_connector_reads_the_feed_without_its_own_writes() {
        let store = store();
        store.set_actor("github");
        run(&store, "create_task", json!({ "project": "WEB", "title": "From GitHub" })).unwrap();
        store.set_actor("cli");
        run(&store, "create_task", json!({ "project": "WEB", "title": "Made here" })).unwrap();
        let all = store.changes_for(0, 1000, "", "").unwrap();
        let others = store.changes_for(0, 1000, "", "github").unwrap();
        assert!(all.iter().any(|line| line["actor"] == "github"));
        assert!(!others.is_empty() && others.iter().all(|line| line["actor"] != "github"), "{others:#?}");
        assert!(others.len() < all.len());
    }

    #[test]
    fn projects_lanes_labels_and_modules_are_made_and_edited_from_the_command() {
        let store = store();
        let made =
            run(&store, "create_project", json!({ "name": "Mobile App", "key": "app", "color": "Teal" })).unwrap();
        assert_eq!((&made["key"], &made["color"]), (&json!("APP"), &json!("teal")));
        assert!(run(&store, "create_project", json!({ "name": "Other", "key": "APP" })).is_err());
        assert!(run(&store, "create_project", json!({ "name": "Other", "color": "plaid" })).is_err());
        let auto = run(&store, "create_project", json!({ "name": "Side Quest" })).unwrap();
        assert!(!auto["key"].as_str().unwrap().is_empty());

        let edited =
            run(&store, "update_project", json!({ "project": "APP", "name": "Phone App", "key": "PH" })).unwrap();
        assert_eq!(
            (&edited["name"], &edited["key"], &edited["color"]),
            (&json!("Phone App"), &json!("PH"), &json!("teal"))
        );
        assert!(run(&store, "update_project", json!({ "project": "PH", "key": "WEB" })).is_err());

        let lanes = |value: &Value| -> Vec<String> {
            value["lanes"]
                .as_array()
                .unwrap()
                .iter()
                .map(|lane| format!("{}:{}", lane["name"].as_str().unwrap(), lane["status"].as_str().unwrap()))
                .collect()
        };
        let added =
            run(&store, "create_lane", json!({ "project": "PH", "name": "Review", "status": "in progress" })).unwrap();
        assert_eq!(lanes(&added), ["Backlog:backlog", "To Do:todo", "In Progress:doing", "Review:doing", "Done:done"]);
        let first =
            run(&store, "create_lane", json!({ "project": "PH", "name": "Inbox", "status": "todo", "index": "0" }))
                .unwrap();
        assert_eq!(lanes(&first)[1], "Inbox:todo");
        for bad in [
            json!({ "project": "PH", "name": "review", "status": "doing" }),
            json!({ "project": "PH", "name": "Later", "status": "backlog" }),
            json!({ "project": "PH", "name": "Later", "status": "someday" }),
        ] {
            assert!(run(&store, "create_lane", bad.clone()).is_err(), "{bad}");
        }

        // A task in the lane follows its new type; name, type, and place change together.
        run(&store, "create_task", json!({ "project": "PH", "title": "Check", "status": "Review" })).unwrap();
        let edited = run(
            &store,
            "update_lane",
            json!({ "project": "PH", "lane": "review", "name": "QA", "status": "done", "index": 9 }),
        )
        .unwrap();
        assert_eq!(lanes(&edited).last().unwrap(), "QA:done");
        let moved = run(&store, "get_task", json!({ "id": "PH-1" })).unwrap();
        assert_eq!((&moved["lane"], &moved["status"]), (&json!("QA"), &json!("done")));
        assert!(run(&store, "update_lane", json!({ "project": "PH", "lane": "doing" })).is_err(), "edits name a lane");
        // A refused part leaves the rest unsaved.
        assert!(
            run(
                &store,
                "update_lane",
                json!({ "project": "PH", "lane": "QA", "name": "Shipped", "status": "backlog" })
            )
            .is_err()
        );
        assert!(
            lanes(&run(&store, "update_lane", json!({ "project": "PH", "lane": "QA" })).unwrap())
                .contains(&"QA:done".to_string())
        );

        let label = run(
            &store,
            "update_label",
            json!({ "project": "WEB", "label": "bug", "name": "Defect", "color": "orange" }),
        )
        .unwrap();
        assert_eq!((&label["name"], &label["color"]), (&json!("Defect"), &json!("orange")));
        assert!(run(&store, "update_label", json!({ "project": "WEB", "label": "Defect", "name": "design" })).is_err());
        assert!(run(&store, "update_label", json!({ "project": "WEB", "label": "Defect", "color": "plaid" })).is_err());
        let module =
            run(&store, "update_module", json!({ "project": "WEB", "module": "launch", "description": "v1" })).unwrap();
        assert_eq!((&module["name"], &module["description"]), (&json!("Launch"), &json!("v1")));
        assert!(run(&store, "update_module", json!({ "project": "WEB", "module": "Nope" })).is_err());

        for tool in ["create_project", "update_project", "create_lane", "update_lane", "update_label", "update_module"]
        {
            assert!(!TOOLS.iter().any(|listed| listed.name == tool), "{tool} is for the command only");
        }
        let Command::Tool(tool, args) =
            parse_command(&argv("lane-add|WEB|Code|Review|--status|doing|--index|2")).unwrap()
        else {
            panic!()
        };
        assert_eq!(
            (tool, args),
            ("create_lane", json!({ "project": "WEB", "name": "Code Review", "status": "doing", "index": "2" }))
        );
        let Command::Tool(tool, args) = parse_command(&argv("project-add|Mobile|App|--key|APP")).unwrap() else {
            panic!()
        };
        assert_eq!((tool, args), ("create_project", json!({ "name": "Mobile App", "key": "APP" })));
        assert!(parse_command(&argv("lane-edit|WEB")).is_err());
        assert!(parse_command(&argv("label-edit|WEB|Bug|extra")).is_err());
    }

    #[test]
    fn export_and_import_go_through_a_file() {
        let store = store();
        run(&store, "create_task", json!({ "project": "WEB", "title": "Ship it", "labels": ["Bug"] })).unwrap();
        let dir = std::env::temp_dir().join(format!("openboard-export-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("backup.json").to_string_lossy().into_owned();

        // Without a file the export is the answer itself; with one it's written and summed up.
        let answer = run(&store, "export_data", json!({})).unwrap();
        assert_eq!(answer["format"], "openboard");
        let written = run(&store, "export_data", json!({ "file": file, "project": "WEB" })).unwrap();
        assert_eq!((written["projects"].as_u64(), written["tasks"].as_u64()), (Some(1), Some(1)));
        assert!(run(&store, "export_data", json!({ "project": "NOPE" })).is_err());

        let empty = ProjectStore::open(IN_MEMORY.into()).unwrap();
        let imported = run(&empty, "import_data", json!({ "file": file })).unwrap();
        assert_eq!((imported["mode"].as_str(), imported["tasks"].as_u64()), (Some("merge"), Some(1)));
        let task = run(&empty, "get_task", json!({ "id": "WEB-1" })).unwrap();
        assert_eq!((task["title"].as_str(), task["labels"][0].as_str()), (Some("Ship it"), Some("Bug")));

        // Replace drops what the file doesn't have.
        run(&empty, "create_task", json!({ "project": "WEB", "title": "Only here" })).unwrap();
        run(&empty, "import_data", json!({ "file": file, "replace": true })).unwrap();
        assert!(run(&empty, "get_task", json!({ "id": "WEB-2" })).is_err());

        assert!(run(&empty, "import_data", json!({ "file": dir.join("missing.json") })).is_err());
        assert!(!TOOLS.iter().any(|tool| tool.name == "export_data" || tool.name == "import_data"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn commit_resolution_precedes_creation_and_date_is_read_only() {
        let store = store();
        let (path, id) = crate::git::test_repository();
        run(&store, "set_project_repository", json!({"project":"WEB", "path":path})).unwrap();
        assert!(run(&store, "create_task", json!({"project":"WEB", "title":"Bad", "commit_id":"deadbeef"})).is_err());
        let created =
            run(&store, "create_task", json!({"project":"WEB", "title":"Good", "commit_id":&id[..7]})).unwrap();
        assert_eq!(created["id"], "WEB-1");
        assert_eq!(created["commit_id"], id);
        assert_eq!(created["commit_date"], "2026-12-06T12:34:56+05:30");
        assert!(run(&store, "update_task", json!({"id":"WEB-1", "commit_date":"2026-12-01"})).is_err());
        let cleared = run(&store, "update_task", json!({"id":"WEB-1", "commit_id":""})).unwrap();
        assert!(cleared["commit_id"].is_null() && cleared["commit_date"].is_null());
        std::fs::remove_dir_all(path).unwrap();
    }

    #[test]
    fn agents_create_edit_and_move_tasks_by_names() {
        let store = store();
        let created = run(
            &store,
            "create_task",
            json!({
                "project": "web", "title": "Fix the header", "priority": "high", "type": "bug",
                "labels": ["bug"], "module": "launch", "due": "2026-12-01", "notes": "Repro on Safari."
            }),
        )
        .unwrap();
        assert_eq!(created["id"], "WEB-1");
        assert_eq!((created["status"].as_str(), created["lane"].as_str()), (Some("todo"), Some("To Do")));
        assert_eq!((created["priority"].as_str(), created["type"].as_str()), (Some("high"), Some("bug")));
        assert_eq!(created["labels"], json!(["Bug"]));
        assert_eq!(created["module"], "Launch");

        let updated = run(
            &store,
            "update_task",
            json!({
                "id": "web-1", "title": "Fix the sticky header", "append_notes": "Also on Chrome.",
                "add_labels": ["Design"], "remove_labels": ["Bug"], "status": "In Progress", "due": ""
            }),
        )
        .unwrap();
        assert_eq!(updated["title"], "Fix the sticky header");
        assert_eq!(updated["notes"], "Repro on Safari.\n\nAlso on Chrome.");
        assert_eq!(updated["labels"], json!(["Design"]));
        assert_eq!(updated["status"], "doing");
        assert_eq!(updated["due"], Value::Null);

        let task = run(&store, "get_task", json!({ "id": "WEB-1" })).unwrap();
        let fields: Vec<&str> =
            task["history"].as_array().unwrap().iter().filter_map(|c| c["field"].as_str()).collect();
        for field in ["created", "title", "notes", "labels", "status", "due date", "priority", "type", "module"] {
            assert!(fields.contains(&field), "history has no {field}: {fields:?}");
        }

        let web = store.projects(false).unwrap().remove(0);
        store.create_lane(web.id.clone(), "Review".into(), TaskStatus::Doing).unwrap();
        run(
            &store,
            "create_task",
            json!({ "project": "WEB", "title": "In review", "status": "Review", "labels": "Bug" }),
        )
        .unwrap();
        let doing = run(&store, "list_tasks", json!({ "project": "WEB", "status": "doing" })).unwrap();
        assert_eq!(doing.as_array().unwrap().len(), 2, "doing covers In Progress and Review: {doing}");
        assert_eq!(
            run(&store, "list_tasks", json!({ "project": "WEB", "status": "review" }))
                .unwrap()
                .as_array()
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            run(&store, "list_tasks", json!({ "project": "WEB", "labels": ["Bug"] })).unwrap()[0]["id"],
            "WEB-2"
        );
        assert!(run(&store, "list_tasks", json!({ "project": "WEB", "label": "Nope" })).is_err());
        run(&store, "delete_task", json!({ "id": "WEB-2" })).unwrap();

        run(&store, "update_task", json!({ "id": "WEB-1", "status": "done" })).unwrap();
        assert_eq!(run(&store, "list_tasks", json!({ "project": "WEB" })).unwrap(), json!([]));
        assert_eq!(
            run(&store, "list_tasks", json!({ "project": "WEB", "include_done": true }))
                .unwrap()
                .as_array()
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            run(&store, "list_tasks", json!({ "project": "WEB", "status": "done" })).unwrap().as_array().unwrap().len(),
            1
        );
        assert_eq!(run(&store, "search_tasks", json!({ "query": "sticky" })).unwrap()[0]["id"], "WEB-1");
        assert_eq!(run(&store, "list_projects", json!({})).unwrap()[0]["done_tasks"], 1);
    }

    #[test]
    fn looking_up_one_task_does_not_decode_the_others() {
        let store = store();
        for title in ["First", "Second"] {
            run(&store, "create_task", json!({ "project": "WEB", "title": title })).unwrap();
        }
        // An unreadable priority makes a whole-project lookup fail without relying on timings.
        store.connection().execute("UPDATE task SET priority = 'unknown' WHERE number = 2", []).unwrap();
        assert_eq!(run(&store, "get_task", json!({ "id": "WEB-1" })).unwrap()["title"], "First");
        assert!(matches!(run(&store, "get_task", json!({ "id": "WEB-2" })), Err(CoreError::Storage { .. })));
    }

    #[test]
    fn bad_names_explain_what_exists_and_change_nothing() {
        let store = store();
        let error =
            run(&store, "create_task", json!({ "project": "WEB", "title": "X", "labels": ["Nope"] })).unwrap_err();
        assert!(error.to_string().contains("Labels: Bug, Design"), "{error}");
        assert!(
            run(&store, "list_tasks", json!({ "project": "WEB", "include_done": true }))
                .unwrap()
                .as_array()
                .unwrap()
                .is_empty()
        );

        assert!(
            run(&store, "create_task", json!({ "project": "NOPE", "title": "X" }))
                .unwrap_err()
                .to_string()
                .contains("WEB (Website)")
        );
        assert!(run(&store, "get_task", json!({ "id": "WEB" })).unwrap_err().to_string().contains("look like WEB-12"));
        assert!(run(&store, "update_task", json!({ "id": "WEB-9" })).is_err());
        assert!(
            run(&store, "create_task", json!({ "project": "WEB", "title": "X", "status": "later" }))
                .unwrap_err()
                .to_string()
                .contains("Lanes:")
        );
        assert!(run(&store, "create_task", json!({ "project": "WEB", "title": "X", "priority": "huge" })).is_err());
        assert!(run(&store, "create_task", json!({ "project": "WEB", "title": "X", "due": "2026-13-01" })).is_err());
        assert!(run(&store, "create_task", json!({ "project": "WEB", "title": "  " })).is_err());
        assert!(
            run(&store, "list_tasks", json!({ "project": "WEB", "include_done": true }))
                .unwrap()
                .as_array()
                .unwrap()
                .is_empty()
        );

        run(&store, "create_task", json!({ "project": "WEB", "title": "Keep" })).unwrap();
        // Archive hides it, get_task still finds it, restore brings it back.
        assert_eq!(run(&store, "archive_task", json!({ "id": "WEB-1" })).unwrap()["archived"], true);
        assert!(run(&store, "list_tasks", json!({ "project": "WEB" })).unwrap().as_array().unwrap().is_empty());
        assert_eq!(run(&store, "list_tasks", json!({ "project": "WEB", "archived": true })).unwrap()[0]["id"], "WEB-1");
        assert_eq!(run(&store, "get_task", json!({ "id": "WEB-1" })).unwrap()["archived"], true);
        assert!(run(&store, "restore_task", json!({ "id": "WEB-1" })).unwrap().get("archived").is_none());
        assert_eq!(run(&store, "list_tasks", json!({ "project": "WEB" })).unwrap().as_array().unwrap().len(), 1);
        assert_eq!(run(&store, "delete_task", json!({ "id": "WEB-1" })).unwrap()["deleted"], "WEB-1");
        assert!(!TOOLS.iter().any(|tool| tool.name == "delete_task"));
        for tool in ["connect_task", "list_connections", "set_connection_state", "disconnect_task"] {
            assert!(!TOOLS.iter().any(|listed| listed.name == tool), "{tool} is for the command only");
        }
    }

    fn argv(line: &str) -> Vec<String> {
        line.split('|').map(str::to_string).collect()
    }

    #[test]
    fn agents_claim_filter_block_and_release_by_names() {
        let store = store();
        run(&store, "create_task", json!({ "project": "WEB", "title": "Fix header" })).unwrap();
        run(&store, "create_task", json!({ "project": "WEB", "title": "Write copy" })).unwrap();

        let claimed = run(&store, "claim_task", json!({ "id": "WEB-1", "agent": "claude" })).unwrap();
        let key = claimed["claim"].as_str().unwrap().to_string();
        assert_eq!((claimed["status"].as_str(), claimed["lane"].as_str()), (Some("doing"), Some("In Progress")));
        // Only the claiming session gets the key.
        assert!(run(&store, "get_task", json!({ "id": "WEB-1" })).unwrap().get("claim").is_none());
        assert_eq!((claimed["agent"].as_str(), claimed["agent_session"].as_str()), (Some("claude"), Some("working")));

        let error = run(&store, "claim_task", json!({ "id": "WEB-1", "agent": "codex" })).unwrap_err().to_string();
        assert!(error.contains("held by claude (working)"), "{error}");

        let mine =
            run(&store, "list_tasks", json!({ "project": "WEB", "agent": "claude", "session": "working" })).unwrap();
        assert_eq!(mine.as_array().unwrap().len(), 1);
        assert_eq!(mine[0]["id"], "WEB-1");
        assert!(run(&store, "list_tasks", json!({ "project": "WEB", "session": "busy" })).is_err());

        // The filter also answers to the field's own name.
        let held = run(&store, "list_tasks", json!({ "project": "WEB", "agent_session": "blocked" })).unwrap();
        assert_eq!(held.as_array().unwrap().len(), 0);

        let blocked = run(
            &store,
            "update_task",
            json!({ "id": "WEB-1", "agent_session": "blocked", "agent": "claude", "claim": key }),
        )
        .unwrap();
        assert_eq!(blocked["agent_session"], "blocked");
        let error =
            run(&store, "update_task", json!({ "id": "WEB-1", "agent_session": "working" })).unwrap_err().to_string();
        assert!(error.contains("needs agent"), "{error}");
        let error = run(
            &store,
            "update_task",
            json!({ "id": "WEB-1", "agent_session": "working", "agent": "codex", "claim": key }),
        )
        .unwrap_err()
        .to_string();
        assert!(error.contains("held by claude, not codex"), "{error}");
        assert!(
            run(
                &store,
                "update_task",
                json!({ "id": "WEB-2", "agent_session": "blocked", "agent": "claude", "claim": key })
            )
            .is_err()
        );
        assert!(
            run(&store, "update_task", json!({ "id": "WEB-1", "agent_session": "idle", "agent": "claude" })).is_err()
        );
        // Names come as strings only, and a blank one is refused rather than read as "anyone".
        assert!(run(&store, "claim_task", json!({ "id": "WEB-2", "agent": true })).is_err());
        assert!(run(&store, "release_task", json!({ "id": "WEB-1", "agent": "" })).is_err());

        let error = run(&store, "release_task", json!({ "id": "WEB-1", "agent": "codex" })).unwrap_err().to_string();
        assert!(error.contains("held by claude, not codex"), "{error}");
        let released = run(&store, "release_task", json!({ "id": "WEB-1", "agent": "claude", "claim": key })).unwrap();
        assert_eq!(released["agent_session"], "idle");
        let taken = run(&store, "claim_task", json!({ "id": "WEB-1", "agent": "codex" })).unwrap();
        assert_eq!(taken["agent"], "codex");

        let done = run(&store, "update_task", json!({ "id": "WEB-1", "status": "done" })).unwrap();
        assert_eq!(done["agent"], "codex");
        assert!(done.get("agent_session").is_none(), "{done}");

        // The archived list takes the same filters.
        run(&store, "claim_task", json!({ "id": "WEB-2", "agent": "claude" })).unwrap();
        run(&store, "archive_task", json!({ "id": "WEB-1" })).unwrap();
        run(&store, "archive_task", json!({ "id": "WEB-2" })).unwrap();
        let archived =
            run(&store, "list_tasks", json!({ "project": "WEB", "archived": true, "agent": "codex" })).unwrap();
        assert_eq!(archived.as_array().unwrap().iter().map(|t| t["id"].clone()).collect::<Vec<_>>(), ["WEB-1"]);
    }

    #[test]
    fn mcp_requires_the_agent_to_release() {
        let store = store();
        run(&store, "create_task", json!({ "project": "WEB", "title": "Fix header" })).unwrap();
        let claimed = run(&store, "claim_task", json!({ "id": "WEB-1", "agent": "claude" })).unwrap();
        let call = |args: Value| {
            let message = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                "params": { "name": "release_task", "arguments": args } });
            handle_mcp(&store, &message).unwrap()["result"].clone()
        };
        let refused = call(json!({ "id": "WEB-1" }));
        assert_eq!(refused["isError"], true);
        assert!(refused["content"][0]["text"].as_str().unwrap().contains("'agent' is required"), "{refused}");
        let refused = call(json!({ "id": "WEB-1", "agent": "claude" }));
        assert!(refused["content"][0]["text"].as_str().unwrap().contains("'claim' is required"), "{refused}");
        assert_eq!(call(json!({ "id": "WEB-1", "agent": "claude", "claim": claimed["claim"] }))["isError"], false);
    }

    #[test]
    fn claim_and_release_command_lines() {
        assert_eq!(
            parse_command(&argv("claim|WEB-3|--agent|claude|--force")).unwrap(),
            Command::Tool("claim_task", json!({ "id": "WEB-3", "agent": "claude", "force": true }))
        );
        assert_eq!(
            parse_command(&argv("release|WEB-3")).unwrap(),
            Command::Tool("release_task", json!({ "id": "WEB-3" }))
        );
        assert_eq!(
            parse_command(&argv("tasks|WEB|--agent|codex|--session|blocked")).unwrap(),
            Command::Tool("list_tasks", json!({ "project": "WEB", "agent": "codex", "session": "blocked" }))
        );
        assert_eq!(
            parse_command(&argv("edit|WEB-3|--agent-session|blocked|--agent|claude")).unwrap(),
            Command::Tool("update_task", json!({ "id": "WEB-3", "agent_session": "blocked", "agent": "claude" }))
        );
        assert!(parse_command(&argv("claim")).is_err());
        // A stray word or a missing value is refused instead of read some other way.
        assert!(parse_command(&argv("claim|WEB-3|--agent|claude|--force|false")).is_err());
        assert!(parse_command(&argv("claim|WEB-3|--agent|--force")).is_err());
        assert!(parse_command(&argv("release|WEB-3|WEB-4")).is_err());
        // Values that only start with dashes still pass.
        assert_eq!(
            parse_command(&argv("edit|WEB-3|--notes|--- draft")).unwrap(),
            Command::Tool("update_task", json!({ "id": "WEB-3", "notes": "--- draft" }))
        );
    }

    #[test]
    fn command_lines_become_tool_calls() {
        assert_eq!(parse_command(&[]).unwrap(), Command::Help);
        assert_eq!(
            parse_command(&argv("add|WEB|Fix the header|--label|Bug,Design|--priority|high|--top")).unwrap(),
            Command::Tool(
                "create_task",
                json!({
                    "project": "WEB", "title": "Fix the header", "labels": ["Bug", "Design"], "priority": "high", "top": true
                })
            )
        );
        assert_eq!(
            parse_command(&argv("edit|WEB-1|--add-label|Bug|--add-label|Docs|--no-due|--append-notes|Done.")).unwrap(),
            Command::Tool(
                "update_task",
                json!({ "id": "WEB-1", "add_labels": ["Bug", "Docs"], "due": "", "append_notes": "Done." })
            )
        );
        assert_eq!(
            parse_command(&argv("move|WEB-1|In|Progress")).unwrap(),
            Command::Tool("update_task", json!({ "id": "WEB-1", "status": "In Progress" }))
        );
        assert_eq!(
            parse_command(&argv("tasks|WEB|--all")).unwrap(),
            Command::Tool("list_tasks", json!({ "project": "WEB", "include_done": true }))
        );
        assert!(matches!(parse_command(&argv("delete|WEB-1")).unwrap(), Command::Refused(_)));
        assert_eq!(
            parse_command(&argv("archive|WEB-1")).unwrap(),
            Command::Tool("archive_task", json!({ "id": "WEB-1" }))
        );
        assert_eq!(
            parse_command(&argv("restore|WEB-1")).unwrap(),
            Command::Tool("restore_task", json!({ "id": "WEB-1" }))
        );
        assert_eq!(
            parse_command(&argv("tasks|WEB|--archived")).unwrap(),
            Command::Tool("list_tasks", json!({ "project": "WEB", "archived": true }))
        );
        assert_eq!(
            parse_command(&argv("delete|WEB-1|--yes")).unwrap(),
            Command::Tool("delete_task", json!({ "id": "WEB-1" }))
        );
        assert_eq!(parse_command(&argv("export")).unwrap(), Command::Tool("export_data", json!({})));
        assert_eq!(
            parse_command(&argv("export|backup.json|--project|WEB")).unwrap(),
            Command::Tool("export_data", json!({ "file": "backup.json", "project": "WEB" }))
        );
        assert!(parse_command(&argv("export|a.json|b.json")).is_err());
        assert_eq!(
            parse_command(&argv("import|backup.json")).unwrap(),
            Command::Tool("import_data", json!({ "file": "backup.json" }))
        );
        assert!(matches!(parse_command(&argv("import|backup.json|--replace")).unwrap(), Command::Refused(_)));
        assert_eq!(
            parse_command(&argv("import|backup.json|--replace|--yes")).unwrap(),
            Command::Tool("import_data", json!({ "file": "backup.json", "replace": true }))
        );
        assert!(parse_command(&argv("import")).is_err());
        assert_eq!(
            parse_command(&argv("changes")).unwrap(),
            Command::Changes { since: None, follow: false, skip_device: String::new(), connector: String::new() }
        );
        assert_eq!(
            parse_command(&argv("changes|--connector|GitHub")).unwrap(),
            Command::Changes { since: None, follow: false, skip_device: String::new(), connector: "github".into() }
        );
        assert!(parse_command(&argv("changes|--connector|no way")).is_err());
        assert_eq!(
            parse_command(&argv("changes|--skip-device|0123456789abcdef")).unwrap(),
            Command::Changes {
                since: None,
                follow: false,
                skip_device: "0123456789abcdef".into(),
                connector: String::new()
            }
        );
        assert!(parse_command(&argv("changes|--skip-device|me")).is_err());
        assert_eq!(parse_command(&argv("apply")).unwrap(), Command::Apply);
        assert!(parse_command(&argv("apply|file.jsonl")).is_err());
        assert_eq!(
            parse_command(&argv("changes|--since|42|--follow")).unwrap(),
            Command::Changes { since: Some(42), follow: true, skip_device: String::new(), connector: String::new() }
        );
        assert!(parse_command(&argv("changes|--since|-1")).is_err());
        assert!(parse_command(&argv("changes|--since|x")).is_err());
        assert!(parse_command(&argv("changes|--all")).is_err());
        assert!(parse_command(&argv("changes|extra")).is_err());
        assert!(parse_command(&argv("add|WEB")).is_err());
        assert!(parse_command(&argv("edit|WEB-1|--title")).is_err());
        assert!(parse_command(&argv("frobnicate")).is_err());
        let Command::Tool(tool, args) = parse_command(&argv("history|WEB-3|--actor|codex")).unwrap() else { panic!() };
        assert_eq!((tool, &args), ("get_history", &json!({ "id": "WEB-3", "actor": "codex" })));
        let Command::Tool(tool, args) = parse_command(&argv("restore-change|t12")).unwrap() else { panic!() };
        assert_eq!((tool, &args), ("restore_change", &json!({ "change": "t12" })));
        assert!(parse_command(&argv("restore-change")).is_err());
    }

    #[test]
    fn sprints_are_planned_run_and_completed_from_the_command() {
        let store = store();
        let today = "2026-12-24"; // a Thursday
        let cmd = |line: &str| -> Result<Value, CoreError> {
            let Command::Tool(tool, mut args) = parse_command(&argv(line)).unwrap() else { panic!("{line}") };
            args["today"] = json!(today);
            call(&store, tool, &args)
        };

        // Defaults: Sprint 1, two weeks from next Monday.
        let first = cmd("cycle-add|WEB|--goal|Ship the beta").unwrap();
        assert_eq!(
            (&first["name"], &first["start"], &first["end"], &first["state"], &first["goal"]),
            (
                &json!("Sprint 1"),
                &json!("2026-12-28"),
                &json!("2027-01-10"),
                &json!("planned"),
                &json!("Ship the beta")
            )
        );
        let second = cmd("cycle-add|WEB").unwrap();
        assert_eq!((&second["name"], &second["start"]), (&json!("Sprint 2"), &json!("2027-01-11")));
        assert!(cmd("cycle-add|WEB|sprint 2").unwrap_err().to_string().contains("already exists"));
        let custom = cmd("cycle-add|WEB|Polish|--start|2027-02-01").unwrap();
        assert_eq!(custom["end"], "2027-02-14", "a start alone keeps two weeks");
        assert!(cmd("cycle-add|WEB|Bad|--start|2027-03-10|--end|2027-03-01").is_err());

        // Tasks join sprints by name, current, or next; unknown names list the real ones.
        let task = cmd("add|WEB|Serve|drills|--cycle|current").unwrap();
        assert_eq!(task["cycle"], "Sprint 1");
        let missing = cmd("add|WEB|X|--cycle|Sprint 9").unwrap_err().to_string();
        assert!(missing.contains("Sprints: Sprint 1, Sprint 2, Polish"), "{missing}");
        cmd("add|WEB|Court|booking|--cycle|Sprint 1").unwrap();
        cmd("add|WEB|Loose|end").unwrap();
        let in_sprint = cmd("tasks|WEB|--cycle|Sprint 1").unwrap();
        assert_eq!(in_sprint.as_array().unwrap().len(), 2);
        assert_eq!(cmd("edit|WEB-3|--cycle|next").unwrap()["cycle"], "Sprint 2");
        assert!(cmd("edit|WEB-3|--no-cycle").unwrap().get("cycle").is_none());

        // Start pulls Sprint 1 to today; only one runs at a time.
        let started = cmd("cycle-start|WEB").unwrap();
        assert_eq!(
            (&started["name"], &started["start"], &started["state"]),
            (&json!("Sprint 1"), &json!(today), &json!("active"))
        );
        assert!(cmd("cycle-start|WEB|Sprint 2").unwrap_err().to_string().contains("Sprint 1 is running"));
        let listed = cmd("cycles|WEB").unwrap();
        assert_eq!(listed[0]["current"], true);
        assert_eq!((&listed[0]["open_tasks"], &listed[0]["done_tasks"]), (&json!(2), &json!(0)));
        assert_eq!(cmd("next|WEB|--cycle|current").unwrap()["cycle"], "Sprint 1");

        // Finish one, complete the sprint: the other moves to Sprint 2.
        cmd("done|WEB-2").unwrap();
        let completed = cmd("cycle-complete|WEB").unwrap();
        assert_eq!(
            (&completed["state"], &completed["moved_tasks"], &completed["moved_to"]),
            (&json!("completed"), &json!(1), &json!("Sprint 2"))
        );
        assert_eq!(cmd("show|WEB-1").unwrap()["cycle"], "Sprint 2");
        assert_eq!(cmd("cycles|WEB").unwrap().as_array().unwrap().len(), 2, "completed sprints are hidden");
        assert_eq!(cmd("cycles|WEB|--all").unwrap().as_array().unwrap().len(), 3);

        // Carry without completing, edit, and delete (which needs --yes and isn't batched).
        let carried = cmd("cycle-carry|WEB|Sprint 2|backlog").unwrap();
        assert_eq!(carried, json!({ "from": "Sprint 2", "to": "backlog", "moved_tasks": 1 }));
        let edited = cmd("cycle-edit|WEB|Polish|--name|Polish week|--goal|").unwrap();
        assert_eq!((&edited["name"], &edited["goal"]), (&json!("Polish week"), &json!("")));
        assert!(matches!(parse_command(&argv("cycle-delete|WEB|Polish week")).unwrap(), Command::Refused(_)));
        assert_eq!(cmd("cycle-delete|WEB|Polish week|--yes").unwrap()["deleted"], "Polish week");
        let batch =
            run_batch(&store, &[json!({ "tool": "delete_cycle", "args": { "project": "WEB", "cycle": "Sprint 2" } })]);
        assert!(batch.is_err());
        assert_eq!(cmd("projects").unwrap()[0]["cycles"], json!(["Sprint 2"]));
    }

    #[test]
    fn mcp_lists_tools_and_answers_calls() {
        let store = store();
        let init = handle_mcp(&store, &json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-06-18" } })).unwrap();
        assert_eq!(init["result"]["serverInfo"]["name"], "openboard");
        assert!(init["result"]["instructions"].as_str().unwrap().contains("WEB-12"));
        assert!(handle_mcp(&store, &json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })).is_none());

        let list = handle_mcp(&store, &json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" })).unwrap();
        let names: Vec<&str> =
            list["result"]["tools"].as_array().unwrap().iter().filter_map(|t| t["name"].as_str()).collect();
        assert_eq!(
            names,
            [
                "set_project_repository",
                "list_projects",
                "list_tasks",
                "next_task",
                "get_task",
                "search_tasks",
                "create_task",
                "create_tasks",
                "create_label",
                "create_module",
                "list_cycles",
                "create_cycle",
                "update_cycle",
                "start_cycle",
                "complete_cycle",
                "carry_cycle",
                "cycle_report",
                "update_task",
                "claim_task",
                "release_task",
                "archive_task",
                "restore_task",
                "link_task",
                "unlink_task",
                "list_attachments",
                "add_attachment",
                "remove_attachment",
                "get_history",
                "restore_change"
            ]
        );

        let created = handle_mcp(
            &store,
            &json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/call",
            "params": { "name": "create_task", "arguments": { "project": "WEB", "title": "From MCP" } } }),
        )
        .unwrap();
        assert_eq!(created["result"]["isError"], false);
        assert!(created["result"]["content"][0]["text"].as_str().unwrap().contains("WEB-1"));

        let refused = handle_mcp(
            &store,
            &json!({ "jsonrpc": "2.0", "id": 4, "method": "tools/call",
            "params": { "name": "delete_task", "arguments": { "id": "WEB-1" } } }),
        )
        .unwrap();
        assert_eq!(refused["result"]["isError"], true);
        let bad = handle_mcp(
            &store,
            &json!({ "jsonrpc": "2.0", "id": 5, "method": "tools/call",
            "params": { "name": "update_task", "arguments": { "id": "WEB-1", "priority": "huge" } } }),
        )
        .unwrap();
        assert_eq!(bad["result"]["isError"], true);
        let unknown = handle_mcp(&store, &json!({ "jsonrpc": "2.0", "id": 6, "method": "resources/list" })).unwrap();
        assert_eq!(unknown["error"]["code"], -32601);
    }

    #[test]
    fn history_records_actor_for_app_cli_and_mcp() {
        let store = store();
        let project = store.projects(false).unwrap().remove(0);
        let todo = store.lanes(project.id.clone()).unwrap().into_iter().find(|l| l.status == TaskStatus::Todo).unwrap();

        // App edits leave actor empty (meaning "you").
        let task = store.create_task(todo.id, "Initial".into(), false).unwrap();
        assert_eq!(store.task_history(task.id.clone()).unwrap()[0].actor, "");

        // MCP initialize captures clientInfo.name and attaches it to changes.
        let _ = handle_mcp(
            &store,
            &json!({
                "jsonrpc": "2.0", "id": 1, "method": "initialize",
                "params": { "protocolVersion": "2025-06-18", "clientInfo": { "name": "claude-code", "version": "1.0" } }
            }),
        );
        let _ = handle_mcp(
            &store,
            &json!({
                "jsonrpc": "2.0", "id": 2, "method": "tools/call",
                "params": { "name": "update_task", "arguments": { "id": "WEB-1", "title": "By MCP" } }
            }),
        );

        // CLI actor uses OPENBOARD_ACTOR when set, falling back to "cli".
        assert_eq!(crate::cli::cli_actor_from(None), "cli");
        assert_eq!(crate::cli::cli_actor_from(Some("  ".into())), "cli");
        assert_eq!(crate::cli::cli_actor_from(Some("codex".into())), "codex");

        store.set_actor(crate::cli::cli_actor_from(Some("codex".into())));
        let _ = call(&store, "update_task", &json!({ "id": "WEB-1", "title": "By CLI" })).unwrap();

        let history = store.task_history(task.id.clone()).unwrap();
        let summary: Vec<(&str, &str)> = history.iter().map(|c| (c.field.as_str(), c.actor.as_str())).collect();
        assert_eq!(summary, vec![("title", "codex"), ("title", "claude-code"), ("created", "")]);

        let shown = call(&store, "get_task", &json!({ "id": "WEB-1" })).unwrap();
        assert_eq!(shown["history"][0]["actor"], "codex");
        assert_eq!(shown["history"][1]["actor"], "claude-code");
        assert_eq!(shown["history"][2]["actor"], "");
    }

    #[test]
    fn agents_link_unlink_and_filter_blocked_tasks() {
        let store = store();
        run(&store, "create_task", json!({ "project": "WEB", "title": "First" })).unwrap();
        run(&store, "create_task", json!({ "project": "WEB", "title": "Second" })).unwrap();

        let cmd = parse_command(&["link".into(), "WEB-1".into(), "blocks".into(), "WEB-2".into()]).unwrap();
        let Command::Tool(tool, args) = cmd else { panic!("expected link_task") };
        let link = run(&store, tool, args).unwrap();
        assert_eq!(link["relation"], "blocks");
        assert_eq!(link["target"], "WEB-2");

        let ev =
            run(&store, "link_task", json!({ "id": "WEB-1", "kind": "evidence", "target": "https://example.com" }))
                .unwrap();
        assert_eq!(ev["kind"], "evidence");

        let blocked = run(&store, "list_tasks", json!({ "project": "WEB", "blocked": true })).unwrap();
        assert_eq!(blocked.as_array().unwrap().len(), 1);
        assert_eq!(blocked[0]["id"], "WEB-2");
        assert_eq!(blocked[0]["blocked"], true);

        let shown = run(&store, "get_task", json!({ "id": "WEB-2" })).unwrap();
        assert_eq!(shown["blocked"], true);
        assert_eq!(shown["links"][0]["relation"], "blocked_by");
        assert_eq!(shown["links"][0]["target"], "WEB-1");

        let unlink_id = link["id"].as_str().unwrap().to_string();
        run(&store, "unlink_task", json!({ "id": "WEB-2", "link_id": unlink_id })).unwrap();
        let blocked_after = run(&store, "list_tasks", json!({ "project": "WEB", "blocked": true })).unwrap();
        assert!(blocked_after.as_array().unwrap().is_empty());
    }

    #[test]
    fn agents_can_create_labels_modules_and_batch_tasks() {
        let store = ProjectStore::open(":memory:".into()).unwrap();
        store.create_project("Web".into()).unwrap();

        let label =
            call(&store, "create_label", &json!({ "project": "WEB", "name": "Perf", "color": "orange" })).unwrap();
        assert_eq!(label["name"], "Perf");
        assert_eq!(label["color"], "orange");

        let module =
            call(&store, "create_module", &json!({ "project": "WEB", "name": "Checkout", "description": "Cart flow" }))
                .unwrap();
        assert_eq!(module["name"], "Checkout");

        let batch = call(
            &store,
            "create_tasks",
            &json!({
                "project": "WEB",
                "tasks": [
                    { "title": "Profile bundle", "labels": ["Perf"], "module": "Checkout", "priority": "high" },
                    { "title": "Lazy load chart", "status": "backlog" }
                ]
            }),
        )
        .unwrap();
        let list = batch.as_array().unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0]["id"], "WEB-1");
        assert_eq!(list[0]["module"], "Checkout");
        assert_eq!(list[1]["id"], "WEB-2");
        assert_eq!(list[1]["status"], "backlog");

        // Duplicate label names (case-insensitive) and non-palette colors are rejected.
        let dup_err = call(&store, "create_label", &json!({ "project": "WEB", "name": "perf" })).unwrap_err();
        assert!(dup_err.to_string().contains("already exists"));
        let color_err =
            call(&store, "create_label", &json!({ "project": "WEB", "name": "Hex", "color": "#ff00ff" })).unwrap_err();
        assert!(color_err.to_string().contains("indigo"));

        // A failing entry in a batch leaves no earlier tasks created.
        let before = store.tasks(store.projects(false).unwrap()[0].id.clone()).unwrap().len();
        let batch_err = call(
            &store,
            "create_tasks",
            &json!({
                "project": "WEB",
                "tasks": [
                    { "title": "Should not be created" },
                    { "title": "Bad label", "labels": ["DoesNotExist"] }
                ]
            }),
        )
        .unwrap_err();
        assert!(batch_err.to_string().contains("tasks[1]"));
        let after = store.tasks(store.projects(false).unwrap()[0].id.clone()).unwrap().len();
        assert_eq!(before, after);
    }

    #[test]
    fn next_task_picks_top_todo_by_priority_due_and_position() {
        let store = ProjectStore::open(":memory:".into()).unwrap();
        store.create_project("Web".into()).unwrap();

        // Empty board returns null
        assert_eq!(call(&store, "next_task", &json!({ "project": "WEB" })).unwrap(), Value::Null);

        // Backlog, doing, done tasks are ignored
        call(
            &store,
            "create_task",
            &json!({ "project": "WEB", "title": "Backlog urgent", "status": "backlog", "priority": "urgent" }),
        )
        .unwrap();
        call(
            &store,
            "create_task",
            &json!({ "project": "WEB", "title": "Doing urgent", "status": "doing", "priority": "urgent" }),
        )
        .unwrap();
        call(
            &store,
            "create_task",
            &json!({ "project": "WEB", "title": "Done urgent", "status": "done", "priority": "urgent" }),
        )
        .unwrap();
        assert_eq!(call(&store, "next_task", &json!({ "project": "WEB" })).unwrap(), Value::Null);

        // Priority wins over due date
        call(&store, "create_task", &json!({ "project": "WEB", "title": "Medium soon", "status": "todo", "priority": "medium", "due": "2026-01-01" })).unwrap();
        call(&store, "create_task", &json!({ "project": "WEB", "title": "High later", "status": "todo", "priority": "high", "due": "2026-12-31" })).unwrap();
        call(&store, "create_task", &json!({ "project": "WEB", "title": "High earlier", "status": "todo", "priority": "high", "due": "2026-06-01" })).unwrap();

        let next = call(&store, "next_task", &json!({ "project": "WEB" })).unwrap();
        assert_eq!(next["title"], "High earlier");

        // Works across all projects when project is omitted
        let any = call(&store, "next_task", &json!({})).unwrap();
        assert_eq!(any["title"], "High earlier");

        // CLI parses `openboard next WEB --label Bug`
        let parsed = parse_command(&["next".into(), "WEB".into(), "--label".into(), "Bug".into()]).unwrap();
        assert_eq!(parsed, Command::Tool("next_task", json!({ "project": "WEB", "label": "Bug" })));
    }

    #[test]
    fn agents_attach_list_detach_and_show_attachments() {
        let root = std::env::temp_dir().join(format!("openboard-agent-attach-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let store_path = root.join("OpenBoard.sqlite");
        let source_a = root.join("spec.pdf");
        let source_b = root.join("notes.txt");
        std::fs::write(&source_a, b"%PDF-1.4 spec").unwrap();
        std::fs::write(&source_b, b"hello world").unwrap();

        let store = ProjectStore::open(store_path.to_string_lossy().into_owned()).unwrap();
        let project = store.create_project("Website".into()).unwrap();
        store.update_project(Project { key: "WEB".into(), ..project }).unwrap();
        run(&store, "create_task", json!({ "project": "WEB", "title": "First" })).unwrap();
        run(&store, "create_task", json!({ "project": "WEB", "title": "Second" })).unwrap();

        // CLI parsing for attach (with and without --name), attachments, and detach.
        let src_a_str = source_a.to_string_lossy().into_owned();
        let src_b_str = source_b.to_string_lossy().into_owned();
        assert_eq!(
            parse_command(&["attach".into(), "WEB-1".into(), src_a_str.clone()]).unwrap(),
            Command::Tool("add_attachment", json!({ "id": "WEB-1", "path": src_a_str }))
        );
        assert_eq!(
            parse_command(&["attach".into(), "WEB-1".into(), src_b_str.clone(), "--name".into(), "renamed.md".into()])
                .unwrap(),
            Command::Tool("add_attachment", json!({ "id": "WEB-1", "path": src_b_str, "filename": "renamed.md" }))
        );
        assert_eq!(
            parse_command(&argv("attach|WEB-1|/tmp/my|file.txt|--name|copy.txt")).unwrap(),
            Command::Tool(
                "add_attachment",
                json!({ "id": "WEB-1", "path": "/tmp/my file.txt", "filename": "copy.txt" })
            )
        );
        assert_eq!(
            parse_command(&argv("attachments|WEB-1")).unwrap(),
            Command::Tool("list_attachments", json!({ "id": "WEB-1" }))
        );
        assert_eq!(
            parse_command(&argv("detach|WEB-1|att-123")).unwrap(),
            Command::Tool("remove_attachment", json!({ "id": "WEB-1", "attachment_id": "att-123" }))
        );
        for bad in
            ["attach", "attach|WEB-1", "attachments", "attachments|WEB-1|extra", "detach|WEB-1", "detach|WEB-1|a|b"]
        {
            assert!(parse_command(&argv(bad)).is_err(), "{bad}");
        }

        // Attach without --name uses basename; attach with --name renames.
        let Command::Tool(tool, args) = parse_command(&["attach".into(), "WEB-1".into(), src_a_str.clone()]).unwrap()
        else {
            panic!()
        };
        let att1 = run(&store, tool, args).unwrap();
        assert_eq!(att1["filename"], "spec.pdf");
        assert_eq!(att1["mime_type"], "application/pdf");
        assert_eq!(att1["size_bytes"], 13);
        assert_eq!(att1["exists"], true);
        let att1_id = att1["id"].as_str().unwrap().to_string();
        let att1_path = std::path::PathBuf::from(att1["path"].as_str().unwrap());
        assert_eq!(std::fs::read(&att1_path).unwrap(), b"%PDF-1.4 spec");
        assert_eq!(att1_path.parent().unwrap().file_name().unwrap(), "attachments");

        let att2 = run(&store, "add_attachment", json!({ "id": "WEB-1", "path": src_b_str, "filename": "renamed.md" }))
            .unwrap();
        assert_eq!(att2["filename"], "renamed.md");
        assert_eq!(att2["mime_type"], "text/markdown");
        assert_eq!(att2["exists"], true);
        let att2_id = att2["id"].as_str().unwrap().to_string();
        let att2_path = std::path::PathBuf::from(att2["path"].as_str().unwrap());

        // Null filename falls back to basename; non-string filename is rejected.
        let att3 = run(&store, "add_attachment", json!({ "id": "WEB-1", "path": src_b_str, "filename": Value::Null }))
            .unwrap();
        assert_eq!(att3["filename"], "notes.txt");
        let att3_id = att3["id"].as_str().unwrap().to_string();
        let att3_path = std::path::PathBuf::from(att3["path"].as_str().unwrap());
        assert!(run(&store, "add_attachment", json!({ "id": "WEB-1", "path": src_b_str, "filename": 123 })).is_err());

        // list_attachments and get_task include attachments with path and exists.
        let listed = run(&store, "list_attachments", json!({ "id": "WEB-1" })).unwrap();
        let list_arr = listed.as_array().unwrap();
        assert_eq!(list_arr.len(), 3);
        assert_eq!(list_arr[0]["id"], att1_id);
        assert_eq!(list_arr[1]["id"], att2_id);
        assert_eq!(list_arr[2]["id"], att3_id);
        assert_eq!(run(&store, "list_attachments", json!({ "id": "WEB-2" })).unwrap(), json!([]));

        let shown = run(&store, "get_task", json!({ "id": "WEB-1" })).unwrap();
        assert_eq!(shown["attachments"], listed);
        assert_eq!(run(&store, "get_task", json!({ "id": "WEB-2" })).unwrap()["attachments"], json!([]));

        // Missing file on disk keeps its contained path and reports exists: false.
        std::fs::remove_file(&att2_path).unwrap();
        let listed_after_missing = run(&store, "list_attachments", json!({ "id": "WEB-1" })).unwrap();
        assert_eq!(listed_after_missing[1]["path"], att2_path.to_string_lossy().into_owned());
        assert_eq!(listed_after_missing[1]["exists"], false);
        let shown_after_missing = run(&store, "get_task", json!({ "id": "WEB-1" })).unwrap();
        assert_eq!(shown_after_missing["attachments"][1]["path"], att2_path.to_string_lossy().into_owned());
        assert_eq!(shown_after_missing["attachments"][1]["exists"], false);

        // Symlinked file inside attachments/ never leaks target path and leaves show/list usable.
        #[cfg(unix)]
        {
            let outside = root.join("outside.txt");
            std::fs::write(&outside, "secret").unwrap();
            std::fs::remove_file(&att3_path).unwrap();
            std::os::unix::fs::symlink(&outside, &att3_path).unwrap();
            let listed_symlink = run(&store, "list_attachments", json!({ "id": "WEB-1" })).unwrap();
            assert!(listed_symlink[2]["path"].is_null());
            assert_eq!(listed_symlink[2]["exists"], false);
            let shown_symlink = run(&store, "get_task", json!({ "id": "WEB-1" })).unwrap();
            assert!(shown_symlink["attachments"][2]["path"].is_null());
            assert_eq!(shown_symlink["attachments"][2]["exists"], false);
        }

        // detach refuses an attachment belonging to a different task (and unknown ids).
        assert!(run(&store, "remove_attachment", json!({ "id": "WEB-2", "attachment_id": att1_id })).is_err());
        assert!(att1_path.exists());
        assert!(run(&store, "remove_attachment", json!({ "id": "WEB-1", "attachment_id": "missing-id" })).is_err());

        // batch refuses remove_attachment so a later rollback can't leave a row whose file is gone.
        let batch_err = run_batch(
            &store,
            &[json!({ "tool": "remove_attachment", "args": { "id": "WEB-1", "attachment_id": att1_id } })],
        )
        .unwrap_err()
        .to_string();
        assert!(batch_err.contains("isn't batched"), "{batch_err}");
        assert!(att1_path.exists());
        assert_eq!(run(&store, "list_attachments", json!({ "id": "WEB-1" })).unwrap().as_array().unwrap().len(), 3);

        // detach removes the owning task's attachment row and stored file.
        let detached = run(&store, "remove_attachment", json!({ "id": "WEB-1", "attachment_id": att1_id })).unwrap();
        assert_eq!(detached["detached"], att1_id);
        assert!(!att1_path.exists());
        assert_eq!(run(&store, "list_attachments", json!({ "id": "WEB-1" })).unwrap().as_array().unwrap().len(), 2);

        // MCP dispatch works end-to-end and enforces required arguments.
        let mcp_call = |name: &str, arguments: Value| {
            let msg = json!({
                "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                "params": { "name": name, "arguments": arguments }
            });
            handle_mcp(&store, &msg).unwrap()["result"].clone()
        };
        assert_eq!(mcp_call("add_attachment", json!({ "id": "WEB-2" }))["isError"], true);
        assert_eq!(mcp_call("remove_attachment", json!({ "id": "WEB-2" }))["isError"], true);
        let added_mcp = mcp_call("add_attachment", json!({ "id": "WEB-2", "path": src_a_str, "filename": "mcp.pdf" }));
        assert_eq!(added_mcp["isError"], false, "{added_mcp}");
        let mcp_att: Value = serde_json::from_str(added_mcp["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(mcp_att["filename"], "mcp.pdf");
        assert_eq!(mcp_att["exists"], true);
        let listed_mcp = mcp_call("list_attachments", json!({ "id": "WEB-2" }));
        assert_eq!(listed_mcp["isError"], false, "{listed_mcp}");
        let removed_mcp = mcp_call("remove_attachment", json!({ "id": "WEB-2", "attachment_id": mcp_att["id"] }));
        assert_eq!(removed_mcp["isError"], false, "{removed_mcp}");
        assert_eq!(run(&store, "list_attachments", json!({ "id": "WEB-2" })).unwrap(), json!([]));

        // In-memory store rejects adding attachments cleanly.
        let mem = self::store();
        run(&mem, "create_task", json!({ "project": "WEB", "title": "Mem task" })).unwrap();
        assert!(run(&mem, "add_attachment", json!({ "id": "WEB-1", "path": src_a_str })).is_err());

        drop(store);
        std::fs::remove_dir_all(&root).unwrap();
    }
}
