//! Pure planning logic: ELF bytes in, flash erase/write plan out.
//!
//! Kept free of USB and filesystem access so the flash geometry rules are
//! testable on the host without a device.

use std::collections::BTreeMap;

use anyhow::{bail, Context, Result};
use object::read::elf::{ElfFile32, FileHeader, ProgramHeader};
use object::Endianness;

/// Start of the memory-mapped flash window on RP2040/RP2350.
pub const FLASH_START: u32 = 0x1000_0000;
/// One past the end of the flash window. Segments that start at or above this
/// belong to RAM and are not flashed.
pub const FLASH_END: u32 = 0x2000_0000;
/// Erase granularity: the flash sector.
pub const SECTOR_SIZE: u32 = 4096;
/// Write granularity: the flash page.
pub const PAGE_SIZE: u32 = 256;
/// What a NOR flash cell reads as once erased.
///
/// Bytes inside a written page that no segment covers are filled with this, so
/// the page keeps the value it would have had if it were left alone.
pub const ERASED_BYTE: u8 = 0xFF;

/// A device-ready flash operation sequence.
///
/// Every `erase` entry is a `(address, length)` pair aligned to
/// [`SECTOR_SIZE`], and every `write` entry is a `(address, data)` pair whose
/// address is aligned to [`PAGE_SIZE`] and whose data length is a whole number
/// of pages, so both can be handed to PICOBOOT unmodified.
///
/// A linker packs segments back to back at arbitrary offsets, so a segment may
/// start part-way into a page. The plan is therefore built from a byte map
/// rather than from segment boundaries: the pages touched by any segment byte
/// are emitted whole, and the bytes in them that no segment covers are filled
/// with [`ERASED_BYTE`] to match freshly erased flash.
///
/// Consecutive pages are **coalesced** into one write chunk, and adjacent
/// erase sectors into one erase range, so neighbouring sectors yield a single
/// `(0x1000_0000, 8192)` entry rather than two. One range means one PICOBOOT
/// command. Both `erase` and `write` are sorted by ascending address.
#[derive(Debug, PartialEq, Eq)]
pub struct WritePlan {
    /// What the image says about the chip it runs on.
    pub built_for: BuiltFor,
    /// Sectors to erase, as `(address, length)`, sorted and coalesced.
    pub erase: Vec<(u32, u32)>,
    /// Page-aligned data to write, as `(address, data)`, sorted by address.
    pub write: Vec<(u32, Vec<u8>)>,
}

/// Builds the erase ranges and page-aligned writes for the flash-resident
/// PT_LOAD segments of `elf`.
///
/// Segments outside the flash window (RAM-resident code, for instance) and
/// segments with no file content are dropped; it is an error for none to
/// remain, and an error for two segments to claim the same byte address.
pub fn write_plan(elf: &[u8]) -> Result<WritePlan> {
    let file = ElfFile32::<Endianness>::parse(elf).context("input is not a 32-bit ELF file")?;
    let bytes = byte_map(&file, elf)?;
    let built_for = built_for(file.elf_header().e_machine(file.endian()), &bytes)?;
    let write = write_chunks(&bytes);
    let erase = erase_ranges(&write)?;

    Ok(WritePlan {
        built_for,
        erase,
        write,
    })
}

/// What an image says about the chip it runs on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuiltFor {
    /// It is for this chip.
    Chip(Chip),
    /// Neither chip would start it.
    NeitherChip,
    /// It does not say, or says it in a way drool does not understand.
    Unknown,
}

/// The two chips drool flashes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Chip {
    Rp2040,
    Rp2350,
}

impl std::fmt::Display for Chip {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Chip::Rp2040 => "RP2040",
            Chip::Rp2350 => "RP2350",
        })
    }
}

/// Refuses an image built for another chip than `board`. An image that does
/// not say which chip it is for is accepted by either, and with `any_chip`
/// every image is.
pub fn refuse_another_chip(image: BuiltFor, board: Chip, any_chip: bool) -> Result<()> {
    if any_chip {
        return Ok(());
    }
    match image {
        BuiltFor::Chip(image) if image != board => bail!(
            "this ELF is built for {image}, but the board is an {board}; \
             nothing was erased or written. If the image is right for this \
             board, pass {ANY_CHIP_FLAG} to write it anyway"
        ),
        _ => refuse_unstartable(image, any_chip),
    }
}

