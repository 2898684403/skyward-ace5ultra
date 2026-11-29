//! The first program of an init_boot image Skyward made to hand a normal
//! boot over to its recovery.
//!
//! The phone's bootloader skips the wireless chip's memory setup when it
//! starts the recovery, so the recovery cannot bring the WLAN up there. It
//! sets the chip up when it starts a normal boot, which otherwise ends in
//! the installed system. The recovery asks for such a boot by leaving a
//! one-time flag in misc; this program, which the kernel starts before
//! either, reads the flag, clears it at once, and unpacks the recovery
//! ramdisk from the slot's vendor_boot over its own root, as the kernel
//! unpacks it when the bootloader starts the recovery. The recovery's own
//! first program takes over from there.
//!
//! Without the flag, or with anything wrong on the way to it, this program
//! unmounts what it mounted and becomes the init_boot image's original
//! first program, kept beside it as `init.next`, so the system starts as it
//! always does. Once the flag is taken, anything that stops the recovery
//! coming up restarts the phone, which the cleared flag then sends to the
//! system rather than back here.
//!
//! The storage's drivers are modules, so the flag cannot be read before
//! they are in: it loads the few the block devices need, and leaves the
//! rest to the system's or the recovery's first stage, which find them
//! already loaded.

// What reads the kernel's files serves the phone and the host tests.
#![cfg_attr(any(not(target_os = "android"), test), allow(dead_code))]
// On the phone the C library calls `main` itself: see it below.
#![cfg_attr(all(target_os = "android", not(test)), no_main)]

use anyhow::{ensure, Context, Result};
use sha2::{Digest, Sha256};

/// The device a uevent file describes: its name, the partition name it
/// carries, and its (major, minor).
fn uevent(text: &str) -> Result<(String, Option<String>, (u32, u32))> {
    let field = |key: &str| text.lines().find_map(|l| l.strip_prefix(key)).map(str::to_string);
    let number = |key: &str| -> Result<u32> { field(key).with_context(|| format!("no {key}"))?.parse().with_context(|| format!("{key} is no number")) };
    Ok((field("DEVNAME=").context("no DEVNAME=")?, field("PARTNAME="), (number("MAJOR=")?, number("MINOR=")?)))
}

/// The platform init the slot's vendor_boot brings, which the recovery
/// takes over from after the ramdisk is unpacked.
const INIT: &str = "/system/bin/init";

/// Modules kept out of the storage-only stage, including recursive loads.
/// Names are normalized in display_module, just as modprobe normalizes them.
const DISPLAY_PREFIXES: [&str; 18] = [
    "panel_", "mediatek_drm", "mtk_drm", "mtk_dsi", "mtk_dpc", "mtk_panel_ext",
    "mdp_drv", "mtk_mml", "ktz8868", "rt4831a_drv", "leds_mtk_disp", "leds_mtk_pwm",
    "pwm_mtk_disp", "drm_", "ktz8866", "mtk_vdisp", "mtk_disp_notify", "cmdq_helper_inf",
];

fn display_module(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path).trim_end_matches(".ko").replace('-', "_");
    DISPLAY_PREFIXES.iter().any(|prefix| name.starts_with(prefix))
}

fn storage_skips<'a>(names: impl IntoIterator<Item = &'a str>, mut blocked: Vec<String>) -> Vec<String> {
    blocked.extend(names.into_iter().filter(|name| display_module(name)).map(str::to_string));
    blocked
}

/// Mark this root only after the unpacked platform init has been patched.
/// The caller reaches this only after taking the flag and unpacking recovery;
/// ordinary system fallback never creates the marker.
fn prepare_recovery_init(init: &std::path::Path, marker: &std::path::Path) -> Result<()> {
    patch_force_normal_boot(init)?;
    let parent = marker.parent().context("the handoff marker has no parent directory")?;
    std::fs::create_dir_all(parent).with_context(|| format!("make {}", parent.display()))?;
    std::fs::write(marker, b"1\n").with_context(|| format!("write {}", marker.display()))
}

/// The first of the two checks for `androidboot.force_normal_boot=1` in
/// the OPD2501 platform init (header v4, Android 14): it decides whether
/// `modules.load.recovery` or `modules.load` is loaded. Its bytes, and the
/// bytes that force the recovery list.
const FORCE_MODULES_AT: usize = 0x10dbf0;
const FORCE_MODULES_OLD: [u8; 24] = [
    0x34, 0x39, 0xff, 0x97, 0xe8, 0x03, 0x00, 0x2a, 0xe0, 0x03, 0x1f, 0x2a, 0x68, 0x0b, 0x00, 0x36, 0xe9, 0xab, 0x4d, 0xa9, 0xf4, 0x03,
    0x18, 0xaa,
];
/// `mov w0, #1; b 0x10dd68`: the recovery's module list, always.
const FORCE_MODULES_NEW: [u8; 8] = [0x20, 0x00, 0x80, 0x52, 0x59, 0x00, 0x00, 0x14];
const FORCE_MODULES_PATCH_AT: usize = 0x10dc00;

