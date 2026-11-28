//! Windows-only regression guard for the embedded icon resource (#332).
//!
//! The exe's `.rsrc` is the shell's and the window's only icon source, so this
//! reads the PE headers of the running test binary directly: no new runtime
//! dependency and no Windows API calls. Linux and macOS never compile it.

const RT_ICON: u32 = 3;
const RT_GROUP_ICON: u32 = 14;

fn u16_at(bytes: &[u8], at: usize) -> u16 {
    let field = bytes.get(at..at + 2).expect("PE field in bounds");
    u16::from_le_bytes([field[0], field[1]])
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    let field = bytes.get(at..at + 4).expect("PE field in bounds");
    u32::from_le_bytes([field[0], field[1], field[2], field[3]])
}

/// Raw bytes of the named section, or `None` when the image has no such section.
fn section<'a>(bytes: &'a [u8], name: &[u8; 8]) -> Option<&'a [u8]> {
    // DOS header -> PE signature -> COFF header -> optional header -> sections.
    let pe = u32_at(bytes, 0x3c) as usize;
    assert_eq!(bytes.get(pe..pe + 4)?, b"PE\0\0", "PE signature");
    let coff = pe + 4;
    let count = u16_at(bytes, coff + 2) as usize;
    let table = coff + 20 + u16_at(bytes, coff + 16) as usize;
    (0..count).find_map(|index| {
        let header = bytes.get(table + index * 40..table + (index + 1) * 40)?;
        (header.get(..8)? == &name[..]).then(|| {
            let size = u32_at(header, 16) as usize; // SizeOfRawData
            let start = u32_at(header, 20) as usize; // PointerToRawData
            bytes.get(start..start + size).expect("section raw data")
        })
    })
}

/// Whether a resource directory leads to a non-empty data entry. Directory
/// offsets have their high bit set (and are relative to the `.rsrc` base);
/// data entries leave it clear and hold OffsetToData followed by Size.
/// Icons live three levels deep: type -> name -> language -> data.
fn has_data(rsrc: &[u8], at: usize, levels_left: usize) -> bool {
    let named = u16_at(rsrc, at + 12) as usize;
    let total = named + u16_at(rsrc, at + 14) as usize;
    (0..total).any(|i| {
        let entry = at + 16 + (named + i) * 8;
        let target = u32_at(rsrc, entry + 4);
        if target & 0x8000_0000 == 0 {
            u32_at(rsrc, target as usize + 4) > 0
        } else if levels_left > 0 {
            has_data(rsrc, (target & 0x7fff_ffff) as usize, levels_left - 1)
        } else {
            false
        }
    })
}

/// Whether the top-level resource directory has type `id` (ids follow named
/// entries) with at least one non-empty icon resource below it.
fn has_resource_type(rsrc: &[u8], id: u32) -> bool {
    let named = u16_at(rsrc, 12) as usize;
    let total = named + u16_at(rsrc, 14) as usize;
    (0..total).any(|i| {
        let entry = 16 + (named + i) * 8;
        let target = u32_at(rsrc, entry + 4);
        u32_at(rsrc, entry) == id
            && target & 0x8000_0000 != 0
            && has_data(rsrc, (target & 0x7fff_ffff) as usize, 2)
    })
}

#[test]
fn the_windows_exe_embeds_the_icon_resource() {
    let exe = std::env::current_exe().expect("test exe path");
    let bytes = std::fs::read(exe).expect("read test exe");
    assert_eq!(
        bytes.get(..2),
        Some(b"MZ".as_slice()),
        "test exe is a PE image"
    );

    let rsrc = section(&bytes, b".rsrc\0\0\0").expect("exe has a .rsrc section");
    assert!(
        has_resource_type(rsrc, RT_ICON),
        ".rsrc holds RT_ICON images"
    );
    assert!(
        has_resource_type(rsrc, RT_GROUP_ICON),
        ".rsrc holds the RT_GROUP_ICON used by Explorer and the title bar"
    );
}
