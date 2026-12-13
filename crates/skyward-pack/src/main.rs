use anyhow::{ensure, Context, Result};
use clap::{Parser, Subcommand};
use sha2::{Digest, Sha256};
use skyward_config::ramdisk as paths;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

mod avb;
mod described;
mod handoff;

use skyward_bootimg::vendor::{PLATFORM as PLATFORM_FRAGMENT, RECOVERY as RECOVERY_FRAGMENT};
use skyward_bootimg::{BootImage, Ramdisk, VendorBootImage};

/// Builds Skyward recovery images from a device's own stock images.
#[derive(Parser)]
#[command(name = "skyward-pack")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Print an image's header and the files in its ramdisk.
    List { image: PathBuf },
    /// Write one ramdisk file to stdout.
    Cat { image: PathBuf, path: String },
    /// Unpack and pack an image's ramdisk unchanged, to check that a rebuilt
    /// archive keeps every entry.
    Repack { image: PathBuf, out: PathBuf },
    /// Put a static handoff init before a stock KernelSU init, keeping its ramdisk.
    Handoff {
        /// The complete, approved 8 MiB init_boot partition, never a previous output.
        #[arg(long)]
        stock: PathBuf,
        /// The statically linked AArch64 handoff-init executable.
        #[arg(long)]
        binary: PathBuf,
        #[arg(long)]
        out: PathBuf,
        /// Explicitly approve a different stock SHA-256; defaults to the verified PLC110 backup.
        #[arg(long)]
        stock_sha256: Option<String>,
    },
    /// Join a kernel and another image's ramdisk into one boot image.
    Boot {
        /// Image holding the kernel (the device's boot partition).
        #[arg(long)]
        kernel: PathBuf,
        /// Image holding the ramdisk.
        #[arg(long)]
        ramdisk: PathBuf,
        #[arg(long)]
        out: PathBuf,
    },
    /// Build a Skyward recovery image on top of the device's stock recovery:
    /// its init, adbd, SELinux policy and libraries stay, the recovery
    /// service becomes Skyward. The image fills the whole partition and ends
    /// in an unsigned AVB footer of its own. A phone with no recovery
    /// partition gives its vendor_boot image instead: Skyward takes the place
    /// of the ramdisk fragment its table names `recovery`, and the image goes
    /// back as a vendor_boot image to flash over that partition.
    Recovery {
        /// The device's stock recovery image: the whole partition, as the
        /// phone or a full update package holds it, ending in its AVB footer.
        /// On a phone with no recovery partition, its whole vendor_boot
        /// partition instead.
        #[arg(long)]
        stock: PathBuf,
        /// Skyward built for the device (aarch64-linux-android).
        #[arg(long)]
        binary: PathBuf,
        /// The first program of a system installed beside the installed
        /// one, skyward-system-init built for the device and linked
        /// statically.
        #[arg(long)]
        system_init: PathBuf,
        /// The device configuration, devices/<codename>.toml.
        #[arg(long)]
        config: PathBuf,
        /// The UI typeface.
        #[arg(long)]
        font: PathBuf,
        /// The terminal's monospaced typeface.
        #[arg(long)]
        mono: PathBuf,
        /// The monospaced typeface's licence, which goes with it.
        #[arg(long)]
        mono_license: PathBuf,
        #[arg(long, help = "Allow Mesa JIT on the verified PLC110 ColorOS 16 recovery policy")]
        plc110_render: bool,
        #[arg(long)]
        out: PathBuf,
    },
    /// Print the stock build a device's recovery is made on, as lines of
    /// name=value: its version, where its full update package is, and the
    /// SHA-256 of the recovery partition in that package. Given somewhere
    /// to write it, also take that partition out of the package on its
    /// server, reading only what the partition takes, and write it there
    /// once its SHA-256 is that one.
    Stock {
        /// The device configuration, devices/<codename>.toml.
        #[arg(long)]
        config: PathBuf,
        /// Where to write the stock recovery image.
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Take what a device's own partitions say of the programs they carry
    /// out of its stock build's full update package on its server: the
    /// init scripts, the service descriptions, the accounts and the build
    /// properties of each partition that carries such programs, written
    /// under `out` as the partition and then the path in it. Only the
    /// parts of the package that hold these files are downloaded, each
    /// checked against the package's own sum of it.
    Described {
        /// The device configuration, devices/<codename>.toml.
        #[arg(long)]
        config: PathBuf,
        /// A partition to take them out of; vendor, odm and system_ext
        /// when none is named.
        #[arg(long = "partition")]
        partitions: Vec<String>,
        /// The folder to write the files under, which is not there yet.
        #[arg(long)]
        out: PathBuf,
    },
}

