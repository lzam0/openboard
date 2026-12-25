uniffi::setup_scaffolding!();

pub mod agent;
mod apply;
mod attachments;
pub mod cli;
mod clock;
pub mod connector;
mod db;
mod discard;
mod error;
mod external_import;
mod feed;
pub mod ffi;
mod git;
mod model;
mod restore;
mod search;
mod sprint;
mod sprint_report;
mod store;
mod transfer;

pub use attachments::AttachmentCopies;
pub use error::CoreError;
pub use git::{CommitDetails, GitCommit};
pub use model::{
    AgentSession, Attachment, Cycle, ItemLink, Lane, LinkKind, Module, NewProject, OutsideLink, Pin, PinKind, Priority,
    Project, SwimlaneMove, TaskChange, TaskItem, TaskKind, TaskLabel, TaskStatus, ThemeMode,
};
pub use search::SearchResults;
pub use sprint::{CycleCarry, CycleCompletion, CycleDraft, CycleState};
pub use sprint_report::{BurnupDay, CycleReport, ScheduleStatus, SprintSuggestion, SuggestionKind};
pub use store::ProjectStore;
pub use transfer::{BundleSummary, ImportMode, ImportSummary};

/// The `openboard` command, for the app's executable when it starts under that name.
#[uniffi::export]
pub fn run_command_line(arguments: Vec<String>) -> i32 {
    cli::run(arguments)
}
