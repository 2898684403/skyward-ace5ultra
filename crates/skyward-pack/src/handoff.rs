//! A deliberately narrow init_boot handoff packer. Never extract a filesystem:
//! unchanged newc records (including inode numbers and hard links) stay verbatim.
//! The general Ramdisk decoder stops at the first trailer and its encoder assigns
//! new inode numbers, so neither is a lossless editor for this operation.

use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use skyward_bootimg::{BootImage, lz4_legacy};
use std::collections::HashSet;
use std::io::{Read, Write};
use std::ops::Range;
use std::path::Path;
use std::process::{Command, Stdio};

const PAGE: usize = 4096;
const PARTITION_SIZE: usize = 8 << 20;
const MAX_ARCHIVE: usize = 64 << 20;
// The restored PLC110 KernelSU backup, independently checked against the supplied
// MD5 2cbe8f5774069baf3e96bbc0f1e8d3b6. Other approved baselines require an
// explicit --stock-sha256; a filename is never evidence that an image is stock.
const PLC110_STOCK_SHA256: &str = "53f8dc9be01470f6845e8bd2601f0657bf51bdded3fb64605cf37b99d4b833da";
const REGULAR: u32 = 0o100000;
const KIND: u32 = 0o170000;

pub fn pack(stock: &Path, binary: &Path, out: &Path, expected: Option<&str>) -> Result<()> {
    for input in [stock, binary] {
        if out.exists() {
            ensure!(out.canonicalize()? != input.canonicalize()?, "output must not overwrite input {}", input.display());
        }
    }
    let source = read_bounded(stock, PARTITION_SIZE)?;
    let program = read_bounded(binary, PARTITION_SIZE)?;
    let bytes = rebuild(&source, &program, expected.unwrap_or(PLC110_STOCK_SHA256))?;
    let parent = out.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    std::fs::create_dir_all(parent).with_context(|| format!("make {}", parent.display()))?;
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    file.write_all(&bytes)?;
    file.as_file().sync_all()?;
    file.persist(out).with_context(|| format!("write {}", out.display()))?;
    println!(
        "wrote {} ({} bytes, init_boot v4, KernelSU init -> init.next, new AVB hash footer)\nstock_sha256={}\nbinary_sha256={}\noutput_sha256={}",
        out.display(), bytes.len(), hex::encode(Sha256::digest(&source)), hex::encode(Sha256::digest(&program)), hex::encode(Sha256::digest(&bytes))
    );
    Ok(())
}

fn read_bounded(path: &Path, limit: usize) -> Result<Vec<u8>> {
    let file = std::fs::File::open(path).with_context(|| format!("open {}", path.display()))?;
    let mut bytes = Vec::new();
    file.take((limit + 1) as u64).read_to_end(&mut bytes).with_context(|| format!("read {}", path.display()))?;
    ensure!(bytes.len() <= limit, "{} exceeds the {limit}-byte input limit", path.display());
    Ok(bytes)
}

fn rebuild(stock: &[u8], binary: &[u8], expected: &str) -> Result<Vec<u8>> {
    ensure!(expected.len() == 64 && expected.bytes().all(|b| b.is_ascii_hexdigit()), "stock SHA-256 must be exactly 64 hexadecimal digits");
    let actual = hex::encode(Sha256::digest(stock));
    ensure!(actual.eq_ignore_ascii_case(expected), "unapproved stock SHA-256 {actual}; expected {expected}; use the approved original backup, not an experimental or already packed image");
    let mut image = stock_image(stock)?;
    validate_elf(binary).context("handoff binary must be a static AArch64 executable")?;
    ensure!(binary.len() <= stock.len() - 3 * PAGE, "handoff binary exceeds the init_boot payload budget");
    let archive = decode_archive(&image.ramdisk)?;
    let replaced = install(&archive, binary)?;
    image.ramdisk = lz4_legacy(&replaced);
    let payload = image.to_bytes()?;
    // Use the original partition length, not the compressed image length or a
    // fixed append size. footed reserves full vbmeta and footer blocks too.
    let result = crate::avb::footed(&payload, "init_boot", stock.len(), &Sha256::digest(&payload))?;
    ensure!(result.len() == stock.len(), "rebuilt partition length changed");
    Ok(result)
}

