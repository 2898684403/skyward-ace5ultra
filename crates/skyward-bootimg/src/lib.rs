//! Android boot images with header version 3 or 4, and the newc archives
//! their ramdisks are: read, changed and written again, by the image packer
//! on a computer and by the recovery on the phone. A phone without a
//! recovery partition keeps its recovery ramdisk in a vendor_boot image
//! instead, among the fragments its table names.

mod image;
mod ramdisk;
pub mod vendor;

pub use image::BootImage;
pub use ramdisk::{lz4_legacy, Entry, Ramdisk};
pub use vendor::VendorBootImage;
