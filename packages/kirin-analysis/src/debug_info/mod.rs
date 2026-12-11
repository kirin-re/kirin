//! Reads debug info for a program: DWARF in the program or in a separate debug file, and
//! PE PDB files.
//!
//! - `dwarf` reads declarations from DWARF sections.
//! - `pdb` reads declarations from a PDB file and finds the PDB of a PE program.
//! - `separate` finds separate DWARF files by `.gnu_debuglink`, build ID or user choice.

pub mod dwarf;
pub mod pdb;
pub mod separate;