fn main() -> Result<()> {
    match Cli::parse().cmd {
        Cmd::List { image } => list(&image),
        Cmd::Cat { image, path } => {
            let rd = Ramdisk::decode(&BootImage::read(&image)?.ramdisk)?;
            let e = rd.find(&path).with_context(|| format!("{path} is not in the ramdisk"))?;
            std::io::stdout().write_all(&e.data)?;
            Ok(())
        }
        Cmd::Repack { image, out } => {
            let mut img = BootImage::read(&image)?;
            img.ramdisk = Ramdisk::decode(&img.ramdisk)?.encode()?;
            write(&out, &img, &img.to_bytes()?)
        }
        Cmd::Handoff { stock, binary, out, stock_sha256 } => handoff::pack(&stock, &binary, &out, stock_sha256.as_deref()),
        Cmd::Boot { kernel, ramdisk, out } => {
            let mut img = BootImage::read(&ramdisk)?;
            img.kernel = BootImage::read(&kernel)?.kernel;
            write(&out, &img, &img.to_bytes()?)
        }
        Cmd::Recovery { stock, binary, system_init, config, font, mono, mono_license, plc110_render, out } => {
            let size = partition_size(&stock)?;
            let image = std::fs::read(&stock).with_context(|| format!("read {}", stock.display()))?;
            let device = skyward_config::DeviceConfig::load(&config)?;
            if plc110_render {
                ensure!(device.device.codename == "plc110" && VendorBootImage::is_vendor_boot(&image), "expected PLC110 vendor_boot");
            }
            let mut policies = 0;
            if VendorBootImage::is_vendor_boot(&image) {
                // A phone without a recovery partition keeps the recovery's
                // ramdisk in its vendor_boot image, as the fragment the table
                // names `recovery`; the bootloader joins the platform's own
                // ramdisk under that one when it starts a recovery. Skyward
                // takes the recovery fragment's place, and the image goes
                // back whole: the platform's fragment, the device tree and
                // the table are as the stock build laid them out.
                let mut vb = VendorBootImage::parse(&image).with_context(|| format!("read {}", stock.display()))?;
                {
                    let fragment = vb
                        .fragment_mut(RECOVERY_FRAGMENT)
                        .with_context(|| format!("{} names no recovery fragment to build on", stock.display()))?;
                    let mut rd = Ramdisk::decode(&fragment.data)?;
                    refuse_custom_recovery(&rd, &stock)?;
                    install(&mut rd, &binary, &system_init, &config, &font, &mono, &mono_license)?;
                    if plc110_render {
                        policies += enable_plc110_renderer(&mut rd)?;
                    }
                    fragment.data = rd.encode()?;
                }
                // 原厂的模块清单在 PLATFORM 分片里（vendor_ramdisk），不在
                // recovery 分片。把 wmt_chrdev_wifi 剔掉，交给 wmt_loader 自己
                // 加载——原厂 rc 写着「load wifi chrdev driver and wlan driver
                // after wmt_loader finish」。
                if let Some(platform) = vb.fragment_mut(PLATFORM_FRAGMENT) {
                    let before = platform.data.len();
                    let mut p = Ramdisk::decode(&platform.data)?;
                    strip_wmt(&mut p)?;
                    if plc110_render {
                        policies += enable_plc110_renderer(&mut p)?;
                    }
                    platform.data = p.encode()?;
                    if platform.data.len() != before {
                        println!("platform ramdisk: {} bytes -> {} bytes (wmt_chrdev_wifi handed to wmt_loader)", before, platform.data.len());
                    }
                }
                if plc110_render {
                    ensure!(policies > 0, "no PLC110 recovery policy found");
                    println!("enabled Mesa JIT in {policies} verified ColorOS 16 policy copies");
                }
                let bytes = vb.to_bytes()?;
                println!(
                    "wrote {} ({} bytes recovery ramdisk, {} bytes device tree, {} fragments, {} bytes in all)",
                    out.display(),
                    vb.fragment(RECOVERY_FRAGMENT).map_or(0, |f| f.data.len()),
                    vb.dtb.len(),
                    vb.fragments.len(),
                    bytes.len()
                );
                write_files(&out, &avb::footed(&bytes, "vendor_boot", size, &Sha256::digest(&bytes))?)
            } else {
                let mut img = BootImage::parse(&image).with_context(|| format!("read {}", stock.display()))?;
                let mut rd = Ramdisk::decode(&img.ramdisk)?;
                refuse_custom_recovery(&rd, &stock)?;
                install(&mut rd, &binary, &system_init, &config, &font, &mono, &mono_license)?;
                img.ramdisk = rd.encode()?;
                let bytes = img.to_bytes()?;
                write(&out, &img, &avb::footed(&bytes, "recovery", size, &Sha256::digest(&bytes))?)
            }
        }
        Cmd::Stock { config, out } => {
            let stock = skyward_config::DeviceConfig::load(&config)?.stock.with_context(|| format!("{} names no stock build", config.display()))?;
            println!("version={}\npackage={}\nrecovery={}", stock.version, stock.package, stock.recovery);
            match out {
                Some(out) => take_stock_recovery(&stock, &out),
                None => Ok(()),
            }
        }
        Cmd::Described { config, partitions, out } => {
            let stock = skyward_config::DeviceConfig::load(&config)?.stock.with_context(|| format!("{} names no stock build", config.display()))?;
            let partitions = if partitions.is_empty() { skyward_programs::phone::PARTITIONS.map(str::to_string).to_vec() } else { partitions };
            described::take(&stock.package, &partitions, &out)
        }
    }
}

