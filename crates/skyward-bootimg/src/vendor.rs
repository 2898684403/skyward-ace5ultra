//! Android vendor_boot images, header version 3 and 4: the vendor ramdisk
//! in the fragments the table names, each of them compressed as a recovery
//! stores it, the device tree blob, and the boot configuration.
//!
//! A MediaTek phone keeps no recovery partition: its recovery ramdisk is one
//! of these fragments, and the bootloader joins both of them into one
//! initramfs, the recovery's over the platform's, when it starts one. The
//! image is laid out as `mkbootimg` writes it: the header on the first page,
//! then the ramdisk's fragments one after another, then the device tree, then
//! the table, then the boot configuration, each starting on a page.

use anyhow::{ensure, Context, Result};
use std::fs;
use std::path::Path;

/// The header's magic.
const MAGIC: &[u8; 8] = b"VNDRBOOT";
/// Every section starts on a page this long.
const PAGE: usize = 4096;
/// The command line the header holds, its end padded with zeroes.
const CMDLINE_LEN: usize = 2048;
/// The name the header holds, its end padded with zeroes.
const NAME_LEN: usize = 16;
/// A version 3 header is this long.
const HEADER_V3: usize = 2112;
/// A version 4 header adds the table's and the boot configuration's sizes.
const HEADER_V4: usize = 2128;
/// One table entry is this long.
const ENTRY_LEN: usize = 108;
/// How many board ids a table entry holds.
const BOARD_IDS: usize = 16;
/// The longest name a table entry holds, its end padded with zeroes.
const ENTRY_NAME: usize = 32;

/// The type of the fragment a platform's own ramdisk is given.
pub const PLATFORM: u32 = 1;
/// The type of the fragment a recovery's own ramdisk is given.
pub const RECOVERY: u32 = 2;
/// The type of the fragment a phone's kernel modules are given.
pub const DLKM: u32 = 3;

/// One fragment of the vendor ramdisk, as the table names it.
pub struct Fragment {
    pub name: String,
    /// What the fragment is: [`PLATFORM`], [`RECOVERY`] or [`DLKM`].
    pub kind: u32,
    pub board_id: [u32; BOARD_IDS],
    /// The fragment as the image stores it, compressed.
    pub data: Vec<u8>,
}

/// A vendor_boot image: the fields of its header, its ramdisk's fragments,
/// its device tree blob and its boot configuration.
pub struct VendorBootImage {
    pub header_version: u32,
    pub kernel_addr: u32,
    pub ramdisk_addr: u32,
    pub cmdline: String,
    pub tags_addr: u32,
    pub name: String,
    pub dtb_addr: u64,
    pub dtb: Vec<u8>,
    pub bootconfig: Vec<u8>,
    pub fragments: Vec<Fragment>,
}

fn u32_at(bytes: &[u8], at: usize) -> Result<u32> {
    let b = bytes.get(at..at + 4).with_context(|| format!("a vendor_boot header is too short for the field at {at}"))?;
    Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn u64_at(bytes: &[u8], at: usize) -> Result<u64> {
    let b = bytes.get(at..at + 8).with_context(|| format!("a vendor_boot header is too short for the field at {at}"))?;
    Ok(u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]))
}

/// The zero-padded text in `bytes`, up to its first zero.
fn text(bytes: &[u8]) -> String {
    let end = bytes.iter().position(|b| *b == 0).unwrap_or(bytes.len());
    String::from_utf8_lossy(&bytes[..end]).into_owned()
}

/// `at` rounded up to the next page.
fn align(at: usize) -> usize {
    at.div_ceil(PAGE) * PAGE
}

impl VendorBootImage {
    /// Whether `bytes` start a vendor_boot image.
    pub fn is_vendor_boot(bytes: &[u8]) -> bool {
        bytes.len() >= HEADER_V3 && bytes.starts_with(MAGIC)
    }

    pub fn read(path: &Path) -> Result<Self> {
        let bytes = fs::read(path).with_context(|| format!("read {}", path.display()))?;
        Self::parse(&bytes).with_context(|| format!("read {}", path.display()))
    }

