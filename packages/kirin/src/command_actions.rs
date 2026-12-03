//! One GPUI action type per command (`command::Save`, `command::Undo`, …),
//! so GPUI can tell commands apart. Command IDs stay their identity: keys,
//! menus, the palette and `keybindings.json` name commands by ID and reach
//! the action through [`action`].
//!
//! A window listens for a command only where it can run ([`listen`]). On
//! macOS that is what greys out the native menu's items: the system asks
//! GPUI whether anything in the focused window listens for an item's
//! action. Elsewhere every command is listened for, so a key whose command
//! cannot run says why in a toast.
use gpui_kit::*;
use std::rc::Rc;

/// Runs a command by ID in a window.
pub type Run = Rc<dyn Fn(&'static str, &mut Window, &mut App)>;
/// Which commands a window listens for, by ID.
pub type Listens = Box<dyn Fn(&str) -> bool>;

macro_rules! commands {
    ($($name:ident => $id:literal,)*) => {
        $(
            #[derive(Action, Clone, Default, serde::Deserialize)]
            #[action(namespace = command, no_json)]
            pub struct $name {
                /// Bound only inside the in-window menubar's menus, so they
                /// show the key wherever focus is (`keybindings::install`).
                /// Pressed there, it does nothing.
                #[serde(skip)]
                pub hint: bool,
                /// A macOS menu item that shows no key ([`keyless`]).
                #[serde(skip)]
                pub keyless: bool,
            }
            /// Equal whatever the hint, so a menu item finds its key through
            /// the hint's binding; a keyless item finds none.
            impl PartialEq for $name {
                fn eq(&self, other: &Self) -> bool {
                    self.keyless == other.keyless
                }
            }
        )*

        /// Every command's ID, in table order.
        pub const IDS: &[&str] = &[$($id),*];

        /// The action that runs `id`, for keys, menus and the palette.
        pub fn action(id: &str) -> Option<Box<dyn Action>> {
            match id {
                $($id => Some(Box::new($name::default())),)*
                _ => None,
            }
        }

        /// The inert copy of `id`'s action the in-window menubar's key hints
        /// are bound to.
        pub fn hint(id: &str) -> Option<Box<dyn Action>> {
            match id {
                $($id => Some(Box::new($name { hint: true, keyless: false })),)*
                _ => None,
            }
        }

        /// `id`'s action as a macOS menu item that shows no key. A key that
        /// a text field types (N, Enter) would reach a native menu item
        /// before the text field, so such items leave it out.
        pub fn keyless(id: &str) -> Option<Box<dyn Action>> {
            match id {
                $($id => Some(Box::new($name { hint: false, keyless: true })),)*
                _ => None,
            }
        }

        /// The command an action runs, if it is a command's.
        pub fn id(action: &dyn Action) -> Option<&'static str> {
            let any = action.as_any();
            $(
                if any.is::<$name>() {
                    return Some($id);
                }
            )*
            None
        }

        /// Listen on `element` for the commands `listens` accepts, running
        /// them with `run`.
        pub fn listen<E: InteractiveElement>(
            mut element: E,
            listens: impl Fn(&str) -> bool,
            run: Run,
        ) -> E {
            $(
                if listens($id) {
                    let run = run.clone();
                    element = element.on_action(move |action: &$name, window, cx| {
                        if !action.hint {
                            run($id, window, cx)
                        }
                    });
                }
            )*
            element
        }

        /// Listen app-wide for the [`APPLICATION`] commands, which run in a
        /// window without a workspace too (Preferences, a form).
        pub fn listen_app(cx: &mut App, run: Rc<dyn Fn(&'static str, &mut App)>) {
            $(
                if APPLICATION.contains(&$id) {
                    let run = run.clone();
                    cx.on_action(move |action: &$name, cx| {
                        if !action.hint {
                            run($id, cx)
                        }
                    });
                }
            )*
        }
    };
}

commands! {
    NextTab => "kirin.next-tab",
    PreviousTab => "kirin.previous-tab",
    CloseTab => "kirin.close-tab",
    Tab1 => "kirin.tab-1",
    Tab2 => "kirin.tab-2",
    Tab3 => "kirin.tab-3",
    Tab4 => "kirin.tab-4",
    Tab5 => "kirin.tab-5",
    Tab6 => "kirin.tab-6",
    Tab7 => "kirin.tab-7",
    Tab8 => "kirin.tab-8",
    LastTab => "kirin.tab-9",
    ShowLogs => "kirin.show-logs",
    About => "kirin.about",
    ShowShortcuts => "kirin.shortcuts",
    ShowMemoryRegions => "kirin.memory-blocks",
    ShowStrings => "kirin.strings",
    ShowTypes => "kirin.types",
    OpenPreferences => "kirin.preferences",
    Disassemble => "kirin.disassemble",
    DisassembleArm => "kirin.disassemble-arm",
    DisassembleThumb => "kirin.disassemble-thumb",
    ChangeType => "kirin.define-data",
    NextUnclassified => "kirin.next-unclassified",
    NextData => "kirin.next-data",
    NextCode => "kirin.next-code",
    CreateFunction => "kirin.create-function",
    EditFunction => "kirin.edit-function",
    DeleteFunction => "kirin.delete-function",
    DefineCycle => "kirin.define-cycle",
    DefineCycleBack => "kirin.define-cycle-back",
    DefineString => "kirin.define-string",
    DefineArray => "kirin.define-array",
    Undefine => "kirin.undefine",
    RestoreClassification => "kirin.restore-classification",
    ShowReferences => "kirin.references",
    FunctionStart => "kirin.function-start",
    NextFunction => "kirin.next-function",
    PreviousFunction => "kirin.previous-function",
    NextBlock => "kirin.next-block",
    PreviousBlock => "kirin.previous-block",
    FollowTarget => "kirin.follow-target",
    Back => "kirin.back",
    Forward => "kirin.forward",
    OpenProject => "kirin.open-project",
    ImportBinary => "kirin.import",
    NewWindow => "kirin.new-window",
    CloseWindow => "kirin.close-window",
    Save => "kirin.save",
    SaveAs => "kirin.save-as",
    ExportFlirt => "kirin.export-flirt",
    ExportFid => "kirin.export-fid",
    CloseProject => "kirin.close-project",
    ImportRaw => "kirin.import-raw",
    CancelAnalysis => "kirin.cancel-analysis",
    Analyze => "kirin.analyze",
    MovePanel => "kirin.move-panel",
    DetachPanel => "kirin.detach-panel",
    ResetLayout => "kirin.reset-layout",
    RestoreLayout => "kirin.restore-layout",
    ShowDecompiler => "kirin.show-decompiler",
    AddDecompiler => "kirin.decompiler",
    FindProgram => "kirin.find",
    RunCommand => "kirin.commands",
    CopyAddress => "kirin.copy-address",
    AddInventory => "kirin.inventory",
    AddContext => "kirin.context",
    AddProgramView => "kirin.program-view",
    QuitKirin => "kirin.quit",
    Rename => "kirin.edit-name",
    EditComment => "kirin.edit-comment",
    EditFunctionComment => "kirin.edit-function-comment",
    EditSignature => "kirin.edit-signature",
    ToggleFullscreen => "kirin.toggle-fullscreen",
    ToggleGraph => "kirin.toggle-graph",
    Undo => "kirin.undo-knowledge",
    Redo => "kirin.redo-knowledge",
}

/// Commands that need no program: they run from any window, in a main
/// window when the focused one has no workspace, and stay enabled in the
/// macOS menus wherever focus is.
pub const APPLICATION: &[&str] = &[
    "kirin.new-window",
    "kirin.open-project",
    "kirin.import",
    "kirin.import-raw",
    "kirin.preferences",
    "kirin.quit",
    "kirin.about",
    "kirin.shortcuts",
    "kirin.show-logs",
];

#[cfg(test)]
mod tests {
    #[core::prelude::v1::test]
    fn every_command_has_one_action() {
        let registry = kirin_application::commands::builtins();
        for id in registry.commands.keys() {
            assert!(super::action(id).is_some(), "{id} has no action");
        }
        let mut seen = std::collections::BTreeSet::new();
        for id in super::IDS {
            assert!(registry.commands.contains_key(*id), "{id} is no command");
            assert!(seen.insert(*id), "{id} twice");
            let action = super::action(id).unwrap();
            assert_eq!(super::id(&*action), Some(*id));
            // A hint finds its command's key; a keyless item does not.
            assert!(action.partial_eq(&*super::hint(id).unwrap()));
            assert!(!action.partial_eq(&*super::keyless(id).unwrap()));
        }
        for id in super::APPLICATION {
            assert!(seen.contains(id), "{id}");
        }
    }
}
