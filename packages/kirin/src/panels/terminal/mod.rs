//! Embedded terminal panel backed by `zgui-terminal` and a local PTY.
//!
//! Each terminal panel holds a [`TerminalSession`] in its panel model so the running shell
//! outlives tab moves, dock splits, and window detaches. New shells start in the active project
//! directory with Kirin's executable directory appended to `PATH`.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use kirin_app::commands;
use kirin_app::navigation::PanelId;
use kirin_app::preferences::{FontChoice, Preferences, TerminalCursorShape};
use zgui::prelude::*;
use zgui::reactive::RenderEffect;
use zgui::vocab::{Key, KeyEvent};
use zgui_terminal::alacritty_terminal::vte::ansi::CursorShape;
use zgui_terminal::portable_pty::CommandBuilder;
use zgui_terminal::transport::{ExitStatus, Pty, TerminalSize};
use zgui_terminal::{
    CursorConfig, KeyFilter, TerminalConfig, TerminalHandle, TerminalProps, TerminalSession,
};
use zgui_ui::prelude::*;

use crate::Boxed;
use crate::state::App;
use crate::state::panels::{KindSpec, PanelKind, Placement};

/// Kind of the embedded Terminal panel.
pub const KIND: PanelKind = "terminal";

const INITIAL_SIZE: TerminalSize = TerminalSize {
    columns: 100,
    lines: 28,
    cell_width: 8,
    cell_height: 16,
};

/// Persistent model of one Terminal panel.
#[derive(Clone)]
struct TerminalModel {
    /// Generation counter incremented on shell restart to remount the `Terminal` component cleanly.
    generation: RwSignal<u64, LocalStorage>,
    /// Active emulator session (survives view remounts when tabs move or detach).
    session: RwSignal<Option<TerminalSession>, LocalStorage>,
    /// Last spawn error, if the shell could not be started.
    spawn_error: RwSignal<Option<String>, LocalStorage>,
    /// Live handle from the currently mounted `Terminal` view.
    handle: RwSignal<Option<TerminalHandle>, LocalStorage>,
    /// Latest OSC title reported by the program running in the shell.
    title: RwSignal<Option<String>, LocalStorage>,
    /// Exit status once the shell process ends.
    exited: RwSignal<Option<ExitStatus>, LocalStorage>,
}

impl TerminalModel {
    fn new() -> Self {
        let model = Self {
            generation: RwSignal::new_local(0),
            session: RwSignal::new_local(None),
            spawn_error: RwSignal::new_local(None),
            handle: RwSignal::new_local(None),
            title: RwSignal::new_local(None),
            exited: RwSignal::new_local(None),
        };
        model.spawn_shell();
        model
    }

    fn spawn_shell(&self) {
        let app = App::get();
        let prefs = app.prefs.values.get_untracked();
        let config = terminal_config_from_prefs(&prefs);
        let command = build_shell_command(&prefs, &app);

        self.handle.set(None);
        self.title.set(None);
        self.exited.set(None);

        match Pty::spawn(command)
            .and_then(|pty| TerminalSession::start(Box::new(pty), config, INITIAL_SIZE))
        {
            Ok(session) => {
                self.spawn_error.set(None);
                self.session.set(Some(session));
                self.generation.update(|g| *g = g.wrapping_add(1));
            }
            Err(error) => {
                self.session.set(None);
                self.spawn_error.set(Some(error.to_string()));
                self.generation.update(|g| *g = g.wrapping_add(1));
            }
        }
    }
}

/// Registers the Terminal panel kind and the `View -> Terminal` command.
pub fn register() {
    let app = App::get();
    app.panels.register_kind(
        KIND,
        KindSpec {
            title: Rc::new(move |id| {
                App::get()
                    .panels
                    .get::<TerminalModel>(id)
                    .and_then(|m| m.title.get())
                    .filter(|t| !t.trim().is_empty())
                    .unwrap_or_else(|| tr!("panel-terminal"))
            }),
            tooltip: Rc::new(|_| None),
            view: Rc::new(move |id| view! { TerminalPanel(id = id) }.boxed()),
            menu: None,
            save: Rc::new(|id| Some(serde_json::json!({ "version": 1, "id": id }))),
            restore: Rc::new(move |id, _| {
                App::get().panels.insert(id, KIND, TerminalModel::new);
                Ok(())
            }),
            placement: Placement::Docked,
            requires_open_project: false,
            placed: None,
        },
    );

    app.commands.register(&commands::TERMINAL, |invocation| {
        crate::workspace::dock::shell::show_or_open(invocation.window, KIND, || {
            let id = kirin_app::identity::allocate();
            App::get().panels.insert(id, KIND, TerminalModel::new);
            id
        });
    });
}

