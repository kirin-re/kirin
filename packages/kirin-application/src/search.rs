//! Program queries return semantic destinations, never UI entities.
use kirin_domain::{Location, program::Program};

#[derive(Clone, Debug)]
pub struct Match {
    pub label: String,
    /// What the match is, without its address (shown separately).
    pub description: String,
    pub kind: MatchKind,
    pub destination: Location,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MatchKind {
    Address,
    Function,
    Data,
    /// A loader symbol that names neither a function nor data.
    Label,
    Annotation,
}
#[derive(Default)]
pub struct Results {
    pub matches: Vec<Match>,
    pub truncated: bool,
    pub diagnostic: Option<String>,
}

pub fn search(program: &Program, query: &str, limit: usize) -> Results {
    search_with_knowledge(program, None, query, limit)
}

/// How well `text` matches a lowercase query; lower is better. Exact names
/// first, then prefixes, word starts and finally any substring.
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

/// Names (user names first), data values and annotations matching `query`,
/// best matches first. Names given by the user are searched in place of the
/// loader's, which remain searchable as secondary text.
pub fn search_with_knowledge(
    program: &Program,
    knowledge: Option<&crate::knowledge::Knowledge>,
    query: &str,
    limit: usize,
) -> Results {
    let mut result = Results::default();
    let query = query.trim();
    let lower = query.to_lowercase();
    // (tier, label length, kind order, address) orders candidates.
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
    for data in &program.data {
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
            // A matching name on a function or data item is already a result.
            if property == crate::knowledge::Property::Name
                && named.contains(&location.virtual_address)
            {
                continue;
            }
            if let Some(rank) = tier(value, &lower) {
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
        let program = kirin_domain::program::sample();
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
