//! Names functions by the address of their first instruction.

use {
    crate::walk::CALL_IMM,
    object::{Object, ObjectSection, ObjectSymbol, SymbolKind},
};

const LDDW: u8 = 0x18;

/// Function names of one program. Names from the symbol table are borrowed from
/// the ELF. Stripped programs get a name derived from the code itself, so an
/// unchanged function keeps its name across builds.
pub struct Symbols<'a> {
    /// Sorted `(pc, mangled name)`.
    names: Vec<(u32, &'a str)>,
    text: &'a [u8],
    /// Sorted function entry points, used to find where a function ends.
    entries: Vec<u32>,
}

impl<'a> Symbols<'a> {
    /// `entries` are the functions the loader knows about.
    pub fn new(elf: &'a [u8], text: &'a [u8], entries: impl Iterator<Item = u32>) -> Self {
        let mut names = symbol_table(elf).unwrap_or_default();
        names.sort_unstable();
        names.dedup_by_key(|(pc, _)| *pc);
        let mut entries: Vec<u32> = entries
            .chain(names.iter().map(|(pc, _)| *pc))
            .chain(relative_calls(text))
            .collect();
        entries.sort_unstable();
        entries.dedup();
        Self {
            names,
            text,
            entries,
        }
    }

    pub fn name(&self, pc: u32) -> String {
        match self.names.binary_search_by_key(&pc, |(pc, _)| *pc) {
            // The alternate form drops the hash, which changes between builds.
            Ok(index) => format!("{:#}", rustc_demangle::demangle(self.names[index].1)),
            Err(_) => format!("fn_{:08x}", self.fingerprint(pc)),
        }
    }

    /// FNV-1a over the instructions, without the immediates of calls and wide
    /// loads, which hold addresses that move when other code changes.
    fn fingerprint(&self, pc: u32) -> u32 {
        let end = self.entries[self.entries.partition_point(|&entry| entry <= pc)..]
            .first()
            .map_or(self.text.len(), |&entry| entry as usize * 8);
        let start = (pc as usize * 8).min(end);
        self.text[start..end]
            .as_chunks::<8>()
            .0
            .iter()
            .flat_map(|i| match i[0] {
                // Zero is the second half of a wide load.
                CALL_IMM | LDDW | 0 => &i[..4],
                _ => &i[..],
            })
            .fold(0x811c_9dc5, |hash, &byte| {
                (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193)
            })
    }
}

fn symbol_table(elf: &[u8]) -> Option<Vec<(u32, &str)>> {
    let file = object::File::parse(elf).ok()?;
    let text = file.section_by_name(".text")?;
    let range = text.address()..text.address() + text.size();
    Some(
        file.symbols()
            .filter(|symbol| symbol.kind() == SymbolKind::Text && range.contains(&symbol.address()))
            .filter_map(|symbol| {
                let pc = (symbol.address() - range.start) / 8;
                Some((pc as u32, symbol.name().ok()?))
            })
            .collect(),
    )
}

/// Targets of calls encoded as `pc + 1 + immediate` (source register 1).
fn relative_calls(text: &[u8]) -> impl Iterator<Item = u32> + '_ {
    let slots = (text.len() / 8) as i64;
    text.as_chunks::<8>()
        .0
        .iter()
        .enumerate()
        .filter_map(move |(pc, i)| {
            let immediate = i32::from_le_bytes([i[4], i[5], i[6], i[7]]);
            let target = pc as i64 + 1 + i64::from(immediate);
            (i[0] == CALL_IMM && i[1] >> 4 == 1 && (0..slots).contains(&target))
                .then_some(target as u32)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fingerprint_ignores_addresses_but_not_code() {
        let build = |opcode: u8, immediate: u8| {
            let mut text = vec![0u8; 24];
            text[0] = opcode;
            text[4] = immediate;
            text[8] = 0x95;
            text[16] = 0x95;
            text
        };
        let name = |text: &[u8]| Symbols::new(&[], text, [0, 2].into_iter()).name(0);
        for moves in [CALL_IMM, LDDW] {
            assert_eq!(name(&build(moves, 1)), name(&build(moves, 9)));
        }
        assert_ne!(name(&build(0x07, 1)), name(&build(0x07, 9)));
    }
}
