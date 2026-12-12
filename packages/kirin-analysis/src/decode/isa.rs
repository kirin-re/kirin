//! Instruction set modes.
//!
//! On some targets, code can switch between several instruction sets (e.g. ARM and Thumb).
//! On these targets, Kirin decodes each function in its own instruction-set mode.
//!
//! A 32-bit ARM raw image has one default mode for the whole image. Analysis therefore records the
//! mode of each function, and each decode server request is sent with the mode of the code it
//! decodes.

use kirin_core::program::{Instruction, Program, ReferenceKind};

/// Returns `true` if analysis chooses an instruction-set mode for each function of `program`.
///
/// Only 32-bit ARM raw images qualify.
pub fn modal(program: &Program) -> bool {
    program.raw_image.is_some() && program.arm32()
}

// Returns the mode of the image. This is the mode in which its entry was imported.
fn image(program: &Program) -> String {
    program
        .raw_image
        .as_ref()
        .and_then(|raw| raw.isa.clone())
        .unwrap_or_else(|| "arm".into())
}

/// Returns the ISA mode used to decode `address`, or `None` if `program` is not modal.
///
/// Uses the mode of the enclosing function if known, or else the image default.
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
        // Code outside functions starts at a seed and is decoded in the mode of that seed.
        None => program
            .seeds
            .get(&address)
            .cloned()
            .flatten()
            .unwrap_or_else(|| image(program)),
    }
}

// Returns the mode that the bytes of a function suggest, when they are clear.
fn guess(program: &Program, start: u64, end: u64) -> Option<String> {
    let length = (end.saturating_sub(start) / 4).clamp(1, 16) * 4;
    let bytes: Vec<u8> = (0..length)
        .map_while(|offset| program.byte_at(start + offset))
        .collect();
    crate::raw_guess::guess_arm_mode(&bytes, start, program.layout.big_endian).map(str::to_owned)
}

/// Returns the mode of a function at `start` if one of the code pointers in `seeds` points to it.
///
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

/// Returns the mode that the target of a direct call runs in, based on the caller mode.
///
/// An ARM `blx` with an immediate target switches between ARM and Thumb, and `bl` keeps the
/// caller's mode.
///
/// Returns `None` if `program` is not modal or `call` is not a direct call.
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

/// Sets load options on `input` that skip the function discovery the engine runs at load.
///
/// Decode servers lift only the ranges they are asked for. The reference walk finds code itself.
/// Neither needs that discovery, which walks the whole program a second time. On a large library,
/// discovery delays the start of the reference walk by tens of seconds.
///
/// The options set the `fast` mode and turn off the listing and fast function discovery.
/// Programs for 32-bit ARM keep their options, since their ARM and Thumb decoding depends
/// on the functions that discovery finds.
pub(crate) fn without_discovery(program: &Program, input: &mut kirin_engine_protocol::Input) {
    if !program.arm32() {
        // The engine loads a windowed program in its windowed form only when the window starts at a
        // named entry. Elsewhere it loads the whole inventory with its discovery walk, which takes
        // seconds on a large binary. Any window of a container without symbols is loaded that way.
        // These options are the only difference between the two loads. With them set, every window
        // is loaded in the windowed form. The output does not change.
        input.mode = Some("fast".into());
        input.options.extend(
            [("listing", "off"), ("fast_funcdisc", "off")]
                .map(|(name, value)| (name.to_owned(), value.to_owned())),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn calls_keep_or_switch_the_callers_mode() {
        let mut program = kirin_core::program::sample();
        let call = |mnemonic: &str| Instruction {
            address: 0x1000,
            bytes: vec![0; 4].into(),
            mnemonic: mnemonic.into(),
            operands: "0x2000".into(),
            target: Some(0x2000),
            reference_kind: ReferenceKind::Call,
            memory_references: Default::default(),
            filler: false,
        };
        assert_eq!(call_target(&program, &call("blx")), None);
        program.architecture = "ARM:LE:32:v8:default".into();
        let mut raw =
            kirin_core::raw_image::RawImage::whole_file(&program.architecture, "", 0x1000, 0x100);
        raw.isa = Some("arm".into());
        program.raw_image = Some(raw);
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

        // ARM words have the "always" condition. Thumb halfwords seldom do.
        let arm = [0xe92d_4010u32, 0xe1a0_4000, 0xe8bd_8010, 0xe12f_ff1e];
        let thumb = [0x4604_b510u32, 0xbd10_2000, 0x4770_4608, 0x2101_6800];
        let words = |words: &[u32]| {
            words
                .iter()
                .flat_map(|w| w.to_le_bytes())
                .collect::<Vec<_>>()
        };
        program.memory = vec![kirin_core::program::MemoryBlock {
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
