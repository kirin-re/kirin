//! User preferences for display, fonts, and analysis resources.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// User preferences. They are stored as `preferences.json` in the config folder.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    /// Language of the interface as a BCP 47 tag (e.g. `de`), or `None` to follow the system.
    ///
    /// A change takes effect after a restart.
    pub language: Option<String>,
    /// Name of the selected theme, or `System` to follow the system appearance.
    pub theme: String,
    /// Font for the interface.
    pub ui_font: FontChoice,
    /// Monospaced font for code.
    pub mono_font: FontChoice,

    /// Controls whether the linear listing shows instruction bytes.
    pub linear_bytes: bool,

    /// Controls whether the linear listing shows comments.
    pub linear_comments: bool,

    /// Controls whether the linear listing shows the minimap.
    pub linear_minimap: bool,

    /// Controls whether the linear listing shows branch arrows.
    pub linear_arrows: bool,

    /// Path of the Kuna engine executable, or `None` to search for it.
    pub engine_path: Option<PathBuf>,
    /// Memory cap for each analysis engine process.
    pub engine_memory: EngineMemory,
    /// Number of analysis engines that decode in the background.
    pub background_engines: BackgroundEngines,
    /// Memory limit for background decoding.
    pub analysis_memory: AnalysisMemory,

    /// Analysis options that a new import starts from.
    ///
    /// Signature files chosen for a single program are not remembered here.
    pub analysis: kirin_core::analysis::AnalysisOptions,

    /// Permissions that the user granted each extension, keyed by the extension's ID.
    ///
    /// Records the file name and SHA-256 hash of the component when the grant was made (RFC 0005).
    /// Kirin asks again if a different file name claims an already-granted ID or if the extension
    /// declares a permission that is not granted here.
    pub extension_grants: std::collections::BTreeMap<String, ExtensionGrant>,

    /// User-chosen values for extension preferences, keyed by extension ID then preference key.
    pub extension_preferences:
        std::collections::BTreeMap<String, std::collections::BTreeMap<String, serde_json::Value>>,

    /// Extension IDs disabled by the user (RFC 0010).
    pub disabled_extensions: std::collections::BTreeSet<String>,

    /// Local MCP and scripting server settings.
    pub server: ServerSettings,

    /// Embedded terminal panel settings.
    pub terminal: TerminalSettings,
}

/// Default TCP port for the local MCP and scripting server.
pub const DEFAULT_SERVER_PORT: u16 = 27345;

/// Settings for the local MCP and scripting server bound to loopback.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ServerSettings {
    /// Whether the local server is enabled.
    pub enabled: bool,
    /// Preferred loopback port (`0` selects an ephemeral port automatically).
    pub port: u16,
    /// When true, write tools that modify project knowledge are refused.
    pub read_only: bool,
}

impl Default for ServerSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            port: DEFAULT_SERVER_PORT,
            read_only: true,
        }
    }
}

/// Cursor shape used by the embedded terminal.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TerminalCursorShape {
    /// Filled rectangle covering the cell.
    #[default]
    Block,
    /// Horizontal bar at the bottom of the cell.
    Underline,
    /// Thin vertical bar at the start of the cell.
    Bar,
}

impl TerminalCursorShape {
    /// Stable identifier used in preferences controls and serialization.
    pub const fn id(self) -> &'static str {
        match self {
            Self::Block => "block",
            Self::Underline => "underline",
            Self::Bar => "bar",
        }
    }

    /// Parses a cursor shape identifier.
    pub fn from_id(id: &str) -> Option<Self> {
        match id {
            "block" => Some(Self::Block),
            "underline" => Some(Self::Underline),
            "bar" => Some(Self::Bar),
            _ => None,
        }
    }
}

/// Settings for the embedded terminal panel.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TerminalSettings {
    /// Shell executable to spawn, or empty to use the system default shell.
    pub shell: String,
    /// Terminal font family, or `None` to inherit Kirin's code font.
    pub font_family: Option<String>,
    /// Font size in CSS pixels.
    pub font_size: f32,
    /// Line height multiplier.
    pub line_height: f32,
    /// Cursor shape.
    pub cursor_shape: TerminalCursorShape,
    /// Whether the cursor blinks by default.
    pub blinking_cursor: bool,
    /// Whether an unfocused terminal draws the cursor as an outline.
    pub hollow_cursor_when_unfocused: bool,
    /// Whether selecting text copies it immediately.
    pub copy_on_select: bool,
    /// Whether Alt / Option sends an escape prefix.
    pub option_as_meta: bool,
    /// Number of scrollback history lines kept.
    pub scrollback: usize,
    /// Scroll to the bottom when typing.
    pub scroll_to_bottom_on_input: bool,
    /// Scroll to the bottom when the program writes output.
    pub scroll_to_bottom_on_output: bool,
    /// Enable font ligatures in the terminal.
    pub ligatures: bool,
    /// Draw box-drawing and powerline glyphs with built-in vector paths.
    pub builtin_glyphs: bool,
    /// Enable the kitty keyboard protocol.
    pub kitty_keyboard: bool,
}

