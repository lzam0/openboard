use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OptionalExtension, Row, params};

use crate::clock::Clock;
use crate::error::CoreError;
use crate::feed::{self, Target};
use crate::model::{
    AgentSession, Attachment, Cycle, DEFAULT_PROJECT_ICON, ItemLink, Lane, LinkKind, Module, OutsideLink,
    PROJECT_COLORS, Pin, PinKind, Project, TaskChange, TaskItem, TaskLabel, TaskStatus, suggested_key,
};

pub(crate) type Migration = fn(&Connection) -> Result<(), CoreError>;

pub(crate) const MIGRATIONS: &[Migration] = &[
    create_projects_and_tasks,
    add_lanes,
    add_keys_numbers_and_labels,
    add_kinds_cycles_and_modules,
    add_project_themes,
    add_pins,
    add_task_history,
    add_task_archive,
    add_task_agent,
    add_task_agent_claim,
    add_task_commit_metadata,
    add_project_repository,
    add_history_actor,
    add_item_links,
    add_device_and_clock,
    feed::create_table,
    add_sync_history,
    ensure_item_links,
    add_outside_links,
    add_connector_state,
    ensure_task_agent,
    ensure_added_columns,
    ensure_module_archive_and_task_agent,
    add_attachments,
];

pub(crate) const DEFAULT_LANES: [(&str, TaskStatus); 4] = [
    ("Backlog", TaskStatus::Backlog),
    ("To Do", TaskStatus::Todo),
    ("In Progress", TaskStatus::Doing),
    ("Done", TaskStatus::Done),
];

const PROJECT_COLUMNS: &str = "id, name, notes, archived, sort_order, created_at, key, icon, color, theme_colors, theme_mode, theme_intensity, theme_grain";
const LABEL_COLUMNS: &str = "id, project_id, name, color, sort_order";
const CYCLE_COLUMNS: &str = "id, project_id, name, start_date, end_date, sort_order, goal, completed_at";
const MODULE_COLUMNS: &str = "id, project_id, name, description, sort_order, archived";
const LANE_COLUMNS: &str = "id, project_id, name, status, sort_order";
const TASK_COLUMNS: &str = "t.id, t.project_id, t.lane_id, t.title, t.notes, t.status, t.priority, t.due_date, \
     t.sort_order, t.created_at, t.completed_at, t.number, \
     (SELECT group_concat(tl.label_id, ',') FROM task_label tl WHERE tl.task_id = t.id), \
     t.kind, t.cycle_id, t.module_id, t.archived_at, t.agent, t.agent_session, t.agent_claim, t.commit_id, t.commit_date";

pub(crate) fn prepare(conn: &Connection) -> Result<(), CoreError> {
    // The app and the `openboard` command can write at once; wait for the other instead of failing.
    // A 512 KB page cache instead of SQLite's 2 MB: a store is small, and the system's file cache
    // holds the rest.
    conn.execute_batch(
        "PRAGMA journal_mode = WAL; PRAGMA foreign_keys = ON; PRAGMA busy_timeout = 5000; PRAGMA cache_size = -512;",
    )?;
    // One migration per transaction, each reading the version inside it: the store opens its
    // connection with BEGIN IMMEDIATE, so a second process opening the file at the same moment waits
    // for the first one's migration and then sees it done, instead of running it again.
    loop {
        let transaction = conn.unchecked_transaction()?;
        let applied: i64 = transaction.query_row("PRAGMA user_version", [], |row| row.get(0))?;
        let applied = usize::try_from(applied).unwrap_or(usize::MAX);
        if applied > MIGRATIONS.len() {
            return Err(CoreError::Storage {
                message: format!("The data file was written by a newer OpenBoard (schema {applied})."),
            });
        }
        let Some(migrate) = MIGRATIONS.get(applied) else {
            add_sprint_columns(&transaction)?;
            transaction.commit()?;
            return feed::prepare_session(conn);
        };
        migrate(&transaction)?;
        transaction.pragma_update(None, "user_version", applied as i64 + 1)?;
        transaction.commit()?;
    }
}

/// Sprint goal and completion, added by this fork. Not a numbered migration on purpose: the schema
/// version stays where upstream left it, so OpenBoard releases keep opening the file (they ignore the
/// two columns) and upstream's next migration still lands in its own slot. Runs on every open and
/// adds only what's missing. To send this upstream, make it an entry in `MIGRATIONS` instead.
fn add_sprint_columns(conn: &Connection) -> Result<(), CoreError> {
    add_column(conn, "cycle", "goal", "TEXT NOT NULL DEFAULT ''")?;
    add_column(conn, "cycle", "completed_at", "INTEGER")
}

fn create_projects_and_tasks(conn: &Connection) -> Result<(), CoreError> {
    conn.execute_batch(
        r"
        CREATE TABLE project (
            id          TEXT PRIMARY KEY,
            name        TEXT NOT NULL,
            notes       TEXT NOT NULL DEFAULT '',
            archived    INTEGER NOT NULL DEFAULT 0,
            sort_order  INTEGER NOT NULL,
            created_at  INTEGER NOT NULL
        );
        CREATE TABLE task (
            id            TEXT PRIMARY KEY,
            project_id    TEXT NOT NULL REFERENCES project(id) ON DELETE CASCADE,
            title         TEXT NOT NULL,
            notes         TEXT NOT NULL DEFAULT '',
            status        TEXT NOT NULL CHECK (status IN ('todo', 'doing', 'done')),
            priority      TEXT NOT NULL CHECK (priority IN ('low', 'normal', 'high')),
            due_date      TEXT,
            sort_order    INTEGER NOT NULL,
            created_at    INTEGER NOT NULL,
            completed_at  INTEGER
        );
        CREATE INDEX task_by_project ON task (project_id, sort_order);
        CREATE INDEX task_by_due_date ON task (due_date) WHERE status != 'done';
        ",
    )?;
    Ok(())
}

/// SQLite cannot change a CHECK constraint in place, so the task table is rebuilt with `lane_id`.
fn add_lanes(conn: &Connection) -> Result<(), CoreError> {
    conn.execute_batch(
        r"
        CREATE TABLE lane (
            id          TEXT PRIMARY KEY,
            project_id  TEXT NOT NULL REFERENCES project(id) ON DELETE CASCADE,
            name        TEXT NOT NULL,
            status      TEXT NOT NULL CHECK (status IN ('backlog', 'todo', 'doing', 'done')),
            sort_order  INTEGER NOT NULL
        );
        CREATE INDEX lane_by_project ON lane (project_id, sort_order);
        ",
    )?;
    let project_ids: Vec<String> =
        conn.prepare("SELECT id FROM project")?.query_map([], |row| row.get(0))?.collect::<Result<_, _>>()?;
    for project_id in project_ids {
        insert_default_lanes(conn, &project_id)?;
    }
    conn.execute_batch(
        r"
        CREATE TABLE task_with_lane (
            id            TEXT PRIMARY KEY,
            project_id    TEXT NOT NULL REFERENCES project(id) ON DELETE CASCADE,
            lane_id       TEXT NOT NULL REFERENCES lane(id) ON DELETE CASCADE,
            title         TEXT NOT NULL,
            notes         TEXT NOT NULL DEFAULT '',
            status        TEXT NOT NULL CHECK (status IN ('backlog', 'todo', 'doing', 'done')),
            priority      TEXT NOT NULL CHECK (priority IN ('low', 'normal', 'high')),
            due_date      TEXT,
            sort_order    INTEGER NOT NULL,
            created_at    INTEGER NOT NULL,
            completed_at  INTEGER
        );
        INSERT INTO task_with_lane
            SELECT t.id, t.project_id,
                   (SELECT l.id FROM lane l
                     WHERE l.project_id = t.project_id AND l.status = t.status
                     ORDER BY l.sort_order LIMIT 1),
                   t.title, t.notes, t.status, t.priority, t.due_date, t.sort_order, t.created_at, t.completed_at
              FROM task t;
        DROP TABLE task;
        ALTER TABLE task_with_lane RENAME TO task;
        CREATE INDEX task_by_lane ON task (lane_id, sort_order);
        CREATE INDEX task_by_due_date ON task (due_date) WHERE status != 'done';
        ",
    )?;
    Ok(())
}

fn add_project_key_columns(conn: &Connection) -> Result<(), CoreError> {
    add_column(conn, "project", "key", "TEXT NOT NULL DEFAULT ''")?;
    add_column(conn, "project", "icon", "TEXT NOT NULL DEFAULT ''")?;
    add_column(conn, "project", "color", "TEXT NOT NULL DEFAULT ''")?;
    add_column(conn, "project", "next_number", "INTEGER NOT NULL DEFAULT 1")
}

/// Adds project keys, icons, colors, per-project task numbers, labels, and the five
/// priorities. The task table is rebuilt once more, this time without CHECK constraints on enums:
/// Rust already rejects unknown values, and future enum cases then need no table rebuild.
fn add_keys_numbers_and_labels(conn: &Connection) -> Result<(), CoreError> {
    add_project_key_columns(conn)?;
    conn.execute_batch(
        r"
        CREATE TABLE label (
            id          TEXT PRIMARY KEY,
            project_id  TEXT NOT NULL REFERENCES project(id) ON DELETE CASCADE,
            name        TEXT NOT NULL,
            color       TEXT NOT NULL,
            sort_order  INTEGER NOT NULL
        );
        CREATE INDEX label_by_project ON label (project_id, sort_order);
        CREATE TABLE task_numbered (
            id            TEXT PRIMARY KEY,
            project_id    TEXT NOT NULL REFERENCES project(id) ON DELETE CASCADE,
            lane_id       TEXT NOT NULL REFERENCES lane(id) ON DELETE CASCADE,
            number        INTEGER NOT NULL DEFAULT 0,
            title         TEXT NOT NULL,
            notes         TEXT NOT NULL DEFAULT '',
            status        TEXT NOT NULL,
            priority      TEXT NOT NULL,
            due_date      TEXT,
            sort_order    INTEGER NOT NULL,
            created_at    INTEGER NOT NULL,
            completed_at  INTEGER
        );
        INSERT INTO task_numbered
            SELECT id, project_id, lane_id, 0, title, notes, status,
                   CASE priority WHEN 'normal' THEN 'none' ELSE priority END,
                   due_date, sort_order, created_at, completed_at
              FROM task;
        DROP TABLE task;
        ALTER TABLE task_numbered RENAME TO task;
        CREATE INDEX task_by_lane ON task (lane_id, sort_order);
        CREATE INDEX task_by_due_date ON task (due_date) WHERE status != 'done';
        CREATE TABLE task_label (
            task_id   TEXT NOT NULL REFERENCES task(id) ON DELETE CASCADE,
            label_id  TEXT NOT NULL REFERENCES label(id) ON DELETE CASCADE,
            PRIMARY KEY (task_id, label_id)
        );
        CREATE INDEX task_label_by_label ON task_label (label_id);
        ",
    )?;
    let projects: Vec<(String, String)> = conn
        .prepare("SELECT id, name FROM project ORDER BY sort_order, created_at")?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<Result<_, _>>()?;
    for (index, (id, name)) in projects.iter().enumerate() {
        let key = unique_key(conn, &suggested_key(name), id)?;
        conn.execute(
            "UPDATE project SET key = ?2, icon = ?3, color = ?4 WHERE id = ?1",
            params![id, key, DEFAULT_PROJECT_ICON, PROJECT_COLORS[index % PROJECT_COLORS.len()]],
        )?;
        conn.execute(
            "UPDATE task SET number = (
                 SELECT COUNT(*) FROM task earlier
                  WHERE earlier.project_id = task.project_id
                    AND (earlier.created_at, earlier.sort_order, earlier.id) <= (task.created_at, task.sort_order, task.id))
             WHERE project_id = ?1",
            [id],
        )?;
        sync_next_number(conn, id)?;
    }
    Ok(())
}

