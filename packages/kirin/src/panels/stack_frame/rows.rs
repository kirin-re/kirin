//! Stack frame slot extraction and sorting for the Stack frame panel.

use kirin_core::decompiler::Variable;

/// One stack-allocated variable or parameter in a function's frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StackSlot {
    /// Index of this variable in [`DecompilerOutput::variables`](kirin_core::decompiler::DecompilerOutput::variables).
    pub var_index: usize,
    pub offset: i64,
    pub size: u64,
    pub name: String,
    pub ty: String,
    /// Address of the first instruction referencing this slot, if known.
    pub address: Option<u64>,
}

/// Stack frame layout built from a decompiler result's stack variables.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrameLayout {
    /// Slots sorted by ascending `(offset, size, name)`.
    pub slots: Vec<StackSlot>,
    /// Byte spans normalized relative to the lowest stack offset for [`LayoutBar`](crate::widgets::layout_bar::LayoutBar).
    pub spans: Vec<(u64, u64)>,
    /// Total byte span covered from the lowest slot start to the highest slot end.
    pub total_size: u64,
}

impl FrameLayout {
    /// Builds a stack frame layout from `variables`, keeping only variables with a stack offset.
    pub fn from_variables(variables: &[Variable]) -> Self {
        let mut slots: Vec<StackSlot> = variables
            .iter()
            .enumerate()
            .filter_map(|(var_index, var)| {
                let offset = var.stack_offset?;
                Some(StackSlot {
                    var_index,
                    offset,
                    size: var.size.max(1),
                    name: var.name.clone(),
                    ty: var.ty.clone().unwrap_or_default(),
                    address: var.addresses.first().copied(),
                })
            })
            .collect();
        slots.sort_by(|a, b| {
            a.offset
                .cmp(&b.offset)
                .then_with(|| a.size.cmp(&b.size))
                .then_with(|| a.name.cmp(&b.name))
        });
        let Some(min_offset) = slots.iter().map(|s| s.offset).min() else {
            return Self {
                slots,
                spans: Vec::new(),
                total_size: 0,
            };
        };
        let mut max_end = 0u64;
        let spans: Vec<(u64, u64)> = slots
            .iter()
            .map(|slot| {
                let start = slot.offset.abs_diff(min_offset);
                let end = start.saturating_add(slot.size);
                max_end = max_end.max(end);
                (start, end)
            })
            .collect();
        Self {
            slots,
            spans,
            total_size: max_end,
        }
    }
}

/// Formats a signed stack offset as signed hexadecimal (e.g. `-0x28`, `+0x10`, `0x0`).
pub fn format_offset(offset: i64) -> String {
    if offset < 0 {
        format!("-{:#x}", offset.unsigned_abs())
    } else if offset > 0 {
        format!("+{offset:#x}")
    } else {
        "0x0".to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn var(name: &str, stack_offset: Option<i64>, size: u64, ty: Option<&str>) -> Variable {
        Variable {
            name: name.to_owned(),
            kind: String::new(),
            arg_index: None,
            stack_offset,
            size,
            line_numbers: Vec::new(),
            addresses: vec![0x1000],
            ty: ty.map(str::to_owned),
        }
    }

    #[test]
    fn builds_sorted_layout_from_stack_variables_only() {
        let vars = [
            var("reg", None, 8, Some("long")),
            var("saved_arg", Some(16), 8, Some("void *")),
            var("buf", Some(-32), 16, Some("char[16]")),
            var("flag", Some(-8), 4, Some("int")),
        ];
        let layout = FrameLayout::from_variables(&vars);
        assert_eq!(layout.slots.len(), 3);
        assert_eq!(layout.slots[0].name, "buf");
        assert_eq!(layout.slots[1].name, "flag");
        assert_eq!(layout.slots[2].name, "saved_arg");
        assert_eq!(layout.spans, vec![(0, 16), (24, 28), (48, 56)]);
        assert_eq!(layout.total_size, 56);
    }

    #[test]
    fn formats_signed_stack_offsets() {
        assert_eq!(format_offset(-0x28), "-0x28");
        assert_eq!(format_offset(0), "0x0");
        assert_eq!(format_offset(0x10), "+0x10");
    }
}