/// Refuses an image that neither chip would start, whatever the board; with
/// `any_chip` no image is refused. This needs no board, so it can be asked
/// before one is rebooted.
pub fn refuse_unstartable(image: BuiltFor, any_chip: bool) -> Result<()> {
    if image == BuiltFor::NeitherChip && !any_chip {
        bail!(
            "this RISC-V ELF has no image definition block in its first \
             {DEFINITION_WINDOW} bytes, so neither RP2040 nor RP2350 would \
             start it; nothing was erased or written. If the image is right \
             for this board, pass {ANY_CHIP_FLAG} to write it anyway"
        );
    }
    Ok(())
}

/// The option that turns [`refuse_another_chip`] off, as typed.
pub const ANY_CHIP_FLAG: &str = "--any-chip";

/// How far into an image the boot ROM looks for an image definition.
const DEFINITION_WINDOW: u32 = 4096;
/// First word of a block, such as an image definition.
const BLOCK_MARKER_START: u32 = 0xffff_ded3;
/// Low half of an image type item: the item type and its one-word length.
const IMAGE_TYPE_ITEM: u32 = 0x0142;
/// The bits of an image type item's flags that say what kind of image it is.
const IMAGE_TYPE_KIND_MASK: u32 = 0x000f;
const IMAGE_TYPE_KIND_EXE: u32 = 0x0001;
/// The bits of an image type item's flags that name the chip.
const IMAGE_TYPE_CHIP_MASK: u32 = 0x7000;
const IMAGE_TYPE_CHIP_RP2040: u32 = 0x0000;
const IMAGE_TYPE_CHIP_RP2350: u32 = 0x1000;

/// Which chip the image mapped in `bytes`, from an ELF for `machine`, runs
/// on.
///
/// Only positive evidence names a chip, so that an image drool does not
/// understand is never refused for it:
///
/// - a block in the image's first [`DEFINITION_WINDOW`] bytes that starts
///   with an image type item for an executable names the chip in that item;
/// - an Arm image with no block there at all is for RP2040: the RP2350 boot
///   ROM does not start an image without one;
/// - a block that starts otherwise, a data image or a chip value drool does
///   not know leaves the chip unknown;
/// - a RISC-V image with no block is for neither chip: RP2040 has no RISC-V
///   core.
fn built_for(machine: u16, bytes: &BTreeMap<u32, u8>) -> Result<BuiltFor> {
    if machine != object::elf::EM_ARM && machine != object::elf::EM_RISCV {
        bail!(
            "the ELF is for a machine that is neither Arm nor RISC-V \
             (e_machine {machine}), so neither RP2040 nor RP2350 can run it"
        );
    }

    let Some(item) = first_block_item(bytes) else {
        if machine == object::elf::EM_ARM {
            return Ok(BuiltFor::Chip(Chip::Rp2040));
        }
        return Ok(BuiltFor::NeitherChip);
    };

    let flags = item >> 16;
    if item & 0xffff != IMAGE_TYPE_ITEM || flags & IMAGE_TYPE_KIND_MASK != IMAGE_TYPE_KIND_EXE {
        return Ok(BuiltFor::Unknown);
    }
    Ok(match flags & IMAGE_TYPE_CHIP_MASK {
        IMAGE_TYPE_CHIP_RP2040 => BuiltFor::Chip(Chip::Rp2040),
        IMAGE_TYPE_CHIP_RP2350 => BuiltFor::Chip(Chip::Rp2350),
        _ => BuiltFor::Unknown,
    })
}

/// The first item of the first block in the image's first
/// [`DEFINITION_WINDOW`] bytes, if a block starts there.
fn first_block_item(bytes: &BTreeMap<u32, u8>) -> Option<u32> {
    let start = *bytes.keys().next()?;
    let word = |addr: u32| -> Option<u32> {
        let mut le = [0u8; 4];
        for (offset, byte) in le.iter_mut().enumerate() {
            *byte = *bytes.get(&addr.checked_add(offset as u32)?)?;
        }
        Some(u32::from_le_bytes(le))
    };

    let first_word = start - (start % 4);
    (first_word..start.saturating_add(DEFINITION_WINDOW))
        .step_by(4)
        .find(|&addr| word(addr) == Some(BLOCK_MARKER_START))
        .and_then(|addr| word(addr.checked_add(4)?))
}