    pub fn parse(bytes: &[u8]) -> Result<Self> {
        ensure!(bytes.len() >= HEADER_V3, "too short to hold a vendor_boot header");
        ensure!(bytes.starts_with(MAGIC), "no vendor_boot image: the header starts {:02x?}", &bytes[..8]);
        let header_version = u32_at(bytes, 8)?;
        ensure!(header_version == 3 || header_version == 4, "vendor_boot header version {header_version} is not 3 or 4");
        let page = u32_at(bytes, 12)? as usize;
        ensure!(page == PAGE, "a {page}-byte page is not the {PAGE} bytes an Android page is");
        let kernel_addr = u32_at(bytes, 16)?;
        let ramdisk_addr = u32_at(bytes, 20)?;
        let ramdisk_size = u32_at(bytes, 24)? as usize;
        let cmdline = text(bytes.get(28..28 + CMDLINE_LEN).context("the header is too short for its command line")?);
        let tags_addr = u32_at(bytes, 2076)?;
        let name = text(bytes.get(2080..2080 + NAME_LEN).context("the header is too short for its name")?);
        u32_at(bytes, 2096)?; // header_size, which mkbootimg always writes whole
        let dtb_size = u32_at(bytes, 2100)? as usize;
        let dtb_addr = u64_at(bytes, 2104)?;

        let ramdisk_at = PAGE;
        let ramdisk_end = ramdisk_at.checked_add(ramdisk_size).context("the ramdisk's size overflows")?;
        ensure!(ramdisk_end <= bytes.len(), "the vendor ramdisk runs past the end of the image");
        let dtb_at = align(ramdisk_end);
        let dtb_declared_end = dtb_at.checked_add(dtb_size).context("the device tree's size overflows")?;
        ensure!(dtb_declared_end <= bytes.len(), "the device tree runs past the end of the image");
        // A MediaTek block carries a 0x40-byte header the declared size does
        // not count; the table starts where the declared size alone puts it.
        let carries_header = bytes.len() >= dtb_at + 4 && bytes[dtb_at..dtb_at + 4] == MTK_DTB_MAGIC;
        let dtb_end = dtb_declared_end.checked_add(if carries_header { 0x40 } else { 0 }).context("the device tree's size overflows")?;
        ensure!(dtb_end <= bytes.len(), "the device tree runs past the end of the image");
        let dtb = bytes[dtb_at..dtb_end].to_vec();

        let (mut table_at, mut table_size, mut entry_count) = (align(dtb_declared_end), 0usize, 0usize);
        let mut bootconfig = Vec::new();
        if header_version >= 4 {
            let size = u32_at(bytes, 2112)? as usize;
            let count = u32_at(bytes, 2116)? as usize;
            let entry = u32_at(bytes, 2120)? as usize;
            let config_size = u32_at(bytes, 2124)? as usize;
            if count > 0 {
                ensure!(entry == ENTRY_LEN, "a {entry}-byte table entry is not the {ENTRY_LEN} bytes an entry is");
                ensure!(size == count * entry, "a table of {size} bytes does not hold {count} entries of {entry} bytes");
                table_at = align(dtb_declared_end);
                table_size = size;
                entry_count = count;
                let table_end = table_at.checked_add(table_size).context("the table's size overflows")?;
                ensure!(table_end <= bytes.len(), "the table runs past the end of the image");
            }
            let config_at = align(table_at + table_size);
            let config_end = config_at.checked_add(config_size).context("the boot configuration's size overflows")?;
            ensure!(config_end <= bytes.len(), "the boot configuration runs past the end of the image");
            if config_size > 0 {
                bootconfig = bytes[config_at..config_end].to_vec();
            }
        }

        let mut fragments = Vec::with_capacity(entry_count);
        for n in 0..entry_count {
            let at = table_at + n * ENTRY_LEN;
            let size = u32_at(bytes, at)? as usize;
            let offset = u32_at(bytes, at + 4)? as usize;
            let kind = u32_at(bytes, at + 8)?;
            let name = text(&bytes[at + 12..at + 12 + ENTRY_NAME]);
            let mut board_id = [0u32; BOARD_IDS];
            for (i, id) in board_id.iter_mut().enumerate() {
                *id = u32_at(bytes, at + 44 + i * 4)?;
            }
            let from = ramdisk_at.checked_add(offset).context("a fragment's offset overflows")?;
            let to = from.checked_add(size).context("a fragment's size overflows")?;
            ensure!(to <= ramdisk_end, "the fragment {name:?} runs past the vendor ramdisk");
            fragments.push(Fragment { name, kind, board_id, data: bytes[from..to].to_vec() });
        }
        if entry_count == 0 {
            // A version 3 image names no fragments: all of the ramdisk is the
            // platform's.
            fragments.push(Fragment { name: String::new(), kind: PLATFORM, board_id: [0; BOARD_IDS], data: bytes[ramdisk_at..ramdisk_end].to_vec() });
        }

        Ok(VendorBootImage {
            header_version,
            kernel_addr,
            ramdisk_addr,
            cmdline,
            tags_addr,
            name,
            dtb_addr,
            dtb,
            bootconfig,
            fragments,
        })
    }

