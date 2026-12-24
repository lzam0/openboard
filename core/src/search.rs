use std::collections::HashMap;

use rusqlite::Connection;

use crate::db;
use crate::error::CoreError;
use crate::model::{Module, Project, TaskItem, TaskStatus};

#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize, uniffi::Record)]
pub struct SearchResults {
    pub projects: Vec<Project>,
    pub tasks: Vec<TaskItem>,
    pub modules: Vec<Module>,
}

const MAX_OTHER_RESULTS: usize = 8;

#[derive(Default)]
pub(crate) struct SearchIndex {
    version: Option<(u64, i64)>,
    projects: Vec<IndexedProject>,
}

struct IndexedProject {
    project: Project,
    name: String,
    key: String,
    notes: String,
    modules: Vec<(Module, String)>,
    tasks: Vec<IndexedTask>,
}

struct IndexedTask {
    task: TaskItem,
    id: String,
    title: String,
    notes: String,
    labels: Vec<String>,
    module: Option<String>,
    cycle: Option<String>,
    attachments: Vec<String>,
}

impl SearchIndex {
    pub(crate) fn search(&mut self, conn: &Connection, query: &str, limit: u32) -> Result<SearchResults, CoreError> {
        let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
        if words.is_empty() {
            return Ok(SearchResults::default());
        }
        let version = (conn.total_changes(), conn.query_row("PRAGMA data_version", [], |row| row.get(0))?);
        if self.version != Some(version) {
            let snapshot = conn.unchecked_transaction()?;
            let mut attachments_by_task: HashMap<String, Vec<String>> = HashMap::new();
            for attachment in db::attachments(&snapshot, None)? {
                attachments_by_task.entry(attachment.task_id).or_default().push(attachment.filename.to_lowercase());
            }
            let projects = db::projects(&snapshot, false)?
                .into_iter()
                .map(|project| IndexedProject::load(&snapshot, project, &attachments_by_task))
                .collect::<Result<Vec<_>, _>>()?;
            snapshot.commit()?;
            self.projects = projects;
            self.version = Some(version);
        }

        let mut results = SearchResults::default();
        let mut scored_tasks = Vec::new();
        for project in &self.projects {
            let in_project = |word: &str| project.name.contains(word) || project.key.contains(word);
            if results.projects.len() < MAX_OTHER_RESULTS
                && words.iter().all(|word| in_project(word) || project.notes.contains(word))
            {
                results.projects.push(project.project.clone());
            }
            for (module, text) in &project.modules {
                if results.modules.len() == MAX_OTHER_RESULTS {
                    break;
                }
                if words.iter().any(|word| text.contains(word))
                    && words.iter().all(|word| text.contains(word) || in_project(word))
                {
                    results.modules.push(module.clone());
                }
            }
            if limit > 0 {
                for task in &project.tasks {
                    if let Some(score) = task.score(&words, in_project) {
                        scored_tasks.push((score, &task.task));
                    }
                }
            }
        }
        scored_tasks.sort_by(|(a_score, a), (b_score, b)| {
            b_score.cmp(a_score).then(b.created_at.cmp(&a.created_at)).then(b.number.cmp(&a.number))
        });
        results.tasks = scored_tasks.into_iter().take(limit as usize).map(|(_, task)| task.clone()).collect();
        Ok(results)
    }
}

