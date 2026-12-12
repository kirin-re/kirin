//! Searches program names, data values, annotations, and addresses.

use kirin_core::{Location, program::Program};

/// A search result, which navigates to `destination` when chosen.
#[derive(Clone, Debug)]
pub struct Match {
    /// Name shown for the match, such as a function name or `Go to 0x…` for an address.
    pub label: String,

    /// Description of the match without its address, which is shown separately.
    pub description: String,

    /// What the match names.
    pub kind: MatchKind,

    /// Location that the match navigates to.
    pub destination: Location,
}

/// Category of a search match.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MatchKind {
    /// A mapped address that the query names.
    Address,

    /// A function, matched by its name.
    Function,

    /// A data item, matched by its name or its displayed value.
    Data,

    /// Loader symbol that names neither a function nor data.
    Label,

    /// A user annotation, such as a comment on an address or a function.
    Annotation,
}

/// The outcome of a search, with its ranked matches.
#[derive(Default)]
pub struct Results {
    /// Matches within the search limit. The best match comes first.
    pub matches: Vec<Match>,

    /// If true, more matches were found than the limit allowed.
    pub truncated: bool,

    /// Message for the user when the query looks like an address that cannot be used.
    pub diagnostic: Option<String>,
}

/// Searches `program` with no user knowledge applied, returning up to `limit` matches.
///
/// See [`search_with_knowledge`] for the matching rules.
pub fn search(program: &Program, query: &str, limit: usize) -> Results {
    search_with_knowledge(program, None, query, limit)
}

// Returns the rank of `text` for a lowercase `query`, where lower is better.
//
// Exact matches rank first, then prefixes, then word starts, and finally any substring.
// `None` means that `text` does not contain `query`.
fn tier(text: &str, query: &str) -> Option<u8> {
    let text = text.to_lowercase();
    if query.is_empty() {
        return Some(3);
    }
    let position = text.find(query)?;
    Some(if text == query {
        0
    } else if position == 0 {
        1
    } else if text[..position].ends_with(['_', '.', ':', ' ', '@']) {
        2
    } else {
        3
    })
}

/// Returns up to `limit` matches for `query`, best first.
///
/// The search covers a mapped hexadecimal address, function and data names, data
/// values, loader labels, and user annotations. A user-assigned name replaces the
/// original name, and the original name is still searchable at a lower rank.
pub fn search_with_knowledge(
    program: &Program,
    knowledge: Option<&crate::knowledge::Knowledge>,
    query: &str,
    limit: usize,
) -> Results {
    let mut result = Results::default();
    let query = query.trim();
    let lower = query.to_lowercase();

    // Candidates are sorted by rank, then by label length, kind, and address.
    let mut candidates: Vec<((u8, usize, u8, u64), Match)> = Vec::new();
    let mut add = |rank: u8, label: String, description: String, kind: MatchKind, address: u64| {
        let order = match kind {
            MatchKind::Address => 0,
            MatchKind::Function => 1,
            MatchKind::Data => 2,
            MatchKind::Label => 3,
            MatchKind::Annotation => 4,
        };
        candidates.push((
            (rank, label.chars().count(), order, address),
            Match {
                label,
                description,
                kind,
                destination: program.location(address),
            },
        ));
    };
    if !query.is_empty() {
        let address_text = query
            .strip_prefix("0x")
            .or_else(|| query.strip_prefix("0X"))
            .unwrap_or(query);
        if let Ok(address) = u64::from_str_radix(address_text, 16) {
            if program.regions.iter().any(|r| r.contains(address)) {
                add(
                    0,
                    format!("Go to 0x{address:x}"),
                    format!("Address in {}", program.address_space),
                    MatchKind::Address,
                    address,
                );
            } else if query.starts_with("0x") || query.starts_with("0X") {
                result.diagnostic = Some(format!(
                    "Virtual address 0x{address:x} is not mapped in this image."
                ));
            }
        } else if query.starts_with("0x") || query.starts_with("0X") {
            result.diagnostic =
                Some("Enter a hexadecimal virtual address of at most 64 bits.".into());
        }
    }
    let mut named = std::collections::HashSet::new();

    for function in &program.functions {
        let shown =
            crate::symbols::name(program, knowledge, function.start).unwrap_or(&function.name);
        let renamed = shown != function.name;
        let rank = tier(shown, &lower).or_else(|| {
            renamed
                .then(|| tier(&function.name, &lower))
                .flatten()
                .map(|t| t + 4)
        });
        if let Some(rank) = rank {
            named.insert(function.start);
            add(
                rank,
                shown.to_owned(),
                if renamed {
                    format!("Function, originally {}", function.name)
                } else {
                    "Function".into()
                },
                MatchKind::Function,
                function.start,
            );
        }
    }
    for data in program.data.iter() {
        let shown = crate::symbols::name(program, knowledge, data.address).unwrap_or(&data.label);
        let rank = tier(shown, &lower)
            .or_else(|| {
                (shown != data.label)
                    .then(|| tier(&data.label, &lower))
                    .flatten()
                    .map(|t| t + 4)
            })
            .or_else(|| tier(&data.display, &lower).map(|t| t + 4));
        if let Some(rank) = rank {
            named.insert(data.address);
            add(
                rank,
                shown.to_owned(),
                data.display.clone(),
                MatchKind::Data,
                data.address,
            );
        }
    }
    for (address, label) in &program.labels {
        if named.contains(address) {
            continue;
        }
        if let Some(rank) = tier(label, &lower) {
            named.insert(*address);
            add(
                rank,
                label.clone(),
                "Label".into(),
                MatchKind::Label,
                *address,
            );
        }
    }
    if let Some(knowledge) = knowledge {
        for (location, property, value) in knowledge.annotations(program) {
            // A name on an address that already matched is not listed again.
            if property == crate::knowledge::Property::Name
                && named.contains(&location.virtual_address)
            {
                continue;
            }
            if let Some(rank) = tier(value, &lower) {
                // The `max(1)` places an exact annotation after an exact original name.
                add(
                    rank.max(1) + 4,
                    crate::knowledge::annotation_preview(value),
                    format!("{} annotation", property.label()),
                    MatchKind::Annotation,
                    location.virtual_address,
                );
            }
        }
    }
    candidates.sort_by_key(|(rank, _)| *rank);
    result.truncated = candidates.len() > limit;
    result.matches = candidates
        .into_iter()
        .take(limit)
        .map(|(_, found)| found)
        .collect();
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn search_distinguishes_mapped_addresses_names_and_unmapped_space() {
        let program = kirin_core::program::sample();
        assert_eq!(
            search(&program, "HELPER", 20).matches[0]
                .destination
                .virtual_address,
            0x1040
        );
        assert_eq!(
            search(&program, "0x1001", 20).matches[0]
                .destination
                .virtual_address,
            0x1001
        );

        let unmapped = search(&program, "0x9999", 20);
        assert!(unmapped.matches.is_empty() && unmapped.diagnostic.is_some());
        assert!(
            search(&program, "0xfffffffffffffffff", 20)
                .diagnostic
                .is_some()
        );
        assert!(search(&program, "", 1).truncated);

        // Exact names outrank substring matches, regardless of program order.
        let ranked = search(&program, "helper", 20);
        assert_eq!(ranked.matches[0].label, "helper");
        assert_eq!(ranked.matches[0].kind, MatchKind::Function);
        assert_eq!(tier("helper", "help"), Some(1));
        assert_eq!(tier("sub_help", "help"), Some(2));
        assert_eq!(tier("xhelp", "help"), Some(3));
        assert_eq!(search(&program, "", 1).matches.len(), 1);
    }
}
