//! `dialogs` interface service: validates dialog bounds and delegates to a UI or test answerer
//!.

use crate::extensions::Session;
use kirin_analysis::Cancellation;
use kirin_extension_protocol::{
    CallError, ConfirmButton, DialogFile, DialogForm, FieldKind, FieldValue, dialogs as proto,
};
use std::path::Path;

/// Minimum number of buttons accepted by `confirm`.
pub const MIN_CONFIRM_BUTTONS: usize = 1;
/// Maximum number of buttons accepted by `confirm`.
pub const MAX_CONFIRM_BUTTONS: usize = 8;
/// Maximum number of items accepted by `choose`.
pub const MAX_CHOOSE_ITEMS: usize = 4096;
/// Maximum number of fields accepted by `form`.
pub const MAX_FORM_FIELDS: usize = 64;
/// Maximum number of bytes read by `open-file` (16 MiB).
pub const MAX_OPEN_FILE_BYTES: usize = 16 * 1024 * 1024;
/// Maximum number of bytes accepted by `save-file` (64 MiB).
pub const MAX_SAVE_FILE_BYTES: usize = 64 * 1024 * 1024;

/// Dialog request sent from a running extension to the UI (or a test harness).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DialogRequest {
    Confirm {
        extension: String,
        title: String,
        message: String,
        buttons: Vec<ConfirmButton>,
    },
    Input {
        extension: String,
        title: String,
        label: String,
        initial: String,
    },
    Choose {
        extension: String,
        title: String,
        items: Vec<String>,
        multiple: bool,
    },
    Form {
        extension: String,
        form: DialogForm,
    },
    OpenFile {
        extension: String,
        title: String,
        extensions: Vec<String>,
    },
    SaveFile {
        extension: String,
        title: String,
        name: String,
        content: Vec<u8>,
    },
}

/// Response from the UI (or test harness) to a [`DialogRequest`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DialogResponse {
    Confirm(Option<u32>),
    Input(Option<String>),
    Choose(Option<Vec<u32>>),
    Form(Option<Vec<FieldValue>>),
    OpenFile(Result<Option<DialogFile>, CallError>),
    SaveFile(Result<bool, CallError>),
}

/// Answers extension dialog requests, blocking until the user responds or `cancel` is set.
pub type DialogAnswerer<'a> = &'a mut dyn FnMut(DialogRequest, &Cancellation) -> DialogResponse;