/// Places every flash-resident segment byte at its absolute address.
///
/// A `BTreeMap` keeps the bytes ordered by address, which is what lets the
/// chunking walk them in one pass, and makes a double-claimed address —
/// two segments overlapping — directly detectable.
fn byte_map(file: &ElfFile32<'_, Endianness>, elf: &[u8]) -> Result<BTreeMap<u32, u8>> {
    let endian = file.endian();

    let mut bytes: BTreeMap<u32, u8> = BTreeMap::new();
    for header in file.elf_program_headers() {
        if header.p_type(endian) != object::elf::PT_LOAD {
            continue;
        }
        let data = header
            .data(endian, elf)
            .map_err(|()| anyhow::anyhow!("PT_LOAD segment data lies outside the ELF file"))?;
        if data.is_empty() {
            continue;
        }

        let base = header.p_paddr(endian);
        if !(FLASH_START..FLASH_END).contains(&base) {
            continue;
        }

        for (offset, byte) in data.iter().enumerate() {
            let offset = u32::try_from(offset)
                .with_context(|| format!("segment at {base:#010x} is too large for a u32 length"))?;
            let addr = base
                .checked_add(offset)
                .with_context(|| format!("segment at {base:#010x} wraps past the address space"))?;
            if bytes.insert(addr, *byte).is_some() {
                bail!(
                    "segments overlap at {addr:#010x}: two PT_LOAD segments claim the same \
                     flash byte, so the ELF cannot be flashed unambiguously"
                );
            }
        }
    }

    if bytes.is_empty() {
        bail!(
            "no loadable segment lies in the flash window \
             [{FLASH_START:#010x}, {FLASH_END:#010x}); nothing to flash"
        );
    }
    Ok(bytes)
}

/// Groups the mapped bytes into page-aligned, page-sized write chunks.
///
/// Every page holding at least one mapped byte is emitted in full; runs of
/// consecutive pages become a single chunk.
fn write_chunks(bytes: &BTreeMap<u32, u8>) -> Vec<(u32, Vec<u8>)> {
    let mut pages: Vec<u32> = bytes
        .keys()
        .map(|addr| addr - (addr % PAGE_SIZE))
        .collect();
    pages.dedup();

    let mut chunks: Vec<(u32, Vec<u8>)> = Vec::new();
    for page in pages {
        let contiguous = chunks
            .last()
            .is_some_and(|(start, data)| start + data.len() as u32 == page);
        if !contiguous {
            chunks.push((page, Vec::new()));
        }

        let (_, data) = chunks.last_mut().expect("a chunk was just ensured");
        data.extend((page..page + PAGE_SIZE).map(|addr| {
            bytes.get(&addr).copied().unwrap_or(ERASED_BYTE)
        }));
    }

    chunks
}