/// The second check: `mkdir /first_stage_ramdisk`, bind it to itself,
/// `SwitchRoot` into it, and start the system instead of the recovery. Its
/// bytes, and the branch that skips straight to `DoFirstStageMount`.
const SWITCH_ROOT_AT: usize = 0x10e1e4;
const SWITCH_ROOT_OLD: [u8; 8] = [0xe9, 0xab, 0x4d, 0xa9, 0xe8, 0x43, 0x43, 0x39];
/// `b 0x10e60c`: past the switch root, to the first stage mount that sees
/// `/system/bin/recovery` and leaves the recovery's own init to mount.
const SWITCH_ROOT_NEW: [u8; 4] = [0x0a, 0x01, 0x00, 0x14];

/// PLC110_16.0.8.300(CN01), PLATFORM /system/bin/init from v63.img.
/// The digest identifies the complete input, not just a matching instruction.
const PLC110_INIT_LEN: usize = 3_180_152;
const PLC110_INIT_SHA256: &str = "7d850d06fe8343f22a77580cf6372b0c8402ad4007752f6211477d5fc4441856";
const PLC110_MODULES_AT: usize = 0x10f248;
const PLC110_MODULES_OLD: [u8; 24] = [
    0x1f, 0x20, 0x03, 0xd5, 0x40, 0x7e, 0x87, 0x30, 0xe1, 0x03, 0x1f, 0x2a,
    0x7f, 0x7c, 0x07, 0x94, 0x60, 0x00, 0x00, 0x34, 0xff, 0x4f, 0x00, 0xb9,
];
/// mov w8, #1; str w8, [sp, #0x4c]; b 0x10f38c.
/// Enum 1 selects modules.load.recovery in the helper at 0x111a20.
const PLC110_MODULES_NEW: [u8; 12] = [
    0x28, 0x00, 0x80, 0x52, 0xe8, 0x4f, 0x00, 0xb9, 0x4f, 0x00, 0x00, 0x14,
];
const PLC110_SWITCH_AT: usize = 0x1101c4;
const PLC110_SWITCH_OLD: [u8; 24] = [
    0xe8, 0x63, 0x43, 0x39, 0xe9, 0x2b, 0x4e, 0xa9, 0x0b, 0xfd, 0x41, 0xd3,
    0x1f, 0x01, 0x00, 0x72, 0x68, 0x01, 0x89, 0x9a, 0xe9, 0x23, 0x40, 0xf9,
];
/// b 0x11064c: skip the normal-boot switch-root block.
const PLC110_SWITCH_NEW: [u8; 4] = [0x22, 0x01, 0x00, 0x14];

fn patch_plc110_init(raw: &mut [u8]) -> Result<()> {
    ensure!(raw.len() == PLC110_INIT_LEN, "the PLC110 init has a different length");
    ensure!(format!("{:x}", Sha256::digest(&*raw)) == PLC110_INIT_SHA256, "the PLC110 init digest is not the verified firmware's digest");
    ensure!(raw[PLC110_MODULES_AT..PLC110_MODULES_AT + PLC110_MODULES_OLD.len()] == PLC110_MODULES_OLD, "the PLC110 module-selection instructions differ");
    ensure!(raw[PLC110_SWITCH_AT..PLC110_SWITCH_AT + PLC110_SWITCH_OLD.len()] == PLC110_SWITCH_OLD, "the PLC110 switch-root instructions differ");
    // Finish every check before changing either site.
    raw[PLC110_MODULES_AT..PLC110_MODULES_AT + PLC110_MODULES_NEW.len()].copy_from_slice(&PLC110_MODULES_NEW);
    raw[PLC110_SWITCH_AT..PLC110_SWITCH_AT + PLC110_SWITCH_NEW.len()].copy_from_slice(&PLC110_SWITCH_NEW);
    Ok(())
}

/// Make the unpacked platform init run the recovery's module list and stay
/// in the recovery's root, rather than follow `androidboot.force_normal_boot`
/// into the system. The bytes are checked first: an init this does not know
/// is left alone, and the caller restarts into the system the flag already
/// cleared.
fn patch_force_normal_boot(path: &std::path::Path) -> Result<()> {
    let mut raw = std::fs::read(path).with_context(|| format!("read {}", path.display()))?;
    patch_init_bytes(&mut raw).with_context(|| format!("patch {}", path.display()))?;
    std::fs::write(path, &raw).with_context(|| format!("write {}", path.display()))
}

