pub fn pe() -> Vec<u8> {
    let mut b = vec![0; 1024];
    b[..2].copy_from_slice(b"MZ");
    b[60] = 128;
    b[128..135].copy_from_slice(b"PE\0\0\x64\x86\x01");
    b[148] = 240;
    b[150] = 2;
    let opt = &mut b[152..392];
    opt[..2].copy_from_slice(&0x20bu16.to_le_bytes());
    opt[16..20].copy_from_slice(&0x1000u32.to_le_bytes());
    opt[24..32].copy_from_slice(&0x140000000u64.to_le_bytes());
    opt[33] = 16;
    opt[37] = 2;
    opt[57] = 32;
    opt[61] = 2;
    opt[108] = 16;
    let text = &mut b[392..432];
    text[..5].copy_from_slice(b".text");
    text[8] = 2;
    text[13] = 16;
    text[17] = 2;
    text[21] = 2;
    text[36] = 0x20;
    text[39] = 0x60;
    b[512..514].copy_from_slice(&[0x90, 0xc3]);
    b
}