impl Default for TerminalSettings {
    fn default() -> Self {
        Self {
            shell: String::new(),
            font_family: None,
            font_size: 13.0,
            line_height: 1.2,
            cursor_shape: TerminalCursorShape::Block,
            blinking_cursor: false,
            hollow_cursor_when_unfocused: true,
            copy_on_select: false,
            option_as_meta: true,
            scrollback: 10_000,
            scroll_to_bottom_on_input: true,
            scroll_to_bottom_on_output: false,
            ligatures: false,
            builtin_glyphs: true,
            kitty_keyboard: true,
        }
    }
}

/// Permissions and WASI capabilities granted to an extension together with the component identity
/// at grant time (RFC 0005, RFC 0015).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ExtensionGrant {
    /// Permissions granted by the user.
    pub permissions: Vec<kirin_extension_protocol::Permission>,
    /// Approved HTTP host patterns (fixed manifest hosts and authorities from URL preferences).
    pub http_hosts: Vec<String>,
    /// Approved socket endpoints declared in the manifest.
    pub socket_endpoints: Vec<kirin_extension_protocol::SocketEndpoint>,
    /// Approved directory mounts configured via directory preferences.
    pub directories: Vec<kirin_extension_protocol::GrantedDirectory>,
    /// File name of the `.wasm` component when the grant was made.
    pub file_name: String,
    /// Lowercase hex SHA-256 hash of the `.wasm` component when the grant was made.
    pub sha256: String,
}

/// Font choice for a text style.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", tag = "source", content = "family")]
pub enum FontChoice {
    /// The font that ships with Kirin.
    #[default]
    Bundled,
    /// The platform default font.
    System,
    /// Installed font family, chosen by name.
    Family(String),
}

/// Memory that Kirin's analysis may use before background decoding pauses.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", tag = "mode", content = "gib")]
pub enum AnalysisMemory {
    /// Uses the automatic allowance, which is 60% of the machine memory.
    #[default]
    Automatic,

    /// Limit in GiB.
    Limit(f64),
    /// Never pauses for memory.
    Unlimited,
}

impl AnalysisMemory {
    /// Returns the background decoding allowance.
    ///
    /// A limit is raised to at least 0.5 GiB.
    pub fn allowance(self) -> crate::analysis::decode::background::allowance::Allowance {
        use crate::analysis::decode::background::allowance::Allowance;

        match self {
            Self::Automatic => Allowance::Automatic,
            Self::Limit(gib) => Allowance::Limit((gib.max(0.5) * (1u64 << 30) as f64) as u64),
            Self::Unlimited => Allowance::Unlimited,
        }
    }
}

/// Number of analysis engines that decode in the background at once.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", tag = "mode", content = "count")]
pub enum BackgroundEngines {
    /// Uses every core but one. Fewer engines run when memory is short.
    #[default]
    Automatic,

    /// Runs at most this many engines. Fewer run if memory is short.
    Fixed(usize),
}

impl BackgroundEngines {
    /// Returns the engine count for `kirin_analysis`.
    ///
    /// A fixed count is raised to at least one.
    pub fn count(self) -> kirin_analysis::EngineCount {
        match self {
            Self::Automatic => kirin_analysis::EngineCount::Automatic,
            Self::Fixed(count) => kirin_analysis::EngineCount::Fixed(count.max(1)),
        }
    }
}

/// Memory that each analysis engine process may use.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", tag = "mode", content = "gib")]
pub enum EngineMemory {
    /// Uses the automatic cap, which is 40% of the memory available when an engine starts.
    #[default]
    Automatic,

    /// Limit in GiB.
    Limit(f64),
    /// Engines run without a memory cap.
    Unlimited,
}