fn patch_init_bytes(raw: &mut [u8]) -> Result<()> {
    if raw.len() == PLC110_INIT_LEN {
        return patch_plc110_init(raw);
    }
    let read = |at: usize, len: usize| raw.get(at..at + len).context("the init is shorter than the check's bytes");
    ensure!(
        read(FORCE_MODULES_AT, FORCE_MODULES_OLD.len())? == FORCE_MODULES_OLD,
        "the init does not hold the expected force_normal_boot module check"
    );
    ensure!(
        read(SWITCH_ROOT_AT, SWITCH_ROOT_OLD.len())? == SWITCH_ROOT_OLD,
        "the init does not hold the expected force_normal_boot switch-root check"
    );
    raw[FORCE_MODULES_PATCH_AT..FORCE_MODULES_PATCH_AT + FORCE_MODULES_NEW.len()].copy_from_slice(&FORCE_MODULES_NEW);
    raw[SWITCH_ROOT_AT..SWITCH_ROOT_AT + SWITCH_ROOT_NEW.len()].copy_from_slice(&SWITCH_ROOT_NEW);
    Ok(())
}

/// The program as the C library starts it, with none of Rust's own start
/// before it: that asks the C library where the main thread's stack is,
/// which bionic reads from /proc, and nothing has mounted /proc yet when
/// the kernel starts the first program.
#[cfg(all(target_os = "android", not(test)))]
#[unsafe(no_mangle)]
unsafe extern "C" fn main(_argc: libc::c_int, _argv: *const *const libc::c_char) -> libc::c_int {
    sys::init()
}

#[cfg(not(target_os = "android"))]
fn main() {
    eprintln!("handoff-init runs only on the phone, as the first program of its init_boot image");
    std::process::exit(1);
}

#[cfg(target_os = "android")]
mod sys {
    use super::{prepare_recovery_init, storage_skips, uevent, INIT};
    use anyhow::{Context, Result};
    use skyward_bootimg::{BootImage, Ramdisk, VendorBootImage};
    use skyward_modules::modprobe::{self, Modprobe};
    use skyward_sys::handoff;
    use std::collections::BTreeSet;
    use std::ffi::CString;
    use std::fs::{self, File, OpenOptions};
    use std::io::Write;
    use std::os::unix::io::{AsRawFd, FromRawFd};
    use std::path::{Path, PathBuf};
    use std::sync::OnceLock;
    use std::time::{Duration, Instant};

    /// The ring the kernel log keeps, where the start says what it does.
    const KMSG: &str = "/dev/kmsg";
    /// The misc partition's node, and where the bootloader's own names for
    /// the partitions are made.
    const MISC_NODE: &str = "/dev/block/misc";
    const BY_NAME: &str = "/dev/block/by-name";
    /// The kernel modules the block devices take, in the order Android's
    /// first stage loads them. The storage's device-tree dependencies
    /// (clocks, PMIC regulators, pinctrl, SPMI) are not symbol dependencies,
    /// so the list is walked in order until the misc partition shows.
    const MODULES: &str = "/lib/modules";
    /// The modules ReSukiSU hides from the kernel, which must stay out of it
    /// before its init has a say.
    const KSU_BLOCK: &str = "/ksu_block_modules";
    /// How long the storage gets to show its partitions once its drivers
    /// are in, and how long the slot's vendor_boot gets to show after that.
    const STORAGE_WAIT: Duration = Duration::from_secs(8);
    const PARTITION_WAIT: Duration = Duration::from_secs(5);
    /// The restart that gives up on a handoff and takes the system, which
    /// the flag already cleared sends there.
    const RESTART_WAIT: Duration = Duration::from_secs(5);

    /// The kernel log, by the /dev it was mounted on, which stays open when
    /// /dev is unmounted.
    static DEV: OnceLock<File> = OnceLock::new();

    fn c(path: &str) -> CString {
        CString::new(path).expect("no NUL in a path written here")
    }

    fn check(rc: libc::c_int, what: impl FnOnce() -> String) -> Result<()> {
        if rc != 0 {
            return Err(std::io::Error::last_os_error()).with_context(what);
        }
        Ok(())
    }

    fn mount(source: &str, target: &str, kind: Option<&str>, flags: libc::c_ulong, data: Option<&str>) -> Result<()> {
        let kind = kind.map(c);
        let data = data.map(c);
        let rc = unsafe {
            libc::mount(
                c(source).as_ptr(),
                c(target).as_ptr(),
                kind.as_ref().map_or(std::ptr::null(), |k| k.as_ptr()),
                flags,
                data.as_ref().map_or(std::ptr::null(), |d| d.as_ptr() as *const libc::c_void),
            )
        };
        check(rc, || format!("mount {source} on {target}"))
    }