/// The partition a recovery is made on, as a full update package names it.
const RECOVERY: &str = "recovery";

/// Take the recovery partition out of the stock build's full update package
/// on its server, reading only what that partition takes of it, and write it
/// to `out` once its SHA-256 is the one the configuration names.
fn take_stock_recovery(stock: &skyward_config::Stock, out: &Path) -> Result<()> {
    let parent = out.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    std::fs::create_dir_all(parent).with_context(|| format!("make {}", parent.display()))?;
    // Taken out beside where it goes, so it is moved there whole.
    let work = tempfile::Builder::new().prefix(".stock").tempdir_in(parent).with_context(|| format!("make a folder in {}", parent.display()))?;
    let payload = unpayload::Payload::open_url(&stock.package).with_context(|| format!("open {}", stock.package))?;
    let options = unpayload::ExtractOptions { output_dir: work.path().to_path_buf(), partitions: vec![RECOVERY.into()], ..Default::default() };
    let report = |event: unpayload::Event<'_>| match event {
        unpayload::Event::Started { partitions } => {
            for (name, bytes) in partitions {
                println!("taking {name} out of the package: {bytes} bytes");
            }
        }
        unpayload::Event::Extracted(image) => println!("took {} out: {} bytes", image.partition, image.size),
        unpayload::Event::Progress { .. } => {}
    };
    let taken = payload.extract(&options, &report).with_context(|| format!("take {RECOVERY} out of {}", stock.package))?;
    let image = taken.iter().find(|i| i.partition == RECOVERY).with_context(|| format!("{} holds no {RECOVERY} partition", stock.package))?;
    let sum = hex::encode(image.sha256.as_deref().context("the package's own sum of the image was not checked")?);
    ensure!(sum == stock.recovery, "the {RECOVERY} partition in {} has the SHA-256 {sum}, where the configuration names {}", stock.package, stock.recovery);
    std::fs::rename(&image.path, out).with_context(|| format!("move {} to {}", image.path.display(), out.display()))?;
    println!("wrote {} ({} bytes), its SHA-256 the one the configuration names", out.display(), image.size);
    Ok(())
}

/// The size of the partition `stock` fills: all of it, as the phone and a
/// full update package hold it, which its AVB footer ends.
fn partition_size(stock: &Path) -> Result<usize> {
    let mut file = File::open(stock).with_context(|| format!("open {}", stock.display()))?;
    let size = file.metadata().with_context(|| format!("stat {}", stock.display()))?.len();
    let mut magic = [0u8; 4];
    if size >= 64 {
        file.seek(SeekFrom::Start(size - 64)).with_context(|| format!("seek in {}", stock.display()))?;
        file.read_exact(&mut magic).with_context(|| format!("read {}", stock.display()))?;
    }
    ensure!(
        &magic == b"AVBf",
        "{} does not end in an AVB footer; give the whole recovery partition, as the phone or a full update package holds it",
        stock.display()
    );
    Ok(usize::try_from(size)?)
}