impl Session<'_> {
    pub(crate) fn answer_dialogs(&mut self, call: proto::Call) -> proto::Return {
        if self.active_transaction.is_some() {
            let err = CallError::Invalid("cannot show dialog during an active transaction".into());
            return match call {
                proto::Call::Confirm { .. } => proto::Return::Confirm(Err(err)),
                proto::Call::Input { .. } => proto::Return::Input(None),
                proto::Call::Choose { .. } => proto::Return::Choose(Err(err)),
                proto::Call::Form(_) => proto::Return::Form(Err(err)),
                proto::Call::OpenFile { .. } => proto::Return::OpenFile(Err(err)),
                proto::Call::SaveFile { .. } => proto::Return::SaveFile(Err(err)),
            };
        }
        match call {
            proto::Call::Confirm {
                title,
                message,
                buttons,
            } => proto::Return::Confirm(self.dialog_confirm(title, message, buttons)),
            proto::Call::Input {
                title,
                label,
                initial,
            } => proto::Return::Input(self.dialog_input(title, label, initial)),
            proto::Call::Choose {
                title,
                items,
                multiple,
            } => proto::Return::Choose(self.dialog_choose(title, items, multiple)),
            proto::Call::Form(form) => proto::Return::Form(self.dialog_form(form)),
            proto::Call::OpenFile { title, extensions } => {
                proto::Return::OpenFile(self.dialog_open_file(title, extensions))
            }
            proto::Call::SaveFile {
                title,
                name,
                content,
            } => proto::Return::SaveFile(self.dialog_save_file(title, name, content)),
        }
    }

    fn dialog_confirm(
        &mut self,
        title: String,
        message: String,
        buttons: Vec<ConfirmButton>,
    ) -> Result<Option<u32>, CallError> {
        if !(MIN_CONFIRM_BUTTONS..=MAX_CONFIRM_BUTTONS).contains(&buttons.len()) {
            return Err(CallError::Invalid(format!(
                "confirm requires {MIN_CONFIRM_BUTTONS} to {MAX_CONFIRM_BUTTONS} buttons"
            )));
        }
        let button_count = buttons.len();
        let response = self.ask_dialog(DialogRequest::Confirm {
            extension: self.extension_name.clone(),
            title,
            message,
            buttons,
        });
        match response {
            Some(DialogResponse::Confirm(Some(index))) if (index as usize) < button_count => {
                Ok(Some(index))
            }
            _ => Ok(None),
        }
    }

    fn dialog_input(&mut self, title: String, label: String, initial: String) -> Option<String> {
        match self.ask_dialog(DialogRequest::Input {
            extension: self.extension_name.clone(),
            title,
            label,
            initial,
        }) {
            Some(DialogResponse::Input(answer)) => answer,
            _ => None,
        }
    }

    fn dialog_choose(
        &mut self,
        title: String,
        items: Vec<String>,
        multiple: bool,
    ) -> Result<Option<Vec<u32>>, CallError> {
        if items.len() > MAX_CHOOSE_ITEMS {
            return Err(CallError::Invalid(format!(
                "choose accepts at most {MAX_CHOOSE_ITEMS} items"
            )));
        }
        let item_count = items.len();
        let response = self.ask_dialog(DialogRequest::Choose {
            extension: self.extension_name.clone(),
            title,
            items,
            multiple,
        });
        match response {
            Some(DialogResponse::Choose(Some(mut indexes))) => {
                indexes.retain(|&index| (index as usize) < item_count);
                if !multiple && indexes.len() > 1 {
                    indexes.truncate(1);
                }
                Ok(Some(indexes))
            }
            _ => Ok(None),
        }
    }

    fn dialog_form(&mut self, form: DialogForm) -> Result<Option<Vec<FieldValue>>, CallError> {
        if form.fields.len() > MAX_FORM_FIELDS {
            return Err(CallError::Invalid(format!(
                "form accepts at most {MAX_FORM_FIELDS} fields"
            )));
        }
        for field in &form.fields {
            match &field.kind {
                FieldKind::Number(n) => {
                    if let (Some(min), Some(max)) = (n.min, n.max)
                        && min > max
                    {
                        return Err(CallError::Invalid(format!(
                            "number field {:?} has min ({min}) greater than max ({max})",
                            field.label
                        )));
                    }
                }
                FieldKind::Choice(c) => {
                    if c.options.is_empty() {
                        return Err(CallError::Invalid(format!(
                            "choice field {:?} has no options",
                            field.label
                        )));
                    }
                }
                FieldKind::Text(_) | FieldKind::Checkbox(_) => {}
            }
        }
        let expected_len = form.fields.len();
        let response = self.ask_dialog(DialogRequest::Form {
            extension: self.extension_name.clone(),
            form,
        });
        match response {
            Some(DialogResponse::Form(Some(values))) if values.len() == expected_len => {
                Ok(Some(values))
            }
            _ => Ok(None),
        }
    }

    fn dialog_open_file(
        &mut self,
        title: String,
        extensions: Vec<String>,
    ) -> Result<Option<DialogFile>, CallError> {
        let response = self.ask_dialog(DialogRequest::OpenFile {
            extension: self.extension_name.clone(),
            title,
            extensions,
        });
        match response {
            Some(DialogResponse::OpenFile(Ok(Some(file)))) => {
                if file.content.len() > MAX_OPEN_FILE_BYTES {
                    return Err(CallError::Invalid(format!(
                        "chosen file exceeds the {} MiB limit",
                        MAX_OPEN_FILE_BYTES / (1024 * 1024)
                    )));
                }
                Ok(Some(DialogFile {
                    name: base_file_name(&file.name),
                    content: file.content,
                }))
            }
            Some(DialogResponse::OpenFile(Ok(None))) | None => Ok(None),
            Some(DialogResponse::OpenFile(Err(error))) => Err(error),
            _ => Ok(None),
        }
    }

    fn dialog_save_file(
        &mut self,
        title: String,
        name: String,
        content: Vec<u8>,
    ) -> Result<bool, CallError> {
        if content.len() > MAX_SAVE_FILE_BYTES {
            return Err(CallError::Invalid(format!(
                "file content exceeds the {} MiB limit",
                MAX_SAVE_FILE_BYTES / (1024 * 1024)
            )));
        }
        let response = self.ask_dialog(DialogRequest::SaveFile {
            extension: self.extension_name.clone(),
            title,
            name: base_file_name(&name),
            content,
        });
        match response {
            Some(DialogResponse::SaveFile(result)) => result,
            _ => Ok(false),
        }
    }

    fn ask_dialog(&mut self, request: DialogRequest) -> Option<DialogResponse> {
        if self.cancel.is_cancelled() {
            return None;
        }
        let answerer = self.dialogs.as_deref_mut()?;
        let response = answerer(request, &self.cancel);
        if self.cancel.is_cancelled() {
            return None;
        }
        Some(response)
    }
}