impl EngineMemory {
    /// Returns the engine memory policy for `kirin_analysis`.
    ///
    /// A limit is raised to at least 0.25 GiB.
    pub fn policy(self) -> kirin_analysis::MemoryPolicy {
        match self {
            Self::Automatic => kirin_analysis::MemoryPolicy::Automatic,
            Self::Limit(gib) => {
                kirin_analysis::MemoryPolicy::Limit((gib.max(0.25) * (1u64 << 30) as f64) as u64)
            }
            Self::Unlimited => kirin_analysis::MemoryPolicy::Unlimited,
        }
    }
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            language: None,
            theme: "System".into(),
            ui_font: FontChoice::System,
            mono_font: FontChoice::Bundled,
            linear_bytes: true,
            linear_comments: true,
            linear_minimap: true,
            linear_arrows: true,
            engine_path: None,
            engine_memory: EngineMemory::Automatic,
            background_engines: BackgroundEngines::Automatic,
            analysis_memory: AnalysisMemory::Automatic,
            analysis: Default::default(),
            extension_grants: Default::default(),
            extension_preferences: Default::default(),
            disabled_extensions: Default::default(),
            server: ServerSettings::default(),
            terminal: TerminalSettings::default(),
        }
    }
}

/// Returns the cap in bytes that the automatic engine memory policy would choose now.
///
/// # Returns
///
/// Returns `None` if the platform does not report its available memory.
pub fn automatic_memory_limit() -> Option<u64> {
    kirin_analysis::automatic_limit()
}

/// Returns the maximum number of background engines that automatic analysis uses.
pub fn engine_ceiling() -> usize {
    kirin_analysis::engine_ceiling()
}

/// Applies the preferences that take effect outside the GUI (e.g. engine limits).
pub fn apply(preferences: &Preferences) {
    kirin_analysis::set_engine_path(preferences.engine_path.clone());
    kirin_analysis::set_memory_policy(preferences.engine_memory.policy());
    kirin_analysis::set_engine_count(preferences.background_engines.count());
    crate::analysis::decode::background::allowance::set_allowance(
        preferences.analysis_memory.allowance(),
    );
}

/// Returns the path of the preferences file.
pub fn path() -> PathBuf {
    kirin_analysis::paths::config().join("preferences.json")
}

/// Loads the preferences file, or returns the defaults if it does not exist.
///
/// # Errors
///
/// Returns the reason if the file cannot be read or parsed. The caller formats the message, because
/// the display language comes from the preferences.
pub fn load() -> Result<Preferences, String> {
    match std::fs::read(path()) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|error| error.to_string()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Preferences::default()),
        Err(error) => Err(error.to_string()),
    }
}

/// Returns the shared signature folder.
///
/// Every analysis may match the signature files in this folder and its subfolders. It may
/// also match the files chosen for a single program.
pub fn signature_folder() -> PathBuf {
    kirin_analysis::paths::data().join("signatures")
}

/// Returns the folder for custom SLEIGH processor specifications.
pub fn sleigh_folder() -> PathBuf {
    kirin_analysis::paths::data().join("sleigh")
}

/// Returns the sorted signature files in `folder` and up to four levels of subfolders.
///
/// Returns no files for a missing or unreadable folder. The call reads the file system, so run it
/// on a worker thread.
pub fn signature_files(folder: &std::path::Path) -> Vec<PathBuf> {
    fn walk(folder: &std::path::Path, depth: usize, found: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(folder) else {
            return;
        };

        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                if depth < 4 {
                    walk(&path, depth + 1, found);
                }
            } else if kirin_core::analysis::SignatureKind::of(&path).is_some() {
                found.push(path);
            }
        }
    }

    let mut found = Vec::new();
    walk(folder, 0, &mut found);
    found.sort();

    found
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn signature_files_are_found_in_nested_folders() {
        let root = std::env::temp_dir().join(format!("kirin-signatures-{}", std::process::id()));
        std::fs::create_dir_all(root.join("x86/rust")).unwrap();

        for name in ["libc.sig", "x86/std.fid", "x86/rust/core.sig", "notes.txt"] {
            std::fs::write(root.join(name), b"").unwrap();
        }
        assert!(signature_files(&root.join("missing")).is_empty());
        let found = signature_files(&root);
        assert_eq!(
            found,
            vec![
                root.join("libc.sig"),
                root.join("x86/rust/core.sig"),
                root.join("x86/std.fid")
            ]
        );
        std::fs::remove_dir_all(root).unwrap();
    }
}