    /// Unmount what is mounted on `target`, if anything is; the caller
    /// leaves the target there for the program that takes over.
    fn unmount(target: &str) -> Result<()> {
        if unsafe { libc::umount2(c(target).as_ptr(), 0) } != 0 {
            let e = std::io::Error::last_os_error();
            if e.raw_os_error() == Some(libc::EINVAL) {
                return Ok(());
            }
            if unsafe { libc::umount2(c(target).as_ptr(), libc::MNT_DETACH) } != 0 {
                let e = std::io::Error::last_os_error();
                if e.raw_os_error() != Some(libc::EINVAL) {
                    return Err(e).with_context(|| format!("unmount {target}"));
                }
            }
        }
        Ok(())
    }

    fn node(path: &str, kind: libc::mode_t, mode: libc::mode_t, dev: (u32, u32)) -> Result<()> {
        if Path::new(path).exists() {
            return Ok(());
        }
        if unsafe { libc::mknod(c(path).as_ptr(), kind | mode, libc::makedev(dev.0, dev.1)) } != 0 {
            let e = std::io::Error::last_os_error();
            if e.raw_os_error() == Some(libc::EEXIST) {
                return Ok(());
            }
            return Err(e).with_context(|| format!("make {path}"));
        }
        Ok(())
    }

    /// A line in the kernel log, from when the start has its /dev. Each
    /// line opens the log afresh: the kernel lets one opening write only so
    /// many lines in a while, and drops the rest.
    fn log(line: &str) {
        let Some(dev) = DEV.get() else {
            return;
        };
        let fd = unsafe { libc::openat(dev.as_raw_fd(), c("kmsg").as_ptr(), libc::O_WRONLY | libc::O_CLOEXEC) };
        if fd < 0 {
            return;
        }
        let kmsg = unsafe { File::from_raw_fd(fd) };
        let _ = (&kmsg).write_all(format!("<3>skyward handoff: {line}\n").as_bytes());
    }

    /// The kernel's own filesystems, and the nodes the rest needs, in a
    /// /dev of its own: the kernel the phone starts with has no devtmpfs
    /// to make them.
    fn basics() -> Result<()> {
        for dir in ["/proc", "/sys", "/dev"] {
            if !Path::new(dir).exists() {
                fs::create_dir(dir).with_context(|| format!("make {dir}"))?;
            }
        }
        mount("proc", "/proc", Some("proc"), 0, None)?;
        mount("sysfs", "/sys", Some("sysfs"), 0, None)?;
        mount("tmpfs", "/dev", Some("tmpfs"), libc::MS_NOSUID, Some("mode=0755"))?;
        fs::create_dir_all(BY_NAME).with_context(|| format!("make {BY_NAME}"))?;
        node("/dev/console", libc::S_IFCHR, 0o600, (5, 1))?;
        node("/dev/null", libc::S_IFCHR, 0o666, (1, 3))?;
        node(KMSG, libc::S_IFCHR, 0o644, (1, 11))?;
        // After the streams, so that it takes none of their places.
        streams()?;
        DEV.set(File::open("/dev").context("open /dev")?).expect("the start mounts /dev once");
        Ok(())
    }

    /// The standard streams, which the kernel gives the first program only
    /// where the ramdisk has a console: nothing to read, and what is
    /// written goes to the kernel's log. Otherwise the files opened next
    /// would take their places.
    fn streams() -> Result<()> {
        use std::os::unix::io::IntoRawFd;
        let null = OpenOptions::new().read(true).write(true).open("/dev/null").context("open /dev/null")?.into_raw_fd();
        let kmsg = OpenOptions::new().write(true).open(KMSG).context("open /dev/kmsg")?.into_raw_fd();
        for (fd, to) in [(null, 0), (kmsg, 1), (kmsg, 2)] {
            if fd != to && unsafe { libc::dup2(fd, to) } == -1 {
                return Err(std::io::Error::last_os_error()).with_context(|| format!("make fd {to} a standard stream"));
            }
        }
        for fd in [null, kmsg] {
            if fd > 2 {
                unsafe { libc::close(fd) };
            }
        }
        Ok(())
    }