impl IndexedProject {
    fn load(
        conn: &Connection,
        project: Project,
        attachments_by_task: &HashMap<String, Vec<String>>,
    ) -> Result<Self, CoreError> {
        let name = project.name.to_lowercase();
        let key = project.key.to_lowercase();
        let notes = project.notes.to_lowercase();
        let labels: HashMap<_, _> =
            db::labels(conn, &project.id)?.into_iter().map(|label| (label.id, label.name.to_lowercase())).collect();
        let modules = db::modules(conn, Some(&project.id))?;
        let module_names: HashMap<_, _> =
            modules.iter().map(|module| (module.id.as_str(), module.name.to_lowercase())).collect();
        let cycle_names: HashMap<_, _> = db::cycles(conn, Some(&project.id))?
            .into_iter()
            .map(|cycle| (cycle.id, cycle.name.to_lowercase()))
            .collect();
        let tasks = db::tasks_in_project(conn, &project.id)?
            .into_iter()
            .map(|task| IndexedTask {
                id: format!("{key}-{}", task.number),
                title: task.title.to_lowercase(),
                notes: task.notes.to_lowercase(),
                labels: task.label_ids.iter().filter_map(|id| labels.get(id).cloned()).collect(),
                module: task.module_id.as_deref().and_then(|id| module_names.get(id).cloned()),
                cycle: task.cycle_id.as_ref().and_then(|id| cycle_names.get(id).cloned()),
                attachments: attachments_by_task.get(&task.id).cloned().unwrap_or_default(),
                task,
            })
            .collect();
        let modules = modules
            .into_iter()
            .map(|module| {
                let text = format!("{} {}", module.name.to_lowercase(), module.description.to_lowercase());
                (module, text)
            })
            .collect();
        Ok(Self { project, name, key, notes, modules, tasks })
    }
}

impl IndexedTask {
    fn score(&self, words: &[String], in_project: impl Fn(&str) -> bool) -> Option<u64> {
        let mut score = 0;
        let mut hits_task = false;
        for word in words {
            let word = word.as_str();
            let hit = if self.id == word {
                100
            } else if self.id.starts_with(word) && word.contains('-') {
                80
            } else if self.title.starts_with(word) {
                40
            } else if self.title.split(|c: char| !c.is_alphanumeric()).any(|part| part.starts_with(word)) {
                30
            } else if self.title.contains(word) {
                20
            } else if self.labels.iter().any(|label| label.contains(word)) {
                12
            } else if self.module.as_ref().is_some_and(|name| name.contains(word)) {
                10
            } else if self.cycle.as_ref().is_some_and(|name| name.contains(word)) {
                9
            } else if self.attachments.iter().any(|name| name.contains(word)) {
                8
            } else if self.notes.contains(word) {
                6
            } else if in_project(word) {
                1
            } else {
                return None;
            };
            hits_task |= hit > 1;
            score += hit;
        }
        hits_task.then_some(score + if self.task.status != TaskStatus::Done { 5 } else { 0 })
    }
}

#[cfg(test)]
mod tests {
    use crate::store::ProjectStore;

    #[test]
    fn search_indexes_attachment_filenames_ranks_above_notes_and_refreshes_on_remove() {
        let root = std::env::temp_dir().join(format!("openboard-search-attach-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let src = root.join("Q4-Invoice.PDF");
        std::fs::write(&src, b"%PDF-1.4").unwrap();

        let store = ProjectStore::open(root.join("OpenBoard.sqlite").to_string_lossy().into_owned()).unwrap();
        let project = store.create_project("Finance".into()).unwrap();
        let todo = store
            .lanes(project.id.clone())
            .unwrap()
            .into_iter()
            .find(|lane| lane.status == crate::model::TaskStatus::Todo)
            .unwrap();
        let notes_task = store.create_task(todo.id.clone(), "Check email".into(), false).unwrap();
        store.update_task(crate::model::TaskItem { notes: "waiting on invoice".into(), ..notes_task.clone() }).unwrap();
        let file_task = store.create_task(todo.id, "Vendor payment".into(), false).unwrap();

        // Warm cache before adding attachment to confirm invalidation works.
        assert_eq!(store.search_tasks("invoice".into(), 10).unwrap().len(), 1);

        let attached = store.add_attachment(file_task.id.clone(), src.to_string_lossy().into_owned(), None).unwrap();
        let hits = store.search_tasks("finance invoice".into(), 10).unwrap();
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].id, file_task.id);
        assert_eq!(hits[1].id, notes_task.id);

        store.remove_attachment(attached.id).unwrap();
        let after = store.search_tasks("invoice".into(), 10).unwrap();
        assert_eq!(after.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), vec![notes_task.id.as_str()]);

        drop(store);
        std::fs::remove_dir_all(&root).unwrap();
    }
}
