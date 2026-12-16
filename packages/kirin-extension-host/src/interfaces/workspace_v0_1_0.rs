//! Adapter for `kirin:extension/workspace@0.1.0`.

use crate::{
    State,
    interfaces::{common_v0_1_0::error_of, unexpected},
    worlds::v0_1_0::kirin::extension::{common, workspace},
};
use kirin_extension_protocol::{Call, Return, workspace as protocol};

impl workspace::Host for State {
    fn state(&mut self) -> wasmtime::Result<workspace::ProjectState> {
        match self.call(Call::Workspace(protocol::Call::State))? {
            Return::Workspace(protocol::Return::State(state)) => Ok(workspace::ProjectState {
                workspace_id: state.workspace_id,
                open: state.open,
                name: state.name,
            }),
            other => Err(unexpected(other)),
        }
    }

    fn open_project(
        &mut self,
        path: String,
    ) -> wasmtime::Result<Result<workspace::OpenedProject, common::Error>> {
        match self.call(Call::Workspace(protocol::Call::OpenProject { path }))? {
            Return::Workspace(protocol::Return::Opened(result)) => Ok(result
                .map(|opened| workspace::OpenedProject {
                    same_workspace: opened.same_workspace,
                    workspace_id: opened.workspace_id,
                })
                .map_err(error_of)),
            other => Err(unexpected(other)),
        }
    }

    fn create_project(
        &mut self,
        binary_path: String,
        project_path: Option<String>,
    ) -> wasmtime::Result<Result<workspace::OpenedProject, common::Error>> {
        match self.call(Call::Workspace(protocol::Call::CreateProject {
            binary_path,
            project_path,
        }))? {
            Return::Workspace(protocol::Return::Opened(result)) => Ok(result
                .map(|opened| workspace::OpenedProject {
                    same_workspace: opened.same_workspace,
                    workspace_id: opened.workspace_id,
                })
                .map_err(error_of)),
            other => Err(unexpected(other)),
        }
    }
}