/// Adds a new Terminal panel into `target`'s tab group in `frame`.
pub fn add_in(frame: crate::workspace::frame::Frame, target: PanelId) -> PanelId {
    let id = kirin_app::identity::allocate();
    App::get().panels.insert(id, KIND, TerminalModel::new);
    crate::workspace::dock::shell::add_panel_in(frame, id, target);
    id
}

#[component]
fn TerminalPanel(id: PanelId) -> AnyView {
    install_stylesheet("kirin-terminal", include_str!("terminal.css"));
    let app = App::get();
    let Some(model) = app.panels.get::<TerminalModel>(id) else {
        return view! { box(class = "kirin-terminal") {} }.boxed();
    };

    // Keep the running terminal's config synced live with Preferences changes.
    let model_for_prefs = model.clone();
    let sync_prefs = RenderEffect::new(move |_| {
        let prefs = app.prefs.values.get();
        if let Some(handle) = model_for_prefs.handle.get() {
            handle.set_config(terminal_config_from_prefs(&prefs));
        }
    });
    on_cleanup_local(move || drop(sync_prefs));

    let clipboard = try_use_clipboard();
    let model_body = model.clone();
    let model_banner = model;

    view! {
        column(class = "kirin-terminal") {
            column(class = "kirin-terminal__body") {
                {move || {
                    let _gen = model_body.generation.get();
                    if let Some(err) = model_body.spawn_error.get() {
                        let retry = model_body.clone();
                        return view! {
                            column(class = "kirin-terminal__error") {
                                text {{tr!("terminal-spawn-failed", error = err)}}
                                Button(
                                    variant = ButtonVariant::Outline,
                                    size = ButtonSize::Sm,
                                    on:click = move |_| retry.spawn_shell(),
                                ) {
                                    text {{tr!("terminal-restart")}}
                                }
                            }
                        }
                        .boxed();
                    }
                    let Some(session) = model_body.session.get_untracked() else {
                        return view! { box(class = "kirin-terminal__body") {} }.boxed();
                    };
                    let config = terminal_config_from_prefs(&app.prefs.values.get_untracked());
                    let m_ready = model_body.clone();
                    let m_title = model_body.clone();
                    let m_exit = model_body.clone();
                    let m_key = model_body.clone();
                    let cb_key = clipboard.clone();

                    let on_key = move |event: &KeyEvent, modifiers: Modifiers| {
                        let primary = if cfg!(target_os = "macos") {
                            modifiers.meta()
                        } else {
                            modifiers.control()
                        };
                        if !primary {
                            return false;
                        }
                        let Some(handle) = m_key.handle.get_untracked() else {
                            return false;
                        };
                        let Key::Character(text) = &event.key_without_modifiers else {
                            return false;
                        };
                        if modifiers.shift() {
                            match text.to_ascii_lowercase().as_str() {
                                "c" => {
                                    if handle.has_selection() {
                                        handle.copy(ClipboardKind::Standard);
                                        return true;
                                    }
                                    return false;
                                }
                                "v" => {
                                    if let Some(cb) = cb_key.as_ref() {
                                        let handle_paste = handle.clone();
                                        cb.read_text(ClipboardKind::Standard, move |pasted| {
                                            if let Some(text) = pasted {
                                                handle_paste.paste(text);
                                            }
                                        });
                                        return true;
                                    }
                                    return false;
                                }
                                _ => {}
                            }
                        }
                        let step = match text.as_str() {
                            "+" | "=" => 1.0,
                            "-" => -1.0,
                            "0" => 0.0,
                            _ => return false,
                        };
                        let default_size = App::get()
                            .prefs
                            .values
                            .with_untracked(|p| p.terminal.font_size.clamp(6.0, 72.0));
                        handle.update_config(|cfg| {
                            cfg.font_size = if step == 0.0 {
                                default_size
                            } else {
                                (cfg.font_size + step).clamp(6.0, 72.0)
                            };
                        });
                        true
                    };

                    view! {
                        Terminal(
                            class = "kirin-terminal__view",
                            session = session,
                            config = config,
                            on_ready = Box::new(move |handle: TerminalHandle| {
                                handle.focus();
                                m_ready.handle.set(Some(handle));
                            }) as Box<dyn Fn(_)>,
                            on_title = Box::new(move |title: Option<String>| {
                                m_title.title.set(title);
                            }) as Box<dyn Fn(_)>,
                            on_exit = Box::new(move |status: ExitStatus| {
                                m_exit.exited.set(Some(status));
                            }) as Box<dyn Fn(_)>,
                            on_key = Box::new(on_key) as KeyFilter,
                        )
                    }
                    .boxed()
                }}
            }
            {move || {
                let status = model_banner.exited.get()?;
                let restart = model_banner.clone();
                let msg = match status.code {
                    Some(code) => tr!("terminal-exited-code", code = code),
                    None => tr!("terminal-exited"),
                };
                Some(
                    view! {
                        row(class = "kirin-terminal__banner") {
                            text {{msg}}
                            Button(
                                variant = ButtonVariant::Outline,
                                size = ButtonSize::Sm,
                                on:click = move |_| restart.spawn_shell(),
                            ) {
                                text {{tr!("terminal-restart")}}
                            }
                        }
                    }
                    .into_view(),
                )
            }}
        }
    }
    .boxed()
}