/// Strips any directory components from `name` so the host never receives or suggests a full path.
pub fn base_file_name(name: &str) -> String {
    Path::new(name)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{knowledge::Knowledge, references::Index};
    use kirin_core::program::Program;
    use kirin_extension_protocol::{
        ButtonStyle, Call, ChoiceField, ConfirmButton, Field, NumberField, Return, TextField,
        ui::ChoiceOption,
    };
    use std::collections::BTreeMap;

    struct TempDir(std::path::PathBuf);
    impl TempDir {
        fn new(label: &str) -> Self {
            let unique = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let path = std::env::temp_dir().join(format!(
                "kirin-dialogs-test-{label}-{}-{unique}",
                std::process::id()
            ));
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
        fn path(&self) -> &std::path::Path {
            &self.0
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn test_fixtures() -> (Program, Index, Knowledge, TempDir) {
        let dir = TempDir::new("unit");
        let program = kirin_core::program::sample();
        let references = Index::new(&program);
        let knowledge = Knowledge::load_at(&program, None, dir.path().join("test.kirin")).unwrap();
        (program, references, knowledge, dir)
    }

    #[test]
    fn headless_session_returns_dismissed_for_all_dialogs() {
        let (program, references, knowledge, dir) = test_fixtures();
        let mut session = Session::new(
            &program,
            &references,
            &knowledge,
            "example.ext",
            &[],
            &[],
            BTreeMap::new(),
            dir.path(),
        );
        assert_eq!(
            session.answer(Call::Dialogs(proto::Call::Confirm {
                title: "Confirm".into(),
                message: "Proceed?".into(),
                buttons: vec![ConfirmButton {
                    label: "OK".into(),
                    style: ButtonStyle::Primary
                }],
            })),
            Return::Dialogs(proto::Return::Confirm(Ok(None)))
        );
        assert_eq!(
            session.answer(Call::Dialogs(proto::Call::Input {
                title: "Rename".into(),
                label: "Name".into(),
                initial: "foo".into(),
            })),
            Return::Dialogs(proto::Return::Input(None))
        );
        assert_eq!(
            session.answer(Call::Dialogs(proto::Call::SaveFile {
                title: "Save".into(),
                name: "out.txt".into(),
                content: b"hi".to_vec(),
            })),
            Return::Dialogs(proto::Return::SaveFile(Ok(false)))
        );
    }

    #[test]
    fn enforces_dialog_size_caps_before_calling_answerer() {
        let (program, references, knowledge, dir) = test_fixtures();
        let mut called = false;
        let mut answerer = |_req: DialogRequest, _cancel: &Cancellation| {
            called = true;
            DialogResponse::Confirm(Some(0))
        };
        let mut session = Session::new(
            &program,
            &references,
            &knowledge,
            "example.ext",
            &[],
            &[],
            BTreeMap::new(),
            dir.path(),
        )
        .with_dialogs("Example", Cancellation::default(), &mut answerer);

        // 0 buttons -> Invalid
        assert!(matches!(
            session.answer(Call::Dialogs(proto::Call::Confirm {
                title: "T".into(),
                message: "M".into(),
                buttons: vec![],
            })),
            Return::Dialogs(proto::Return::Confirm(Err(CallError::Invalid(_))))
        ));
        // 9 buttons -> Invalid
        assert!(matches!(
            session.answer(Call::Dialogs(proto::Call::Confirm {
                title: "T".into(),
                message: "M".into(),
                buttons: (0..9)
                    .map(|i| ConfirmButton {
                        label: format!("B{i}"),
                        style: ButtonStyle::Normal
                    })
                    .collect(),
            })),
            Return::Dialogs(proto::Return::Confirm(Err(CallError::Invalid(_))))
        ));
        // 4097 choose items -> Invalid
        assert!(matches!(
            session.answer(Call::Dialogs(proto::Call::Choose {
                title: "Pick".into(),
                items: vec!["x".into(); MAX_CHOOSE_ITEMS + 1],
                multiple: false,
            })),
            Return::Dialogs(proto::Return::Choose(Err(CallError::Invalid(_))))
        ));
        // 65 form fields -> Invalid
        let text_field = Field {
            label: "F".into(),
            description: None,
            kind: FieldKind::Text(TextField {
                initial: String::new(),
                placeholder: None,
            }),
        };
        assert!(matches!(
            session.answer(Call::Dialogs(proto::Call::Form(DialogForm {
                title: "Form".into(),
                error: None,
                fields: vec![text_field; MAX_FORM_FIELDS + 1],
            }))),
            Return::Dialogs(proto::Return::Form(Err(CallError::Invalid(_))))
        ));
        // Number min > max -> Invalid
        assert!(matches!(
            session.answer(Call::Dialogs(proto::Call::Form(DialogForm {
                title: "Form".into(),
                error: None,
                fields: vec![Field {
                    label: "Count".into(),
                    description: None,
                    kind: FieldKind::Number(NumberField {
                        initial: 5,
                        min: Some(10),
                        max: Some(2),
                    }),
                }],
            }))),
            Return::Dialogs(proto::Return::Form(Err(CallError::Invalid(_))))
        ));
        // Empty choice options -> Invalid
        assert!(matches!(
            session.answer(Call::Dialogs(proto::Call::Form(DialogForm {
                title: "Form".into(),
                error: None,
                fields: vec![Field {
                    label: "Mode".into(),
                    description: None,
                    kind: FieldKind::Choice(ChoiceField {
                        initial: String::new(),
                        options: vec![],
                    }),
                }],
            }))),
            Return::Dialogs(proto::Return::Form(Err(CallError::Invalid(_))))
        ));
        assert!(
            !called,
            "invalid dialog requests must not invoke the answerer"
        );
    }

    #[test]
    fn scripted_answerer_drives_dialogs_and_sanitizes_open_file_name() {
        let (program, references, knowledge, dir) = test_fixtures();
        let mut answerer = |req: DialogRequest, _cancel: &Cancellation| match req {
            DialogRequest::Confirm { extension, .. } => {
                assert_eq!(extension, "Example Ext");
                DialogResponse::Confirm(Some(1))
            }
            DialogRequest::Form { form, .. } => {
                assert_eq!(form.fields.len(), 2);
                DialogResponse::Form(Some(vec![
                    FieldValue::Text("prefix_".into()),
                    FieldValue::Choice("fast".into()),
                ]))
            }
            DialogRequest::OpenFile { .. } => DialogResponse::OpenFile(Ok(Some(DialogFile {
                name: "/secret/dir/symbols.json".into(),
                content: b"{}".to_vec(),
            }))),
            _ => unreachable!(),
        };

        let mut session = Session::new(
            &program,
            &references,
            &knowledge,
            "example.ext",
            &[],
            &[],
            BTreeMap::new(),
            dir.path(),
        )
        .with_dialogs("Example Ext", Cancellation::default(), &mut answerer);

        assert_eq!(
            session.answer(Call::Dialogs(proto::Call::Confirm {
                title: "Confirm".into(),
                message: "Apply?".into(),
                buttons: vec![
                    ConfirmButton {
                        label: "No".into(),
                        style: ButtonStyle::Normal
                    },
                    ConfirmButton {
                        label: "Yes".into(),
                        style: ButtonStyle::Primary
                    },
                ],
            })),
            Return::Dialogs(proto::Return::Confirm(Ok(Some(1))))
        );

        assert_eq!(
            session.answer(Call::Dialogs(proto::Call::Form(DialogForm {
                title: "Options".into(),
                error: None,
                fields: vec![
                    Field {
                        label: "Prefix".into(),
                        description: None,
                        kind: FieldKind::Text(TextField {
                            initial: String::new(),
                            placeholder: None,
                        }),
                    },
                    Field {
                        label: "Mode".into(),
                        description: None,
                        kind: FieldKind::Choice(ChoiceField {
                            initial: "fast".into(),
                            options: vec![ChoiceOption {
                                value: "fast".into(),
                                label: "Fast".into(),
                            }],
                        }),
                    },
                ],
            }))),
            Return::Dialogs(proto::Return::Form(Ok(Some(vec![
                FieldValue::Text("prefix_".into()),
                FieldValue::Choice("fast".into()),
            ]))))
        );

        assert_eq!(
            session.answer(Call::Dialogs(proto::Call::OpenFile {
                title: "Import".into(),
                extensions: vec!["json".into()],
            })),
            Return::Dialogs(proto::Return::OpenFile(Ok(Some(DialogFile {
                name: "symbols.json".into(),
                content: b"{}".to_vec(),
            }))))
        );
    }

    #[test]
    fn cancellation_skips_dialog_and_returns_dismissed() {
        let (program, references, knowledge, dir) = test_fixtures();
        let cancel = Cancellation::default();
        cancel.cancel();
        let mut called = false;
        let mut answerer = |_req: DialogRequest, _cancel: &Cancellation| {
            called = true;
            DialogResponse::Input(Some("should not run".into()))
        };
        let mut session = Session::new(
            &program,
            &references,
            &knowledge,
            "example.ext",
            &[],
            &[],
            BTreeMap::new(),
            dir.path(),
        )
        .with_dialogs("Example", cancel, &mut answerer);

        assert_eq!(
            session.answer(Call::Dialogs(proto::Call::Input {
                title: "T".into(),
                label: "L".into(),
                initial: String::new(),
            })),
            Return::Dialogs(proto::Return::Input(None))
        );
        assert!(!called);
    }
}
