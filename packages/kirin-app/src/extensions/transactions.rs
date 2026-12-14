//! Explicit background transaction service.

use crate::{
    extensions::{session::Session, storage::StagedStorage},
    knowledge::Batch,
};
use kirin_extension_protocol::{CallError, Permission, transactions as proto};
use kirin_project::Origin;

/// Commits an explicit background transaction staged by a service.
pub type TransactionCommitter<'a> =
    &'a mut dyn FnMut(&str, Batch, StagedStorage) -> Result<(), CallError>;

impl<'a> Session<'a> {
    pub(crate) fn answer_transactions(&mut self, call: proto::Call) -> proto::Return {
        match call {
            proto::Call::Begin { label } => proto::Return::Ack(self.begin_transaction(label)),
            proto::Call::Commit => proto::Return::Ack(self.commit_transaction()),
            proto::Call::Abort => {
                self.abort_transaction();
                proto::Return::Aborted
            }
        }
    }

    fn begin_transaction(&mut self, label: String) -> Result<(), CallError> {
        if !self.has_permission(Permission::EditProject) {
            return Err(CallError::Denied(Permission::EditProject));
        }
        if label.trim().is_empty() {
            return Err(CallError::Invalid(
                "transaction label must not be empty".into(),
            ));
        }
        if self.active_transaction.is_some() {
            return Err(CallError::Invalid(
                "a transaction is already active for this host".into(),
            ));
        }
        self.active_transaction = Some(label);
        self.batch = Batch::new(Origin::Extension(self.extension_id.clone()));
        Ok(())
    }

    fn commit_transaction(&mut self) -> Result<(), CallError> {
        let Some(label) = self.active_transaction.take() else {
            return Err(CallError::Invalid("no active transaction to commit".into()));
        };
        let batch = std::mem::replace(
            &mut self.batch,
            Batch::new(Origin::Extension(self.extension_id.clone())),
        );
        let storage = self.storage.take_staged_copy();
        if let Some(committer) = self.transaction_committer.as_deref_mut() {
            committer(&label, batch, storage)
        } else {
            // Restore staged edits so a single-run caller without a committer can still inspect them.
            self.batch = batch;
            Ok(())
        }
    }

    pub(crate) fn abort_transaction(&mut self) {
        self.active_transaction = None;
        self.batch = Batch::new(Origin::Extension(self.extension_id.clone()));
    }
}