    /// The image, laid out as [`Self::parse`] reads it. A version 4 header
    /// keeps its version and the device tree addresses its header carries;
    /// every size and offset is taken from the parts here.
    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        ensure!(self.header_version == 3 || self.header_version == 4, "vendor_boot header version {} is not 3 or 4", self.header_version);
        ensure!(!self.fragments.is_empty(), "a vendor_boot image holds at least one ramdisk fragment");
        let header_len = if self.header_version >= 4 { HEADER_V4 } else { HEADER_V3 };
        let mut out = vec![0u8; header_len];
        out[..8].copy_from_slice(MAGIC);
        out[8..12].copy_from_slice(&self.header_version.to_le_bytes());
        out[12..16].copy_from_slice(&(PAGE as u32).to_le_bytes());
        out[16..20].copy_from_slice(&self.kernel_addr.to_le_bytes());
        out[20..24].copy_from_slice(&self.ramdisk_addr.to_le_bytes());
        let cmdline = self.cmdline.as_bytes();
        ensure!(cmdline.len() < CMDLINE_LEN, "the command line is longer than {CMDLINE_LEN} bytes");
        out[28..28 + cmdline.len()].copy_from_slice(cmdline);
        out[2076..2080].copy_from_slice(&self.tags_addr.to_le_bytes());
        let name = self.name.as_bytes();
        ensure!(name.len() <= NAME_LEN, "the name is longer than {NAME_LEN} bytes");
        out[2080..2080 + name.len()].copy_from_slice(name);
        out[2096..2100].copy_from_slice(&(header_len as u32).to_le_bytes());
        out[2104..2112].copy_from_slice(&self.dtb_addr.to_le_bytes());

        // The fragments, one after another, and where each of them starts in
        // the ramdisk they make up.
        pad_to_page(&mut out);
        let ramdisk_at = out.len();
        let mut offsets = Vec::with_capacity(self.fragments.len());
        for fragment in &self.fragments {
            offsets.push(u32::try_from(out.len() - ramdisk_at).context("the vendor ramdisk is larger than 4 GiB")?);
            out.extend_from_slice(&fragment.data);
        }
        let ramdisk_size = out.len() - ramdisk_at;
        out[24..28].copy_from_slice(&u32::try_from(ramdisk_size).context("the vendor ramdisk is larger than 4 GiB")?.to_le_bytes());

        // The device tree. A MediaTek device tree block is a 0x40-byte header
        // followed by the FDT, and the header's size field counts only the
        // FDT: that field, not the block's own length, is what the stock
        // vendor_boot carries. Writing the block's length here (which is what
        // mkbootimg does with the file it is given) leaves the bootloader
        // looking at two different numbers, and it starts neither the system
        // nor the recovery.
        pad_to_page(&mut out);
        out.extend_from_slice(&self.dtb);
        let dtb_size = fdt_len(&self.dtb);
        out[2100..2104].copy_from_slice(&u32::try_from(dtb_size).context("the device tree is larger than 4 GiB")?.to_le_bytes());