/// The minimal set of sectors covering `write`, coalesced and sorted.
fn erase_ranges(write: &[(u32, Vec<u8>)]) -> Result<Vec<(u32, u32)>> {
    let mut sectors: Vec<(u32, u32)> = write
        .iter()
        .map(|(addr, data)| {
            let len = u32::try_from(data.len())
                .with_context(|| format!("chunk at {addr:#010x} is too large for a u32 length"))?;
            let end = addr
                .checked_add(len)
                .with_context(|| format!("chunk at {addr:#010x} wraps past the address space"))?;
            let start = addr - (addr % SECTOR_SIZE);
            let end = end.next_multiple_of(SECTOR_SIZE).max(start + SECTOR_SIZE);
            Ok((start, end))
        })
        .collect::<Result<Vec<(u32, u32)>>>()?;
    sectors.sort_by_key(|(start, _)| *start);

    let mut coalesced: Vec<(u32, u32)> = Vec::new();
    for (start, end) in sectors {
        match coalesced.last_mut() {
            Some((_, prev_end)) if *prev_end >= start => *prev_end = (*prev_end).max(end),
            _ => coalesced.push((start, end)),
        }
    }

    Ok(coalesced
        .into_iter()
        .map(|(start, end)| (start, end - start))
        .collect())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Builds a minimal 32-bit little-endian ELF carrying `segments` as
    /// PT_LOAD program headers, so the planner can be exercised without a
    /// linker.
    ///
    /// Each segment is given as `(paddr, data)`. Segment data is laid out back
    /// to back after the program header table.
    pub(crate) fn elf_with_segments(segments: &[(u32, &[u8])]) -> Vec<u8> {
        const EHDR_SIZE: usize = 52;
        const PHDR_SIZE: usize = 32;

        let phoff = EHDR_SIZE;
        let data_start = phoff + PHDR_SIZE * segments.len();

        let mut out = Vec::new();

        // ELF header: 32-bit, little-endian, ET_EXEC, EM_ARM.
        out.extend_from_slice(&[0x7f, b'E', b'L', b'F']);
        out.push(1); // EI_CLASS = ELFCLASS32
        out.push(1); // EI_DATA  = ELFDATA2LSB
        out.push(1); // EI_VERSION
        out.push(0); // EI_OSABI
        out.extend_from_slice(&[0; 8]); // EI_ABIVERSION + padding
        out.extend_from_slice(&2u16.to_le_bytes()); // e_type = ET_EXEC
        out.extend_from_slice(&40u16.to_le_bytes()); // e_machine = EM_ARM
        out.extend_from_slice(&1u32.to_le_bytes()); // e_version
        out.extend_from_slice(&0u32.to_le_bytes()); // e_entry
        out.extend_from_slice(&(phoff as u32).to_le_bytes()); // e_phoff
        out.extend_from_slice(&0u32.to_le_bytes()); // e_shoff
        out.extend_from_slice(&0u32.to_le_bytes()); // e_flags
        out.extend_from_slice(&(EHDR_SIZE as u16).to_le_bytes()); // e_ehsize
        out.extend_from_slice(&(PHDR_SIZE as u16).to_le_bytes()); // e_phentsize
        out.extend_from_slice(&(segments.len() as u16).to_le_bytes()); // e_phnum
        out.extend_from_slice(&0u16.to_le_bytes()); // e_shentsize
        out.extend_from_slice(&0u16.to_le_bytes()); // e_shnum
        out.extend_from_slice(&0u16.to_le_bytes()); // e_shstrndx
        assert_eq!(out.len(), EHDR_SIZE, "ELF header must be 52 bytes");

        // Program header table.
        let mut offset = data_start;
        for (paddr, data) in segments {
            out.extend_from_slice(&1u32.to_le_bytes()); // p_type = PT_LOAD
            out.extend_from_slice(&(offset as u32).to_le_bytes()); // p_offset
            out.extend_from_slice(&paddr.to_le_bytes()); // p_vaddr
            out.extend_from_slice(&paddr.to_le_bytes()); // p_paddr
            out.extend_from_slice(&(data.len() as u32).to_le_bytes()); // p_filesz
            out.extend_from_slice(&(data.len() as u32).to_le_bytes()); // p_memsz
            out.extend_from_slice(&5u32.to_le_bytes()); // p_flags = R+X
            out.extend_from_slice(&4u32.to_le_bytes()); // p_align
            offset += data.len();
        }
        assert_eq!(out.len(), data_start, "program headers must be contiguous");

        for (_, data) in segments {
            out.extend_from_slice(data);
        }
        out
    }

    /// Offset of `e_machine` in the ELF header.
    const E_MACHINE: usize = 18;
    const EM_386: u16 = 3;
    pub(crate) const EM_RISCV: u16 = 243;

    pub(crate) fn for_machine(mut elf: Vec<u8>, machine: u16) -> Vec<u8> {
        elf[E_MACHINE..E_MACHINE + 2].copy_from_slice(&machine.to_le_bytes());
        elf
    }

    /// `len` bytes of image holding an image definition block at `offset`
    /// whose image type item carries `flags`.
    fn image_with_definition(len: usize, offset: usize, flags: u16) -> Vec<u8> {
        let block = [
            0xffff_ded3u32,
            (u32::from(flags) << 16) | 0x0142,
            0x0000_01ff,
            0,
            0xab12_3579,
        ];
        let mut image = vec![0u8; len];
        for (index, word) in block.iter().enumerate() {
            let at = offset + index * 4;
            image[at..at + 4].copy_from_slice(&word.to_le_bytes());
        }
        image
    }

    const EXE_FOR_RP2350_ARM: u16 = 0x1021;
    const EXE_FOR_RP2350_RISCV: u16 = 0x1101;
    const EXE_FOR_RP2040: u16 = 0x0001;

    #[test]
    fn given_an_arm_elf_without_an_image_definition_when_planned_then_it_is_built_for_rp2040() {
        let elf = elf_with_segments(&[(0x1000_0000, &[0x11; 512])]);

        let plan = write_plan(&elf).expect("the segment lies in flash");

        assert_eq!(plan.built_for, BuiltFor::Chip(Chip::Rp2040));
    }

    #[test]
    fn given_an_elf_with_an_rp2350_image_definition_when_planned_then_it_is_built_for_rp2350() {
        for (flags, machine) in [(EXE_FOR_RP2350_ARM, 40), (EXE_FOR_RP2350_RISCV, EM_RISCV)] {
            let image = image_with_definition(512, 0x100, flags);
            let elf = for_machine(elf_with_segments(&[(0x1000_0000, &image)]), machine);

            let plan = write_plan(&elf).expect("the segment lies in flash");

            assert_eq!(plan.built_for, BuiltFor::Chip(Chip::Rp2350), "flags {flags:#06x}");
        }
    }

    #[test]
    fn given_an_image_definition_naming_rp2040_when_planned_then_it_is_built_for_rp2040() {
        let image = image_with_definition(512, 0x100, EXE_FOR_RP2040);
        let elf = elf_with_segments(&[(0x1000_0000, &image)]);

        let plan = write_plan(&elf).expect("the segment lies in flash");

        assert_eq!(plan.built_for, BuiltFor::Chip(Chip::Rp2040));
    }

    #[test]
    fn given_an_image_that_does_not_start_at_the_start_of_flash_when_planned_then_its_definition_is_still_found(
    ) {
        let image = image_with_definition(512, 0x100, EXE_FOR_RP2350_ARM);
        let elf = elf_with_segments(&[(0x1004_0000, &image)]);

        let plan = write_plan(&elf).expect("the segment lies in flash");

        assert_eq!(plan.built_for, BuiltFor::Chip(Chip::Rp2350));
    }

    #[test]
    fn given_an_image_definition_past_the_first_4096_bytes_when_planned_then_it_does_not_count() {
        let image = image_with_definition(8192, 4096, EXE_FOR_RP2350_ARM);
        let elf = elf_with_segments(&[(0x1000_0000, &image)]);

        let plan = write_plan(&elf).expect("the segment lies in flash");

        assert_eq!(plan.built_for, BuiltFor::Chip(Chip::Rp2040));
    }

    #[test]
    fn given_a_block_that_does_not_start_with_an_image_type_when_planned_then_the_chip_is_unknown() {
        // A block whose first item is not an image type item, with the bits
        // an image type item would use for "executable for RP2350" set in
        // its upper half.
        let mut image = image_with_definition(512, 0x100, EXE_FOR_RP2350_ARM);
        image[0x104..0x108].copy_from_slice(&0x1001_010au32.to_le_bytes());
        let elf = elf_with_segments(&[(0x1000_0000, &image)]);

        let plan = write_plan(&elf).expect("the segment lies in flash");

        assert_eq!(plan.built_for, BuiltFor::Unknown);
    }

    #[test]
    fn given_an_image_definition_that_is_not_an_executable_when_planned_then_the_chip_is_unknown() {
        const DATA: u16 = 0x0002;
        const INVALID: u16 = 0x0000;
        const EXE_FOR_A_RESERVED_CHIP: u16 = 0x2001;
        for flags in [DATA, INVALID, EXE_FOR_A_RESERVED_CHIP] {
            let image = image_with_definition(512, 0x100, flags);
            let elf = elf_with_segments(&[(0x1000_0000, &image)]);

            let plan = write_plan(&elf).expect("the segment lies in flash");

            assert_eq!(plan.built_for, BuiltFor::Unknown, "flags {flags:#06x}");
        }
    }

    #[test]
    fn given_an_image_that_starts_between_word_boundaries_when_planned_then_its_definition_is_still_found(
    ) {
        let image = image_with_definition(512, 0x100, EXE_FOR_RP2350_ARM);
        let elf = elf_with_segments(&[(0x1000_0002, &image[2..])]);

        let plan = write_plan(&elf).expect("the segment lies in flash");

        assert_eq!(plan.built_for, BuiltFor::Chip(Chip::Rp2350));
    }

    #[test]
    fn given_an_image_whose_chip_is_unknown_when_checked_then_any_board_accepts_it() {
        assert!(refuse_another_chip(BuiltFor::Unknown, Chip::Rp2040, false).is_ok());
        assert!(refuse_another_chip(BuiltFor::Unknown, Chip::Rp2350, false).is_ok());
    }

    #[test]
    fn given_an_elf_for_a_machine_neither_chip_has_when_planned_then_it_is_refused() {
        let elf = for_machine(elf_with_segments(&[(0x1000_0000, &[0x11; 256])]), EM_386);

        let err = write_plan(&elf).expect_err("an x86 ELF runs on neither chip");

        let message = format!("{err:#}");
        assert!(
            message.contains("neither Arm nor RISC-V"),
            "error should name the machine problem, got: {message}"
        );
    }

    #[test]
    fn given_a_riscv_elf_without_an_image_definition_when_planned_then_it_is_built_for_neither_chip(
    ) {
        let elf = for_machine(elf_with_segments(&[(0x1000_0000, &[0x11; 256])]), EM_RISCV);

        let plan = write_plan(&elf).expect("the segment lies in flash");

        assert_eq!(plan.built_for, BuiltFor::NeitherChip);
    }

    #[test]
    fn given_an_image_built_for_neither_chip_when_checked_then_every_board_refuses_it() {
        for board in [Chip::Rp2040, Chip::Rp2350] {
            let err = refuse_another_chip(BuiltFor::NeitherChip, board, false)
                .expect_err("neither chip starts it");

            let message = err.to_string();
            assert!(message.contains("image definition"), "says what is missing: {message}");
            assert!(
                message.contains("nothing was erased or written"),
                "says the board is untouched: {message}"
            );
            assert!(message.contains("--any-chip"), "names the way past it: {message}");
        }
    }

    #[test]
    fn given_an_image_built_for_the_other_chip_when_checked_then_the_refusal_names_the_flag_that_writes_it_anyway(
    ) {
        let err = refuse_another_chip(BuiltFor::Chip(Chip::Rp2040), Chip::Rp2350, false)
            .expect_err("the chips differ");

        assert!(err.to_string().contains("--any-chip"), "{err}");
    }

    #[test]
    fn given_the_user_asked_for_any_chip_when_checked_then_no_image_is_refused() {
        for image in [
            BuiltFor::Chip(Chip::Rp2040),
            BuiltFor::Chip(Chip::Rp2350),
            BuiltFor::NeitherChip,
            BuiltFor::Unknown,
        ] {
            for board in [Chip::Rp2040, Chip::Rp2350] {
                assert!(
                    refuse_another_chip(image, board, true).is_ok(),
                    "{image:?} on {board}"
                );
            }
        }
    }

    #[test]
    fn given_an_image_built_for_the_board_when_checked_then_it_is_accepted() {
        assert!(refuse_another_chip(BuiltFor::Chip(Chip::Rp2040), Chip::Rp2040, false).is_ok());
        assert!(refuse_another_chip(BuiltFor::Chip(Chip::Rp2350), Chip::Rp2350, false).is_ok());
    }

    #[test]
    fn given_an_image_built_for_the_other_chip_when_checked_then_it_is_refused_and_says_nothing_was_written(
    ) {
        for (image, board) in [(Chip::Rp2040, Chip::Rp2350), (Chip::Rp2350, Chip::Rp2040)] {
            let err = refuse_another_chip(BuiltFor::Chip(image), board, false).expect_err("the chips differ");

            let message = err.to_string();
            assert!(
                message.contains(&format!("built for {image}")),
                "names the image's chip: {message}"
            );
            assert!(
                message.contains(&format!("is an {board}")),
                "names the board's chip: {message}"
            );
            assert!(
                message.contains("nothing was erased or written"),
                "says the board is untouched: {message}"
            );
        }
    }

    #[test]
    fn sub_page_segment_fills_the_rest_of_the_page_with_erased_bytes() {
        let elf = elf_with_segments(&[(0x1000_0000, &[0xAB; 300])]);

        let plan = write_plan(&elf).expect("the segment lies in flash");

        assert_eq!(plan.erase, vec![(0x1000_0000, 4096)]);
        assert_eq!(plan.write.len(), 1);
        let (addr, data) = &plan.write[0];
        assert_eq!(*addr, 0x1000_0000);
        assert_eq!(data.len(), 512, "300 bytes span two 256-byte pages");
        assert_eq!(&data[..300], &[0xAB; 300]);
        assert_eq!(&data[300..], &[0xFF; 212], "gap bytes read as erased flash");
    }

    #[test]
    fn ram_segment_is_dropped() {
        let elf = elf_with_segments(&[
            (0x1000_0000, &[0x11; 256]),
            (0x2000_0000, &[0x22; 100]),
        ]);

        let plan = write_plan(&elf).expect("the flash segment survives");

        assert_eq!(plan.write.len(), 1, "only the flash segment is planned");
        let (addr, data) = &plan.write[0];
        assert_eq!(*addr, 0x1000_0000);
        assert_eq!(data.len(), 256);
        assert_eq!(&data[..], &[0x11; 256]);
    }

    #[test]
    fn segment_below_the_flash_window_is_dropped() {
        let elf = elf_with_segments(&[
            (0x0FFF_FF00, &[0x22; 256]),
            (0x1000_0000, &[0x11; 256]),
        ]);

        let plan = write_plan(&elf).expect("the flash segment survives");

        assert_eq!(plan.erase, vec![(0x1000_0000, 4096)]);
        assert_eq!(plan.write, vec![(0x1000_0000, vec![0x11; 256])]);
    }

    #[test]
    fn page_aligned_segment_offset_into_a_sector_erases_the_whole_sector() {
        let elf = elf_with_segments(&[(0x1000_0100, &[0x5A; 256])]);

        let plan = write_plan(&elf).expect("the segment lies in flash");

        assert_eq!(plan.erase, vec![(0x1000_0000, 4096)]);
        assert_eq!(plan.write, vec![(0x1000_0100, vec![0x5A; 256])]);
    }

    #[test]
    fn misaligned_segment_is_padded_back_to_its_page() {
        let elf = elf_with_segments(&[(0x1000_01c0, &[0x11; 64])]);

        let plan = write_plan(&elf).expect("a misaligned start is legal");

        assert_eq!(plan.erase, vec![(0x1000_0000, 4096)]);
        assert_eq!(plan.write.len(), 1);
        let (addr, data) = &plan.write[0];
        assert_eq!(*addr, 0x1000_0100, "the write starts at the page boundary");
        assert_eq!(data.len(), 256);
        assert_eq!(&data[..192], &[0xFF; 192], "bytes before the segment stay erased");
        assert_eq!(&data[192..], &[0x11; 64]);
    }

    #[test]
    fn consecutive_pages_coalesce_into_one_chunk() {
        let elf = elf_with_segments(&[
            (0x1000_0000, &[0x01; 4096]),
            (0x1000_1000, &[0x02; 256]),
        ]);

        let plan = write_plan(&elf).expect("both segments lie in flash");

        assert_eq!(
            plan.erase,
            vec![(0x1000_0000, 8192)],
            "adjacent sectors coalesce into a single erase range"
        );
        assert_eq!(plan.write.len(), 1, "consecutive pages form one chunk");
        let (addr, data) = &plan.write[0];
        assert_eq!(*addr, 0x1000_0000);
        assert_eq!(data.len(), 4352);
        assert_eq!(&data[..4096], &[0x01; 4096]);
        assert_eq!(&data[4096..], &[0x02; 256]);
    }

    #[test]
    fn adjacent_segments_share_a_page() {
        let elf = elf_with_segments(&[
            (0x1000_0000, &[0xAA; 100]),
            (0x1000_0064, &[0xBB; 100]),
        ]);

        let plan = write_plan(&elf).expect("neither segment overlaps the other");

        assert_eq!(plan.write.len(), 1);
        let (addr, data) = &plan.write[0];
        assert_eq!(*addr, 0x1000_0000);
        assert_eq!(data.len(), 256);
        assert_eq!(&data[..100], &[0xAA; 100]);
        assert_eq!(&data[100..200], &[0xBB; 100]);
        assert_eq!(&data[200..], &[0xFF; 56]);
    }

    #[test]
    fn overlapping_segments_are_rejected() {
        let elf = elf_with_segments(&[
            (0x1000_0000, &[0xAA; 200]),
            (0x1000_0080, &[0xBB; 200]),
        ]);

        let err = write_plan(&elf).expect_err("overlapping segments must be rejected");

        let message = format!("{err:#}");
        assert!(
            message.contains("overlap"),
            "error should name the overlap, got: {message}"
        );
    }

    #[test]
    fn input_that_is_not_an_elf_is_rejected() {
        let err = write_plan(b"not an ELF").expect_err("garbage must be rejected");

        let message = format!("{err:#}");
        assert!(
            message.contains("not a 32-bit ELF"),
            "error should say the input is not an ELF, got: {message}"
        );
    }

    #[test]
    fn an_elf_with_nothing_in_flash_is_rejected() {
        let elf = elf_with_segments(&[(0x2000_0000, &[0x22; 100])]);

        let err = write_plan(&elf).expect_err("there is nothing to flash");

        let message = format!("{err:#}");
        assert!(
            message.contains("nothing to flash"),
            "error should say nothing lies in flash, got: {message}"
        );
    }

    #[test]
    fn segment_with_no_file_content_is_dropped() {
        let elf = elf_with_segments(&[
            (0x1000_0000, &[]),
            (0x1000_1000, &[0x33; 256]),
        ]);

        let plan = write_plan(&elf).expect("the segment with content survives");

        assert_eq!(plan.erase, vec![(0x1000_1000, 4096)]);
        assert_eq!(plan.write, vec![(0x1000_1000, vec![0x33; 256])]);
    }

    #[test]
    fn segment_that_is_not_pt_load_is_dropped() {
        let mut elf = elf_with_segments(&[
            (0x1000_0000, &[0x44; 256]),
            (0x1000_1000, &[0x33; 256]),
        ]);
        // Retype the first program header (right after the 52-byte ELF
        // header) from PT_LOAD to PT_NOTE.
        elf[52..56].copy_from_slice(&4u32.to_le_bytes());

        let plan = write_plan(&elf).expect("the PT_LOAD segment survives");

        assert_eq!(plan.erase, vec![(0x1000_1000, 4096)]);
        assert_eq!(plan.write, vec![(0x1000_1000, vec![0x33; 256])]);
    }

    #[test]
    fn pages_with_a_gap_between_them_stay_separate_chunks() {
        let elf = elf_with_segments(&[
            (0x1000_0000, &[0x01; 256]),
            (0x1000_0200, &[0x02; 256]),
        ]);

        let plan = write_plan(&elf).expect("both segments lie in flash");

        assert_eq!(
            plan.erase,
            vec![(0x1000_0000, 4096)],
            "both pages share one sector"
        );
        assert_eq!(
            plan.write,
            vec![
                (0x1000_0000, vec![0x01; 256]),
                (0x1000_0200, vec![0x02; 256]),
            ],
            "the untouched page between them is not written"
        );
    }

    #[test]
    fn separate_chunks_in_adjacent_sectors_share_one_erase_range() {
        let elf = elf_with_segments(&[
            (0x1000_0000, &[0x01; 256]),
            (0x1000_1100, &[0x02; 256]),
        ]);

        let plan = write_plan(&elf).expect("both segments lie in flash");

        assert_eq!(plan.write.len(), 2, "the pages are not contiguous");
        assert_eq!(
            plan.erase,
            vec![(0x1000_0000, 8192)],
            "sectors that touch coalesce even when their chunks do not"
        );
    }

    #[test]
    fn sectors_with_a_gap_between_them_stay_separate_erase_ranges() {
        let elf = elf_with_segments(&[
            (0x1000_0000, &[0x01; 256]),
            (0x1000_2000, &[0x02; 256]),
        ]);

        let plan = write_plan(&elf).expect("both segments lie in flash");

        assert_eq!(
            plan.erase,
            vec![(0x1000_0000, 4096), (0x1000_2000, 4096)],
            "the untouched sector between them is not erased"
        );
    }
}