/// What a recovery image says about the build it is: the version and patch
/// levels of its own ramdisk's system and vendor partition, which are older
/// than those installed beside it whenever the phone has taken an update.
/// The phone's secure services read these to tell the secure world which
/// build is running, and keys the installed system made are refused when
/// they say the wrong one, so they are left out here for the recovery to
/// fill in from the installed system once it has that mounted.
const BUILD_VERSION: [&str; 3] = ["ro.build.version.release", "ro.build.version.security_patch", "ro.vendor.build.security_patch"];

/// The scheduling profiles a recovery's programs look up by name. A
/// recovery's cgroup setup mounts no controllers, so of all a system's
/// profiles do, only the timer slack applies here.
const TASK_PROFILES: &[u8] = include_bytes!("task_profiles.json");

/// The init rules that give the USB port file transfer beside adb, which a
/// stock recovery does not offer.
const MTP_RC: &[u8] = include_bytes!("mtp.rc");

/// The WiFi bring-up probe: a program that walks the whole sequence of the
/// chip's bringing-up on its own, saying each step to the kernel log, so
/// that a try is driven over adb (`setprop ctl.start wifi_probe`) and read
/// back with `adb shell dmesg` — no repackaging per try. It is disabled and
/// oneshot: nothing runs it but adb, and it leaves after each run. An
/// updated build pushed to /dev/tmp/wifi-probe is run instead of this one,
/// which the read-only ramdisk keeps; the probe itself opens /dev/tmp to
/// every user for exactly that.
const WIFI_PROBE: &[u8] = include_bytes!("../assets/wifi-probe");

/// 一段极小的 LD_PRELOAD 库：把 `ro.bootmode` 的读取答成 normal。wlan_assistant
/// 读 boot mode 时在 recovery 里走另一个分支（写完 NVRAM 就停手），伪装成
/// normal 后它照常把 WiFi 带起来。它拦新旧两个属性 API
/// （__system_property_get 和 __system_property_read_callback），源码在
/// assets/fakeboot.c，由构建脚本用 NDK clang 编出来。
const LIBFAKEBOOT: &[u8] = include_bytes!("../assets/libfakeboot.so");

/// conninfra 的配置（原厂 /vendor/firmware/conninfra.cfg，17 字节）。它只有
/// co_clock_flag 一行，但它的存在与否就是 pre-cal 的开关：recovery 第一阶段
/// init insmod conninfra 时分区还没挂，request_firmware 读不到它，conf_init
/// 失败 → "disable pre-cal" → 上电永远等不到 pre-cal flow → 10 秒超时。内核
/// 固件的默认搜索路径里有 /lib/firmware，放这里第一阶段就能读到。
const CONNINFRA_CFG: &[u8] = include_bytes!("../assets/conninfra.cfg");

/// The init rules of the Trustonic TEE a phone keeps on its vendor partition,
/// which a stock recovery never loads: the stock one does not decrypt data,
/// so its init names none of these services. They are inlined into the
/// recovery's own init fragment rather than imported, because init reads its
/// rules before it mounts /vendor. mobicore comes first; it is the one that
/// sets ro.vendor.trustonic.ready, which keymint and gatekeeper wait for.
const TRUSTONIC_RC: &str = concat!(
    include_str!("../assets/tee.rc"),
    "\n",
    include_str!("../assets/trustonic.rc"),
    "\n",
    include_str!("../assets/android.hardware.security.keymint@3.0-service.trustonic.rc"),
    "\n",
    include_str!("../assets/android.hardware.gatekeeper-service.trustonic.rc"),
    "\n",
    // 这台的 init.rc 只 class_start default，core 和 early_hal 两个 class 都
    // 不会被拉起，所以这几个服务要显式 start。顺序上 mobicore 先起：它把
    // ro.vendor.trustonic.ready 置上之后，keymint 和 gatekeeper 才开始。
    "on boot\n",
    "    start mobicore\n",
    "\n",
    "on property:ro.vendor.trustonic.ready=true\n",
    "    start vendor.keymint-trustonic\n",
    "    start vendor.gatekeeper-default\n",
    "\n",
    // WiFi 探针：disabled + oneshot，只有 adb 的 ctl.start 拉得起来，
    // 每次都重新跑一遍；root 身份，跑完退出。
    "service wifi_probe /system/bin/wifi-probe\n",
    "    disabled\n",
    "    oneshot\n",
    "    seclabel u:r:recovery:s0\n",
);

