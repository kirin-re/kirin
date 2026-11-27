//! Incremental analysis runs off the UI thread and publishes immutable view data.
pub mod background;
use crate::program_view::ProgramView;
use kirin_domain::program::Program;
use std::path::Path;

pub fn undecoded_function(program: &Program, address: u64) -> Option<u64> {
    let function = program.function_at(address)?;
    (!function_complete(program, function)).then_some(function.start)
}
fn function_complete(program: &Program, function: &kirin_domain::program::Function) -> bool {
    let mut cursor = function.start;
    let first = program
        .instructions
        .partition_point(|i| i.address < function.start);
    for instruction in &program.instructions[first..] {
        if instruction.address >= function.end {
            break;
        }
        if instruction.address != cursor {
            return false;
        }
        cursor = instruction
            .address
            .saturating_add(instruction.bytes.len() as u64);
    }
    cursor == function.end
}
/// Automatic decoding must not overwrite any explicit classification in a function.
pub fn automatic_target(
    program: &Program,
    address: u64,
    ranges: &[crate::knowledge::ClassifiedRange],
) -> Result<u64, &'static str> {
    let start =
        undecoded_function(program, address).ok_or("No incomplete function at this location")?;
    let end = program.function_at(start).unwrap().end;
    if ranges
        .iter()
        .any(|entry| entry.range.start < end && entry.range.end > start)
    {
        return Err("Function has a manual classification override");
    }
    Ok(start)
}

#[derive(Clone, Default)]
pub struct DecodeRequest {
    cancellation: kirin_kuna::Cancellation,
}
impl DecodeRequest {
    pub fn cancel(&self) {
        self.cancellation.cancel();
    }
    pub fn run(
        &self,
        source: &Path,
        program: &Program,
        function: u64,
    ) -> Result<(ProgramView, Vec<String>), String> {
        let (program, mut notes) = kirin_kuna::Kuna::discover()
            .decode_function(source, program, function, &self.cancellation)
            .map_err(|e| e.to_string())?;
        if self.cancellation.is_cancelled() {
            return Err("Decoding cancelled".into());
        }
        match crate::open::restore(&program.image) {
            Ok(mut opened) => {
                opened.program = program.clone();
                for note in &notes {
                    if !opened.notes.contains(note) {
                        opened.notes.push(note.clone());
                    }
                }
                if let Err(error) = crate::open::save_cache(&opened) {
                    notes.push(format!(
                        "Updated analysis cache could not be saved: {error}"
                    ));
                }
            }
            Err(error) => {
                notes.push(format!(
                    "Decoded instructions are available for this session, but could not be cached: {error}"
                ));
            }
        }
        Ok((ProgramView::new(program).map_err(str::to_owned)?, notes))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn automatic_target_respects_manual_ranges_and_function_boundaries() {
        use crate::knowledge::{Classification, ClassifiedRange};
        let mut program = kirin_domain::program::sample();
        assert!(automatic_target(&program, 0x1000, &[]).is_err());
        program.instructions.retain(|i| i.address != 0x1006);
        assert_eq!(automatic_target(&program, 0x1009, &[]), Ok(0x1000));
        assert!(automatic_target(&program, 0x2000, &[]).is_err());
        let end = program.function_at(0x1000).unwrap().end;
        for classification in [Classification::Code, Classification::Undefined] {
            for range in [0x1000..0x1001, 0x1006..0x1007, 0xff0..end + 1] {
                assert!(
                    automatic_target(
                        &program,
                        0x1009,
                        &[ClassifiedRange {
                            range,
                            classification
                        }]
                    )
                    .is_err()
                );
            }
            for range in [0xff0..0x1000, end..end + 1] {
                assert_eq!(
                    automatic_target(
                        &program,
                        0x1009,
                        &[ClassifiedRange {
                            range,
                            classification
                        }]
                    ),
                    Ok(0x1000)
                );
            }
        }
    }

    #[test]
    fn coverage_checks_the_whole_function_not_just_its_entry() {
        let mut program = kirin_domain::program::sample();
        assert_eq!(undecoded_function(&program, 0x1000), None);
        assert_eq!(undecoded_function(&program, 0x2000), None);
        program.instructions.retain(|i| i.address != 0x1006);
        assert_eq!(undecoded_function(&program, 0x1000), Some(0x1000));
        assert_eq!(undecoded_function(&program, 0x1009), Some(0x1000));
        assert_eq!(undecoded_function(&program, 0x1040), None);
    }
}
