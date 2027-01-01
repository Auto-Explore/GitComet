mod abort;
pub(in crate::view) mod availability;
pub(super) mod create_branch_row;
mod dialog_parts;
pub(in crate::view) mod finish;
pub(in crate::view) mod integrate;
mod popover;
mod preflight;
pub(in crate::view) mod start;
mod type_pills;
mod undo;
pub(in crate::view) mod update;
mod warnings;

pub(super) use popover::panel;

/// The open Git Flow dialog's form, one per dialog.
#[derive(Default)]
pub(in crate::view) struct GitFlowForms {
    opened_revision: u64,
    confirmation: Option<Box<preflight::Confirmation>>,
    pub(in crate::view::panels::popover) start: Option<start::StartForm>,
    pub(in crate::view::panels::popover) finish: Option<finish::FinishForm>,
    pub(in crate::view::panels::popover) update: Option<update::UpdateForm>,
    pub(in crate::view::panels::popover) integrate: Option<integrate::IntegrateForm>,
}

impl GitFlowForms {
    pub(super) fn reviewing(&self) -> bool {
        self.confirmation.is_some()
    }
}
