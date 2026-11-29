//! The WiFi bring-up probe: one program that walks the whole sequence the
//! phone's own system uses to bring its WiFi chip up, saying every step it
//! takes to the kernel log, so that a run is read back with nothing but
//! `adb shell dmesg` and a try costs no repackaging at all.
//!
//! init runs it as root when adb says `setprop ctl.start wifi_probe` (the
//! service in the ramdisk is disabled and oneshot). A newer build pushed to
//! /dev/tmp/wifi-probe is run instead of the one the ramdisk keeps, which
//! is read-only: the probe opens /dev/tmp to every user for exactly that.

use anyhow::{anyhow, bail, ensure, Context, Result};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command as Process, ExitCode, Stdio};
use std::thread;
use std::time::{Duration, Instant};
use std::fs;

/// The probe the ramdisk ships with, whose only extra duty over an updated
/// one is handing the run over.
const BAKED: &str = "/system/bin/wifi-probe";
/// Where an updated probe is pushed to through adb.
const UPDATED: &str = "/dev/tmp/wifi-probe";

/// The nvdata partition, which holds the WiFi chip's calibration.
const NVDATA: &str = "/mnt/vendor/nvdata";

/// The driver's modules, and where each is looked for, in order.
/// btmtk_uart_unify（BT 的 UART 驱动）注册 BT 的 pre-cal 回调：conninfra 要
/// BT/WiFi 两边的回调都在才触发 pre-cal（efuse 读校准），缺 BT 这边
/// pre_cal_status 永远是 0，上电只会 10 秒超时。bluetooth 必须在 btmtk 之前
/// （system_dlkm 的正版；btmtk 的依赖表指向 vendor 的旧副本，先装正版后
/// 那个 insmod 会以 EEXIST 落空）。
/// 注意 mt6991-mt6681 / connscp 不能加：recovery 里 insmod 会打崩内核。
const MODULE_NAMES: [&str; 5] = [
    "rfkill",
    "bluetooth",
    "wmt_chrdev_wifi_connac3",
    "wlan_drv_gen4m_6991_6653",
    "btmtk_uart_unify",
];
const SOURCES: [&str; 4] = ["system_dlkm", "vendor", "vendor_dlkm", "vendor_boot"];

/// The conninfra chain, in the order it is taken down and put back: the
/// first boot's conninfra read its config out of a partition that was not
/// mounted yet, and without it conninfra disables the pre-calibration the
/// chip's power-on waits for. Taken down after the partitions are up and
/// put back, the config is read and pre-cal lives.
const CONNINFRA_CHAIN: [&str; 4] = [
    "wlan_drv_gen4m_6991_6653",
    "btmtk_uart_unify",
    "connadp",
    "conninfra",
];
const CONNINFRA_RELOAD: [&str; 4] = [
    "/vendor/lib/modules/conninfra.ko",
    "/vendor/lib/modules/connadp.ko",
    "/vendor/lib/modules/wlan_drv_gen4m_6991_6653.ko",
    "/vendor/lib/modules/btmtk_uart_unify.ko",
];

/// The chip's firmware loader, and the property it sets when it is done.
const LOADER: &str = "/vendor/bin/conninfra_loader";
const LOADER_READY: (&str, &str) = ("vendor.connsys.driver.ready", "yes");

/// The phone's NVRAM service, and the property it sets once the chip's
/// calibration has been read out of nvdata.
const NVRAM: &str = "/vendor/bin/hw/vendor.mediatek.hardware.nvram-service";
const NVRAM_READY: (&str, &str) = ("vendor.mtk.nvram.ready", "1");

/// The phone's assistant, which hands the chip its NVRAM through its
/// control device — the write that brings the chip up.
const ASSISTANT: &str = "/vendor/bin/wlan_assistant";
const ASSISTANT_GROUPS: [&str; 3] = ["system", "gps", "inet"];

/// How long a program or a property may take.
const WAIT: Duration = Duration::from_secs(30);
/// How long the driver may take to make its interface: the assistant is a
/// slow one, and finishes its work over a minute.
const INTERFACE_WAIT: Duration = Duration::from_secs(60);