fn enable_plc110_renderer(ramdisk: &mut Ramdisk) -> Result<usize> {
    const STOCK_POLICY: &str = "b1fe048e0bd5567419d1c64a3c33b723b7244f8fef2813244a972e8c8e996820";
    const RECOVERY_PROCESS_ALLOW: [u8; 12] = [0x7d, 4, 0x7d, 4, 2, 0, 1, 0, 0x7d, 0x7f, 0x25, 0];
    const EXECMEM: u32 = 1 << 25;
    let mut changed = 0;
    for entry in ramdisk.entries.iter_mut().filter(|entry| entry.name == "sepolicy") {
        ensure!(hex::encode(Sha256::digest(&entry.data)) == STOCK_POLICY, "unrecognized PLC110 policy, refusing to change it");
        let offset = entry.data.windows(12).position(|record| record == RECOVERY_PROCESS_ALLOW)
            .context("missing recovery process rule")?;
        let permissions = &mut entry.data[offset + 8..offset + 12];
        let current = u32::from_le_bytes(permissions[..].try_into()?);
        permissions.copy_from_slice(&(current | EXECMEM).to_le_bytes());
        changed += 1;
    }
    Ok(changed)
}

/// 把 wmt_chrdev_wifi 从模块清单里剔掉：原厂的 first stage 会抢在固件下载
/// 之前加载它，那时 connsys 的固件还没进芯片，WiFi 上电只会得到
/// "WMT turn on WIFI fail / Invalid pointer"。交给 Skyward 在固件下载之后
/// （[wlan] 的 loader，conninfra_loader 设 vendor.connsys.driver.ready 后）
/// 再加载。
/// 把 `module` 的行从两份模块清单里剔掉。清单的行就是文件名。
fn strip_module_lines(rd: &mut Ramdisk, module: &str) -> Result<()> {
    for list in ["lib/modules/modules.load", "lib/modules/modules.load.recovery"] {
        let Some(entry) = rd.find(list) else { continue };
        let text = String::from_utf8_lossy(&entry.data).into_owned();
        if !text.contains(module) {
            continue;
        }
        let kept: Vec<&str> = text.lines().filter(|l| !l.contains(module)).collect();
        let mut rebuilt = kept.join("\n");
        if text.ends_with('\n') {
            rebuilt.push('\n');
        }
        rd.replace(list, rebuilt.into_bytes())?;
    }
    Ok(())
}

fn strip_wmt(rd: &mut Ramdisk) -> Result<()> {
    // conninfra 不能在第一阶段加载：那时分区还没挂，它读不到自己的配置
    // （conninfra.cfg），conf_init 失败会 "disable pre-cal"，之后芯片上电
    // 永远等不到 pre-cal flow（10 秒超时）。内核固件路径参数被 MTK 定死为
    // /vendor/firmware，所以只能等它挂载后由 Skyward 自己加载（[wlan]
    // 的 modules 列表第一位）。
    strip_module_lines(rd, "conninfra.ko")?;
    for list in ["lib/modules/modules.load", "lib/modules/modules.load.recovery"] {
        let Some(entry) = rd.find(list) else { continue };
        let text = String::from_utf8_lossy(&entry.data).into_owned();
        if !text.contains("wmt_chrdev_wifi") {
            continue;
        }
        let kept: Vec<&str> = text.lines().filter(|l| !l.contains("wmt_chrdev_wifi")).collect();
        let mut rebuilt = kept.join("\n");
        if text.ends_with('\n') {
            rebuilt.push('\n');
        }
        rd.replace(list, rebuilt.into_bytes())?;
    }
    Ok(())
}

/// A property file without the lines that set any of `names`.
fn without(props: &[u8], names: &[&str]) -> Vec<u8> {
    let mut out = Vec::with_capacity(props.len());
    for line in props.split_inclusive(|b| *b == b'\n') {
        let key = line.split(|b| *b == b'=').next().unwrap_or_default();
        if !names.iter().any(|n| n.as_bytes() == key) {
            out.extend_from_slice(line);
        }
    }
    out
}

/// The stock recovery's own supervisor, as OPlus's init names it. It keeps
/// the time the stock recovery has been at work and, when that runs out,
/// reboots the phone through init. Skyward is the recovery now and keeps
/// its own time, so the stock init is kept from starting it.
const PHOENIX: &[u8] = b"phoenix_recovery";

