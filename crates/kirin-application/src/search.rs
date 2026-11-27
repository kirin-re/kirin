//! Program queries return semantic destinations, never UI entities.
use kirin_domain::{Location, program::Program};

#[derive(Clone, Debug)]
pub struct Match {
    pub label: String,
    pub description: String,
    pub destination: Location,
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

pub fn search_with_knowledge(
    program: &Program,
    knowledge: Option<&crate::knowledge::Knowledge>,
    query: &str,
    limit: usize,
) -> Results {
    let mut result = Results::default();
    let query = query.trim();
    let lower = query.to_lowercase();
    let mut add = |label: String, description: String, address: u64| {
        if result.matches.len() == limit {
            result.truncated = true;
        } else {
            result.matches.push(Match {
                label,
                description,
                destination: program.location(address),
            });
        }
    };
    if !query.is_empty() {
        let address_text = query
            .strip_prefix("0x")
            .or_else(|| query.strip_prefix("0X"))
            .unwrap_or(query);
        if let Ok(address) = u64::from_str_radix(address_text, 16) {
            if program.regions.iter().any(|r| r.contains(address)) {
                add(
                    format!("Go to 0x{address:x}"),
                    format!("Virtual address in {}", program.address_space),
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
    for function in &program.functions {
        if function.name.to_lowercase().contains(&lower) {
            add(
                function.name.clone(),
                format!("Function · 0x{:x}", function.start),
                function.start,
            );
        }
    }
    for data in &program.data {
        if data.label.to_lowercase().contains(&lower)
            || data.display.to_lowercase().contains(&lower)
        {
            add(
                data.label.clone(),
                format!("Data · 0x{:x} · {}", data.address, data.display),
                data.address,
            );
        }
    }
    if let Some(knowledge) = knowledge {
        for (location, property, value) in knowledge.annotations(program) {
            if value.to_lowercase().contains(&lower) {
                add(
                    crate::knowledge::annotation_preview(value),
                    format!(
                        "{} annotation · 0x{:x}",
                        property.label(),
                        location.virtual_address
                    ),
                    location.virtual_address,
                );
            }
        }
    }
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
        assert_eq!(search(&program, "", 1).matches.len(), 1);
    }
}
