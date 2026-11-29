//! WLAN's normal-boot prerequisite and the explicit, one-time reboot request.

use anyhow::{Context, Result};
use skyward_config::Wlan;
use skyward_sys::{bcb, handoff};
use std::fs;
use std::path::Path;

/// The bootloader must have reserved memory and supplied a usable EMI address.
/// An older configuration has no such prerequisite.
pub fn hardware_ready(cfg: &Wlan) -> bool {
    let Some(node) = cfg.ready_dt_node.as_deref() else { return true };
    // Older configurations name an EMI node. A direct property path also
    // supports chips whose usable address has a different property name.
    let emi = Path::new(cfg.ready_dt_emi.as_deref().unwrap_or(node));
    let property = if emi.is_dir() { emi.join("emi-addr") } else { emi.to_path_buf() };
    Path::new(node).join("memory-region").exists()
        && fs::read(property).is_ok_and(|bytes| bytes.iter().any(|&b| b != 0))
}

/// Only the explicit WLAN confirmation calls this. The supplied action must
/// request Power::System: booting Recovery would skip the required DT setup.
/// Both the flag and BCB are synced by their writers before power is requested.
pub fn handoff_reboot(misc: &Path, normal_boot: impl FnOnce() -> Result<()>) -> Result<()> {
    let requested = (|| {
        handoff::clear(misc).context("clear an earlier WLAN handoff request")?;
        handoff::write(misc).context("write and sync the WLAN handoff request")?;
        bcb::clear(misc).context("clear the bootloader recovery request")?;
        normal_boot().context("request a normal boot for WLAN")
    })();
    if let Err(e) = requested {
        return match handoff::clear(misc) {
            Ok(()) => Err(e),
            Err(rollback) => Err(e.context(format!("WLAN handoff rollback also failed: {rollback:#}"))),
        };
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use skyward_config::DeviceConfig;

    fn config() -> Wlan {
        DeviceConfig::parse(include_str!("../../../devices/plc110.toml")).unwrap().wlan.unwrap()
    }

    #[test]
    fn readiness_requires_memory_and_readable_nonzero_emi() {
        let dir = tempfile::tempdir().unwrap();
        let mut cfg = config();
        cfg.ready_dt_node = Some(dir.path().to_string_lossy().into_owned());
        cfg.ready_dt_emi = None;
        assert!(!hardware_ready(&cfg));
        fs::write(dir.path().join("memory-region"), [0, 0, 0, 1]).unwrap();
        assert!(!hardware_ready(&cfg));
        fs::write(dir.path().join("emi-addr"), []).unwrap();
        assert!(!hardware_ready(&cfg));
        fs::write(dir.path().join("emi-addr"), [0; 4]).unwrap();
        assert!(!hardware_ready(&cfg));
        fs::write(dir.path().join("emi-addr"), [0, 0, 1, 0]).unwrap();
        assert!(hardware_ready(&cfg));
        fs::remove_file(dir.path().join("emi-addr")).unwrap();
        fs::create_dir(dir.path().join("emi-addr")).unwrap();
        assert!(!hardware_ready(&cfg), "a failed read is not readiness");
    }

    #[test]
    fn emi_can_live_in_another_node_but_memory_is_required_in_the_first() {
        let dir = tempfile::tempdir().unwrap();
        let node = dir.path().join("wifi");
        let emi = dir.path().join("emi");
        fs::create_dir(&node).unwrap();
        fs::create_dir(&emi).unwrap();
        fs::write(emi.join("emi-addr"), [1, 0, 0, 0]).unwrap();
        let mut cfg = config();
        cfg.ready_dt_node = Some(node.to_string_lossy().into_owned());
        cfg.ready_dt_emi = Some(emi.to_string_lossy().into_owned());
        assert!(!hardware_ready(&cfg));
        fs::write(node.join("memory-region"), [0; 4]).unwrap();
        assert!(hardware_ready(&cfg));
        cfg.ready_dt_node = None;
        cfg.ready_dt_emi = Some("/missing".into());
        assert!(hardware_ready(&cfg), "an unconfigured prerequisite preserves the old behavior");
    }

    #[test]
    fn a_direct_emi_property_accepts_only_readable_nonzero_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let property = dir.path().join("conninfra-emi-addr");
        let mut cfg = config();
        cfg.ready_dt_node = Some(dir.path().to_string_lossy().into_owned());
        cfg.ready_dt_emi = Some(property.to_string_lossy().into_owned());
        fs::write(dir.path().join("memory-region"), [0, 0, 6, 0x4e]).unwrap();
        fs::write(dir.path().join("emi-addr"), [0; 4]).unwrap();
        assert!(!hardware_ready(&cfg), "missing direct property");
        fs::write(&property, []).unwrap();
        assert!(!hardware_ready(&cfg), "empty direct property");
        fs::write(&property, [0; 8]).unwrap();
        assert!(!hardware_ready(&cfg), "all-zero direct property");
        fs::write(&property, [0, 0, 0, 0, 0xed, 0, 0, 0]).unwrap();
        assert!(hardware_ready(&cfg), "PLC110's normal-boot property; emi-addr stays zero");
        fs::remove_file(dir.path().join("memory-region")).unwrap();
        assert!(!hardware_ready(&cfg), "the memory reservation is still required");
    }

    fn misc() -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("misc");
        fs::write(&path, vec![0; 128 * 1024]).unwrap();
        bcb::write(&path, &bcb::Bcb { command: "boot-recovery".into(), args: vec!["--wipe_data".into()] }).unwrap();
        (dir, path)
    }

    #[test]
    fn confirmation_syncs_the_flag_and_clears_bcb_before_normal_boot() {
        let (_dir, path) = misc();
        handoff::write(&path).unwrap();
        handoff_reboot(&path, || {
            assert!(handoff::standing(&path)?.flag.is_some());
            assert!(bcb::read(&path)?.command.is_empty());
            assert!(bcb::read(&path)?.args.is_empty());
            Ok(())
        }).unwrap();
    }

    #[test]
    fn a_failed_power_request_rolls_back_and_preserves_the_error() {
        let (_dir, path) = misc();
        let result = handoff_reboot(&path, || anyhow::bail!("power refused"));
        assert!(format!("{:#}", result.unwrap_err()).contains("power refused"));
        assert!(handoff::standing(&path).unwrap().flag.is_none());
    }

    #[test]
    fn a_flag_write_failure_does_not_request_power_or_clear_bcb() {
        let (_dir, path) = misc();
        let mut bytes = fs::read(&path).unwrap();
        bytes[4096..4096 + handoff::LEN].fill(0x55);
        bytes[65536..65536 + handoff::LEN].fill(0x55);
        fs::write(&path, &bytes).unwrap();
        assert!(handoff_reboot(&path, || panic!("must not reboot")).is_err());
        assert_eq!(fs::read(&path).unwrap(), bytes);
    }
}
