//! What a running connector may ask the `openboard` command to do: the permissions it asked for
//! when it was added, and nothing else. The runner starts it with `OPENBOARD_CONNECTOR`, and every
//! call it makes (a command, each call of a batch) is checked against its manifest. This keeps a
//! connector to what it said it does; it is not a sandbox, since the program runs as the person.

use serde_json::Value;

use super::{Manifest, Permission};
use crate::error::CoreError;

/// The permission a tool needs, or `None` for tools no connector may use.
fn needs(tool: &str) -> Option<Permission> {
    Some(match tool {
        "list_projects" | "list_tasks" | "get_task" | "search_tasks" | "get_history" | "list_connections"
        | "list_attachments" | "export_data" | "list_cycles" | "cycle_report" => Permission::Read,
        "create_task" | "create_tasks" | "update_task" | "claim_task" | "release_task" | "archive_task"
        | "restore_task" | "link_task" | "unlink_task" | "add_attachment" | "remove_attachment" | "restore_change"
        | "carry_cycle" => Permission::WriteTasks,
        "connect_task" | "set_connection_state" | "disconnect_task" => Permission::Links,
        "create_project" | "update_project" | "create_lane" | "update_lane" | "create_label" | "update_label"
        | "create_module" | "update_module" | "create_cycle" | "update_cycle" | "start_cycle" | "complete_cycle" => {
            Permission::Create
        }
        "delete_task" | "delete_cycle" => Permission::Delete,
        "import_data" | "discard_changes" => Permission::Apply,
        _ => return None,
    })
}

fn refused(manifest: &Manifest, what: &str, permission: Option<Permission>) -> CoreError {
    CoreError::invalid(match permission {
        Some(permission) => format!(
            "The {} connector may not {what}: it didn't ask for \"{}\" when it was added.",
            manifest.name,
            permission.as_str()
        ),
        None => format!("The {} connector may not {what}.", manifest.name),
    })
}

/// Checks one tool call a connector makes.
pub fn check_tool(manifest: &Manifest, tool: &str, args: &Value) -> Result<(), CoreError> {
    if tool == "connector_state" {
        // Its own state, and only its own.
        let named = args.get("connector").and_then(Value::as_str).unwrap_or_default().trim().to_lowercase();
        return if named == manifest.id {
            Ok(())
        } else {
            Err(refused(manifest, "read or change another connector's state", None))
        };
    }
    match needs(tool) {
        Some(permission) if manifest.has(permission) => Ok(()),
        permission => Err(refused(manifest, &tool.replace('_', " "), permission)),
    }
}

/// Checks reading the change feed: it needs `read`, and `--connector` names itself.
pub fn check_changes(manifest: &Manifest, connector: &str) -> Result<(), CoreError> {
    if !manifest.has(Permission::Read) {
        return Err(refused(manifest, "read the change feed", Some(Permission::Read)));
    }
    if !connector.is_empty() && connector != manifest.id {
        return Err(refused(manifest, "read the feed from another connector's place", None));
    }
    Ok(())
}

pub fn check_apply(manifest: &Manifest) -> Result<(), CoreError> {
    if manifest.has(Permission::Apply) {
        Ok(())
    } else {
        Err(refused(manifest, "apply changes", Some(Permission::Apply)))
    }
}

pub fn refuse(manifest: &Manifest, what: &str) -> CoreError {
    refused(manifest, what, None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_connector_does_only_what_it_asked_for() {
        let mut value = json!({
            "id": "github", "name": "GitHub Issues", "version": "1.0.0", "run": { "linux": "run", "macos": "run" },
            "mode": "manual", "permissions": ["read", "links"], "contract": 1
        });
        let manifest = Manifest::parse(&value.to_string()).unwrap();
        check_tool(&manifest, "get_task", &json!({})).unwrap();
        check_tool(&manifest, "connect_task", &json!({})).unwrap();
        let error = check_tool(&manifest, "update_task", &json!({})).unwrap_err().to_string();
        assert_eq!(
            error,
            "The GitHub Issues connector may not update task: it didn't ask for \"write-tasks\" when it was added."
        );
        assert!(check_tool(&manifest, "delete_task", &json!({})).is_err());
        assert!(check_tool(&manifest, "set_project_repository", &json!({})).is_err());
        check_tool(&manifest, "connector_state", &json!({ "connector": "GitHub" })).unwrap();
        assert!(check_tool(&manifest, "connector_state", &json!({ "connector": "sync" })).is_err());
        check_changes(&manifest, "github").unwrap();
        assert!(check_changes(&manifest, "sync").is_err());
        assert!(check_apply(&manifest).is_err());
        check_tool(&manifest, "list_attachments", &json!({})).unwrap();
        let add_err = check_tool(&manifest, "add_attachment", &json!({})).unwrap_err().to_string();
        assert_eq!(
            add_err,
            "The GitHub Issues connector may not add attachment: it didn't ask for \"write-tasks\" when it was added."
        );
        let remove_err = check_tool(&manifest, "remove_attachment", &json!({})).unwrap_err().to_string();
        assert_eq!(
            remove_err,
            "The GitHub Issues connector may not remove attachment: it didn't ask for \"write-tasks\" when it was added."
        );
        value["permissions"] = json!(["apply"]);
        let syncer = Manifest::parse(&value.to_string()).unwrap();
        check_apply(&syncer).unwrap();
        assert!(check_changes(&syncer, "").is_err());
        assert!(check_tool(&syncer, "list_attachments", &json!({})).is_err());
        value["permissions"] = json!(["write-tasks"]);
        let writer = Manifest::parse(&value.to_string()).unwrap();
        check_tool(&writer, "add_attachment", &json!({})).unwrap();
        check_tool(&writer, "remove_attachment", &json!({})).unwrap();
    }
}
