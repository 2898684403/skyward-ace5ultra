use super::*;
use clap::Parser;

fn put16(bytes: &mut [u8], at: usize, value: u16) {
    bytes[at..at + 2].copy_from_slice(&value.to_le_bytes());
}

fn put32(bytes: &mut [u8], at: usize, value: u32) {
    bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

fn put64(bytes: &mut [u8], at: usize, value: u64) {
    bytes[at..at + 8].copy_from_slice(&value.to_le_bytes());
}

/// A bounded file-backed executable segment; tests never run these bytes.
fn executable() -> Vec<u8> {
    let mut elf = vec![0u8; 1024];
    elf[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
    put16(&mut elf, 16, 2);
    put16(&mut elf, 18, 183);
    put32(&mut elf, 20, 1);
    put64(&mut elf, 24, 0x400200);
    put64(&mut elf, 32, 64);
    put16(&mut elf, 52, 64);
    put16(&mut elf, 54, 56);
    put16(&mut elf, 56, 1);
    put32(&mut elf, 64, 1);
    put32(&mut elf, 68, 5);
    put64(&mut elf, 80, 0x400000);
    put64(&mut elf, 96, 1024);
    put64(&mut elf, 104, 1024);
    elf[512..516].copy_from_slice(&[0xc0, 0x03, 0x5f, 0xd6]);
    elf
}

fn dynamic(kind: u32, needed: bool) -> Vec<u8> {
    let mut elf = executable();
    put16(&mut elf, 16, 3);
    put16(&mut elf, 56, 2);
    put32(&mut elf, 120, kind);
    put64(&mut elf, 128, 768);
    put64(&mut elf, 152, 32);
    if needed {
        put64(&mut elf, 768, 1);
    }
    elf
}

fn add_record(archive: &mut Vec<u8>, name: &str, mut fields: [u32; 13], data: &[u8]) {
    fields[6] = data.len() as u32;
    fields[11] = name.len() as u32 + 1;
    archive.extend_from_slice(b"070701");
    for field in fields {
        archive.extend_from_slice(format!("{field:08x}").as_bytes());
    }
    archive.extend_from_slice(name.as_bytes());
    archive.push(0);
    archive.resize(archive.len().next_multiple_of(4), 0);
    archive.extend_from_slice(data);
    archive.resize(archive.len().next_multiple_of(4), 0);
}

fn metadata(ino: u32, mode: u32) -> [u32; 13] {
    [ino, mode, 0, 0, 1, 1_700_000_000, 0, 0, 0, 0, 0, 0, 0]
}

fn archive() -> Vec<u8> {
    let mut archive = Vec::new();
    let mut stub = executable();
    stub[600..619].copy_from_slice(b"KernelSU/init.real\0");
    add_record(&mut archive, "init", metadata(40, REGULAR | 0o755), &stub);
    add_record(&mut archive, "init.real", metadata(41, REGULAR | 0o750), &executable());
    let mut module = executable();
    put16(&mut module, 16, 1);
    add_record(&mut archive, "kernelsu.ko", metadata(42, REGULAR | 0o755), &module);
    let mut fields = metadata(43, 0o040711);
    fields[2] = 1000;
    fields[3] = 2000;
    fields[4] = 2;
    fields[7] = 8;
    fields[8] = 9;
    add_record(&mut archive, "empty", fields, &[]);
    fields = metadata(44, 0o020640);
    fields[2] = 12;
    fields[3] = 34;
    fields[9] = 5;
    fields[10] = 1;
    add_record(&mut archive, "console", fields, &[]);
    fields[1] = 0o060600;
    fields[0] = 45;
    add_record(&mut archive, "disk", fields, &[]);
    add_record(&mut archive, "symlink", metadata(46, 0o120777), b"/init.real");
    add_record(&mut archive, "fifo", metadata(47, 0o010600), &[]);
    add_record(&mut archive, "socket", metadata(48, 0o140600), &[]);
    fields = metadata(49, REGULAR | 0o2640);
    fields[2] = 77;
    fields[3] = 88;
    fields[4] = 2;
    add_record(&mut archive, "hard-a", fields, &[]);
    add_record(&mut archive, "hard-b", fields, b"shared inode");
    add_record(&mut archive, "TRAILER!!!", metadata(50, 0), &[]);
    archive
}

fn stock_with_archive(archive: &[u8]) -> Vec<u8> {
    let compressed = lz4_legacy(archive);
    let mut payload = vec![0; PAGE];
    payload[..8].copy_from_slice(b"ANDROID!");
    put32(&mut payload, 12, compressed.len() as u32);
    put32(&mut payload, 16, 503316902); // Original OS version/patch field is retained.
    put32(&mut payload, 20, 1584);
    put32(&mut payload, 40, 4);
    payload[44..61].copy_from_slice(b"test=preserve-me\0");
    payload.extend_from_slice(&compressed);
    payload.resize(payload.len().next_multiple_of(PAGE), 0);
    crate::avb::footed(&payload, "init_boot", PARTITION_SIZE, &[0x42; 32]).unwrap()
}

fn stock() -> Vec<u8> {
    stock_with_archive(&archive())
}

fn hash(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn rebuilt(source: &[u8], binary: &[u8]) -> Result<Vec<u8>> {
    rebuild(source, binary, &hash(source))
}

fn check_preserved(before: &[u8], after: &[u8], binary: &[u8]) {
    let originals = records(before).unwrap();
    let output = records(after).unwrap();
    assert_eq!(output.len(), originals.len() + 1);
    for original in originals {
        let renamed = if original.name == "init" { "init.next" } else { original.name };
        let entry = output.iter().find(|e| e.name == renamed).unwrap();
        assert_eq!(&before[original.data.clone()], &after[entry.data.clone()], "{} contents", original.name);
        let mut fields = original.fields;
        if original.name == "init" {
            fields[11] = 10;
        }
        assert_eq!(fields, entry.fields, "{} metadata, including inode and hard links", original.name);
        if original.name != "init" {
            assert_eq!(&before[original.raw], &after[entry.raw.clone()], "{} raw record", original.name);
        }
    }
    let init = output.iter().find(|e| e.name == "init").unwrap();
    assert_eq!(&after[init.data.clone()], binary);
    assert_eq!(init.fields[1], REGULAR | 0o755);
    assert_eq!(init.fields[2..5], [0, 0, 1]);
    assert!(output.iter().filter(|e| e.name != "init").all(|e| e.fields[0] != init.fields[0]));
}

fn check_avb(image: &[u8]) {
    assert_eq!(image.len(), PARTITION_SIZE);
    let footer = &image[image.len() - 64..];
    assert_eq!(&footer[..4], b"AVBf");
    let original = u64be(footer, 12).unwrap() as usize;
    let offset = u64be(footer, 20).unwrap() as usize;
    let len = u64be(footer, 28).unwrap() as usize;
    assert_eq!(offset, original);
    assert!(original.is_multiple_of(PAGE));
    assert!(offset + len <= image.len() - PAGE);
    assert!(image[offset + len..image.len() - 64].iter().all(|&b| b == 0));
    let vbmeta = &image[offset..offset + len];
    assert_eq!(&vbmeta[..4], b"AVB0");
    assert_eq!(u64be(vbmeta, 12).unwrap(), 0); // No stale authentication/signature.
    assert_eq!(u32::from_be_bytes(vbmeta[28..32].try_into().unwrap()), 0);
    let descriptor = &vbmeta[256..];
    assert_eq!(u64be(descriptor, 0).unwrap(), 2);
    assert_eq!(u64be(descriptor, 16).unwrap() as usize, original);
    assert_eq!(&descriptor[24..30], b"sha256");
    assert_eq!(u32::from_be_bytes(descriptor[56..60].try_into().unwrap()), 9);
    assert_eq!(u32::from_be_bytes(descriptor[60..64].try_into().unwrap()), 32);
    assert_eq!(u32::from_be_bytes(descriptor[64..68].try_into().unwrap()), 32);
    assert_eq!(&descriptor[132..141], b"init_boot");
    let salt = &descriptor[141..173];
    assert_eq!(salt, Sha256::digest(&image[..original]).as_slice());
    let digest = Sha256::new().chain_update(salt).chain_update(&image[..original]).finalize();
    assert_eq!(&descriptor[173..205], digest.as_slice());
    assert_eq!(BootImage::parse(image).unwrap().to_bytes().unwrap(), image[..original]);
}

#[test]
fn same_stock_and_binary_produce_identical_partition_and_fresh_avb() {
    let source = stock();
    let saved = source.clone();
    let binary = executable();
    let first = rebuilt(&source, &binary).unwrap();
    let second = rebuilt(&source, &binary).unwrap();
    assert_eq!(first, second);
    assert_eq!(source, saved);
    check_avb(&first);
    let old_vbmeta = u64be(&source[source.len() - 64..], 20).unwrap() as usize;
    let new_vbmeta = u64be(&first[first.len() - 64..], 20).unwrap() as usize;
    assert_ne!(&first[new_vbmeta..new_vbmeta + 512], &source[old_vbmeta..old_vbmeta + 512]);
    let before = decode_archive(&BootImage::parse(&source).unwrap().ramdisk).unwrap();
    let after = decode_archive(&BootImage::parse(&first).unwrap().ramdisk).unwrap();
    check_preserved(&before, &after, &binary);
    assert_eq!(&first[..12], &source[..12]);
    assert_eq!(&first[16..PAGE], &source[16..PAGE]);
}

#[test]
fn a_previous_package_is_refused_even_when_its_hash_is_explicitly_approved() {
    let source = stock();
    let first = rebuilt(&source, &executable()).unwrap();
    let error = rebuilt(&first, &executable()).unwrap_err().to_string();
    assert!(error.contains("init.next"), "{error}");
    assert!(rebuild(&source, &executable(), PLC110_STOCK_SHA256).is_err());
    assert!(rebuild(&source, &executable(), "not a digest").is_err());
}

#[test]
fn elf_validation_refuses_interpreters_needed_dependencies_and_malformed_tables() {
    validate_elf(&executable()).unwrap();
    validate_elf(&dynamic(2, false)).unwrap(); // Static PIE may carry PT_DYNAMIC.
    for binary in [dynamic(3, false), dynamic(2, true)] {
        assert!(validate_elf(&binary).is_err());
        assert!(rebuilt(&stock(), &binary).is_err());
    }
    let mut section_needed = executable();
    put64(&mut section_needed, 40, 800);
    put16(&mut section_needed, 58, 64);
    put16(&mut section_needed, 60, 1);
    put32(&mut section_needed, 804, 6);
    put64(&mut section_needed, 824, 900);
    put64(&mut section_needed, 832, 32);
    put64(&mut section_needed, 856, 16);
    put64(&mut section_needed, 900, 1);
    assert!(validate_elf(&section_needed).is_err());
    for bytes in [b"#!/system/bin/sh".as_slice(), &executable()[..63]] {
        assert!(validate_elf(bytes).is_err());
    }
    let mut wrong = executable();
    put16(&mut wrong, 18, 62);
    assert!(validate_elf(&wrong).is_err());
    put16(&mut wrong, 18, 183);
    put64(&mut wrong, 32, u64::MAX);
    assert!(validate_elf(&wrong).is_err());
    let mut entry = executable();
    put64(&mut entry, 24, 0);
    assert!(validate_elf(&entry).is_err());
    let mut truncated = dynamic(2, false);
    put64(&mut truncated, 152, 17);
    assert!(validate_elf(&truncated).is_err());
}

#[test]
fn init_boot_signature_unknown_padding_and_bad_avb_ranges_fail_closed() {
    let source = stock();
    for (offset, value) in [(8, 1), (40, 3), (20, 1580), (1580, 4096), (12, u32::MAX)] {
        let mut changed = source.clone();
        put32(&mut changed, offset, value);
        assert!(stock_image(&changed).is_err(), "header offset {offset}");
    }
    let mut padded = source.clone();
    padded[2000] = 1;
    assert!(stock_image(&padded).is_err());
    assert!(stock_image(&source[..source.len() - 1]).is_err());
    let footer = source.len() - 64;
    for (field, value) in [(12, 1), (20, u64::MAX), (28, u64::MAX)] {
        let mut changed = source.clone();
        changed[footer + field..footer + field + 8].copy_from_slice(&value.to_be_bytes());
        assert!(stock_image(&changed).is_err());
    }
    let mut bad_magic = source.clone();
    bad_magic[footer] = 0;
    assert!(stock_image(&bad_magic).is_err());
}

#[test]
fn concatenated_archives_frames_duplicate_aliases_and_truncation_are_refused() {
    let original = archive();
    let joined = [original.clone(), original.clone()].concat();
    assert!(records(&joined).is_err());
    assert!(rebuilt(&stock_with_archive(&joined), &executable()).is_err());
    let compressed = lz4_legacy(&original);
    assert!(decode_archive(&[compressed.clone(), compressed.clone()].concat()).is_err());
    assert!(decode_archive(&compressed[..compressed.len() - 1]).is_err());
    assert!(decode_archive(&[compressed, vec![0]].concat()).is_err());
    assert!(records(&original[..original.len() - 1]).is_err());
    let records_before = records(&original).unwrap();
    let trailer = records_before.last().unwrap();
    for name in ["init", "./init", "../init", "/init", "init.next", "init.next/x"] {
        let mut changed = original[..trailer.raw.start].to_vec();
        add_record(&mut changed, name, metadata(99, REGULAR | 0o755), &executable());
        changed.extend_from_slice(&original[trailer.raw.clone()]);
        assert!(install(&changed, &executable()).is_err(), "accepted {name}");
    }
    // Zero archive padding is recognized, preserved and never hides a record.
    let mut padded = original.clone();
    padded.extend_from_slice(&[0; 512]);
    let result = install(&padded, &executable()).unwrap();
    assert!(result.ends_with(&[0; 512]));
    check_preserved(&padded, &result, &executable());
}

#[test]
fn unexpected_kernel_su_layout_and_init_hard_links_are_refused() {
    let original = archive();
    let original_records = records(&original).unwrap();
    let init = original_records.iter().find(|e| e.name == "init").unwrap();
    for (field, value) in [(1, 0o120755), (2, 1000), (4, 2)] {
        let mut changed = original.clone();
        let start = init.raw.start + 6 + field * 8;
        changed[start..start + 8].copy_from_slice(format!("{value:08x}").as_bytes());
        assert!(install(&changed, &executable()).is_err());
    }
    let mut changed = original.clone();
    changed[init.data.start + 600] = 0;
    assert!(install(&changed, &executable()).is_err());
    for name in ["init.real", "kernelsu.ko"] {
        let absent = original_records.iter().find(|e| e.name == name).unwrap();
        let mut changed = original[..absent.raw.start].to_vec();
        changed.extend_from_slice(&original[absent.raw.end..]);
        assert!(install(&changed, &executable()).is_err());
    }
}

#[test]
fn oversized_binary_or_encoded_payload_never_fits_by_truncation() {
    let source = stock();
    let mut oversized = executable();
    oversized.resize(PARTITION_SIZE, 0);
    assert!(rebuilt(&source, &oversized).is_err());
    // An executable below the direct size limit but incompressible enough that
    // the preserved stock archive plus new vbmeta/footer cross the partition.
    let mut large = executable();
    let mut state = 0x1234_5678u32;
    large.resize(PARTITION_SIZE - 3 * PAGE, 0);
    for byte in &mut large[1024..] {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        *byte = state as u8;
    }
    let error = rebuilt(&source, &large).unwrap_err().to_string();
    assert!(error.contains("do not fit"), "{error}");
}

#[test]
fn cli_and_atomic_output_preserve_inputs_and_failed_output() {
    let parsed = crate::Cli::try_parse_from(["skyward-pack", "handoff", "--stock", "stock.img", "--binary", "handoff-init", "--out", "out.img"]).unwrap();
    assert!(matches!(parsed.cmd, crate::Cmd::Handoff { .. }));
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("stock.img");
    let binary = dir.path().join("handoff-init");
    let out = dir.path().join("out.img");
    let original = stock();
    std::fs::write(&source, &original).unwrap();
    std::fs::write(&binary, executable()).unwrap();
    assert!(pack(&source, &binary, &source, Some(&hash(&original))).is_err());
    assert!(pack(&source, &binary, &binary, Some(&hash(&original))).is_err());
    pack(&source, &binary, &out, Some(&hash(&original))).unwrap();
    let first = std::fs::read(&out).unwrap();
    pack(&source, &binary, &out, Some(&hash(&original))).unwrap();
    assert_eq!(first, std::fs::read(&out).unwrap());
    assert_eq!(original, std::fs::read(&source).unwrap());
    std::fs::write(&binary, dynamic(3, false)).unwrap();
    assert!(pack(&source, &binary, &out, Some(&hash(&original))).is_err());
    assert_eq!(first, std::fs::read(&out).unwrap());
    check_avb(&first);
}

#[test]
#[ignore = "requires the independently verified PLC110 backup; set SKYWARD_HANDOFF_STOCK"]
fn approved_plc110_backup_round_trips_with_kernel_su_and_new_avb() {
    let path = std::env::var_os("SKYWARD_HANDOFF_STOCK").expect("set SKYWARD_HANDOFF_STOCK to the approved original backup");
    let source = std::fs::read(path).unwrap();
    assert_eq!(source.len(), 8_388_608);
    assert_eq!(hash(&source), PLC110_STOCK_SHA256);
    let binary = match std::env::var_os("SKYWARD_HANDOFF_BINARY") {
        Some(path) => std::fs::read(path).unwrap(),
        None => executable(),
    };
    let first = rebuild(&source, &binary, PLC110_STOCK_SHA256).unwrap();
    assert_eq!(first, rebuild(&source, &binary, PLC110_STOCK_SHA256).unwrap());
    let before = decode_archive(&BootImage::parse(&source).unwrap().ramdisk).unwrap();
    let after = decode_archive(&BootImage::parse(&first).unwrap().ramdisk).unwrap();
    check_preserved(&before, &after, &binary);
    check_avb(&first);
    assert!(rebuild(&first, &binary, PLC110_STOCK_SHA256).is_err());
    assert!(rebuilt(&first, &binary).unwrap_err().to_string().contains("init.next"));
}
