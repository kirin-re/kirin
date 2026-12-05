use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Command {
    pub id: String,
    pub label: String,
    pub description: String,
    pub required_capabilities: Vec<String>,
}
#[derive(Default)]
pub struct Registry {
    pub commands: BTreeMap<String, Command>,
}
impl Registry {
    pub fn register_command(&mut self, command: Command) -> Result<(), &'static str> {
        if !command.id.contains('.') {
            return Err("Command ID must be namespaced");
        }
        if self.commands.contains_key(&command.id) {
            return Err("Command already registered");
        }
        self.commands.insert(command.id.clone(), command);
        Ok(())
    }
}