fn slice(bytes: &[u8], at: usize, len: usize) -> Result<&[u8]> {
    let end = at.checked_add(len).context("range overflow")?;
    bytes.get(at..end).context("range exceeds input")
}

fn u32le(bytes: &[u8], at: usize) -> Result<u32> {
    Ok(u32::from_le_bytes(slice(bytes, at, 4)?.try_into()?))
}

fn u16le(bytes: &[u8], at: usize) -> Result<u16> {
    Ok(u16::from_le_bytes(slice(bytes, at, 2)?.try_into()?))
}

fn u64le(bytes: &[u8], at: usize) -> Result<u64> {
    Ok(u64::from_le_bytes(slice(bytes, at, 8)?.try_into()?))
}

fn u64be(bytes: &[u8], at: usize) -> Result<u64> {
    Ok(u64::from_be_bytes(slice(bytes, at, 8)?.try_into()?))
}

fn index(n: u64) -> Result<usize> {
    usize::try_from(n).context("offset does not fit the host")
}

fn stock_image(stock: &[u8]) -> Result<BootImage> {
    ensure!(stock.len() == PARTITION_SIZE, "stock must be the complete 8388608-byte init_boot partition");
    ensure!(&stock[..8] == b"ANDROID!", "not an Android boot image");
    ensure!(u32le(stock, 40)? == 4 && u32le(stock, 20)? == 1584, "only init_boot header v4 (1584 bytes) is supported");
    ensure!(u32le(stock, 8)? == 0, "init_boot must have no kernel");
    ensure!(u32le(stock, 12)? > 0, "init_boot ramdisk is empty");
    // BootImage::to_bytes intentionally clears this field and discards the
    // signature. Refuse it instead of silently stripping authenticated bytes.
    ensure!(u32le(stock, 1580)? == 0, "v4 boot signature is unsupported; refusing to discard it");
    let size = u32le(stock, 12)? as usize;
    let end = PAGE.checked_add(size).context("ramdisk range overflow")?;
    let payload_end = end.checked_next_multiple_of(PAGE).context("payload alignment overflow")?;
    ensure!(payload_end <= stock.len() - 2 * PAGE, "stock ramdisk overlaps AVB or runs past partition");
    let footer = &stock[stock.len() - 64..];
    ensure!(&footer[..4] == b"AVBf", "stock is missing its AVB footer");
    ensure!(footer[4..12] == [0, 0, 0, 1, 0, 0, 0, 0] && footer[36..].iter().all(|&b| b == 0), "unsupported AVB footer version or reserved bytes");
    let original = index(u64be(footer, 12)?)?;
    let offset = index(u64be(footer, 20)?)?;
    let len = index(u64be(footer, 28)?)?;
    ensure!(original == payload_end, "AVB original size does not cover exactly the boot payload");
    ensure!(offset >= original && offset.is_multiple_of(PAGE) && len >= 256, "invalid AVB vbmeta position or size");
    let vbmeta_end = offset.checked_add(len).context("vbmeta range overflow")?;
    ensure!(vbmeta_end <= stock.len() - PAGE, "stock vbmeta overlaps footer block");
    ensure!(stock[original..offset].iter().all(|&b| b == 0) && stock[vbmeta_end..stock.len() - 64].iter().all(|&b| b == 0), "unrecognized data outside stock payload/vbmeta");
    let vbmeta = slice(stock, offset, len)?;
    ensure!(&vbmeta[..4] == b"AVB0", "stock footer does not point to vbmeta");
    let auth = index(u64be(vbmeta, 12)?)?;
    let aux = index(u64be(vbmeta, 20)?)?;
    ensure!(256usize.checked_add(auth).and_then(|n| n.checked_add(aux)) == Some(len), "vbmeta block lengths do not match footer");
    let descriptors_offset = index(u64be(vbmeta, 96)?)?;
    let descriptors_size = index(u64be(vbmeta, 104)?)?;
    ensure!(descriptors_offset.checked_add(descriptors_size).is_some_and(|n| n <= aux), "vbmeta descriptors exceed auxiliary block");
    let descriptors = slice(vbmeta, 256 + auth + descriptors_offset, descriptors_size)?;
    let mut pos = 0;
    let mut hashes = 0;
    while pos < descriptors.len() {
        let tag = u64be(descriptors, pos)?;
        let following = index(u64be(descriptors, pos + 8)?)?;
        let length = 16usize.checked_add(following).context("descriptor length overflow")?;
        ensure!(length.is_multiple_of(8), "unaligned AVB descriptor");
        let descriptor = slice(descriptors, pos, length)?;
        if tag == 2 {
            ensure!(length >= 132, "short AVB hash descriptor");
            let name_len = u32::from_be_bytes(descriptor[56..60].try_into()?) as usize;
            ensure!(slice(descriptor, 132, name_len)? == b"init_boot", "stock hash descriptor is not for init_boot");
            hashes += 1;
        }
        pos += length;
    }
    ensure!(hashes == 1, "stock must have exactly one init_boot AVB hash descriptor");
    // KernelSU may leave a stale *old* hash descriptor. The trusted whole-file
    // SHA-256 above identifies the source, not that descriptor's obsolete hash.
    let image = BootImage::parse(stock)?;
    ensure!(image.to_bytes()? == stock[..original], "BootImage round trip would lose header, padding or payload bytes; refusing stock");
    Ok(image)
}