/// The stock init rules with OPlus's recovery supervisor kept from starting:
/// the line that starts it by name is made a comment of, and its service
/// is marked disabled, so that the class it is in does not start it either.
/// Its `critical` is left alone, which only bears on a service that runs.
fn quiet_phoenix(text: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len() + 64);
    for line in text.split_inclusive(|b| *b == b'\n') {
        let words: Vec<&[u8]> = line.split(|b| b.is_ascii_whitespace()).filter(|w| !w.is_empty()).collect();
        match words.first().copied() {
            Some(b"start") if words.get(1).copied() == Some(PHOENIX) => {
                out.extend_from_slice(b"# Skyward keeps its own time: ");
            }
            Some(b"service") if words.get(1).copied() == Some(PHOENIX) => {
                out.extend_from_slice(line);
                out.extend_from_slice(b"    disabled\n");
                continue;
            }
            _ => {}
        }
        out.extend_from_slice(line);
    }
    out
}

/// Write `bytes`, the image `img` makes, to `out`.
fn write(out: &Path, img: &BootImage, bytes: &[u8]) -> Result<()> {
    std::fs::write(out, bytes).with_context(|| format!("write {}", out.display()))?;
    println!(
        "wrote {} ({} bytes kernel, {} bytes ramdisk, {} bytes in all)",
        out.display(),
        img.kernel.len(),
        img.ramdisk.len(),
        bytes.len()
    );
    Ok(())
}

/// Write `bytes` to `out`.
fn write_files(out: &Path, bytes: &[u8]) -> Result<()> {
    std::fs::write(out, bytes).with_context(|| format!("write {}", out.display()))?;
    println!("wrote {} ({} bytes in all)", out.display(), bytes.len());
    Ok(())
}

/// Refuse a ramdisk another custom recovery made: a stock recovery's ramdisk
/// holds no third-party tree.
fn refuse_custom_recovery(rd: &Ramdisk, stock: &Path) -> Result<()> {
    if let Some(e) = rd.entries.iter().find(|e| e.name == "FFiles" || e.name.starts_with("twres")) {
        anyhow::bail!("{} holds {}, which is not a stock recovery", stock.display(), e.name);
    }
    Ok(())
}

