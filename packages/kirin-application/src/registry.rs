use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PanelRegistration {
    pub type_id: String,
    pub title: String,
    pub icon: String,
    pub multiple: bool,
    pub creation_command: String,
    pub minimum_size: [f32; 2],
    pub default_placement: String,
    pub state_version: u32,
    pub binding_modes: Vec<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Command {
    pub id: String,
    pub label: String,
    pub description: String,
    pub argument_schema: serde_json::Value,
    pub required_capabilities: Vec<String>,
    pub shortcut: Option<String>,
}
#[derive(Default)]
pub struct Registry {
    pub panels: BTreeMap<String, PanelRegistration>,
    pub commands: BTreeMap<String, Command>,
}
impl Registry {
    pub fn register_panel(&mut self, panel: PanelRegistration) -> Result<(), &'static str> {
        if !panel.type_id.contains('.') {
            return Err("Panel type must be namespaced");
        }
        if self.panels.contains_key(&panel.type_id) {
            return Err("Panel type already registered");
        }
        self.panels.insert(panel.type_id.clone(), panel);
        Ok(())
    }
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
    pub fn search_commands(&self, query: &str) -> Vec<&Command> {
        let query = query.to_lowercase();
        self.commands
            .values()
            .filter(|c| {
                format!("{} {} {}", c.id, c.label, c.description)
                    .to_lowercase()
                    .contains(&query)
            })
            .collect()
    }
}