/// Converts Kirin's persisted preferences into a `zgui-terminal` [`TerminalConfig`].
fn terminal_config_from_prefs(prefs: &Preferences) -> TerminalConfig {
    let t = &prefs.terminal;
    let mut font_family = Vec::new();
    if let Some(custom) = t.font_family.as_deref().filter(|s| !s.trim().is_empty()) {
        font_family.push(custom.to_owned());
    } else if let FontChoice::Family(mono) = &prefs.mono_font
        && !mono.trim().is_empty()
    {
        font_family.push(mono.clone());
    }
    font_family.push("monospace".to_owned());

    let shape = match t.cursor_shape {
        TerminalCursorShape::Block => CursorShape::Block,
        TerminalCursorShape::Underline => CursorShape::Underline,
        TerminalCursorShape::Bar => CursorShape::Beam,
    };

    TerminalConfig {
        font_family,
        font_size: t.font_size.clamp(6.0, 72.0),
        line_height: t.line_height.clamp(0.8, 2.5),
        padding: 4.0,
        cursor: CursorConfig {
            shape,
            blinking: t.blinking_cursor,
            hollow_when_unfocused: t.hollow_cursor_when_unfocused,
            ..CursorConfig::default()
        },
        scrollback: t.scrollback.min(100_000),
        copy_on_select: t.copy_on_select,
        scroll_to_bottom_on_input: t.scroll_to_bottom_on_input,
        scroll_to_bottom_on_output: t.scroll_to_bottom_on_output,
        ligatures: t.ligatures,
        builtin_glyphs: t.builtin_glyphs,
        kitty_keyboard: t.kitty_keyboard,
        alt_sends_escape: t.option_as_meta,
        ..TerminalConfig::default()
    }
}

/// Builds the shell `CommandBuilder` with the active working directory and Kirin on `PATH`.
fn build_shell_command(prefs: &Preferences, app: &App) -> CommandBuilder {
    let shell = default_shell(&prefs.terminal.shell);
    let (program, args) = parse_shell_command(&shell);
    let mut cmd = CommandBuilder::new(&program);
    cmd.args(args);
    cmd.env("TERM", "xterm-256color");
    cmd.env("COLORTERM", "truecolor");

    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
        && let Some(path) = append_to_path(std::env::var_os("PATH").as_deref(), dir)
    {
        cmd.env("PATH", path);
    }

    if let Some(cwd) = active_working_dir(app)
        .or_else(dirs::home_dir)
        .or_else(|| std::env::current_dir().ok())
    {
        cmd.cwd(cwd);
    }

    cmd
}

