//! Adapter for `kirin:extension/common@0.1.0`.

use crate::{State, worlds::v0_1_0::kirin::extension::common};
use kirin_extension_protocol::{self as protocol, CallError};

impl common::Host for State {}

pub(crate) fn error_of(error: CallError) -> common::Error {
    match error {
        CallError::Denied(protocol::Permission::EditProject) => {
            common::Error::Denied(common::Permission::EditProject)
        }
        CallError::Denied(protocol::Permission::RunInBackground) => {
            common::Error::Denied(common::Permission::RunInBackground)
        }
        CallError::Denied(protocol::Permission::ManageProjects) => {
            common::Error::Denied(common::Permission::ManageProjects)
        }
        CallError::Invalid(reason) => common::Error::Invalid(reason),
        CallError::NoProgram => common::Error::NoProgram,
    }
}