fn add_task_planning_columns(conn: &Connection) -> Result<(), CoreError> {
    add_column(conn, "task", "kind", "TEXT NOT NULL DEFAULT 'task'")?;
    add_column(conn, "task", "cycle_id", "TEXT REFERENCES cycle(id) ON DELETE SET NULL")?;
    add_column(conn, "task", "module_id", "TEXT REFERENCES module(id) ON DELETE SET NULL")
}

fn add_kinds_cycles_and_modules(conn: &Connection) -> Result<(), CoreError> {
    conn.execute_batch(
        r"
        CREATE TABLE cycle (
            id          TEXT PRIMARY KEY,
            project_id  TEXT NOT NULL REFERENCES project(id) ON DELETE CASCADE,
            name        TEXT NOT NULL,
            start_date  TEXT NOT NULL,
            end_date    TEXT NOT NULL,
            sort_order  INTEGER NOT NULL
        );
        CREATE INDEX cycle_by_project ON cycle (project_id, start_date);
        CREATE TABLE module (
            id           TEXT PRIMARY KEY,
            project_id   TEXT NOT NULL REFERENCES project(id) ON DELETE CASCADE,
            name         TEXT NOT NULL,
            description  TEXT NOT NULL DEFAULT '',
            sort_order   INTEGER NOT NULL
        );
        CREATE INDEX module_by_project ON module (project_id, sort_order);
        ",
    )?;
    add_task_planning_columns(conn)
}

/// Adds the window theme of a project: gradient colors (comma separated), light or dark mode,
/// intensity, and grain.
fn add_project_themes(conn: &Connection) -> Result<(), CoreError> {
    add_column(conn, "project", "theme_colors", "TEXT NOT NULL DEFAULT ''")?;
    add_column(conn, "project", "theme_mode", "TEXT NOT NULL DEFAULT 'auto'")?;
    add_column(conn, "project", "theme_intensity", "INTEGER NOT NULL DEFAULT 50")?;
    add_column(conn, "project", "theme_grain", "INTEGER NOT NULL DEFAULT 0")
}

/// Archived tasks leave the board but stay in the store, ready to restore.
fn add_project_repository(conn: &Connection) -> Result<(), CoreError> {
    conn.execute_batch("CREATE TABLE project_repository (project_id TEXT PRIMARY KEY REFERENCES project(id) ON DELETE CASCADE, path TEXT NOT NULL);")?;
    Ok(())
}

fn add_task_commit_metadata(conn: &Connection) -> Result<(), CoreError> {
    add_column(conn, "task", "commit_id", "TEXT")?;
    add_column(conn, "task", "commit_date", "TEXT")
}

fn add_task_archive(conn: &Connection) -> Result<(), CoreError> {
    add_column(conn, "task", "archived_at", "INTEGER")
}

/// The agent that holds a task, and what it's doing with it.
fn add_task_agent(conn: &Connection) -> Result<(), CoreError> {
    add_column(conn, "task", "agent", "TEXT NOT NULL DEFAULT ''")?;
    add_column(conn, "task", "agent_session", "TEXT NOT NULL DEFAULT ''")
}

/// The key of the claim that holds a task, so two sessions of one agent don't share a claim.
fn add_task_agent_claim(conn: &Connection) -> Result<(), CoreError> {
    add_column(conn, "task", "agent_claim", "TEXT NOT NULL DEFAULT ''")
}

/// Work item links: `blocks` and `relates` point at another task, `evidence` points at a URL or path.
pub(crate) fn add_item_links(conn: &Connection) -> Result<(), CoreError> {
    conn.execute_batch(
        r"
        CREATE TABLE IF NOT EXISTS item_link (
            id          TEXT PRIMARY KEY,
            source_item TEXT NOT NULL REFERENCES task(id) ON DELETE CASCADE,
            kind        TEXT NOT NULL CHECK (kind IN ('blocks', 'relates', 'evidence')),
            target_item TEXT REFERENCES task(id) ON DELETE CASCADE,
            target_ref  TEXT,
            created_at  INTEGER NOT NULL,
            CHECK (
                (kind IN ('blocks', 'relates') AND target_item IS NOT NULL AND target_ref IS NULL) OR
                (kind = 'evidence' AND target_item IS NULL AND target_ref IS NOT NULL)
            )
        );
        CREATE INDEX IF NOT EXISTS item_link_by_source ON item_link (source_item);
        CREATE INDEX IF NOT EXISTS item_link_by_target ON item_link (target_item);
        ",
    )?;
    Ok(())
}

fn item_link_from_row(row: &Row<'_>) -> rusqlite::Result<ItemLink> {
    Ok(ItemLink {
        id: row.get(0)?,
        source_item: row.get(1)?,
        kind: row.get(2)?,
        target_item: row.get(3)?,
        target_ref: row.get(4)?,
        created_at: row.get(5)?,
    })
}