/// Appends `dir` to `PATH` when it is not already present.
fn append_to_path(current: Option<&OsStr>, dir: &Path) -> Option<OsString> {
    let mut paths: Vec<PathBuf> = current
        .map(|val| std::env::split_paths(val).collect())
        .unwrap_or_default();
    if paths.iter().any(|existing| existing == dir) {
        return None;
    }
    paths.push(dir.to_path_buf());
    std::env::join_paths(paths).ok()
}

/// Resolves the saved project folder or source binary folder for the active program.
fn active_working_dir(app: &App) -> Option<PathBuf> {
    let active_image = crate::workspace::dock::workspaces::Workspaces::get()
        .frontmost()
        .and_then(|ws| {
            let recent = ws.dock().recent();
            app.hub.contexts.with_untracked(|ctxs| {
                recent
                    .into_iter()
                    .find_map(|panel_id| ctxs.get(&panel_id).map(|c| c.program.image.clone()))
            })
        })
        .or_else(|| {
            app.hub
                .contexts
                .with_untracked(|ctxs| ctxs.values().next().map(|c| c.program.image.clone()))
        })?;
    app.hub.projects.with_untracked(|projects| {
        let state = projects.get(&active_image)?;
        state
            .file
            .as_ref()
            .and_then(|f| f.parent().map(PathBuf::from))
            .or_else(|| {
                state.program(&active_image).and_then(|p| {
                    p.source
                        .as_ref()
                        .and_then(|s| s.parent().map(PathBuf::from))
                })
            })
    })
}

fn default_shell(configured: &str) -> String {
    let trimmed = configured.trim();
    if !trimmed.is_empty() {
        return trimmed.to_owned();
    }
    #[cfg(windows)]
    {
        std::env::var("COMSPEC")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "cmd.exe".to_owned())
    }
    #[cfg(not(windows))]
    {
        std::env::var("SHELL")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "/bin/sh".to_owned())
    }
}

/// Splits a shell command line into `(program, args)`.
///
/// If the entire string is an existing file path (for example an unquoted path containing spaces),
/// it is returned verbatim with no arguments.
fn parse_shell_command(spec: &str) -> (String, Vec<String>) {
    let trimmed = spec.trim();
    if trimmed.is_empty() || Path::new(trimmed).is_file() {
        return (trimmed.to_owned(), Vec::new());
    }
    match shell_words::split(trimmed) {
        Ok(mut words) if !words.is_empty() => {
            let program = words.remove(0);
            (program, words)
        }
        _ => (trimmed.to_owned(), Vec::new()),
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;
    use std::path::Path;

    use super::{append_to_path, parse_shell_command};

    #[test]
    fn appends_exe_dir_to_path_once() {
        let existing = std::env::join_paths(["/usr/local/bin", "/usr/bin"]).unwrap();
        let updated = append_to_path(Some(existing.as_os_str()), Path::new("/opt/kirin/bin"))
            .expect("should append new dir");
        let entries: Vec<_> = std::env::split_paths(&updated).collect();
        assert_eq!(
            entries.last().map(|p| p.as_path()),
            Some(Path::new("/opt/kirin/bin"))
        );
        assert!(append_to_path(Some(updated.as_os_str()), Path::new("/opt/kirin/bin")).is_none());
        assert_eq!(
            append_to_path(None, Path::new("/opt/kirin/bin")).as_deref(),
            Some(OsStr::new("/opt/kirin/bin"))
        );
    }

    #[test]
    fn parses_shell_with_quoted_args() {
        let (prog, args) = parse_shell_command(r#"/bin/zsh -ilc "nu -il""#);
        assert_eq!(prog, "/bin/zsh");
        assert_eq!(args, vec!["-ilc", "nu -il"]);
    }

    #[test]
    fn parses_plain_shell_path() {
        let (prog, args) = parse_shell_command("/bin/zsh");
        assert_eq!(prog, "/bin/zsh");
        assert!(args.is_empty());
    }

    #[test]
    fn parses_single_quoted_program_and_args() {
        let (prog, args) = parse_shell_command("'/opt/my shell/nu' --login");
        assert_eq!(prog, "/opt/my shell/nu");
        assert_eq!(args, vec!["--login"]);
    }
}