    /// Wait up to `within` for the partition named `name` to show, and make
    /// its node at `at`.
    fn partition(name: &str, at: &str, within: Duration) -> Result<()> {
        let start = Instant::now();
        loop {
            for entry in fs::read_dir("/sys/class/block").context("read /sys/class/block")? {
                let path = entry?.path().join("uevent");
                let Ok(text) = fs::read_to_string(&path) else { continue };
                let Ok((_, partname, dev)) = uevent(&text) else { continue };
                if partname.as_deref() == Some(name) {
                    node(at, libc::S_IFBLK, 0o600, dev)?;
                    return Ok(());
                }
            }
            if start.elapsed() > within {
                anyhow::bail!("no partition {name} showed within {within:?}");
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Wait up to `within` for the first available partition matching
    /// `names` (in the order given), make its node under [`BY_NAME`], and
    /// return the matched partition name and the node's path.
    fn partition_any(names: &[String], within: Duration) -> Result<(String, PathBuf)> {
        let start = Instant::now();
        loop {
            let mut found = Vec::new();
            for entry in fs::read_dir("/sys/class/block").context("read /sys/class/block")? {
                let path = entry?.path().join("uevent");
                let Ok(text) = fs::read_to_string(&path) else { continue };
                let Ok((_, partname, dev)) = uevent(&text) else { continue };
                if let Some(partname) = partname
                    && names.iter().any(|n| n == &partname)
                {
                    found.push((partname, dev));
                }
            }
            for name in names {
                if let Some((_, dev)) = found.iter().find(|(n, _)| n == name) {
                    let at = Path::new(BY_NAME).join(name);
                    let at_text = at.to_string_lossy().into_owned();
                    node(&at_text, libc::S_IFBLK, 0o600, *dev)?;
                    return Ok((name.clone(), at));
                }
            }
            if start.elapsed() > within {
                anyhow::bail!("no partition {} showed within {within:?}", names.join(" or "));
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// The modules ReSukiSU hides, as its block list names them.
    fn ksu_skips() -> Vec<String> {
        match fs::read_to_string(KSU_BLOCK) {
            Ok(text) => text.split(',').map(str::trim).filter(|n| !n.is_empty()).map(str::to_string).collect(),
            Err(_) => Vec::new(),
        }
    }

    /// Load the platform modules the block devices need, in the order the
    /// first stage would, until the misc partition shows. The storage's
    /// device-tree dependencies (clocks, PMIC regulators, pinctrl, SPMI) are
    /// not symbol dependencies, so the two storage modules alone would wait
    /// at -EPROBE_DEFER forever. Display modules are left out for speed, and
    /// the rest are left to the first stage that takes over.
    fn storage() -> Result<()> {
        if partition("misc", MISC_NODE, Duration::from_millis(150)).is_ok() {
            return Ok(());
        }
        let cmdline = String::from_utf8_lossy(&fs::read("/proc/cmdline").context("read /proc/cmdline")?).into_owned();
        let m = Modprobe::new(&[MODULES.to_string()], "modules.load", &cmdline).context("read the first stage's modules")?;
        let skip = storage_skips(m.names(), ksu_skips());
        let mut m = m.skipping(&skip);
        let skip: BTreeSet<String> = skip.iter().filter_map(|name| modprobe::canonical(name)).collect();
        let list = match fs::read_to_string(Path::new(MODULES).join("modules.load")) {
            Ok(list) => list,
            Err(e) => {
                log(&format!("read modules.load: {e}"));
                return partition("misc", MISC_NODE, STORAGE_WAIT);
            }
        };
        let mut loaded = 0usize;
        for line in list.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
            let name = modprobe::canonical(line).unwrap_or_default();
            if skip.contains(&name) {
                continue;
            }
            // Check before each load as well: misc may appear while the
            // previous module's asynchronous probe finishes.
            if partition("misc", MISC_NODE, Duration::ZERO).is_ok() {
                log(&format!("the storage came up after {loaded} modules"));
                return Ok(());
            }
            log(&format!("loading storage candidate {line}"));
            match m.load(line) {
                Ok(()) => loaded += 1,
                Err(e) => log(&format!("{line} was not loaded: {e:#}")),
            }
            // The partition shows as soon as the storage controller and its
            // regulator chain are up; the rest need not wait.
            if partition("misc", MISC_NODE, Duration::ZERO).is_ok() {
                log(&format!("the storage came up after {loaded} modules"));
                return Ok(());
            }
        }
        log(&format!("{loaded} modules loaded, and the misc partition still did not show"));
        partition("misc", MISC_NODE, STORAGE_WAIT)
    }

    /// Take down what this program mounted, for the first program that
    /// takes over to mount it as it does.
    fn take_down() {
        for dir in ["/dev", "/sys", "/proc"] {
            if let Err(e) = unmount(dir) {
                log(&format!("{e:#}"));
            }
        }
    }

    /// Become `program`, with no arguments past its name, as the kernel
    /// starts the first program. Only a failure comes back, as the error.
    fn exec(program: &str) -> anyhow::Error {
        // The kernel starts the first program as `/init`; the handoff and
        // what it hands over keep that name, whatever their file is.
        let name = c("/init");
        let path = c(program);
        let argv = [name.as_ptr(), std::ptr::null()];
        unsafe { libc::execv(path.as_ptr(), argv.as_ptr()) };
        Err::<std::convert::Infallible, _>(std::io::Error::last_os_error()).with_context(|| format!("start {program}")).unwrap_err()
    }

    /// Restart into the system, which the cleared flag sends there rather
    /// than back here.
    fn restart() -> ! {
        log("restarting into the system");
        unsafe { libc::sync() };
        unsafe {
            libc::syscall(
                libc::SYS_reboot,
                libc::LINUX_REBOOT_MAGIC1,
                libc::LINUX_REBOOT_MAGIC2,
                libc::LINUX_REBOOT_CMD_RESTART,
                0 as libc::c_long,
            );
        }
        std::thread::sleep(RESTART_WAIT);
        log("the restart did not finish, so the phone restarts at once");
        if let Err(e) = fs::write("/proc/sysrq-trigger", "b") {
            log(&format!("restart at once: {e}"));
        }
        stay()
    }

    /// The first program must not end; the kernel would stop.
    fn stay() -> ! {
        loop {
            std::thread::sleep(Duration::from_secs(3600));
        }
    }

    /// Become the init_boot image's original first program, the system's
    /// start going on as it would without this program in front of it.
    fn system() -> ! {
        take_down();
        log("no handoff, so the system starts");
        let e = exec("/init.next");
        log(&format!("{e:#}"));
        let e = exec("/init.real");
        log(&format!("{e:#}"));
        restart()
    }

    /// Read the recovery ramdisk out of the slot's vendor_boot, whole, so
    /// that nothing is left to fail after the root is changed.
    fn recovery_ramdisk() -> Result<Ramdisk> {
        let suffix = skyward_block::slot_suffix()?.unwrap_or_default();
        let names = vec![format!("vendor_boot{suffix}"), format!("recovery{suffix}")];
        let (name, at) = partition_any(&names, PARTITION_WAIT)?;
        log(&format!("reading the recovery ramdisk from {name}"));
        let raw = fs::read(&at).with_context(|| format!("read {}", at.display()))?;
        let compressed = if VendorBootImage::is_vendor_boot(&raw) {
            let image = VendorBootImage::parse(&raw).with_context(|| format!("read the image in {name}"))?;
            // This tree's skyward-bootimg keeps the fragments as fields of the
            // image instead of a recovery_ramdisk() helper.
            image
                .fragments
                .iter()
                .find(|f| f.kind == skyward_bootimg::vendor::RECOVERY)
                .with_context(|| format!("no recovery ramdisk fragment in {name}"))?
                .data
                .clone()
        } else {
            BootImage::parse(&raw).with_context(|| format!("read the image in {name}"))?.ramdisk
        };
        Ramdisk::decode(&compressed).with_context(|| format!("read the ramdisk in {name}"))
    }

    /// Bring the recovery up in this program's place: unpack its ramdisk
    /// over the root, and start its first program there.
    fn recovery(ramdisk: &Ramdisk) -> Result<std::convert::Infallible> {
        take_down();
        ramdisk.unpack(Path::new("/")).context("unpack the recovery ramdisk over the root")?;
        prepare_recovery_init(Path::new(INIT), Path::new(handoff::BOOT_MARKER)).context("prepare the platform init and mark this recovery handoff")?;
        log("the recovery ramdisk is unpacked and the platform init kept in this root, and its first program takes over");
        Err(exec("/init"))
    }

    /// The start: mount what reads the flag, take it, and either bring the
    /// recovery up or hand the boot to the system.
    pub fn init() -> libc::c_int {
        if let Err(e) = basics() {
            // Without /dev there is no way to say why, and the system's
            // own first stage may still come up.
            eprintln!("skyward handoff: {e:#}");
            system();
        }
        log("starting handoff init; probing storage before reading the flag");
        if let Err(e) = storage() {
            log(&format!("{e:#}"));
            system();
        }
        match handoff::take(Path::new(MISC_NODE)) {
            Ok(false) => system(),
            Ok(true) => log("the WLAN handoff flag is taken and cleared"),
            Err(e) => {
                log(&format!("the handoff flag was not read: {e:#}"));
                system();
            }
        }
        let ramdisk = match recovery_ramdisk() {
            Ok(rd) => rd,
            Err(e) => {
                // The flag is cleared, so a restart would come back to the
                // system; there is nothing to recover here.
                log(&format!("the recovery ramdisk was not read: {e:#}"));
                system();
            }
        };
        match recovery(&ramdisk) {
            Ok(never) => match never {},
            Err(e) => {
                log(&format!("the recovery did not come up: {e:#}"));
                restart()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_exclusions_cover_plc110_backlight_and_normalize_names() {
        for name in [
            "leds-mtk-disp.ko", "/lib/modules/leds-mtk-pwm.ko", "pwm_mtk_disp",
            "mediatek-drm.ko", "mtk_vdisp_v2.ko", "panel-alpha-jdi.ko",
        ] {
            assert!(display_module(name), "{name} must not load while looking for storage");
        }
        for name in ["phy-mtk-ufs.ko", "ufs-mediatek-mod-ise.ko", "spmi-mtk-pmif.ko", "mt6373-regulator.ko"] {
            assert!(!display_module(name), "{name} must remain available to storage");
        }
    }

    #[test]
    fn an_unknown_plc110_sized_init_is_left_unchanged() {
        let mut raw = vec![0u8; PLC110_INIT_LEN];
        raw[PLC110_MODULES_AT..PLC110_MODULES_AT + PLC110_MODULES_OLD.len()].copy_from_slice(&PLC110_MODULES_OLD);
        raw[PLC110_SWITCH_AT..PLC110_SWITCH_AT + PLC110_SWITCH_OLD.len()].copy_from_slice(&PLC110_SWITCH_OLD);
        let original = raw.clone();
        assert!(patch_init_bytes(&mut raw).is_err(), "matching instructions alone must not identify the firmware");
        assert_eq!(raw, original, "a failed check must not leave either patch applied");
    }

    #[test]
    #[ignore = "requires SKYWARD_PLC110_INIT_FIXTURE from the verified platform ramdisk"]
    fn the_actual_plc110_init_accepts_only_the_two_reviewed_patches() {
        let path = std::env::var_os("SKYWARD_PLC110_INIT_FIXTURE").expect("set the PLC110 init fixture path");
        let original = std::fs::read(path).unwrap();
        let mut raw = original.clone();
        patch_init_bytes(&mut raw).unwrap();
        assert_eq!(&raw[PLC110_MODULES_AT..PLC110_MODULES_AT + PLC110_MODULES_NEW.len()], &PLC110_MODULES_NEW);
        assert_eq!(&raw[PLC110_SWITCH_AT..PLC110_SWITCH_AT + PLC110_SWITCH_NEW.len()], &PLC110_SWITCH_NEW);
        for (i, (old, new)) in original.iter().zip(&raw).enumerate() {
            if old != new {
                assert!((PLC110_MODULES_AT..PLC110_MODULES_AT + 12).contains(&i)
                    || (PLC110_SWITCH_AT..PLC110_SWITCH_AT + 4).contains(&i), "unrelated byte changed at {i:#x}");
            }
        }
        let branch_target = |at: usize| {
            let ins = u32::from_le_bytes(raw[at..at + 4].try_into().unwrap());
            assert_eq!(ins & 0xfc00_0000, 0x1400_0000);
            at + ((ins & 0x03ff_ffff) as usize) * 4
        };
        assert_eq!(branch_target(PLC110_MODULES_AT + 8), 0x10f38c);
        assert_eq!(branch_target(PLC110_SWITCH_AT), 0x11064c);
        // Give the offline disassembler the actual Rust patcher's output.
        if let Some(output) = std::env::var_os("SKYWARD_PLC110_PATCHED_FIXTURE") {
            std::fs::write(output, &raw).unwrap();
        }
        let mut damaged = original;
        damaged[0x100] ^= 1;
        let before = damaged.clone();
        assert!(patch_init_bytes(&mut damaged).is_err());
        assert_eq!(damaged, before);
    }


    struct Root(std::path::PathBuf);

    impl Root {
        fn new() -> Self {
            static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            loop {
                let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let path = std::env::temp_dir().join(format!("skyward-handoff-init-{}-{id}", std::process::id()));
                match std::fs::create_dir(&path) {
                    Ok(()) => return Self(path),
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                    Err(e) => panic!("make {}: {e}", path.display()),
                }
            }
        }
    }

    impl Drop for Root {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn known_init() -> Vec<u8> {
        let len = (FORCE_MODULES_AT + FORCE_MODULES_OLD.len()).max(SWITCH_ROOT_AT + SWITCH_ROOT_OLD.len());
        let mut raw = vec![0u8; len];
        raw[FORCE_MODULES_AT..FORCE_MODULES_AT + FORCE_MODULES_OLD.len()].copy_from_slice(&FORCE_MODULES_OLD);
        raw[SWITCH_ROOT_AT..SWITCH_ROOT_AT + SWITCH_ROOT_OLD.len()].copy_from_slice(&SWITCH_ROOT_OLD);
        raw
    }

    #[test]
    fn storage_skips_expand_real_display_names_and_keep_ksu_blocks() {
        let names = ["ufs_mtk", "panel_alpha", "mediatek_drm", "mtk_dsi", "leds_mtk_disp", "leds_mtk_disp_helper", "pinctrl_mtk", "regulator_mtk", "mtk_mml_sys"];
        let skip = storage_skips(names, vec!["/lib/modules/ksu-hidden.ko".to_string()]);
        assert_eq!(skip, ["/lib/modules/ksu-hidden.ko", "panel_alpha", "mediatek_drm", "mtk_dsi", "leds_mtk_disp", "leds_mtk_disp_helper", "mtk_mml_sys"]);
        assert!(!skip.iter().any(|name| name == "panel_"), "Modprobe receives exact names, never prefix placeholders");
    }

    #[test]
    fn the_marker_is_written_after_the_platform_init_is_patched() {
        let root = Root::new();
        let init = root.0.join("init");
        let marker = root.0.join("skyward/handoff-wlan");
        let mut expected = known_init();
        std::fs::write(&init, &expected).unwrap();
        patch_init_bytes(&mut expected).unwrap();
        prepare_recovery_init(&init, &marker).unwrap();
        assert_eq!(std::fs::read(&init).unwrap(), expected);
        assert_eq!(std::fs::read(&marker).unwrap(), b"1\n");
    }

    #[test]
    fn a_patch_failure_does_not_create_a_handoff_marker() {
        let root = Root::new();
        let init = root.0.join("init");
        let marker = root.0.join("skyward/handoff-wlan");
        let mut raw = known_init();
        raw[SWITCH_ROOT_AT] ^= 1;
        std::fs::write(&init, &raw).unwrap();
        assert!(prepare_recovery_init(&init, &marker).is_err());
        assert!(!marker.parent().unwrap().exists());
        assert_eq!(std::fs::read(&init).unwrap(), raw, "validation precedes any write to init");
    }

    #[test]
    fn a_marker_write_failure_stops_recovery_preparation() {
        let root = Root::new();
        let init = root.0.join("init");
        let parent = root.0.join("skyward");
        std::fs::write(&init, known_init()).unwrap();
        std::fs::write(&parent, b"not a directory").unwrap();
        assert!(prepare_recovery_init(&init, &parent.join("handoff-wlan")).is_err());
        assert_eq!(std::fs::read(&parent).unwrap(), b"not a directory");
    }

    #[test]
    fn the_force_normal_boot_checks_are_patched() {
        let mut raw = vec![0u8; 0x10e1f0];
        raw[super::FORCE_MODULES_AT..super::FORCE_MODULES_AT + super::FORCE_MODULES_OLD.len()].copy_from_slice(&super::FORCE_MODULES_OLD);
        raw[super::SWITCH_ROOT_AT..super::SWITCH_ROOT_AT + super::SWITCH_ROOT_OLD.len()].copy_from_slice(&super::SWITCH_ROOT_OLD);
        super::patch_init_bytes(&mut raw).unwrap();
        assert_eq!(&raw[super::FORCE_MODULES_PATCH_AT..super::FORCE_MODULES_PATCH_AT + super::FORCE_MODULES_NEW.len()], &super::FORCE_MODULES_NEW);
        assert_eq!(&raw[super::SWITCH_ROOT_AT..super::SWITCH_ROOT_AT + super::SWITCH_ROOT_NEW.len()], &super::SWITCH_ROOT_NEW);
        assert_eq!(&raw[super::SWITCH_ROOT_AT + super::SWITCH_ROOT_NEW.len()..super::SWITCH_ROOT_AT + super::SWITCH_ROOT_OLD.len()], &super::SWITCH_ROOT_OLD[super::SWITCH_ROOT_NEW.len()..]);
    }

    #[test]
    fn an_init_with_different_bytes_is_left_alone() {
        let mut raw = vec![0u8; 0x10e1f0];
        assert!(super::patch_init_bytes(&mut raw).is_err());
    }

    #[test]
    fn a_partitions_uevent_names_it_and_its_numbers() {
        let text = "MAJOR=259\nMINOR=14\nDEVNAME=sda30\nDEVTYPE=partition\nDISKSEQ=33\nPARTN=30\nPARTNAME=misc\n";
        assert_eq!(uevent(text).unwrap(), ("sda30".into(), Some("misc".into()), (259, 14)));
        assert_eq!(uevent("MAJOR=8\nMINOR=0\nDEVNAME=sda\nDEVTYPE=disk\n").unwrap().1, None, "a whole disk has no partition name");
        assert!(uevent("DEVNAME=sda\n").is_err());
    }
}