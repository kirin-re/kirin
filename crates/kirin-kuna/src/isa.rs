//! Instruction-set modes on targets that switch between several. Objects keep
//! Kuna's inference from mapping symbols; an ARM raw image has none beyond
//! its entry, so analysis records each function's mode and every engine call
//! names it.
use kirin_domain::program::{Instruction, Program, ReferenceKind};

/// Functions of this image carry an analysis-chosen mode.
pub fn modal(program: &Program) -> bool {
    program.raw_image.is_some() && program.arm32()
}

/// The image's mode, the one its entry was imported in.
fn image(program: &Program) -> String {
    program
        .raw_image
        .as_ref()
        .and_then(|raw| raw.isa.clone())
        .unwrap_or_else(|| "arm".into())
}

/// The mode to decode `address` in: its function's, else the image's.
pub fn at(program: &Program, address: u64) -> Option<String> {
    modal(program).then(|| of_function(program, address))
}

fn of_function(program: &Program, address: u64) -> String {
    match program.function_at(address) {
        Some(function) => function
            .isa
            .clone()
            .or_else(|| guess(program, function.start, function.end))
            .unwrap_or_else(|| image(program)),
        // Code outside functions starts at a seed, decoded in its mode.
        None => program
            .seeds
            .get(&address)
            .cloned()
            .flatten()
            .unwrap_or_else(|| image(program)),
    }
}

/// The mode bytes at `start` suggest for a function that may run to `end`.
pub(crate) fn guess_at(program: &Program, start: u64, end: u64) -> Option<String> {
    modal(program).then(|| guess(program, start, end)).flatten()
}

/// The mode a function's own bytes suggest, when they are clear.
fn guess(program: &Program, start: u64, end: u64) -> Option<String> {
    let length = (end.saturating_sub(start) / 4).clamp(1, 16) * 4;
    let bytes: Vec<u8> = (0..length)
        .map_while(|offset| program.byte_at(start + offset))
        .collect();
    kirin_domain::raw_image::guess_arm_mode(&bytes, start, program.layout.big_endian)
        .map(str::to_owned)
}

/// The mode of a function starting at `start`, when a code pointer names it.
/// ARM code pointers set bit 0 for Thumb.
pub(crate) fn seed(program: &Program, seeds: &[u64], start: u64) -> Option<String> {
    if !modal(program) {
        return None;
    }
    if seeds.contains(&(start | 1)) {
        Some("thumb".into())
    } else if seeds.contains(&start) {
        Some("arm".into())
    } else {
        None
    }
}

/// The mode a direct call's target runs in, given its caller's: ARM `blx`
/// with an immediate target switches between ARM and Thumb, `bl` keeps it.
pub fn call_target(program: &Program, call: &Instruction) -> Option<String> {
    if !modal(program) || call.reference_kind != ReferenceKind::Call || call.target.is_none() {
        return None;
    }
    let caller = of_function(program, call.address);
    let switches = call.mnemonic.to_ascii_lowercase().starts_with("blx");
    Some(match (switches, caller.as_str()) {
        (true, "thumb") => "arm".into(),
        (true, _) => "thumb".into(),
        (false, _) => caller,
    })
}

/// Engine arguments for a decoding run. Decoding needs none of the function
/// discovery Kuna runs at load, which `--mode fast` skips, leaving the lift
/// unchanged and each run 25-30% quicker; except on 32-bit ARM, whose
/// ARM/Thumb decoding depends on what that discovery finds.
pub(crate) fn decode_mode(program: &Program) -> Vec<std::ffi::OsString> {
    if program.arm32() {
        Vec::new()
    } else {
        // A caller-bounded window takes the engine's windowed load only when
        // its start is a named entry; elsewhere (any window of a container,
        // which has no symbols) it falls back to the whole inventory load
        // and its discovery walk, seconds on a large binary. The windowed
        // load differs only by these options, so asking for them makes every
        // window take it, with the same output.
        [
            "--mode",
            "fast",
            "--option",
            "listing",
            "off",
            "--option",
            "fast_funcdisc",
            "off",
        ]
        .map(Into::into)
        .to_vec()
    }
}

/// Engine arguments selecting `isa`.
pub(crate) fn args(isa: Option<&str>) -> Vec<std::ffi::OsString> {
    isa.map_or_else(Vec::new, |isa| vec!["--isa".into(), isa.into()])
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn calls_keep_or_switch_the_callers_mode() {
        let mut program = kirin_domain::program::sample();
        let call = |mnemonic: &str| Instruction {
            address: 0x1000,
            bytes: vec![0; 4].into(),
            mnemonic: mnemonic.into(),
            operands: "0x2000".into(),
            target: Some(0x2000),
            reference_kind: ReferenceKind::Call,
            memory_references: Default::default(),
        };
        assert_eq!(call_target(&program, &call("blx")), None);
        program.architecture = "ARM:LE:32:v8:default".into();
        program.raw_image = Some(kirin_domain::raw_image::RawImage {
            target: program.architecture.clone(),
            isa: Some("arm".into()),
            base: 0x1000,
            entry: Some(0x1000),
            block_name: "image".into(),
            writable: false,
            source_identity: String::new(),
            regions: vec![],
        });
        assert_eq!(call_target(&program, &call("bl")).as_deref(), Some("arm"));
        assert_eq!(
            call_target(&program, &call("blx")).as_deref(),
            Some("thumb")
        );
        program.functions[0].isa = Some("thumb".into());
        assert_eq!(call_target(&program, &call("blx")).as_deref(), Some("arm"));
        assert_eq!(call_target(&program, &call("bl")).as_deref(), Some("thumb"));
        assert_eq!(at(&program, 0x1000).as_deref(), Some("thumb"));
        assert_eq!(seed(&program, &[0x2001], 0x2000).as_deref(), Some("thumb"));

        // ARM words carry the "always" condition; Thumb halfwords seldom do.
        let arm = [0xe92d_4010u32, 0xe1a0_4000, 0xe8bd_8010, 0xe12f_ff1e];
        let thumb = [0x4604_b510u32, 0xbd10_2000, 0x4770_4608, 0x2101_6800];
        let words = |words: &[u32]| {
            words
                .iter()
                .flat_map(|w| w.to_le_bytes())
                .collect::<Vec<_>>()
        };
        program.memory = vec![kirin_domain::program::MemoryBlock {
            start: 0x4000,
            length: 32,
            file_offset: 0,
            source: None,
            bytes: [words(&arm), words(&thumb)].concat().into(),
        }];
        program.regions[0].start = 0x4000;
        assert_eq!(guess(&program, 0x4000, 0x4010).as_deref(), Some("arm"));
        assert_eq!(guess(&program, 0x4010, 0x4020).as_deref(), Some("thumb"));
        assert_eq!(guess(&program, 0x4012, 0x4020).as_deref(), Some("thumb"));
    }
}