/// Validate both program and section dynamic tables, accepting a static PIE but
/// never a runtime interpreter or shared-library dependency. Check all bounds
/// before interpreting headers; a mere ELF magic/e_machine check is insufficient.
fn validate_elf(binary: &[u8]) -> Result<()> {
    ensure!(binary.len() >= 64 && &binary[..7] == b"\x7fELF\x02\x01\x01", "expected ELF64 little-endian version 1");
    ensure!(matches!(u16le(binary, 16)?, 2 | 3) && u16le(binary, 18)? == 183 && u32le(binary, 20)? == 1, "expected an AArch64 ET_EXEC or static ET_DYN executable");
    ensure!(u16le(binary, 52)? == 64, "invalid ELF header size");
    let phoff = index(u64le(binary, 32)?)?;
    let phnum = u16le(binary, 56)? as usize;
    ensure!(phoff >= 64 && phnum > 0 && phnum < 65535 && u16le(binary, 54)? == 56, "unsupported ELF program header table");
    let programs = slice(binary, phoff, phnum * 56)?;
    let entry = u64le(binary, 24)?;
    let mut executable_entry = false;
    for program in programs.chunks_exact(56) {
        let kind = u32le(program, 0)?;
        ensure!(kind != 3, "PT_INTERP is forbidden in handoff init");
        let offset = index(u64le(program, 8)?)?;
        let file_size = index(u64le(program, 32)?)?;
        let data = slice(binary, offset, file_size)?;
        if kind == 1 {
            let address = u64le(program, 16)?;
            let end = address.checked_add(file_size as u64).context("PT_LOAD address overflow")?;
            ensure!(u64le(program, 40)? >= file_size as u64, "PT_LOAD filesz exceeds memsz");
            executable_entry |= u32le(program, 4)? & 1 != 0 && entry >= address && entry < end;
        }
        if kind == 2 {
            validate_dynamic(data)?;
        }
    }
    ensure!(executable_entry, "ELF entry point is outside executable file-backed PT_LOAD");
    let shoff = index(u64le(binary, 40)?)?;
    let shnum = u16le(binary, 60)? as usize;
    if shoff == 0 {
        ensure!(shnum == 0, "ELF section count without a section table");
    } else {
        ensure!(shnum > 0 && u16le(binary, 58)? == 64, "unsupported ELF section header table");
        for section in slice(binary, shoff, shnum * 64)?.chunks_exact(64) {
            if u32le(section, 4)? == 6 {
                ensure!(u64le(section, 56)? == 16, "invalid SHT_DYNAMIC entry size");
                validate_dynamic(slice(binary, index(u64le(section, 24)?)?, index(u64le(section, 32)?)?)?)?;
            }
        }
    }
    Ok(())
}

fn validate_dynamic(data: &[u8]) -> Result<()> {
    ensure!(!data.is_empty() && data.len().is_multiple_of(16), "truncated ELF dynamic table");
    let mut terminated = false;
    for dynamic in data.chunks_exact(16) {
        let tag = u64le(dynamic, 0)?;
        ensure!(tag != 1, "dynamic DT_NEEDED dependency is forbidden in handoff init");
        terminated |= tag == 0;
    }
    ensure!(terminated, "unterminated ELF dynamic table");
    Ok(())
}

