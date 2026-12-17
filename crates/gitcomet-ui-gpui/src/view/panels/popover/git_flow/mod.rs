mod abort;
pub(in crate::view) mod availability;
mod check;
pub(super) mod create_branch_row;
mod dialog;
mod dialog_parts;
pub(in crate::view) mod finish;
pub(in crate::view) mod form;
pub(in crate::view) mod integrate;
mod popover;
mod settings;
pub(in crate::view) mod setup;
mod shared;
pub(in crate::view) mod start;
mod table;
mod type_pills;
mod undo;
pub(in crate::view) mod update;

pub(super) use popover::panel;

/// The open Git Flow dialog's form, one per dialog.
#[derive(Default)]
pub(in crate::view) struct GitFlowForms {
    pub(in crate::view::panels::popover) settings: Option<form::SettingsForm>,
    pub(in crate::view::panels::popover) start: Option<start::StartForm>,
    pub(in crate::view::panels::popover) finish: Option<finish::FinishForm>,
    pub(in crate::view::panels::popover) update: Option<update::UpdateForm>,
    pub(in crate::view::panels::popover) integrate: Option<integrate::IntegrateForm>,
}