        if self.header_version >= 4 {
            // The table, then the boot configuration.
            let mut table = Vec::with_capacity(self.fragments.len() * ENTRY_LEN);
            for (fragment, offset) in self.fragments.iter().zip(&offsets) {
                table.extend_from_slice(&u32::try_from(fragment.data.len()).context("a fragment is larger than 4 GiB")?.to_le_bytes());
                table.extend_from_slice(&offset.to_le_bytes());
                table.extend_from_slice(&fragment.kind.to_le_bytes());
                let name = fragment.name.as_bytes();
                ensure!(name.len() <= ENTRY_NAME, "a fragment's name is longer than {ENTRY_NAME} bytes");
                table.extend_from_slice(name);
                table.resize(table.len() + ENTRY_NAME - name.len(), 0);
                for id in fragment.board_id {
                    table.extend_from_slice(&id.to_le_bytes());
                }
            }
            let entries = u32::try_from(self.fragments.len()).context("too many fragments")?;
            pad_to_page(&mut out);
            out.extend_from_slice(&table);
            out[2112..2116].copy_from_slice(&u32::try_from(table.len()).context("the table is larger than 4 GiB")?.to_le_bytes());
            out[2116..2120].copy_from_slice(&entries.to_le_bytes());
            out[2120..2124].copy_from_slice(&(ENTRY_LEN as u32).to_le_bytes());

            pad_to_page(&mut out);
            out.extend_from_slice(&self.bootconfig);
            out[2124..2128].copy_from_slice(&u32::try_from(self.bootconfig.len()).context("the boot configuration is larger than 4 GiB")?.to_le_bytes());
        }
        pad_to_page(&mut out);
        Ok(out)
    }

    /// The fragment of `kind`, which a phone has one of.
    pub fn fragment(&self, kind: u32) -> Option<&Fragment> {
        self.fragments.iter().find(|f| f.kind == kind)
    }

    /// The fragment of `kind` to write over.
    pub fn fragment_mut(&mut self, kind: u32) -> Option<&mut Fragment> {
        self.fragments.iter_mut().find(|f| f.kind == kind)
    }
}

fn pad_to_page(out: &mut Vec<u8>) {
    out.resize(align(out.len()), 0);
}

/// The magic of the header a MediaTek device tree block starts with.
const MTK_DTB_MAGIC: [u8; 4] = [0xd7, 0xb7, 0xab, 0x1e];

