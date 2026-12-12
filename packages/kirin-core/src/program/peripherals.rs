//! Peripheral registers from the CMSIS-SVD file of a program.
//!
//! Peripheral registers come from the CMSIS-SVD device file that the user chose for a program.
//!
//! [`Program::peripheral_register`](super::Program::peripheral_register) finds the register at an
//! address.

use crate::data::DataSymbol;

impl super::Program {
    /// Returns the peripheral register whose bytes include `address`.
    ///
    /// The lookup binary-searches `Program::peripheral_registers`. That list must be sorted
    /// by address.
    pub fn peripheral_register(&self, address: u64) -> Option<&DataSymbol> {
        let after = self
            .peripheral_registers
            .partition_point(|register| register.address <= address);
        let register = &self.peripheral_registers[after.checked_sub(1)?];
        (address - register.address < register.size).then_some(register)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_register_holds_each_of_its_bytes() {
        let mut program = crate::program::sample();
        program.peripheral_registers = std::sync::Arc::new(vec![
            DataSymbol {
                address: 0x4002_1000,
                size: 4,
                name: "RCC_CR".into(),
            },
            DataSymbol {
                address: 0x4002_1008,
                size: 2,
                name: "RCC_CFGR".into(),
            },
        ]);
        let name = |address| {
            program
                .peripheral_register(address)
                .map(|register| register.name.as_str())
        };
        assert_eq!(name(0x4002_0fff), None);
        assert_eq!(name(0x4002_1000), Some("RCC_CR"));
        assert_eq!(name(0x4002_1003), Some("RCC_CR"));
        assert_eq!(name(0x4002_1004), None);
        assert_eq!(name(0x4002_1009), Some("RCC_CFGR"));
        assert_eq!(name(0x4002_100a), None);
    }
}