fn decode_archive(compressed: &[u8]) -> Result<Vec<u8>> {
    // The command-line decoder may silently accept a second frame or trailing
    // garbage. Walk *all* legacy framing first, then bound its decoded output.
    ensure!(compressed.starts_with(&0x184c_2102u32.to_le_bytes()), "only a single legacy LZ4 ramdisk is supported");
    let mut pos = 4;
    while pos < compressed.len() {
        let len = u32le(compressed, pos)? as usize;
        ensure!(len > 0 && len <= (8 << 20) + (8 << 20) / 255 + 16, "invalid LZ4 block or concatenated/trailing frame");
        slice(compressed, pos + 4, len)?;
        pos += 4 + len;
    }
    ensure!(pos == compressed.len() && pos > 4, "empty or truncated LZ4 stream");
    let mut child = Command::new("lz4").args(["-d", "-c"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().context("run lz4 (install the host lz4 tool)")?;
    let mut stdin = child.stdin.take().context("lz4 stdin")?;
    let input = compressed.to_vec();
    let writer = std::thread::spawn(move || stdin.write_all(&input));
    let mut archive = Vec::new();
    let read = child.stdout.take().context("lz4 stdout")?.take((MAX_ARCHIVE + 1) as u64).read_to_end(&mut archive);
    if read.is_err() || archive.len() > MAX_ARCHIVE {
        let _ = child.kill();
    }
    let status = child.wait().context("wait for lz4");
    let written = writer.join().map_err(|_| anyhow::anyhow!("lz4 input writer panicked"))?;
    read.context("read decoded ramdisk")?;
    ensure!(archive.len() <= MAX_ARCHIVE, "decoded ramdisk exceeds {MAX_ARCHIVE} bytes");
    ensure!(status?.success(), "lz4 rejected ramdisk");
    written.context("feed lz4")?;
    Ok(archive)
}

#[derive(Debug)]
struct Record<'a> {
    name: &'a str,
    fields: [u32; 13],
    raw: Range<usize>,
    data: Range<usize>,
}

impl Record<'_> {
    fn regular(&self) -> bool {
        self.fields[1] & KIND == REGULAR && self.fields[4] == 1
    }
}

fn records(archive: &[u8]) -> Result<Vec<Record<'_>>> {
    ensure!(archive.len() <= MAX_ARCHIVE, "cpio exceeds archive limit");
    let mut entries = Vec::new();
    let mut names = HashSet::new();
    let mut pos = 0;
    loop {
        let header = slice(archive, pos, 110).context("missing or truncated newc trailer/header")?;
        ensure!(&header[..6] == b"070701", "only newc without CRC is supported");
        let mut fields = [0u32; 13];
        for (field, text) in fields.iter_mut().zip(header[6..].chunks_exact(8)) {
            *field = u32::from_str_radix(std::str::from_utf8(text)?, 16).context("invalid newc hex field")?;
        }
        ensure!(fields[11] > 1 && fields[12] == 0, "invalid newc name size or check field");
        let name = slice(archive, pos + 110, fields[11] as usize)?;
        ensure!(name.last() == Some(&0) && !name[..name.len() - 1].contains(&0), "invalid newc NUL-terminated name");
        let name = std::str::from_utf8(&name[..name.len() - 1]).context("non-UTF8 cpio path unsupported")?;
        let data_start = (pos + 110 + fields[11] as usize).checked_next_multiple_of(4).context("cpio name alignment overflow")?;
        let data_end = data_start.checked_add(fields[6] as usize).context("cpio data overflow")?;
        let end = data_end.checked_next_multiple_of(4).context("cpio data alignment overflow")?;
        slice(archive, pos, end - pos)?;
        ensure!(archive[pos + 110 + fields[11] as usize..data_start].iter().all(|&b| b == 0) && archive[data_end..end].iter().all(|&b| b == 0), "nonzero cpio record padding unsupported");
        entries.push(Record { name, fields, raw: pos..end, data: data_start..data_end });
        if name == "TRAILER!!!" {
            ensure!(fields[6] == 0 && archive[end..].iter().all(|&b| b == 0), "data after first cpio trailer (multiple archives unsupported)");
            return Ok(entries);
        }
        ensure!(name == "." || name.split('/').all(|part| !part.is_empty() && part != "." && part != ".."), "noncanonical cpio path {name:?}");
        ensure!(names.insert(name), "duplicate cpio path {name:?}");
        let kind = fields[1] & KIND;
        ensure!(matches!(kind, 0o010000 | 0o020000 | 0o040000 | 0o060000 | 0o100000 | 0o120000 | 0o140000), "unsupported cpio file kind for {name}");
        ensure!(name != "." || kind == 0o040000, "cpio root is not a directory");
        pos = end;
    }
}