/// How long the FDT in `block` is: what the MediaTek header before it says,
/// or the whole block where it carries no such header. The header writes its
/// size big-endian, unlike the boot image header's own fields.
fn fdt_len(block: &[u8]) -> usize {
    if block.len() >= 8 && block[..4] == MTK_DTB_MAGIC {
        let n = u32::from_be_bytes([block[4], block[5], block[6], block[7]]) as usize;
        if n > 0 && n <= block.len() {
            return n;
        }
    }
    block.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image(with_table: bool) -> VendorBootImage {
        VendorBootImage {
            header_version: if with_table { 4 } else { 3 },
            kernel_addr: 0x8000_0000,
            ramdisk_addr: 0xa6f0_0000,
            cmdline: "bootopt=64S3,32N2,64N2 buildvariant=user".into(),
            tags_addr: 0x87c8_0000,
            name: "plc110".into(),
            dtb_addr: 0x87c8_0000,
            dtb: vec![0xd0, 0x0d, 0xfe, 0xed, 0x00, 0x08, 0x40, 0xd0],
            bootconfig: Vec::new(),
            fragments: vec![
                Fragment { name: String::new(), kind: PLATFORM, board_id: [0; BOARD_IDS], data: vec![0x02, 0x21, 0x4c, 0x18, 0, 0, 0, 0] },
                Fragment { name: "recovery".into(), kind: RECOVERY, board_id: [0; BOARD_IDS], data: vec![0x02, 0x21, 0x4c, 0x18, 1, 2, 3, 4] },
            ],
        }
    }

    #[test]
    fn what_is_written_is_read_back_whole() {
        let bytes = image(true).to_bytes().unwrap();
        assert!(VendorBootImage::is_vendor_boot(&bytes));
        let back = VendorBootImage::parse(&bytes).unwrap();
        assert_eq!(back.header_version, 4);
        assert_eq!(back.cmdline, "bootopt=64S3,32N2,64N2 buildvariant=user");
        assert_eq!(back.dtb, image(true).dtb);
        assert_eq!(back.fragments.len(), 2, "the platform's and the recovery's");
        assert_eq!(back.fragments[1].name, "recovery");
        assert_eq!(back.fragments[1].kind, RECOVERY);
        assert_eq!(back.fragments[1].data, vec![0x02, 0x21, 0x4c, 0x18, 1, 2, 3, 4]);
        assert_eq!(back.fragment(RECOVERY).unwrap().kind, RECOVERY);
    }

    #[test]
    fn a_version_three_image_reads_its_ramdisk_as_one_fragment() {
        // A version 3 header names no fragments, so both of them come back as
        // the platform's, joined, which is what the kernel unpacks anyway.
        let bytes = image(false).to_bytes().unwrap();
        let back = VendorBootImage::parse(&bytes).unwrap();
        assert_eq!(back.header_version, 3);
        assert_eq!(back.fragments.len(), 1);
        assert_eq!(back.fragments[0].kind, PLATFORM);
        assert_eq!(back.fragments[0].data.len(), 16);
        assert_eq!(back.dtb, image(false).dtb);
    }

    #[test]
    fn every_section_starts_on_a_page() {
        let bytes = image(true).to_bytes().unwrap();
        assert_eq!(bytes.len() % PAGE, 0);
        // The device tree starts on the second page at the earliest, right
        // after the fragments' page.
        assert_eq!(bytes[PAGE..PAGE + 8].to_vec(), vec![0x02, 0x21, 0x4c, 0x18, 0, 0, 0, 0]);
        assert_eq!(u32_at(&bytes, 2100).unwrap() as usize, image(true).dtb.len());
        assert_eq!(u32_at(&bytes, 2116).unwrap(), 2, "two entries");
        assert_eq!(u32_at(&bytes, 2120).unwrap() as usize, ENTRY_LEN);
    }

    #[test]
    fn a_fragment_that_runs_past_the_ramdisk_is_refused() {
        let mut bytes = image(true).to_bytes().unwrap();
        let at = align(align(PAGE + 16) + 8);
        bytes[at..at + 4].copy_from_slice(&(1u32 << 20).to_le_bytes());
        assert!(VendorBootImage::parse(&bytes).is_err());
    }

    #[test]
    fn a_mediatek_device_tree_header_counts_the_fdt_alone() {
        // A stock MediaTek vendor_boot's device tree block: a 0x40-byte header
        // saying the FDT after it is 540944 bytes, then the FDT.
        let mut img = image(true);
        img.dtb = vec![0u8; 0x40 + 540944];
        img.dtb[..4].copy_from_slice(&[0xd7, 0xb7, 0xab, 0x1e]);
        img.dtb[4..8].copy_from_slice(&540944u32.to_be_bytes());
        img.dtb[0x40..0x44].copy_from_slice(&[0xd0, 0x0d, 0xfe, 0xed]);
        let bytes = img.to_bytes().unwrap();
        assert_eq!(u32_at(&bytes, 2100).unwrap(), 540944, "the header carries the FDT's length, not the block's");
        let back = VendorBootImage::parse(&bytes).unwrap();
        assert_eq!(back.dtb.len(), 0x40 + 540944, "the whole block comes back");
        assert_eq!(back.fragment(RECOVERY).unwrap().kind, RECOVERY);
    }

    #[test]
    fn something_that_is_no_vendor_boot_image_is_refused() {
        assert!(!VendorBootImage::is_vendor_boot(b"ANDROID!"));
        assert!(VendorBootImage::parse(&[0u8; HEADER_V3]).is_err());
    }
}
