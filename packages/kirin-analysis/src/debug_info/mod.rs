//! Debug info of a program.
//!
//! Debug info is read from DWARF sections in the program, from a separate debug file, or from
//! a PE program's PDB file.
//!
//! - `dwarf` reads declarations from DWARF sections.
//! - `pdb` reads declarations from a PDB file and finds a PE program's PDB.
//! - `separate` finds separate DWARF files by `.gnu_debuglink`, build ID, or user choice.

pub mod dwarf;
pub mod pdb;
pub mod separate;