fn say(step: &str) {
    let _ = skyward_sys::kmsg(&format!("wifiprobe: {step}"));
}

// libc 的 crate 没有这个绑定的 Android 声明，这里自己来。
unsafe extern "C" {
    fn delete_module(name: *const libc::c_char, flags: libc::c_int) -> libc::c_int;
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            let _ = skyward_sys::kmsg(&format!("wifiprobe: FAILED: {e:#}"));
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<()> {
    delegate_to_updated()?;
    open_the_probe_to_updates()?;
    say("[1] killing whatever a previous run or the recovery itself left over");
    kill_the_leftovers();
    say("[2] mounting nvdata");
    mount_nvdata()?;
    say("[3] running the chip's firmware loader");
    run_loader()?;
    say("[4] loading the driver's modules");
    load_drivers()?;
    say("[5] giving the device nodes their owners");
    let given = skyward_sys::ueventd::apply().context("give the device nodes their owners")?;
    say(&format!("[5] {given} nodes given their owners"));
    say("[5.1] starting the UART launcher for Bluetooth pre-calibration");
    Process::new("/vendor/bin/uart_launcher")
        .args(["-f", "1", "-p", "/dev/ttyS3"])
        .env("LD_LIBRARY_PATH", "/system/lib64:/vendor/lib64")
        .spawn().context("start the UART launcher")?;
    say("[5.5] recon of the paths the assistant watches");
    recon();
    say("[6] running the NVRAM service");
    if let Err(e) = run_nvram() {
        say(&format!("[6] the NVRAM service did not say ready in time: {e:#}"));
        say("[6] saying ready ourselves, for the assistant reads the file itself");
        let _ = skyward_sys::set_prop("vendor.mtk.nvram.ready", "1");
        let size = fs::metadata("/mnt/vendor/nvdata/APCFG/APRDEB/WIFI").map(|m| m.len()).unwrap_or(0);
        let _ = skyward_sys::set_prop("vendor.service.wifi_nvram", &format!("Ready:1,{size}"));
        let _ = skyward_sys::set_prop("vendor.service.nvram_init", "Ready");
    }
    skyward_sys::set_prop("vendor.service.connxo_nvram.file", "/mnt/vendor/nvdata/APCFG/APRDEB/CONNXO")?;
    say("[7] starting the assistant");
    start_assistant()?;
    say("[8] touching the nodes again, which is what wakes the assistant");
    thread::sleep(Duration::from_millis(500));
    skyward_sys::ueventd::apply().context("touch the device nodes again")?;
    say("[8.5] powering on after the stock assistant supplies both calibration buffers");
    fs::write("/dev/wmtWifi", b"1").context("power on WiFi after calibration")?;
    say("[9] waiting for wlan0");
    let net = Path::new("/sys/class/net/wlan0");
    let until = Instant::now() + INTERFACE_WAIT;
    while !net.exists() {
        ensure!(Instant::now() < until, "the driver made no wlan0 in {} seconds", INTERFACE_WAIT.as_secs());
        thread::sleep(Duration::from_millis(200));
    }
    say("SUCCESS: wlan0 is there");
    Ok(())
}

/// Where the ramdisk's probe is an older build than the one pushed to
/// /dev/tmp, the run is handed to the updated one. The updated probe sees
/// itself named by its own path and does not hand over again.
fn delegate_to_updated() -> Result<()> {
    let arg0 = std::env::args().next().unwrap_or_default();
    if arg0 != BAKED || fs::metadata(UPDATED).is_err() {
        return Ok(());
    }
    say("an updated probe is in /dev/tmp; running it instead");
    fs::set_permissions(UPDATED, PermissionsExt::from_mode(0o755)).context("make the updated probe executable")?;
    let err = Process::new(UPDATED).arg0(UPDATED).exec();
    bail!("exec {UPDATED}: {err}")
}

/// Make /dev/tmp, where an updated probe is pushed to, writable by adb.
fn open_the_probe_to_updates() -> Result<()> {
    fs::create_dir_all("/dev/tmp").context("make /dev/tmp")?;
    fs::set_permissions("/dev/tmp", PermissionsExt::from_mode(0o777)).context("open /dev/tmp to every user")
}

/// Programs of the recovery's own bringing-up that are still about: the
/// recovery retries its WLAN on its own, and two assistants at once are one
/// too many.
fn kill_the_leftovers() {
    for entry in fs::read_dir("/proc").into_iter().flatten().flatten() {
        let Some(name) = entry.file_name().to_str().map(str::to_string) else { continue };
        if !name.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        let Ok(cmd) = fs::read(format!("/proc/{name}/cmdline")) else { continue };
        let cmd = String::from_utf8_lossy(&cmd);
        if cmd.contains("wlan_assistant") || cmd.contains("nvram-service") || cmd.contains("conninfra_loader") || cmd.contains("uart_launcher") {
            let pid: u32 = name.parse().unwrap_or(0);
            if pid > 0 {
                unsafe { libc::kill(pid as libc::c_int, libc::SIGKILL) };
                say(&format!("    killed {pid} ({})", cmd.trim_end_matches('\0')));
            }
        }
    }
}

/// Mount the nvdata partition read-only, where the NVRAM service reads the
/// chip's calibration. One already mounted is left as it is.
fn mount_nvdata() -> Result<()> {
    fs::create_dir_all(NVDATA).with_context(|| format!("make {NVDATA}"))?;
    let device = Path::new(skyward_block::BY_NAME).join("nvdata");
    if let Err(e) = skyward_block::mount::mount_ro(&device, Path::new(NVDATA)) {
        say(&format!("    nvdata was not mounted (it may be there already): {e:#}"));
    }
    Ok(())
}

/// Run the chip's firmware loader and wait for the property it sets when
/// the chip has its patch.
fn run_loader() -> Result<()> {
    let mut child = Process::new(LOADER).spawn().with_context(|| format!("start {LOADER}"))?;
    let reaper = thread::Builder::new()
        .name("loader".into())
        .spawn(move || child.wait())
        .context("spawn a thread to reap the loader")?;
    let (name, value) = LOADER_READY;
    let ready = skyward_sys::wait_prop(name, value, WAIT);
    let ended = reaper
        .join()
        .map_err(|_| anyhow!("the thread reaping {LOADER} panicked"))?
        .context("wait for the loader to end")?;
    say(&format!("    loader left with {ended:?}"));
    ready.with_context(|| format!("wait for {name}={value}"))
}

/// Load the driver's modules with their dependencies; what the kernel
/// already has counts as loaded.
fn load_drivers() -> Result<()> {
    let dirs: Vec<PathBuf> = SOURCES.iter().map(|s| skyward_modules::source_dir(s)).collect::<Result<_>>()?;
    let names: Vec<String> = MODULE_NAMES.iter().map(|s| s.to_string()).collect();
    for path in skyward_modules::load(&dirs, &names)? {
        say(&format!("    loaded {}", path.display()));
    }
    Ok(())
}

/// Dump what is at the paths of this run: the assistant watches two files
/// for writes (its inotify), and the NVRAM service reads the chip's
/// calibration out of nvdata — what exists and what does not says which
/// link of the chain is missing.
fn recon() {
    for dir in ["/data/vendor", "/data/vendor/nvramwifi", "/data/vendor/macwifi", "/mnt/vendor/nvdata", "/mnt/vendor/nvdata/APCFG", "/mnt/vendor/nvdata/APCFG/APRDEB"] {
        match fs::read_dir(dir) {
            Ok(entries) => {
                let mut count = 0;
                for entry in entries.flatten() {
                    let what = entry.metadata().ok().map(|m| if m.is_dir() { "dir" } else { "file" }).unwrap_or("?");
                    let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
                    let name = entry.file_name().to_string_lossy().into_owned();
                    say(&format!("    {dir}/{name}: {what} {size} bytes"));
                    count += 1;
                    if count >= 30 {
                        say(&format!("    ... more than 30 entries in {dir}"));
                        break;
                    }
                }
                if count == 0 {
                    say(&format!("    {dir}: (empty)"));
                }
            }
            Err(e) => say(&format!("    {dir}: {e}")),
        }
    }
    if let Ok(mounts) = fs::read_to_string("/proc/mounts") {
        for line in mounts.lines().filter(|l| l.contains("nvdata") || l.contains(" /data ")) {
            say(&format!("    mount: {line}"));
        }
    }
}

/// Run the phone's NVRAM service and wait for the property it sets once the
/// chip's calibration is read out of nvdata.
fn run_nvram() -> Result<()> {
    Process::new(NVRAM).spawn().with_context(|| format!("start {NVRAM}"))?;
    let (name, value) = NVRAM_READY;
    skyward_sys::wait_prop(name, value, WAIT).with_context(|| format!("wait for {name}={value}"))
}

/// Take the conninfra chain down and put it back, so the driver reads its
/// config (with the pre-calibration switches) out of the mounted vendor
/// partition this time: the first boot's copy came off the ramdisk, before
/// any partition was mounted, and read nothing.
fn reload_conninfra() {
    for name in CONNINFRA_CHAIN {
        let Ok(c) = std::ffi::CString::new(name) else { continue };
        let r = unsafe { delete_module(c.as_ptr(), 0) };
        if r == 0 {
            say(&format!("    rmmod {name}: ok"));
        } else {
            say(&format!("    rmmod {name}: {}", std::io::Error::last_os_error()));
        }
    }
    for path in CONNINFRA_RELOAD {
        match skyward_modules::insmod(path, "") {
            Ok(()) => say(&format!("    insmod {path}: ok")),
            Err(e) => say(&format!("    insmod {path}: {e:#}")),
        }
    }
}

/// What a file starts with, as hex, for the run's log.
fn hex_head(path: &str, bytes: usize) -> String {
    match fs::read(path) {
        Ok(data) => data
            .iter()
            .take(bytes)
            .map(|b| format!("{b:02X}"))
            .collect::<Vec<_>>()
            .join(" "),
        Err(e) => format!("unreadable: {e}"),
    }
}

/// Start the assistant as the account the phone's init runs it as. It does
/// not end by itself; it is only started.
fn start_assistant() -> Result<()> {
    use skyward_sys::ueventd;
    let known = ueventd::accounts(&ueventd::PASSWD_FILES.iter().chain(&ueventd::GROUP_FILES).copied().collect::<Vec<_>>());
    let id = |name: &str| ueventd::account(&known, name).with_context(|| format!("the phone has no account named {name}"));
    let uid = id("wifi")?;
    let mut gids: Vec<libc::gid_t> = ASSISTANT_GROUPS.iter().map(|g| id(g)).collect::<Result<Vec<_>>>()?;
    let gid = if gids.is_empty() { uid } else { gids.remove(0) };
    let mut cmd = Process::new(ASSISTANT);
    cmd.current_dir("/").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    // The assistant reads ro.bootmode and takes another path in a recovery,
    // where it brings the chip up for nobody: a library pushed beside the
    // probe answers the read with a normal boot, so that it does what it
    // does in the phone's own system.
    if Path::new("/dev/tmp/libfakeboot.so").exists() {
        say("    (LD_PRELOAD of the pushed boot-mode library)");
        cmd.env("LD_PRELOAD", "/dev/tmp/libfakeboot.so");
    }
    // Between the fork and the exec only system calls run, on what was
    // worked out before it.
    unsafe {
        cmd.pre_exec(move || {
            if libc::setgroups(gids.len(), gids.as_ptr()) != 0
                || libc::setresgid(gid, gid, gid) != 0
                || libc::setresuid(uid, uid, uid) != 0
            {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    cmd.spawn().with_context(|| format!("start {ASSISTANT}"))?;
    Ok(())
}
