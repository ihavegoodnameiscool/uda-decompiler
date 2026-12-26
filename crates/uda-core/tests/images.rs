mod fixtures;
use fixtures::pe;
use uda_core::{Error, Image, Stop};

// Minimal section-table fixtures, built in memory without a cross-linker.
fn elf() -> Vec<u8> {
    let mut b = vec![0; 0x102];
    b[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
    b[16] = 2;
    b[18] = 62;
    b[20] = 1;
    b[24..32].copy_from_slice(&0x401000u64.to_le_bytes());
    b[40] = 64;
    b[52] = 64;
    b[58] = 64;
    b[60] = 3;
    b[62] = 2;
    let text = &mut b[128..192];
    text[0] = 1;
    text[4] = 1;
    text[8] = 6;
    text[16..24].copy_from_slice(&0x401000u64.to_le_bytes());
    text[24..32].copy_from_slice(&0x100u64.to_le_bytes());
    text[32] = 2;
    let names = &mut b[192..256];
    names[4] = 3;
    names[24] = 240;
    names[32] = 7;
    b[240..247].copy_from_slice(b"\0.text\0");
    b[256..].copy_from_slice(&[0x90, 0xc3]);
    b
}
#[test]
fn maps_linked_images_and_stops_before_padding() {
    for (bytes, entry) in [(elf(), 0x401000), (pe(), 0x140001000)] {
        let image = Image::parse(&bytes).unwrap();
        assert_eq!(image.info().entry, Some(entry));
        let listing = image.disassemble(None, 8).unwrap();
        assert_eq!(listing.instructions.len(), 2);
        assert_eq!(listing.instructions[1].text, "ret");
        assert_eq!(listing.stop, Stop::SectionEnd);
        assert!(matches!(
            image.disassemble(Some(entry + 2), 1),
            Err(Error::Unmapped(_))
        ));
        assert!(matches!(image.disassemble(None, 0), Err(Error::Count)));
    }
}
#[test]
fn rejects_invalid_files() {
    assert!(Image::parse(b"not an image").is_err());
    assert!(Image::parse(&elf()[..72]).is_err());
    assert!(Image::parse(&pe()[..160]).is_err());
}