/// Put Skyward into `rd`, a stock recovery's ramdisk: the recovery service
/// binary becomes Skyward, the commands install scripts look for beside it
/// point at it, and what Skyward reads of the phone goes in beside them.
fn install(rd: &mut Ramdisk, binary: &Path, system_init: &Path, config: &Path, font: &Path, mono: &Path, mono_license: &Path) -> Result<()> {
    let read = |p: &Path| std::fs::read(p).with_context(|| format!("read {}", p.display()));
    rd.replace(paths::RECOVERY, read(binary)?)?;
    // Install scripts look for the commands a stock recovery lacks among its
    // programs, and its unzip there too, a link to ziptool until it points
    // here; the recovery binary is each of them.
    let (_, recovery) = paths::RECOVERY.rsplit_once('/').expect("the recovery binary is in a folder");
    for command in paths::COMMANDS {
        rd.link(command, recovery)?;
    }
    rd.add(paths::SYSTEM_INIT, 0o755, read(system_init)?)?;
    rd.add(paths::CONFIG, 0o644, read(config)?)?;
    rd.add(paths::FONT, 0o644, read(font)?)?;
    rd.add(paths::MONO, 0o644, read(mono)?)?;
    rd.add(paths::MONO_LICENSE, 0o644, read(mono_license)?)?;
    // A stock ramdisk may run logd without any scheduling profiles, and logd
    // stops as soon as it cannot find the one it asks for.
    if rd.find(paths::TASK_PROFILES).is_none() {
        rd.add(paths::TASK_PROFILES, 0o644, TASK_PROFILES.to_vec())?;
    }
    rd.add(paths::MTP_RC, 0o644, MTP_RC.to_vec())?;
    rd.add("/system/bin/wifi-probe", 0o755, WIFI_PROBE.to_vec())?;
    rd.add("/system/lib64/libfakeboot.so", 0o644, LIBFAKEBOOT.to_vec())?;
    rd.add("/lib/firmware/conninfra.cfg", 0o644, CONNINFRA_CFG.to_vec())?;
    // 原厂的模块清单会在 first stage 里抢着加载 wmt_chrdev_wifi，那时 connsys
    // 的固件还没下载（conninfra_loader 在 /vendor 挂载后才能读固件），WiFi
    // 上电只会得到 "WMT turn on WIFI fail / Invalid pointer"。所以把它从清单
    // 里剔掉，交给 Skyward 在固件下载之后（[wlan] 的 loader）再加载。
    // 注意：这台只有 /lib/modules/modules.load，没有 modules.load.recovery。
    for list in ["/lib/modules/modules.load", "/lib/modules/modules.load.recovery"] {
        let Some(entry) = rd.find(list) else { continue };
        let text = String::from_utf8_lossy(&entry.data).into_owned();
        if !text.contains("wmt_chrdev_wifi") {
            continue;
        }
        let kept: Vec<&str> = text.lines().filter(|l| !l.contains("wmt_chrdev_wifi")).collect();
        let mut rebuilt = kept.join("\n");
        if text.ends_with('\n') {
            rebuilt.push('\n');
        }
        rd.replace(list, rebuilt.into_bytes())?;
    }
    // 解密 data 要 Trustonic TEE 的 mobicore / keymint / gatekeeper。原厂
    // recovery 从来不解密，它的 init 里一条都没有；而 `import
    // /vendor/etc/init/*.rc` 也不行 —— init 解析 rc 的时候 /vendor 还没挂载
    // （日志里是直接 "No such file or directory"）。所以把这几份 rc 的内容
    // 直接内联进 ramdisk 的 init 片段：service 的 exec 发生在 on boot 之后，
    // 那时 /vendor 早挂好了。
    let recovery_rcs: Vec<String> = rd
        .entries
        .iter()
        .filter(|e| e.name.starts_with("init.recovery.") && e.name.ends_with(".rc"))
        .map(|e| e.name.clone())
        .collect();
    for name in recovery_rcs {
        let Some(entry) = rd.find(&name) else { continue };
        if entry.data.windows(13).any(|w| w == b"trustonic.rc\n" || w == b"trustonic.rc ") {
            continue;
        }
        let mut text = entry.data.clone();
        text.extend_from_slice(b"\n");
        text.extend_from_slice(TRUSTONIC_RC.as_bytes());
        rd.replace(&name, text)?;
    }
    // OPlus 的 init 在 on fs 里就 `start phoenix_recovery`，这个看门狗到点就
    // `setprop sys.powerctl reboot`（实测约 10 分钟一次）。Skyward 自己管时间，
    // 不需要它：把那行 start 注释掉，service 再加 disabled（否则 class_start
    // default 也会把它拉起来）。
    if let Some(entry) = rd.find(paths::INIT_RC) {
        let quiet = quiet_phoenix(&entry.data);
        if quiet != entry.data {
            rd.replace(paths::INIT_RC, quiet)?;
        }
    }
    // On an unlocked device adbd keeps root when ro.secure is 0 and lets any
    // computer in without authorization when ro.adb.secure is 0; init lets a
    // later line of a property file override an earlier one. update_engine
    // refuses a package built before the recovery itself unless both of the
    // last two are set; the recovery checks packages against the installed
    // system instead.
    let stock_props = &rd
        .find(paths::PROP_DEFAULT)
        .with_context(|| format!("{} is not in the ramdisk", paths::PROP_DEFAULT))?
        .data;
    let mut props = without(stock_props, &BUILD_VERSION);
    props.extend_from_slice(b"\nro.secure=0\nro.adb.secure=0\nro.debuggable=1\nro.ota.allow_downgrade=true\n");
    rd.replace(paths::PROP_DEFAULT, props)?;
    Ok(())
}

