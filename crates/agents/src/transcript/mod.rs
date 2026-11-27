mod command_label;
mod file_refs;
mod markdown;
mod quick_reply;
mod run_detect;
mod trail;

#[cfg(test)]
mod fixture;

pub use command_label::display_command;
pub use file_refs::{Candidate, Link, candidates, in_project_index, is_file, resolve};
pub use quick_reply::{offers_yes_no, turn_offers_yes_no};
pub use run_detect::{CodeBlock, Runnable, bang_command, runnable};
pub use trail::{
    Block, Fold, Item, Notice, Options, Role, Tool, ToolKind, ToolStatus, activity_still_running,
    first_foldable_index, foldable_work, folded_items, group, prose_summary, work_summary,
};
