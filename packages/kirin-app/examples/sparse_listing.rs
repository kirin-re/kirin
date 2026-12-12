//! Sparse listing example.
//!
//! This example writes a project for checking scrolling and expansion over sparse memory in the UI.
//!
//! It adds a sparse block and a zero-filled block to the memory layout of `/usr/bin/true`. The
//! first argument is the output `.kirin` path.

use kirin_app::{
    analysis::open::{OpenRequest, Target},
    memory::layout::{Backing, Block, Layout},
    project,
};
use std::path::Path;
fn main() {
    let output = std::env::args().nth(1).expect("output .kirin path");
    assert!(!Path::new(&output).exists(), "output already exists");
    let source = Path::new("/usr/bin/true");
    let opened = OpenRequest::default()
        .open(Target::File(source), &Default::default())
        .unwrap();
    let program = &opened.program;
    let knowledge = project::create(program, Some(source)).unwrap();
    let mut layout = Layout::from_program(program);
    layout.blocks.push(Block {
        name: "Sparse test".into(),
        space: program.address_space.clone(),
        start: 0x1_0000_0000,
        length: 1 << 40,
        readable: true,
        writable: true,
        executable: false,
        backing: Backing::Unavailable,
    });

    layout.blocks.push(Block {
        name: "Padding test".into(),
        space: program.address_space.clone(),
        start: 0x200_0000_0000,
        length: 1 << 20,
        readable: true,
        writable: true,
        executable: false,
        backing: Backing::Zero,
    });

    let knowledge = knowledge
        .edit_memory_layout(knowledge.revision(), program, Some(source), Some(layout))
        .unwrap();
    project::save(&knowledge, Path::new(&output)).unwrap();
    project::discard(&knowledge);
}
