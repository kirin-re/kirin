//! Adapter for `kirin:extension/dialogs@0.1.0` and `kirin:extension/ui@0.1.0`.

use crate::{
    State,
    interfaces::{common_v0_1_0::error_of, unexpected},
    worlds::v0_1_0::kirin::extension::{common, dialogs, ui},
};
use kirin_extension_protocol::{Call, Return, dialogs as proto, ui as proto_ui};

impl ui::Host for State {}

fn field_of(field: ui::Field) -> proto_ui::Field {
    let kind = match field.kind {
        ui::FieldKind::Text(t) => proto_ui::FieldKind::Text(proto_ui::TextField {
            initial: t.initial,
            placeholder: t.placeholder,
        }),
        ui::FieldKind::Number(n) => proto_ui::FieldKind::Number(proto_ui::NumberField {
            initial: n.initial,
            min: n.min,
            max: n.max,
        }),
        ui::FieldKind::Checkbox(checked) => proto_ui::FieldKind::Checkbox(checked),
        ui::FieldKind::Choice(c) => proto_ui::FieldKind::Choice(proto_ui::ChoiceField {
            initial: c.initial,
            options: c
                .options
                .into_iter()
                .map(|o| proto_ui::ChoiceOption {
                    value: o.value,
                    label: o.label,
                })
                .collect(),
        }),
    };
    proto_ui::Field {
        label: field.label,
        description: field.description,
        kind,
    }
}

fn field_value_to_wit(value: proto_ui::FieldValue) -> ui::FieldValue {
    match value {
        proto_ui::FieldValue::Text(s) => ui::FieldValue::Text(s),
        proto_ui::FieldValue::Number(n) => ui::FieldValue::Number(n),
        proto_ui::FieldValue::Checkbox(b) => ui::FieldValue::Checkbox(b),
        proto_ui::FieldValue::Choice(s) => ui::FieldValue::Choice(s),
    }
}

impl dialogs::Host for State {
    fn confirm(
        &mut self,
        title: String,
        message: String,
        buttons: Vec<dialogs::ConfirmButton>,
    ) -> wasmtime::Result<Result<Option<u32>, common::Error>> {
        let buttons = buttons
            .into_iter()
            .map(|button| proto::ConfirmButton {
                label: button.label,
                style: match button.style {
                    ui::ButtonStyle::Normal => proto_ui::ButtonStyle::Normal,
                    ui::ButtonStyle::Primary => proto_ui::ButtonStyle::Primary,
                    ui::ButtonStyle::Destructive => proto_ui::ButtonStyle::Destructive,
                },
            })
            .collect();
        match self.call(Call::Dialogs(proto::Call::Confirm {
            title,
            message,
            buttons,
        }))? {
            Return::Dialogs(proto::Return::Confirm(res)) => Ok(res.map_err(error_of)),
            other => Err(unexpected(other)),
        }
    }

    fn input(
        &mut self,
        title: String,
        label: String,
        initial: String,
    ) -> wasmtime::Result<Option<String>> {
        match self.call(Call::Dialogs(proto::Call::Input {
            title,
            label,
            initial,
        }))? {
            Return::Dialogs(proto::Return::Input(answer)) => Ok(answer),
            other => Err(unexpected(other)),
        }
    }

    fn choose(
        &mut self,
        title: String,
        items: Vec<String>,
        multiple: bool,
    ) -> wasmtime::Result<Result<Option<Vec<u32>>, common::Error>> {
        match self.call(Call::Dialogs(proto::Call::Choose {
            title,
            items,
            multiple,
        }))? {
            Return::Dialogs(proto::Return::Choose(res)) => Ok(res.map_err(error_of)),
            other => Err(unexpected(other)),
        }
    }

    fn form(
        &mut self,
        form: dialogs::DialogForm,
    ) -> wasmtime::Result<Result<Option<Vec<ui::FieldValue>>, common::Error>> {
        let proto_form = proto::Form {
            title: form.title,
            error: form.error,
            fields: form.fields.into_iter().map(field_of).collect(),
        };
        match self.call(Call::Dialogs(proto::Call::Form(proto_form)))? {
            Return::Dialogs(proto::Return::Form(res)) => Ok(res
                .map(|opt| opt.map(|vals| vals.into_iter().map(field_value_to_wit).collect()))
                .map_err(error_of)),
            other => Err(unexpected(other)),
        }
    }

    fn open_file(
        &mut self,
        title: String,
        extensions: Vec<String>,
    ) -> wasmtime::Result<Result<Option<dialogs::File>, common::Error>> {
        match self.call(Call::Dialogs(proto::Call::OpenFile { title, extensions }))? {
            Return::Dialogs(proto::Return::OpenFile(res)) => Ok(res
                .map(|opt| {
                    opt.map(|file| dialogs::File {
                        name: file.name,
                        content: file.content,
                    })
                })
                .map_err(error_of)),
            other => Err(unexpected(other)),
        }
    }

    fn save_file(
        &mut self,
        title: String,
        name: String,
        content: Vec<u8>,
    ) -> wasmtime::Result<Result<bool, common::Error>> {
        match self.call(Call::Dialogs(proto::Call::SaveFile {
            title,
            name,
            content,
        }))? {
            Return::Dialogs(proto::Return::SaveFile(res)) => Ok(res.map_err(error_of)),
            other => Err(unexpected(other)),
        }
    }
}