fn list(image: &Path) -> Result<()> {
    let img = BootImage::read(image)?;
    let h = &img.header;
    println!(
        "header v{}  kernel {} bytes  ramdisk {} bytes  {:?}",
        h.header_version(),
        img.kernel.len(),
        img.ramdisk.len(),
        h.osversionpatch
    );
    if img.ramdisk.is_empty() {
        return Ok(());
    }
    let rd = Ramdisk::decode(&img.ramdisk)?;
    for e in &rd.entries {
        println!("{:06o} {:>5}:{:<5} {:>10}  {}", e.mode, e.uid, e.gid, e.data.len(), e.name);
    }
    println!("{} entries", rd.entries.len());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lines_that_set_a_name_are_the_only_ones_left_out() {
        let props = b"ro.build.id=TQ\nro.build.version.release=13\nro.build.version.release_or_codename=13\nro.product.name=ishtar\n\
ro.vendor.build.security_patch=2026-10-01\nro.vendor.build.security_patch_level=1\n";
        let out = without(props, &BUILD_VERSION);
        let text = String::from_utf8(out).expect("property files are text");
        assert!(!text.contains("ro.build.version.release=13"));
        assert!(!text.contains("ro.vendor.build.security_patch=2026-10-01"), "the vendor partition's patch level is left out too");
        assert!(text.contains("ro.build.version.release_or_codename=13"), "a longer name is left alone");
        assert!(text.contains("ro.vendor.build.security_patch_level=1"), "a longer name is left alone");
        assert!(text.contains("ro.build.id=TQ") && text.contains("ro.product.name=ishtar"));
    }

    #[test]
    fn the_oplus_supervisor_is_kept_from_starting_and_nothing_else_is_touched() {
        let stock = b"on fs\n\
                   \x20   start servicemanager\n\
                   \x20   start phoenix_recovery\n\
                   \x20   #ifdef OPLUS_FEATURE_PHOENIX_RECOVERY\n\
                   \n\
                   service phoenix_recovery /system/bin/phoenix_recovery\n\
                   \x20   critical\n\
                   \x20   user root\n\
                   \n\
                   service recovery /system/bin/recovery\n\
                   \x20   user root\n\
                   \x20   start phoenix_recovery_tool\n";
        let out = String::from_utf8(quiet_phoenix(stock)).unwrap();
        assert!(out.contains("# Skyward keeps its own time:     start phoenix_recovery\n"), "{out}");
        assert!(out.contains("service phoenix_recovery /system/bin/phoenix_recovery\n    disabled\n    critical\n"), "{out}");
        assert!(out.contains("    start servicemanager\n"), "the service beside it is started as before");
        assert!(out.contains("    start phoenix_recovery_tool\n"), "a longer name is left alone");
        assert_eq!(out.matches("disabled").count(), 1, "{out}");
        let other = b"on boot\n    start recovery\n";
        assert_eq!(quiet_phoenix(other), other, "rules without the supervisor are given back as they are");
    }

    #[test]
    fn the_profiles_name_all_the_recovery_asks_for() {
        let profiles: serde_json::Value = serde_json::from_slice(TASK_PROFILES).expect("the profiles are JSON");
        let names = |key: &str| -> Vec<String> {
            profiles[key].as_array().expect("a list").iter().map(|p| p["Name"].as_str().expect("a name").to_string()).collect()
        };
        let (plain, aggregate) = (names("Profiles"), names("AggregateProfiles"));
        // What libprocessgroup asks for when a program sets its scheduling
        // policy, and what the recovery's own init scripts give logd.
        let asked = [
            "SCHED_SP_DEFAULT",
            "SCHED_SP_BACKGROUND",
            "SCHED_SP_FOREGROUND",
            "SCHED_SP_TOP_APP",
            "SCHED_SP_SYSTEM",
            "SCHED_SP_RT_APP",
            "CPUSET_SP_DEFAULT",
            "CPUSET_SP_BACKGROUND",
            "CPUSET_SP_FOREGROUND",
            "CPUSET_SP_TOP_APP",
            "CPUSET_SP_SYSTEM",
            "CPUSET_SP_RESTRICTED",
            "BlkIOBackground",
            "BlkIOForeground",
            "ServiceCapacityLow",
        ];
        for name in asked {
            assert!(plain.iter().chain(&aggregate).any(|n| n == name), "{name} is missing");
        }
        for a in profiles["AggregateProfiles"].as_array().expect("a list") {
            for part in a["Profiles"].as_array().expect("a list") {
                let part = part.as_str().expect("a name");
                assert!(plain.iter().any(|n| n == part), "{} is made of {part}, which is not a profile", a["Name"]);
            }
        }
    }

    #[test]
    fn the_partition_is_as_large_as_a_stock_image_ending_in_its_footer() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("recovery.img");
        let mut whole = vec![0u8; 8192];
        whole[8192 - 64..8192 - 60].copy_from_slice(b"AVBf");
        std::fs::write(&path, &whole).unwrap();
        assert_eq!(partition_size(&path).unwrap(), 8192);
        std::fs::write(&path, &whole[..8000]).unwrap();
        assert!(partition_size(&path).is_err(), "an image cut short of its partition's end");
        std::fs::write(&path, b"AVBf").unwrap();
        assert!(partition_size(&path).is_err(), "too short to end in a footer");
    }

    #[test]
    fn a_file_without_a_last_newline_keeps_its_last_line() {
        let out = without(b"a=1\nro.build.version.release=13", &BUILD_VERSION);
        assert_eq!(out, b"a=1\n");
        let kept = without(b"a=1\nb=2", &BUILD_VERSION);
        assert_eq!(kept, b"a=1\nb=2");
    }
}