fn install(archive: &[u8], binary: &[u8]) -> Result<Vec<u8>> {
    let entries = records(archive)?;
    ensure!(!entries.iter().any(|entry| entry.name == "init.next" || entry.name.starts_with("init.next/")), "init.next already exists; refusing a second handoff package");
    let find = |name| entries.iter().find(|entry| entry.name == name).with_context(|| format!("stock has no {name}; expected KernelSU init/init.real/kernelsu.ko"));
    let init = find("init")?;
    ensure!(init.regular() && init.fields[1] == REGULAR | 0o755 && init.fields[2..4] == [0, 0], "stock init must be a root-owned 0755 regular file with one link");
    let stub = &archive[init.data.clone()];
    validate_elf(stub).context("unexpected KernelSU init ELF")?;
    ensure!(stub.windows(8).any(|s| s == b"KernelSU") && stub.windows(10).any(|s| s == b"/init.real"), "stock init is not the expected KernelSU stub");
    ensure!(!stub.windows(10).any(|s| s == b"/init.next"), "stock init already contains a handoff");
    let real = find("init.real")?;
    ensure!(real.regular() && real.fields[1] & 0o111 != 0 && real.fields[2..4] == [0, 0], "unexpected init.real entry");
    validate_elf(&archive[real.data.clone()]).context("unexpected original init.real ELF")?;
    let module = find("kernelsu.ko")?;
    let data = &archive[module.data.clone()];
    ensure!(module.regular() && data.len() >= 64 && &data[..7] == b"\x7fELF\x02\x01\x01" && u16le(data, 16)? == 1 && u16le(data, 18)? == 183, "unexpected kernelsu.ko module entry");
    let ino = entries.iter().map(|e| e.fields[0]).max().context("empty archive")?.checked_add(1).context("no unused inode for handoff")?;
    let mut result = Vec::new();
    for entry in &entries {
        if entry.name == "init" {
            // Change only namesize and pathname. The original inode, ownership,
            // mode, time, links, device numbers and stub bytes all stay intact.
            result.extend_from_slice(&archive[entry.raw.start..entry.raw.start + 94]);
            result.extend_from_slice(b"0000000a");
            result.extend_from_slice(&archive[entry.raw.start + 102..entry.raw.start + 110]);
            result.extend_from_slice(b"init.next\0");
            result.resize(result.len().next_multiple_of(4), 0);
            result.extend_from_slice(&archive[entry.data.clone()]);
            result.resize(result.len().next_multiple_of(4), 0);
            let mut fields = [0u32; 13];
            fields[0] = ino;
            fields[1] = REGULAR | 0o755;
            fields[4] = 1;
            fields[6] = u32::try_from(binary.len()).context("handoff file size")?;
            fields[11] = 5;
            result.extend_from_slice(b"070701");
            for field in fields {
                result.extend_from_slice(format!("{field:08x}").as_bytes());
            }
            result.extend_from_slice(b"init\0");
            result.resize(result.len().next_multiple_of(4), 0);
            result.extend_from_slice(binary);
            result.resize(result.len().next_multiple_of(4), 0);
        } else {
            result.extend_from_slice(&archive[entry.raw.clone()]);
        }
    }
    let end = entries.last().context("missing trailer")?.raw.end;
    result.extend_from_slice(&archive[end..]);
    ensure!(result.len() <= MAX_ARCHIVE, "rebuilt cpio exceeds archive limit");
    // Also validate the edited archive before giving it to the compressor.
    records(&result).context("validate rebuilt newc")?;
    Ok(result)
}

#[cfg(test)]
#[path = "handoff_tests.rs"]
mod tests;