pub(crate) fn item_links(conn: &Connection, task_id: Option<&str>) -> Result<Vec<ItemLink>, CoreError> {
    let mut statement = conn.prepare_cached(
        "SELECT id, source_item, kind, target_item, target_ref, created_at FROM item_link
         WHERE ?1 IS NULL OR source_item = ?1 OR target_item = ?1
         ORDER BY created_at ASC, id ASC",
    )?;
    let rows = statement.query_map([task_id], item_link_from_row)?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Work items tied to items outside OpenBoard by a connector (`OutsideLink`).
fn add_outside_links(conn: &Connection) -> Result<(), CoreError> {
    conn.execute_batch(
        r"
        CREATE TABLE outside_link (
            id          TEXT PRIMARY KEY,
            task_id     TEXT NOT NULL REFERENCES task(id) ON DELETE CASCADE,
            connector   TEXT NOT NULL,
            outside_id  TEXT NOT NULL,
            url         TEXT NOT NULL DEFAULT '',
            agreed      TEXT NOT NULL DEFAULT '',
            created_at  INTEGER NOT NULL,
            updated_at  INTEGER NOT NULL DEFAULT 0,
            UNIQUE (connector, outside_id),
            UNIQUE (task_id, connector)
        );
        ",
    )?;
    Ok(())
}

/// What each connector keeps on this device between runs: its place in the change feed
/// (`position`) and small values of its own (a cursor, a last sync time). Not synced, not exported.
fn add_connector_state(conn: &Connection) -> Result<(), CoreError> {
    conn.execute_batch(
        r"
        CREATE TABLE connector_state (
            connector   TEXT NOT NULL,
            key         TEXT NOT NULL,
            value       TEXT NOT NULL,
            updated_at  INTEGER NOT NULL,
            PRIMARY KEY (connector, key)
        ) WITHOUT ROWID;
        ",
    )?;
    Ok(())
}

pub(crate) fn ensure_module_archive_and_task_agent(conn: &Connection) -> Result<(), CoreError> {
    // Earlier builds used the previous schema version for either agent columns or module archiving.
    ensure_task_agent(conn)?;
    add_column(conn, "module", "archived", "INTEGER NOT NULL DEFAULT 0")
}

/// Local file attachments on work items. Bytes live in `attachments/<storage_key>` beside the store.
/// Excluded from `change_feed` and `keep_deleted` in v1.
fn add_attachments(conn: &Connection) -> Result<(), CoreError> {
    conn.execute_batch(
        r"
        CREATE TABLE IF NOT EXISTS attachment (
            id           TEXT PRIMARY KEY,
            task_id      TEXT NOT NULL REFERENCES task(id) ON DELETE CASCADE,
            filename     TEXT NOT NULL,
            storage_key  TEXT NOT NULL UNIQUE,
            mime_type    TEXT NOT NULL DEFAULT 'application/octet-stream',
            size_bytes   INTEGER NOT NULL CHECK (size_bytes >= 0),
            created_at   INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS attachment_by_task ON attachment (task_id, created_at, id);
        ",
    )?;
    Ok(())
}

const ATTACHMENT_COLUMNS: &str = "id, task_id, filename, storage_key, mime_type, size_bytes, created_at";

fn attachment_from_row(row: &Row<'_>) -> rusqlite::Result<Attachment> {
    Ok(Attachment {
        id: row.get(0)?,
        task_id: row.get(1)?,
        filename: row.get(2)?,
        storage_key: row.get(3)?,
        mime_type: row.get(4)?,
        size_bytes: row.get(5)?,
        created_at: row.get(6)?,
    })
}

pub(crate) fn attachments(conn: &Connection, task_id: Option<&str>) -> Result<Vec<Attachment>, CoreError> {
    let mut statement = conn.prepare_cached(&format!(
        "SELECT {ATTACHMENT_COLUMNS} FROM attachment
         WHERE ?1 IS NULL OR task_id = ?1
         ORDER BY created_at ASC, id ASC"
    ))?;
    let rows = statement.query_map([task_id], attachment_from_row)?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub(crate) fn attachment(conn: &Connection, id: &str) -> Result<Attachment, CoreError> {
    conn.query_row(&format!("SELECT {ATTACHMENT_COLUMNS} FROM attachment WHERE id = ?1"), [id], attachment_from_row)
        .optional()?
        .ok_or_else(|| CoreError::not_found(id))
}

pub(crate) fn attachment_by_storage_key(conn: &Connection, storage_key: &str) -> Result<Option<Attachment>, CoreError> {
    Ok(conn
        .query_row(
            &format!("SELECT {ATTACHMENT_COLUMNS} FROM attachment WHERE storage_key = ?1"),
            [storage_key],
            attachment_from_row,
        )
        .optional()?)
}

pub(crate) fn attachment_keys_for_task(conn: &Connection, task_id: &str) -> Result<Vec<String>, CoreError> {
    let mut statement = conn.prepare_cached("SELECT storage_key FROM attachment WHERE task_id = ?1")?;
    let rows = statement.query_map([task_id], |row| row.get(0))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub(crate) fn attachment_keys_in_project(conn: &Connection, project_id: &str) -> Result<Vec<String>, CoreError> {
    let mut statement = conn.prepare_cached(
        "SELECT a.storage_key FROM attachment a JOIN task t ON t.id = a.task_id WHERE t.project_id = ?1",
    )?;
    let rows = statement.query_map([project_id], |row| row.get(0))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub(crate) fn write_attachment(conn: &Connection, attachment: &Attachment) -> Result<(), CoreError> {
    conn.prepare_cached(&format!(
        "INSERT INTO attachment ({ATTACHMENT_COLUMNS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT (id) DO UPDATE SET
             task_id = excluded.task_id, filename = excluded.filename,
             storage_key = excluded.storage_key, mime_type = excluded.mime_type,
             size_bytes = excluded.size_bytes, created_at = excluded.created_at"
    ))?
    .execute(params![
        attachment.id,
        attachment.task_id,
        attachment.filename,
        attachment.storage_key,
        attachment.mime_type,
        attachment.size_bytes,
        attachment.created_at
    ])?;
    Ok(())
}

pub(crate) fn delete_attachment(conn: &Connection, id: &str) -> Result<usize, CoreError> {
    Ok(conn.prepare_cached("DELETE FROM attachment WHERE id = ?1")?.execute([id])?)
}

pub(crate) fn connector_state(conn: &Connection, connector: &str) -> Result<HashMap<String, String>, CoreError> {
    let mut statement = conn.prepare_cached("SELECT key, value FROM connector_state WHERE connector = ?1")?;
    let rows = statement.query_map([connector], |row| Ok((row.get(0)?, row.get(1)?)))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub(crate) fn set_connector_value(
    conn: &Connection,
    connector: &str,
    key: &str,
    value: Option<&str>,
) -> Result<(), CoreError> {
    match value {
        Some(value) => conn
            .prepare_cached(
                "INSERT INTO connector_state (connector, key, value, updated_at) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT (connector, key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
            )?
            .execute(params![connector, key, value, now_millis()])?,
        None => conn
            .prepare_cached("DELETE FROM connector_state WHERE connector = ?1 AND key = ?2")?
            .execute(params![connector, key])?,
    };
    Ok(())
}

pub(crate) fn clear_connector_state(conn: &Connection, connector: &str) -> Result<(), CoreError> {
    conn.prepare_cached("DELETE FROM connector_state WHERE connector = ?1")?.execute([connector])?;
    Ok(())
}

const OUTSIDE_COLUMNS: &str = "id, task_id, connector, outside_id, url, agreed, created_at, updated_at";

fn outside_link_from_row(row: &Row<'_>) -> rusqlite::Result<OutsideLink> {
    Ok(OutsideLink {
        id: row.get(0)?,
        task_id: row.get(1)?,
        connector: row.get(2)?,
        outside_id: row.get(3)?,
        url: row.get(4)?,
        agreed: row.get(5)?,
        created_at: row.get(6)?,
        updated_at: row.get(7)?,
    })
}

/// Outside links, of one task or one connector or both, oldest first.
pub(crate) fn outside_links(
    conn: &Connection,
    task_id: Option<&str>,
    connector: Option<&str>,
) -> Result<Vec<OutsideLink>, CoreError> {
    let mut statement = conn.prepare_cached(&format!(
        "SELECT {OUTSIDE_COLUMNS} FROM outside_link WHERE (?1 IS NULL OR task_id = ?1) AND (?2 IS NULL OR connector = ?2)
         ORDER BY created_at, id"
    ))?;
    let rows = statement.query_map(params![task_id, connector], outside_link_from_row)?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub(crate) fn outside_link(conn: &Connection, id: &str) -> Result<OutsideLink, CoreError> {
    conn.query_row(&format!("SELECT {OUTSIDE_COLUMNS} FROM outside_link WHERE id = ?1"), [id], outside_link_from_row)
        .optional()?
        .ok_or_else(|| CoreError::not_found(id))
}

/// The link of `connector` that is `outside_id` over there, or that `task_id` has.
pub(crate) fn outside_link_by(
    conn: &Connection,
    connector: &str,
    outside_id: Option<&str>,
    task_id: Option<&str>,
) -> Result<Option<OutsideLink>, CoreError> {
    Ok(conn
        .query_row(
            &format!(
                "SELECT {OUTSIDE_COLUMNS} FROM outside_link
                 WHERE connector = ?1 AND (outside_id = ?2 OR task_id = ?3) ORDER BY outside_id = ?2 DESC LIMIT 1"
            ),
            params![connector, outside_id, task_id],
            outside_link_from_row,
        )
        .optional()?)
}

pub(crate) fn write_outside_link(conn: &Connection, link: &OutsideLink) -> Result<(), CoreError> {
    conn.prepare_cached(&format!(
        "INSERT INTO outside_link ({OUTSIDE_COLUMNS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
         ON CONFLICT (id) DO UPDATE SET task_id = excluded.task_id, connector = excluded.connector,
             outside_id = excluded.outside_id, url = excluded.url, agreed = excluded.agreed,
             created_at = excluded.created_at, updated_at = excluded.updated_at"
    ))?
    .execute(params![
        link.id,
        link.task_id,
        link.connector,
        link.outside_id,
        link.url,
        link.agreed,
        link.created_at,
        link.updated_at
    ])?;
    Ok(())
}

/// Saves an outside link and records it in the change feed (as `outside`, in its task's project).
pub(crate) fn upsert_outside_link(conn: &Connection, link: &OutsideLink) -> Result<(), CoreError> {
    in_write(conn, || {
        let before = outside_link(conn, &link.id).ok();
        write_outside_link(conn, link)?;
        let project_id = task(conn, &link.task_id)?.project_id;
        let target = Target { entity: "outside", id: &link.id, project_id: &project_id };
        feed::record_row(conn, &target, before.as_ref(), link, &[])
    })
}

pub(crate) fn item_link(conn: &Connection, id: &str) -> Result<ItemLink, CoreError> {
    conn.query_row(
        "SELECT id, source_item, kind, target_item, target_ref, created_at FROM item_link WHERE id = ?1",
        [id],
        item_link_from_row,
    )
    .optional()?
    .ok_or_else(|| CoreError::not_found(id))
}

/// Saves a link and records it in the change feed (as `link`, in its source task's project).
pub(crate) fn upsert_item_link(conn: &Connection, link: &ItemLink) -> Result<(), CoreError> {
    in_write(conn, || {
        let before = item_link(conn, &link.id).ok();
        write_item_link(conn, link)?;
        let project_id = task(conn, &link.source_item)?.project_id;
        let target = Target { entity: "link", id: &link.id, project_id: &project_id };
        feed::record_row(conn, &target, before.as_ref(), link, &[])
    })
}

pub(crate) fn write_item_link(conn: &Connection, link: &ItemLink) -> Result<(), CoreError> {
    conn.prepare_cached(
        "INSERT INTO item_link (id, source_item, kind, target_item, target_ref, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT (id) DO UPDATE SET
             source_item = excluded.source_item, kind = excluded.kind,
             target_item = excluded.target_item, target_ref = excluded.target_ref,
             created_at = excluded.created_at",
    )?
    .execute(params![link.id, link.source_item, link.kind, link.target_item, link.target_ref, link.created_at])?;
    Ok(())
}

pub(crate) fn delete_item_link(conn: &Connection, id: &str) -> Result<bool, CoreError> {
    Ok(delete_row(conn, "link", id)? > 0)
}

pub(crate) fn blocks_targets(conn: &Connection, source_item: &str) -> Result<Vec<String>, CoreError> {
    let mut statement = conn.prepare_cached(
        "SELECT target_item FROM item_link WHERE source_item = ?1 AND kind = 'blocks' AND target_item IS NOT NULL",
    )?;
    let rows = statement.query_map([source_item], |row| row.get(0))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub(crate) fn item_link_exists(
    conn: &Connection,
    source_item: &str,
    kind: LinkKind,
    target_item: Option<&str>,
    target_ref: Option<&str>,
) -> Result<bool, CoreError> {
    let count: i64 = match kind {
        LinkKind::Blocks => conn.query_row(
            "SELECT COUNT(*) FROM item_link WHERE source_item = ?1 AND kind = 'blocks' AND target_item = ?2",
            params![source_item, target_item],
            |row| row.get(0),
        )?,
        LinkKind::Relates => conn.query_row(
            "SELECT COUNT(*) FROM item_link
             WHERE kind = 'relates'
               AND ((source_item = ?1 AND target_item = ?2) OR (source_item = ?2 AND target_item = ?1))",
            params![source_item, target_item],
            |row| row.get(0),
        )?,
        LinkKind::Evidence => conn.query_row(
            "SELECT COUNT(*) FROM item_link WHERE source_item = ?1 AND kind = 'evidence' AND target_ref = ?2",
            params![source_item, target_ref],
            |row| row.get(0),
        )?,
    };
    Ok(count > 0)
}

/// Open (non-done, non-archived) task ids that have at least one unfinished, unarchived blocker.
pub(crate) fn blocked_task_ids(conn: &Connection, project_id: Option<&str>) -> Result<Vec<String>, CoreError> {
    let mut statement = conn.prepare_cached(
        "SELECT DISTINCT l.target_item
           FROM item_link l
           JOIN task blocker ON blocker.id = l.source_item
           JOIN task target ON target.id = l.target_item
          WHERE l.kind = 'blocks'
            AND blocker.status != 'done'
            AND blocker.archived_at IS NULL
            AND target.status != 'done'
            AND target.archived_at IS NULL
            AND (?1 IS NULL OR target.project_id = ?1)",
    )?;
    let rows = statement.query_map([project_id], |row| row.get(0))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Each task keeps a list of its changes.
fn add_task_history(conn: &Connection) -> Result<(), CoreError> {
    conn.execute_batch(
        r"
        CREATE TABLE task_change (
            seq        INTEGER PRIMARY KEY AUTOINCREMENT,
            task_id    TEXT NOT NULL REFERENCES task(id) ON DELETE CASCADE,
            at         INTEGER NOT NULL,
            field      TEXT NOT NULL,
            old_value  TEXT NOT NULL DEFAULT '',
            new_value  TEXT NOT NULL DEFAULT ''
        );
        CREATE INDEX task_change_by_task ON task_change (task_id, at);
        ",
    )?;
    Ok(())
}

fn add_history_actor(conn: &Connection) -> Result<(), CoreError> {
    add_column(conn, "task_change", "actor", "TEXT NOT NULL DEFAULT ''")
}

/// Each store is a device with its own id, made once and never exported, and keeps the latest edit
/// clock it gave or saw, so the clock never goes back across restarts or between the app and the
/// command.
fn add_device_and_clock(conn: &Connection) -> Result<(), CoreError> {
    conn.execute_batch(
        r"
        CREATE TABLE IF NOT EXISTS device (
            id     TEXT NOT NULL,
            clock  TEXT NOT NULL DEFAULT ''
        );
        INSERT INTO device (id) SELECT lower(hex(randomblob(8))) WHERE NOT EXISTS (SELECT 1 FROM device);
        ",
    )?;
    add_column(conn, "task_change", "device", "TEXT NOT NULL DEFAULT ''")?;
    add_column(conn, "task_change", "clock", "TEXT NOT NULL DEFAULT ''")
}

/// Adds a column unless the table has it. The sync migrations run again on stores that builds of
/// the sync work, made before `add_item_links` took its place, already moved to a later schema.
fn add_column(conn: &Connection, table: &str, column: &str, declaration: &str) -> Result<(), CoreError> {
    let exists: bool = conn.query_row(
        &format!("SELECT COUNT(*) FROM pragma_table_info('{table}') WHERE name = ?1"),
        [column],
        |row| row.get::<_, i64>(0).map(|count| count > 0),
    )?;
    if !exists {
        conn.execute_batch(&format!("ALTER TABLE {table} ADD COLUMN {column} {declaration}"))?;
    }
    Ok(())
}

/// `add_item_links` once more, for stores that builds of the sync work moved past its place.
pub(crate) fn ensure_item_links(conn: &Connection) -> Result<(), CoreError> {
    add_item_links(conn)
}

/// Agent columns once more, for stores that reached this schema without them. A store can already
/// have `agent_claim` from an older layout and still be missing `agent` and `agent_session`.
fn ensure_task_agent(conn: &Connection) -> Result<(), CoreError> {
    add_task_agent(conn)?;
    add_task_agent_claim(conn)
}

/// Re-runs every `add_column` migration so stores that reached a later schema without one of them
/// (for example `task_change.actor`, `task.commit_id`, or `task.archived_at`) get repaired cleanly.
pub(crate) fn ensure_added_columns(conn: &Connection) -> Result<(), CoreError> {
    add_project_key_columns(conn)?;
    add_task_planning_columns(conn)?;
    add_project_themes(conn)?;
    add_task_archive(conn)?;
    add_task_agent(conn)?;
    add_task_agent_claim(conn)?;
    add_task_commit_metadata(conn)?;
    add_history_actor(conn)?;
    add_device_and_clock(conn)?;
    add_sync_history(conn)
}

/// What device sync and connectors need to keep every incoming change: the newest clock of each
/// field, and History entries that say where a change came from and what became of it.
fn add_sync_history(conn: &Connection) -> Result<(), CoreError> {
    conn.execute_batch(
        r"
        CREATE TABLE IF NOT EXISTS field_clock (
            entity     TEXT NOT NULL,
            entity_id  TEXT NOT NULL,
            field      TEXT NOT NULL,
            clock      TEXT NOT NULL,
            PRIMARY KEY (entity, entity_id, field)
        ) WITHOUT ROWID;
        CREATE INDEX IF NOT EXISTS change_feed_by_origin ON change_feed (origin) WHERE origin != '';
        CREATE TABLE IF NOT EXISTS entity_change (
            seq         INTEGER PRIMARY KEY AUTOINCREMENT,
            entity      TEXT NOT NULL,
            entity_id   TEXT NOT NULL,
            project_id  TEXT NOT NULL DEFAULT '',
            at          INTEGER NOT NULL,
            field       TEXT NOT NULL,
            old_value   TEXT NOT NULL DEFAULT '',
            new_value   TEXT NOT NULL DEFAULT '',
            actor       TEXT NOT NULL DEFAULT '',
            device      TEXT NOT NULL DEFAULT '',
            clock       TEXT NOT NULL DEFAULT '',
            origin      TEXT NOT NULL DEFAULT '',
            outcome     TEXT NOT NULL DEFAULT '',
            old_raw     TEXT NOT NULL DEFAULT '',
            new_raw     TEXT NOT NULL DEFAULT '',
            reason      TEXT NOT NULL DEFAULT ''
        );
        CREATE INDEX IF NOT EXISTS entity_change_by_entity ON entity_change (entity, entity_id, at);
        ",
    )?;
    for column in ["origin", "outcome", "old_raw", "new_raw", "reason"] {
        add_column(conn, "task_change", column, "TEXT NOT NULL DEFAULT ''")?;
    }
    Ok(())
}

/// Moves this store's clock past `seen`, a clock from another device, and returns its new value.
/// Refuses a clock more than a day ahead (see `Clock::receive`).
pub(crate) fn see_clock(conn: &Connection, seen: &Clock) -> Result<(), CoreError> {
    let (device, last): (String, String) =
        conn.prepare_cached("SELECT id, clock FROM device")?.query_row([], |row| Ok((row.get(0)?, row.get(1)?)))?;
    let clock = Clock::receive(Clock::parse(&last).as_ref(), seen, now_millis(), &device)?.to_string();
    conn.prepare_cached("UPDATE device SET clock = ?1")?.execute([&clock])?;
    Ok(())
}

/// This store's device id.
pub(crate) fn device_id(conn: &Connection) -> Result<String, CoreError> {
    Ok(conn.prepare_cached("SELECT id FROM device")?.query_row([], |row| row.get(0))?)
}

/// The clock for a local edit made now, saved as the store's latest. Call it inside the edit's
/// write transaction, so two connections never hand out the same clock.
pub(crate) fn next_clock(conn: &Connection) -> Result<String, CoreError> {
    let (device, last): (String, String) =
        conn.prepare_cached("SELECT id, clock FROM device")?.query_row([], |row| Ok((row.get(0)?, row.get(1)?)))?;
    let clock = Clock::tick(Clock::parse(&last).as_ref(), now_millis(), &device).to_string();
    conn.prepare_cached("UPDATE device SET clock = ?1")?.execute([&clock])?;
    Ok(clock)
}

/// Saves a history entry. A local edit is `stamped` with this device and a new clock; history read
/// from an export file keeps neither, since it was made before it got here.
pub(crate) fn record_change(conn: &Connection, change: &TaskChange, stamped: bool) -> Result<(), CoreError> {
    let (device, clock) = if stamped { (device_id(conn)?, next_clock(conn)?) } else { Default::default() };
    conn.prepare_cached(
        "INSERT INTO task_change (task_id, at, field, old_value, new_value, actor, device, clock, outcome)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
    )?
    .execute(params![
        change.task_id,
        change.at,
        change.field,
        change.old_value,
        change.new_value,
        change.actor,
        device,
        clock,
        change.outcome
    ])?;
    Ok(())
}

pub(crate) struct LatestChange {
    pub seq: i64,
    pub at: i64,
    pub field: String,
    pub old_value: String,
    pub actor: String,
    /// Empty for an edit made here; `applied`, `older`, … for one that came from another device.
    pub outcome: String,
}

/// The task's most recently kept change: its row number, time, field, old value, actor, and outcome.
pub(crate) fn latest_change(conn: &Connection, task_id: &str) -> Result<Option<LatestChange>, CoreError> {
    let mut statement = conn.prepare_cached(
        "SELECT seq, at, field, old_value, actor, outcome FROM task_change WHERE task_id = ?1
         ORDER BY seq DESC LIMIT 1",
    )?;
    let mut rows = statement.query([task_id])?;
    Ok(match rows.next()? {
        Some(row) => Some(LatestChange {
            seq: row.get(0)?,
            at: row.get(1)?,
            field: row.get(2)?,
            old_value: row.get(3)?,
            actor: row.get(4)?,
            outcome: row.get(5)?,
        }),
        None => None,
    })
}

/// Saves a local history entry with the raw values (ids, as JSON) beside what it shows, so restoring
/// it still works after a lane, label, module, or cycle is renamed.
pub(crate) fn record_change_raw(
    conn: &Connection,
    change: &TaskChange,
    old_raw: &serde_json::Value,
    new_raw: &serde_json::Value,
) -> Result<(), CoreError> {
    record_change(conn, change, true)?;
    conn.prepare_cached("UPDATE task_change SET old_raw = ?1, new_raw = ?2 WHERE seq = last_insert_rowid()")?
        .execute(params![old_raw.to_string(), new_raw.to_string()])?;
    Ok(())
}

/// History of a project and its lanes, labels, cycles, modules, and pins, newest first, as agents
/// see it (`change` is the id `restore_change` takes).
pub(crate) fn item_changes(conn: &Connection, project_id: &str) -> Result<Vec<serde_json::Value>, CoreError> {
    let mut statement = conn.prepare(
        "SELECT seq, entity, entity_id, at, field, old_value, new_value, actor, outcome, reason FROM entity_change
         WHERE project_id = ?1 ORDER BY seq DESC",
    )?;
    let rows = statement.query_map([project_id], |row| {
        let mut entry = serde_json::json!({
            "change": format!("e{}", row.get::<_, i64>(0)?),
            "item": row.get::<_, String>(1)?,
            "item_id": row.get::<_, String>(2)?,
            "at": row.get::<_, i64>(3)?,
            "field": row.get::<_, String>(4)?,
            "from": row.get::<_, String>(5)?,
            "to": row.get::<_, String>(6)?,
            "actor": row.get::<_, String>(7)?,
        });
        for (key, index) in [("outcome", 8), ("reason", 9)] {
            let value: String = row.get(index)?;
            if !value.is_empty() {
                entry[key] = serde_json::json!(value);
            }
        }
        Ok(entry)
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Gives an existing change a new value and time, and a new clock: it's a new edit to the field.
pub(crate) fn extend_change(conn: &Connection, seq: i64, new_value: &str, at: i64) -> Result<(), CoreError> {
    let clock = next_clock(conn)?;
    conn.prepare_cached("UPDATE task_change SET new_value = ?2, at = ?3, clock = ?4 WHERE seq = ?1")?
        .execute(params![seq, new_value, at, clock])?;
    Ok(())
}

pub(crate) fn delete_change(conn: &Connection, seq: i64) -> Result<(), CoreError> {
    conn.prepare_cached("DELETE FROM task_change WHERE seq = ?1")?.execute([seq])?;
    Ok(())
}

/// A task's changes, newest first; `None` gives every task's, oldest first, for export.
pub(crate) fn task_changes(conn: &Connection, task_id: Option<&str>) -> Result<Vec<TaskChange>, CoreError> {
    let order = if task_id.is_some() { "DESC" } else { "ASC" };
    let sql = format!(
        "SELECT task_id, at, field, old_value, new_value, actor, outcome, seq FROM task_change
         WHERE ?1 IS NULL OR task_id = ?1 ORDER BY at {order}, seq {order}"
    );
    let changes = conn
        .prepare_cached(&sql)?
        .query_map([task_id], |row| {
            Ok(TaskChange {
                task_id: row.get(0)?,
                at: row.get(1)?,
                field: row.get(2)?,
                old_value: row.get(3)?,
                new_value: row.get(4)?,
                actor: row.get(5)?,
                outcome: row.get(6)?,
                seq: row.get(7)?,
            })
        })?
        .collect::<Result<_, _>>()?;
    Ok(changes)
}

/// Sidebar pins. One column per kind of item, so deleting the item deletes its pin.
fn add_pins(conn: &Connection) -> Result<(), CoreError> {
    conn.execute_batch(
        r"
        CREATE TABLE pin (
            id          TEXT PRIMARY KEY,
            project_id  TEXT NOT NULL REFERENCES project(id) ON DELETE CASCADE,
            task_id     TEXT REFERENCES task(id) ON DELETE CASCADE,
            cycle_id    TEXT REFERENCES cycle(id) ON DELETE CASCADE,
            module_id   TEXT REFERENCES module(id) ON DELETE CASCADE,
            sort_order  INTEGER NOT NULL,
            CHECK ((task_id IS NOT NULL) + (cycle_id IS NOT NULL) + (module_id IS NOT NULL) = 1)
        );
        CREATE UNIQUE INDEX pin_by_item ON pin (coalesce(task_id, cycle_id, module_id));
        CREATE INDEX pin_by_project ON pin (project_id, sort_order);
        ",
    )?;
    Ok(())
}

const PIN_COLUMNS: &str = "id, project_id, task_id, cycle_id, module_id, sort_order";

fn pin_from_row(row: &Row<'_>) -> rusqlite::Result<Pin> {
    let task: Option<String> = row.get(2)?;
    let cycle: Option<String> = row.get(3)?;
    let module: Option<String> = row.get(4)?;
    let (kind, item_id) = match (task, cycle, module) {
        (Some(id), _, _) => (PinKind::Task, id),
        (_, Some(id), _) => (PinKind::Cycle, id),
        (_, _, Some(id)) => (PinKind::Module, id),
        _ => (PinKind::Task, String::new()),
    };
    Ok(Pin { id: row.get(0)?, project_id: row.get(1)?, kind, item_id, sort_order: row.get(5)? })
}

pub(crate) fn pins(conn: &Connection, project_id: Option<&str>) -> Result<Vec<Pin>, CoreError> {
    let sql = format!(
        "SELECT {PIN_COLUMNS} FROM pin WHERE ?1 IS NULL OR project_id = ?1 ORDER BY project_id, sort_order, id"
    );
    let pins = conn.prepare_cached(&sql)?.query_map([project_id], pin_from_row)?.collect::<Result<_, _>>()?;
    Ok(pins)
}

pub(crate) fn pin_for_item(conn: &Connection, kind: PinKind, item_id: &str) -> Result<Option<Pin>, CoreError> {
    let column = pin_column(kind);
    let sql = format!("SELECT {PIN_COLUMNS} FROM pin WHERE {column} = ?1");
    Ok(conn.query_row(&sql, [item_id], pin_from_row).optional()?)
}

pub(crate) fn write_pin(conn: &Connection, pin: &Pin) -> Result<(), CoreError> {
    let id = |kind: PinKind| (pin.kind == kind).then_some(pin.item_id.as_str());
    conn.prepare_cached(
        "INSERT INTO pin (id, project_id, task_id, cycle_id, module_id, sort_order) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT (id) DO UPDATE SET
            project_id = excluded.project_id, task_id = excluded.task_id, cycle_id = excluded.cycle_id,
            module_id = excluded.module_id, sort_order = excluded.sort_order",
    )?
    .execute(params![
        pin.id,
        pin.project_id,
        id(PinKind::Task),
        id(PinKind::Cycle),
        id(PinKind::Module),
        pin.sort_order
    ])?;
    Ok(())
}

pub(crate) fn delete_pin_for_item(conn: &Connection, kind: PinKind, item_id: &str) -> Result<usize, CoreError> {
    match pin_for_item(conn, kind, item_id)? {
        Some(pin) => delete_row(conn, "pin", &pin.id),
        None => Ok(0),
    }
}

pub(crate) fn write_pin_order(conn: &Connection, ordered_ids: &[String]) -> Result<(), CoreError> {
    let mut statement = conn.prepare_cached("UPDATE pin SET sort_order = ?2 WHERE id = ?1")?;
    for (order, id) in ordered_ids.iter().enumerate() {
        statement.execute(params![id, order as i64])?;
    }
    Ok(())
}

/// The project a task, cycle, or module belongs to.
pub(crate) fn project_of_item(conn: &Connection, kind: PinKind, item_id: &str) -> Result<String, CoreError> {
    Ok(match kind {
        PinKind::Task => task(conn, item_id)?.project_id,
        PinKind::Cycle => cycle(conn, item_id)?.project_id,
        PinKind::Module => module(conn, item_id)?.project_id,
    })
}

fn pin_column(kind: PinKind) -> &'static str {
    match kind {
        PinKind::Task => "task_id",
        PinKind::Cycle => "cycle_id",
        PinKind::Module => "module_id",
    }
}

pub(crate) fn now_millis() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or_default()
}

pub(crate) fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

fn split_colors(joined: &str) -> Vec<String> {
    joined.split(',').filter(|color| !color.is_empty()).map(str::to_string).collect()
}

fn project_from_row(row: &Row) -> rusqlite::Result<Project> {
    Ok(Project {
        id: row.get(0)?,
        name: row.get(1)?,
        notes: row.get(2)?,
        archived: row.get(3)?,
        sort_order: row.get(4)?,
        created_at: row.get(5)?,
        key: row.get(6)?,
        icon: row.get(7)?,
        color: row.get(8)?,
        theme_colors: split_colors(&row.get::<_, String>(9)?),
        theme_mode: row.get(10)?,
        theme_intensity: row.get(11)?,
        theme_grain: row.get(12)?,
    })
}

fn label_from_row(row: &Row) -> rusqlite::Result<TaskLabel> {
    Ok(TaskLabel {
        id: row.get(0)?,
        project_id: row.get(1)?,
        name: row.get(2)?,
        color: row.get(3)?,
        sort_order: row.get(4)?,
    })
}

fn lane_from_row(row: &Row) -> rusqlite::Result<Lane> {
    Ok(Lane {
        id: row.get(0)?,
        project_id: row.get(1)?,
        name: row.get(2)?,
        status: row.get(3)?,
        sort_order: row.get(4)?,
    })
}

fn task_from_row(row: &Row) -> rusqlite::Result<TaskItem> {
    Ok(TaskItem {
        id: row.get(0)?,
        project_id: row.get(1)?,
        lane_id: row.get(2)?,
        title: row.get(3)?,
        notes: row.get(4)?,
        status: row.get(5)?,
        priority: row.get(6)?,
        due_date: row.get(7)?,
        sort_order: row.get(8)?,
        created_at: row.get(9)?,
        completed_at: row.get(10)?,
        number: row.get(11)?,
        label_ids: row
            .get::<_, Option<String>>(12)?
            .map(|joined| {
                let mut ids: Vec<String> = joined.split(',').map(str::to_string).collect();
                ids.sort();
                ids
            })
            .unwrap_or_default(),
        kind: row.get(13)?,
        cycle_id: row.get(14)?,
        module_id: row.get(15)?,
        archived_at: row.get(16)?,
        agent: row.get(17)?,
        agent_session: row.get(18)?,
        agent_claim: row.get(19)?,
        commit_id: row.get(20)?,
        commit_date: row.get(21)?,
    })
}

fn cycle_from_row(row: &Row) -> rusqlite::Result<Cycle> {
    Ok(Cycle {
        id: row.get(0)?,
        project_id: row.get(1)?,
        name: row.get(2)?,
        start_date: row.get(3)?,
        end_date: row.get(4)?,
        sort_order: row.get(5)?,
        goal: row.get(6)?,
        completed_at: row.get(7)?,
    })
}

fn module_from_row(row: &Row) -> rusqlite::Result<Module> {
    Ok(Module {
        id: row.get(0)?,
        project_id: row.get(1)?,
        name: row.get(2)?,
        description: row.get(3)?,
        sort_order: row.get(4)?,
        archived: row.get(5)?,
    })
}

pub(crate) fn cycles(conn: &Connection, project_id: Option<&str>) -> Result<Vec<Cycle>, CoreError> {
    let sql = format!(
        "SELECT {CYCLE_COLUMNS} FROM cycle WHERE ?1 IS NULL OR project_id = ?1 ORDER BY project_id, start_date, sort_order"
    );
    let mut statement = conn.prepare_cached(&sql)?;
    let rows = statement.query_map([project_id], cycle_from_row)?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub(crate) fn cycle(conn: &Connection, id: &str) -> Result<Cycle, CoreError> {
    let sql = format!("SELECT {CYCLE_COLUMNS} FROM cycle WHERE id = ?1");
    conn.query_row(&sql, [id], cycle_from_row).optional()?.ok_or_else(|| CoreError::not_found(id))
}

pub(crate) fn write_cycle(conn: &Connection, cycle: &Cycle) -> Result<(), CoreError> {
    conn.prepare_cached(
        "INSERT INTO cycle (id, project_id, name, start_date, end_date, sort_order, goal, completed_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
         ON CONFLICT (id) DO UPDATE SET
             project_id = excluded.project_id, name = excluded.name, start_date = excluded.start_date,
             end_date = excluded.end_date, sort_order = excluded.sort_order, goal = excluded.goal,
             completed_at = excluded.completed_at",
    )?
    .execute(params![
        cycle.id,
        cycle.project_id,
        cycle.name,
        cycle.start_date,
        cycle.end_date,
        cycle.sort_order,
        cycle.goal,
        cycle.completed_at
    ])?;
    Ok(())
}

pub(crate) fn modules(conn: &Connection, project_id: Option<&str>) -> Result<Vec<Module>, CoreError> {
    let sql = format!(
        "SELECT {MODULE_COLUMNS} FROM module WHERE ?1 IS NULL OR project_id = ?1 ORDER BY project_id, sort_order, name"
    );
    let mut statement = conn.prepare_cached(&sql)?;
    let rows = statement.query_map([project_id], module_from_row)?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub(crate) fn module(conn: &Connection, id: &str) -> Result<Module, CoreError> {
    let sql = format!("SELECT {MODULE_COLUMNS} FROM module WHERE id = ?1");
    conn.query_row(&sql, [id], module_from_row).optional()?.ok_or_else(|| CoreError::not_found(id))
}

pub(crate) fn write_module(conn: &Connection, module: &Module) -> Result<(), CoreError> {
    conn.prepare_cached(
        "INSERT INTO module (id, project_id, name, description, sort_order, archived) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT (id) DO UPDATE SET
             project_id = excluded.project_id, name = excluded.name,
             description = excluded.description, sort_order = excluded.sort_order, archived = excluded.archived",
    )?
    .execute(params![
        module.id,
        module.project_id,
        module.name,
        module.description,
        module.sort_order,
        module.archived
    ])?;
    Ok(())
}

pub(crate) fn next_order(conn: &Connection, table: &str, project_id: &str) -> Result<i64, CoreError> {
    let sql = format!("SELECT COALESCE(MAX(sort_order), 0) + 1 FROM {table} WHERE project_id = ?1");
    Ok(conn.query_row(&sql, [project_id], |row| row.get(0))?)
}

pub(crate) fn projects(conn: &Connection, include_archived: bool) -> Result<Vec<Project>, CoreError> {
    let sql = format!("SELECT {PROJECT_COLUMNS} FROM project WHERE archived = 0 OR ?1 ORDER BY sort_order, created_at");
    let mut statement = conn.prepare_cached(&sql)?;
    let rows = statement.query_map([include_archived], project_from_row)?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub(crate) fn project(conn: &Connection, id: &str) -> Result<Project, CoreError> {
    let sql = format!("SELECT {PROJECT_COLUMNS} FROM project WHERE id = ?1");
    conn.query_row(&sql, [id], project_from_row).optional()?.ok_or_else(|| CoreError::not_found(id))
}

pub(crate) fn project_exists(conn: &Connection, id: &str) -> Result<bool, CoreError> {
    Ok(conn.query_row("SELECT 1 FROM project WHERE id = ?1", [id], |_| Ok(())).optional()?.is_some())
}

pub(crate) fn next_project_order(conn: &Connection) -> Result<i64, CoreError> {
    Ok(conn.query_row("SELECT COALESCE(MAX(sort_order), 0) + 1 FROM project", [], |row| row.get(0))?)
}

pub(crate) fn write_project(conn: &Connection, project: &Project) -> Result<(), CoreError> {
    conn.prepare_cached(
        "INSERT INTO project (id, name, notes, archived, sort_order, created_at, key, icon, color,
                              theme_colors, theme_mode, theme_intensity, theme_grain)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
         ON CONFLICT (id) DO UPDATE SET
             name = excluded.name, notes = excluded.notes, archived = excluded.archived,
             sort_order = excluded.sort_order, created_at = excluded.created_at,
             key = excluded.key, icon = excluded.icon, color = excluded.color,
             theme_colors = excluded.theme_colors, theme_mode = excluded.theme_mode,
             theme_intensity = excluded.theme_intensity,
             theme_grain = excluded.theme_grain",
    )?
    .execute(params![
        project.id,
        project.name,
        project.notes,
        project.archived,
        project.sort_order,
        project.created_at,
        project.key,
        project.icon,
        project.color,
        project.theme_colors.join(","),
        project.theme_mode,
        project.theme_intensity,
        project.theme_grain
    ])?;
    Ok(())
}

pub(crate) fn project_count(conn: &Connection) -> Result<usize, CoreError> {
    Ok(conn.query_row("SELECT COUNT(*) FROM project", [], |row| row.get::<_, i64>(0))? as usize)
}

/// `base`, or `base` with a number when another project already uses it.
pub(crate) fn unique_key(conn: &Connection, base: &str, project_id: &str) -> Result<String, CoreError> {
    if !key_is_taken(conn, base, project_id)? {
        return Ok(base.to_string());
    }
    for suffix in 2.. {
        let digits = suffix.to_string();
        let candidate = format!("{}{digits}", &base[..base.len().min(5 - digits.len())]);
        if !key_is_taken(conn, &candidate, project_id)? {
            return Ok(candidate);
        }
    }
    unreachable!("an unused key always exists")
}

pub(crate) fn key_is_taken(conn: &Connection, key: &str, project_id: &str) -> Result<bool, CoreError> {
    Ok(conn
        .query_row("SELECT 1 FROM project WHERE key = ?1 AND id != ?2", params![key, project_id], |_| Ok(()))
        .optional()?
        .is_some())
}

/// Hands out the project's next task number and advances the counter.
pub(crate) fn take_task_number(conn: &Connection, project_id: &str) -> Result<i64, CoreError> {
    let number: i64 =
        conn.query_row("SELECT next_number FROM project WHERE id = ?1", [project_id], |row| row.get(0))?;
    conn.execute("UPDATE project SET next_number = ?2 WHERE id = ?1", params![project_id, number + 1])?;
    Ok(number)
}

/// Keeps the counter above every number in use, for example after an import.
pub(crate) fn sync_next_number(conn: &Connection, project_id: &str) -> Result<(), CoreError> {
    conn.execute(
        "UPDATE project SET next_number = MAX(next_number,
             (SELECT COALESCE(MAX(number), 0) + 1 FROM task WHERE project_id = ?1))
         WHERE id = ?1",
        [project_id],
    )?;
    Ok(())
}

pub(crate) fn labels(conn: &Connection, project_id: &str) -> Result<Vec<TaskLabel>, CoreError> {
    let sql = format!("SELECT {LABEL_COLUMNS} FROM label WHERE project_id = ?1 ORDER BY sort_order, name");
    let mut statement = conn.prepare_cached(&sql)?;
    let rows = statement.query_map([project_id], label_from_row)?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub(crate) fn all_labels(conn: &Connection) -> Result<Vec<TaskLabel>, CoreError> {
    let sql = format!("SELECT {LABEL_COLUMNS} FROM label ORDER BY project_id, sort_order, name");
    let mut statement = conn.prepare_cached(&sql)?;
    let rows = statement.query_map([], label_from_row)?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub(crate) fn label(conn: &Connection, id: &str) -> Result<TaskLabel, CoreError> {
    let sql = format!("SELECT {LABEL_COLUMNS} FROM label WHERE id = ?1");
    conn.query_row(&sql, [id], label_from_row).optional()?.ok_or_else(|| CoreError::not_found(id))
}

pub(crate) fn write_label(conn: &Connection, label: &TaskLabel) -> Result<(), CoreError> {
    conn.prepare_cached(
        "INSERT INTO label (id, project_id, name, color, sort_order) VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT (id) DO UPDATE SET
             project_id = excluded.project_id, name = excluded.name,
             color = excluded.color, sort_order = excluded.sort_order",
    )?
    .execute(params![label.id, label.project_id, label.name, label.color, label.sort_order])?;
    Ok(())
}

pub(crate) fn next_label_order(conn: &Connection, project_id: &str) -> Result<i64, CoreError> {
    Ok(conn.query_row(
        "SELECT COALESCE(MAX(sort_order), 0) + 1 FROM label WHERE project_id = ?1",
        [project_id],
        |row| row.get(0),
    )?)
}

pub(crate) fn write_task_labels(conn: &Connection, task_id: &str, label_ids: &[String]) -> Result<(), CoreError> {
    conn.execute("DELETE FROM task_label WHERE task_id = ?1", [task_id])?;
    let mut statement = conn.prepare_cached("INSERT OR IGNORE INTO task_label (task_id, label_id) VALUES (?1, ?2)")?;
    for label_id in label_ids {
        statement.execute(params![task_id, label_id])?;
    }
    Ok(())
}

pub(crate) fn insert_default_lanes(conn: &Connection, project_id: &str) -> Result<Vec<Lane>, CoreError> {
    let mut lanes = Vec::with_capacity(DEFAULT_LANES.len());
    for (order, (name, status)) in DEFAULT_LANES.into_iter().enumerate() {
        let lane = Lane {
            id: new_id(),
            project_id: project_id.to_string(),
            name: name.to_string(),
            status,
            sort_order: order as i64,
        };
        upsert_lane(conn, &lane)?;
        lanes.push(lane);
    }
    Ok(lanes)
}

pub(crate) fn lanes(conn: &Connection, project_id: &str) -> Result<Vec<Lane>, CoreError> {
    let sql = format!("SELECT {LANE_COLUMNS} FROM lane WHERE project_id = ?1 ORDER BY sort_order");
    let mut statement = conn.prepare_cached(&sql)?;
    let rows = statement.query_map([project_id], lane_from_row)?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub(crate) fn all_lanes(conn: &Connection) -> Result<Vec<Lane>, CoreError> {
    let sql = format!("SELECT {LANE_COLUMNS} FROM lane ORDER BY project_id, sort_order");
    let mut statement = conn.prepare_cached(&sql)?;
    let rows = statement.query_map([], lane_from_row)?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub(crate) fn lane(conn: &Connection, id: &str) -> Result<Lane, CoreError> {
    let sql = format!("SELECT {LANE_COLUMNS} FROM lane WHERE id = ?1");
    conn.query_row(&sql, [id], lane_from_row).optional()?.ok_or_else(|| CoreError::not_found(id))
}

pub(crate) fn first_lane_with_status(
    conn: &Connection,
    project_id: &str,
    status: TaskStatus,
) -> Result<Option<Lane>, CoreError> {
    let sql =
        format!("SELECT {LANE_COLUMNS} FROM lane WHERE project_id = ?1 AND status = ?2 ORDER BY sort_order LIMIT 1");
    Ok(conn.query_row(&sql, params![project_id, status], lane_from_row).optional()?)
}

pub(crate) fn write_lane(conn: &Connection, lane: &Lane) -> Result<(), CoreError> {
    conn.prepare_cached(
        "INSERT INTO lane (id, project_id, name, status, sort_order) VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT (id) DO UPDATE SET
             project_id = excluded.project_id, name = excluded.name,
             status = excluded.status, sort_order = excluded.sort_order",
    )?
    .execute(params![lane.id, lane.project_id, lane.name, lane.status, lane.sort_order])?;
    Ok(())
}

pub(crate) fn write_project_order(conn: &Connection, ordered_ids: &[String]) -> Result<(), CoreError> {
    let mut statement = conn.prepare_cached("UPDATE project SET sort_order = ?2 WHERE id = ?1")?;
    for (order, id) in ordered_ids.iter().enumerate() {
        statement.execute(params![id, order as i64])?;
    }
    Ok(())
}

pub(crate) fn write_lane_order(conn: &Connection, ordered_ids: &[String]) -> Result<(), CoreError> {
    let mut statement = conn.prepare_cached("UPDATE lane SET sort_order = ?2 WHERE id = ?1")?;
    for (order, id) in ordered_ids.iter().enumerate() {
        statement.execute(params![id, order as i64])?;
    }
    Ok(())
}

pub(crate) fn tasks_in_project(conn: &Connection, project_id: &str) -> Result<Vec<TaskItem>, CoreError> {
    let sql = format!(
        "SELECT {TASK_COLUMNS} FROM task t WHERE t.project_id = ?1 AND t.archived_at IS NULL ORDER BY t.sort_order"
    );
    let mut statement = conn.prepare_cached(&sql)?;
    let rows = statement.query_map([project_id], task_from_row)?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// The project's archived tasks, most recently archived first.
pub(crate) fn archived_tasks_in_project(conn: &Connection, project_id: &str) -> Result<Vec<TaskItem>, CoreError> {
    let sql = format!(
        "SELECT {TASK_COLUMNS} FROM task t WHERE t.project_id = ?1 AND t.archived_at IS NOT NULL ORDER BY t.archived_at DESC"
    );
    let mut statement = conn.prepare_cached(&sql)?;
    let rows = statement.query_map([project_id], task_from_row)?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub(crate) fn task_ids_in_lane(conn: &Connection, lane_id: &str) -> Result<Vec<String>, CoreError> {
    let mut statement = conn.prepare_cached("SELECT id FROM task WHERE lane_id = ?1 ORDER BY sort_order")?;
    let rows = statement.query_map([lane_id], |row| row.get(0))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub(crate) fn write_task_order(conn: &Connection, ordered_ids: &[String]) -> Result<(), CoreError> {
    let mut statement = conn.prepare_cached("UPDATE task SET sort_order = ?2 WHERE id = ?1")?;
    for (order, id) in ordered_ids.iter().enumerate() {
        statement.execute(params![id, order as i64 + 1])?;
    }
    Ok(())
}

pub(crate) fn all_tasks(conn: &Connection) -> Result<Vec<TaskItem>, CoreError> {
    let sql = format!("SELECT {TASK_COLUMNS} FROM task t ORDER BY t.project_id, t.lane_id, t.sort_order");
    let mut statement = conn.prepare_cached(&sql)?;
    let rows = statement.query_map([], task_from_row)?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub(crate) fn task(conn: &Connection, id: &str) -> Result<TaskItem, CoreError> {
    let sql = format!("SELECT {TASK_COLUMNS} FROM task t WHERE t.id = ?1");
    conn.query_row(&sql, [id], task_from_row).optional()?.ok_or_else(|| CoreError::not_found(id))
}

/// If an import repeated a number, look through active tasks in sort order, then newest archived first.
pub(crate) fn task_by_number(conn: &Connection, project_id: &str, number: i64) -> Result<Option<TaskItem>, CoreError> {
    let sql = format!(
        "SELECT {TASK_COLUMNS} FROM task t WHERE t.project_id = ?1 AND t.number = ?2
         ORDER BY t.archived_at DESC NULLS FIRST, CASE WHEN t.archived_at IS NULL THEN t.sort_order END LIMIT 1"
    );
    Ok(conn.prepare_cached(&sql)?.query_row(params![project_id, number], task_from_row).optional()?)
}

pub(crate) fn write_task(conn: &Connection, task: &TaskItem) -> Result<(), CoreError> {
    conn.prepare_cached(
        "INSERT INTO task (id, project_id, lane_id, title, notes, status, priority, due_date, sort_order,
                           created_at, completed_at, number, kind, cycle_id, module_id, archived_at,
                           agent, agent_session, commit_id, commit_date)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20)
         ON CONFLICT (id) DO UPDATE SET
             project_id = excluded.project_id, lane_id = excluded.lane_id, title = excluded.title,
             notes = excluded.notes, status = excluded.status, priority = excluded.priority,
             due_date = excluded.due_date, sort_order = excluded.sort_order,
             created_at = excluded.created_at, completed_at = excluded.completed_at,
             number = excluded.number, kind = excluded.kind, cycle_id = excluded.cycle_id,
             module_id = excluded.module_id, archived_at = excluded.archived_at,
             commit_id = excluded.commit_id, commit_date = excluded.commit_date",
    )?
    .execute(params![
        task.id,
        task.project_id,
        task.lane_id,
        task.title,
        task.notes,
        task.status,
        task.priority,
        task.due_date,
        task.sort_order,
        task.created_at,
        task.completed_at,
        task.number,
        task.kind,
        task.cycle_id,
        task.module_id,
        task.archived_at,
        task.agent,
        task.agent_session,
        task.commit_id,
        task.commit_date
    ])?;
    Ok(())
}

/// Sets who holds a task. The agent fields change only here: `upsert_task` writes them for a new
/// row and leaves them alone on an existing one, so a save from a copy read before a claim can't
/// undo that claim.
pub(crate) fn set_task_agent(
    conn: &Connection,
    id: &str,
    agent: &str,
    session: AgentSession,
    claim: &str,
) -> Result<(), CoreError> {
    conn.prepare_cached("UPDATE task SET agent = ?2, agent_session = ?3, agent_claim = ?4 WHERE id = ?1")?
        .execute(params![id, agent, session, claim])?;
    Ok(())
}

#[cfg(test)]
pub(crate) fn create_version_one_schema(conn: &Connection) -> Result<(), CoreError> {
    create_projects_and_tasks(conn)?;
    conn.pragma_update(None, "user_version", 1)?;
    Ok(())
}

// MARK: Writes that the change feed records

/// Runs `write` in a write transaction: the caller's, or one of its own that takes the lock first.
/// A write and its feed rows land together, and two connections never hand out the same clock.
/// A store method's write: its own `BEGIN IMMEDIATE` transaction, or, when one is open already
/// (`openboard batch`), a savepoint inside it, so the method's changes go or stay together and the
/// batch's go or stay as one. Dropped without `commit`, it rolls back either way.
pub(crate) enum Write<'a> {
    Top(rusqlite::Transaction<'a>),
    Nested(rusqlite::Savepoint<'a>),
}

impl Write<'_> {
    pub(crate) fn commit(self) -> Result<(), CoreError> {
        match self {
            Write::Top(transaction) => transaction.commit()?,
            Write::Nested(savepoint) => savepoint.commit()?,
        }
        Ok(())
    }
}

impl std::ops::Deref for Write<'_> {
    type Target = Connection;

    fn deref(&self) -> &Connection {
        match self {
            Write::Top(transaction) => transaction,
            Write::Nested(savepoint) => savepoint,
        }
    }
}

pub(crate) fn write(conn: &mut Connection) -> Result<Write<'_>, CoreError> {
    Ok(if conn.is_autocommit() { Write::Top(conn.transaction()?) } else { Write::Nested(conn.savepoint()?) })
}

pub(crate) fn in_write<T>(conn: &Connection, write: impl FnOnce() -> Result<T, CoreError>) -> Result<T, CoreError> {
    if !conn.is_autocommit() {
        return write();
    }
    conn.execute_batch("BEGIN IMMEDIATE")?;
    match write() {
        Ok(value) => {
            conn.execute_batch("COMMIT")?;
            Ok(value)
        }
        Err(error) => {
            let _ = conn.execute_batch("ROLLBACK");
            Err(error)
        }
    }
}

fn pin(conn: &Connection, id: &str) -> Result<Option<Pin>, CoreError> {
    let sql = format!("SELECT {PIN_COLUMNS} FROM pin WHERE id = ?1");
    Ok(conn.query_row(&sql, [id], pin_from_row).optional()?)
}

fn ids(conn: &Connection, sql: &str, key: &str) -> Result<Vec<String>, CoreError> {
    let mut statement = conn.prepare_cached(sql)?;
    let rows = statement.query_map([key], |row| row.get(0))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub(crate) fn upsert_project(conn: &Connection, project: &Project) -> Result<(), CoreError> {
    in_write(conn, || {
        let before = crate::db::project(conn, &project.id).ok();
        write_project(conn, project)?;
        let after = crate::db::project(conn, &project.id)?;
        let target = Target { entity: "project", id: &project.id, project_id: &project.id };
        feed::record_row(conn, &target, before.as_ref(), &after, &["sort_order"])
    })
}

pub(crate) fn upsert_lane(conn: &Connection, lane: &Lane) -> Result<(), CoreError> {
    in_write(conn, || {
        let before = crate::db::lane(conn, &lane.id).ok();
        write_lane(conn, lane)?;
        let after = crate::db::lane(conn, &lane.id)?;
        let target = Target { entity: "lane", id: &lane.id, project_id: &lane.project_id };
        feed::record_row(conn, &target, before.as_ref(), &after, &["sort_order"])
    })
}

pub(crate) fn upsert_label(conn: &Connection, label: &TaskLabel) -> Result<(), CoreError> {
    in_write(conn, || {
        let before = crate::db::label(conn, &label.id).ok();
        write_label(conn, label)?;
        let after = crate::db::label(conn, &label.id)?;
        let target = Target { entity: "label", id: &label.id, project_id: &label.project_id };
        feed::record_row(conn, &target, before.as_ref(), &after, &[])
    })
}

pub(crate) fn upsert_cycle(conn: &Connection, cycle: &Cycle) -> Result<(), CoreError> {
    in_write(conn, || {
        let before = crate::db::cycle(conn, &cycle.id).ok();
        write_cycle(conn, cycle)?;
        let after = crate::db::cycle(conn, &cycle.id)?;
        let target = Target { entity: "cycle", id: &cycle.id, project_id: &cycle.project_id };
        feed::record_row(conn, &target, before.as_ref(), &after, &[])
    })
}

pub(crate) fn upsert_module(conn: &Connection, module: &Module) -> Result<(), CoreError> {
    in_write(conn, || {
        let before = crate::db::module(conn, &module.id).ok();
        write_module(conn, module)?;
        let after = crate::db::module(conn, &module.id)?;
        let target = Target { entity: "module", id: &module.id, project_id: &module.project_id };
        feed::record_row(conn, &target, before.as_ref(), &after, &[])
    })
}

pub(crate) fn upsert_task(conn: &Connection, task: &TaskItem) -> Result<(), CoreError> {
    in_write(conn, || {
        let before = crate::db::task(conn, &task.id).ok();
        write_task(conn, task)?;
        let after = crate::db::task(conn, &task.id)?;
        let target = Target { entity: "task", id: &task.id, project_id: &task.project_id };
        feed::record_row(conn, &target, before.as_ref(), &after, &["sort_order", "label_ids"])
    })
}

pub(crate) fn upsert_pin(conn: &Connection, pin: &Pin) -> Result<(), CoreError> {
    in_write(conn, || {
        let before = crate::db::pin(conn, &pin.id)?;
        write_pin(conn, pin)?;
        let after = crate::db::pin(conn, &pin.id)?.ok_or_else(|| CoreError::not_found(&pin.id))?;
        let target = Target { entity: "pin", id: &pin.id, project_id: &pin.project_id };
        feed::record_row(conn, &target, before.as_ref(), &after, &["sort_order"])
    })
}

pub(crate) fn set_task_labels(conn: &Connection, task_id: &str, label_ids: &[String]) -> Result<(), CoreError> {
    in_write(conn, || {
        let before = ids(conn, "SELECT label_id FROM task_label WHERE task_id = ?1", task_id)?;
        write_task_labels(conn, task_id, label_ids)?;
        let after = ids(conn, "SELECT label_id FROM task_label WHERE task_id = ?1", task_id)?;
        let project_id = crate::db::task(conn, task_id)?.project_id;
        let target = Target { entity: "task", id: task_id, project_id: &project_id };
        feed::record_labels(conn, &target, before, after)
    })
}

pub(crate) fn set_project_order(conn: &Connection, ordered_ids: &[String]) -> Result<(), CoreError> {
    in_write(conn, || {
        let before = ids(conn, "SELECT id FROM project WHERE ?1 = ?1 ORDER BY sort_order, created_at", "")?;
        write_project_order(conn, ordered_ids)?;
        let after = ids(conn, "SELECT id FROM project WHERE ?1 = ?1 ORDER BY sort_order, created_at", "")?;
        feed::record_order(
            conn,
            &Target { entity: "project", id: "", project_id: "" },
            "projects",
            &before,
            &after,
            false,
        )
    })
}

pub(crate) fn set_lane_order(conn: &Connection, ordered_ids: &[String]) -> Result<(), CoreError> {
    let Some(first) = ordered_ids.first() else { return Ok(()) };
    in_write(conn, || {
        let project_id = crate::db::lane(conn, first)?.project_id;
        let sql = "SELECT id FROM lane WHERE project_id = ?1 ORDER BY sort_order";
        let before = ids(conn, sql, &project_id)?;
        write_lane_order(conn, ordered_ids)?;
        let after = ids(conn, sql, &project_id)?;
        let target = Target { entity: "project", id: &project_id, project_id: &project_id };
        feed::record_order(conn, &target, "lanes", &before, &after, false)
    })
}

pub(crate) fn set_task_order(conn: &Connection, ordered_ids: &[String]) -> Result<(), CoreError> {
    let Some(first) = ordered_ids.first() else { return Ok(()) };
    in_write(conn, || {
        let task = crate::db::task(conn, first)?;
        let before = task_ids_in_lane(conn, &task.lane_id)?;
        write_task_order(conn, ordered_ids)?;
        let after = task_ids_in_lane(conn, &task.lane_id)?;
        let target = Target { entity: "lane", id: &task.lane_id, project_id: &task.project_id };
        feed::record_order(conn, &target, "tasks", &before, &after, true)
    })
}

pub(crate) fn set_pin_order(conn: &Connection, ordered_ids: &[String]) -> Result<(), CoreError> {
    let Some(first) = ordered_ids.first() else { return Ok(()) };
    in_write(conn, || {
        let Some(project_id) = crate::db::pin(conn, first)?.map(|pin| pin.project_id) else {
            return write_pin_order(conn, ordered_ids);
        };
        let sql = "SELECT id FROM pin WHERE project_id = ?1 ORDER BY sort_order, id";
        let before = ids(conn, sql, &project_id)?;
        write_pin_order(conn, ordered_ids)?;
        let after = ids(conn, sql, &project_id)?;
        let target = Target { entity: "project", id: &project_id, project_id: &project_id };
        feed::record_order(conn, &target, "pins", &before, &after, false)
    })
}

/// Deletes one row of `entity` (`project`, `lane`, `label`, `cycle`, `module`, `task`, `pin`, or
/// `link`, whose table is `item_link`), and records it. Returns how many rows went (0 or 1). What the database removes
/// with it (a project's lanes and tasks, a task's labels) goes the same way on every device.
pub(crate) fn delete_row(conn: &Connection, entity: &str, id: &str) -> Result<usize, CoreError> {
    let (table, sql) = match entity {
        "project" => ("project", "SELECT id FROM project WHERE id = ?1".to_string()),
        "lane" | "label" | "cycle" | "module" | "task" | "pin" => {
            (entity, format!("SELECT project_id FROM {entity} WHERE id = ?1"))
        }
        "outside" => (
            "outside_link",
            "SELECT task.project_id FROM outside_link JOIN task ON task.id = outside_link.task_id WHERE outside_link.id = ?1"
                .to_string(),
        ),
        // A link belongs to its source task's project.
        "link" => (
            "item_link",
            "SELECT task.project_id FROM item_link JOIN task ON task.id = item_link.source_item WHERE item_link.id = ?1"
                .to_string(),
        ),
        _ => return Err(CoreError::invalid(format!("Unknown kind of item '{entity}'."))),
    };
    in_write(conn, || {
        let Some(project_id) = conn.query_row(&sql, [id], |row| row.get::<_, String>(0)).optional()? else {
            return Ok(0);
        };
        feed::record_delete(conn, &Target { entity, id, project_id: &project_id })?;
        keep_deleted(conn, entity, id, &project_id)?;
        Ok(conn.execute(&format!("DELETE FROM {table} WHERE id = ?1"), [id])?)
    })
}

/// A History entry for a deleted item that outlives it (a task's own History goes with the task),
/// with the whole row as it was, so it can be brought back.
fn keep_deleted(conn: &Connection, entity: &str, id: &str, project_id: &str) -> Result<(), CoreError> {
    let Some(actor) = feed::actor(conn) else { return Ok(()) };
    let json = |value: Result<serde_json::Value, serde_json::Error>| value.unwrap_or_default();
    let (name, row) = match entity {
        "project" => project(conn, id).map(|row| (row.name.clone(), json(serde_json::to_value(row))))?,
        "lane" => lane(conn, id).map(|row| (row.name.clone(), json(serde_json::to_value(row))))?,
        "label" => label(conn, id).map(|row| (row.name.clone(), json(serde_json::to_value(row))))?,
        "cycle" => cycle(conn, id).map(|row| (row.name.clone(), json(serde_json::to_value(row))))?,
        "module" => module(conn, id).map(|row| (row.name.clone(), json(serde_json::to_value(row))))?,
        "task" => task(conn, id).map(|row| (row.title.clone(), json(serde_json::to_value(row))))?,
        "link" => item_link(conn, id).map(|row| (row.kind.as_str().to_string(), json(serde_json::to_value(row))))?,
        "outside" => outside_link(conn, id)
            .map(|row| (format!("{} {}", row.connector, row.outside_id), json(serde_json::to_value(row))))?,
        _ => (String::new(), json(serde_json::to_value(pin(conn, id)?))),
    };
    conn.prepare_cached(
        "INSERT INTO entity_change (entity, entity_id, project_id, at, field, old_value, actor, device, clock, old_raw)
         VALUES (?1, ?2, ?3, ?4, 'deleted', ?5, ?6, ?7, ?8, ?9)",
    )?
    .execute(params![
        entity,
        id,
        project_id,
        now_millis(),
        name,
        actor,
        device_id(conn)?,
        next_clock(conn)?,
        row.to_string()
    ])?;
    Ok(())
}

#[cfg(test)]
pub(crate) fn tests_connection(store: &crate::store::ProjectStore) -> std::sync::MutexGuard<'_, Connection> {
    store.tests_connection()
}

#[cfg(test)]
pub(crate) fn tests_task(store: &crate::store::ProjectStore, id: &str) -> TaskItem {
    task(&store.tests_connection(), id).unwrap()
}
