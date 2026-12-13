//! 软件渲染后端：给浏览器补一套 lavapipe（Mesa 的 CPU Vulkan 实现）。
//!
//! 运行时（`runtime.xz`）自带的图形栈是给高通准备的：`usr/lib/dri/` 里只有
//! `zink_dri.so`，Vulkan ICD 只有 `freedreno_icd.json`，而且那个 gallium
//! 构建里 llvmpipe / softpipe 的实现被裁掉了（`__driDriverGetExtensions_swrast`
//! 一个都没有）。PLC110 是天玑 9400+，既没有 freedreno 也没有可用的 DRM
//! render node，于是 Zink 的 `vkCreateInstance` 直接失败，surfaceless EGL
//! 拿不到显示，worker 在 `Could not create surfaceless EGL display` 处退出。
//!
//! 这里从 Alpine 的 aarch64 仓库取 9 个 apk，解出 14 个文件落到
//! `work_dir/extra-libs`；`sandbox::ChildMounts` 会把它们 bind 进 jail 的
//! `/usr/lib` 和 `/usr/share/vulkan/icd.d`，于是 `VK_ICD_FILENAMES` 指的那个
//! `lvp_icd.aarch64.json` 真的存在了，Zink 就能从 lavapipe 起一个 Vulkan
//! 设备，surfaceless EGL 也就通了。
//!
//! 为什么不塞进 ramdisk：`libLLVM.so.23.1` 一个就 177 MB，xz 压缩后仍有
//! 40 MB，而 lk 给的 vendor_ramdisk 上限约 59 MB（实测 58.84 MiB 已经贴着
//! 天花板）。所以按需下载，解一次留在 data 上，下次进浏览器直接用。
//!
//! llvmpipe 要靠 JIT 生成代码，需要可执行内存；recovery 域原本没有
//! `execmem`，镜像里的 `sepolicy` 已经补了这一条（见 `skyward-pack`），
//! 否则 Mesa 会打印 `llvmpipe: JIT is not permitted in this process`。

use anyhow::{Context, Result, bail, ensure};
use flate2::read::MultiGzDecoder;
use sha2::{Digest, Sha256};
use skyward_net::download::{self, Progress, Sum};
use skyward_net::http::{self, Servers};
use std::fs::{self, File};
use std::io::{BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

/// 放下载下来的 apk 的目录名（在 `work_dir` 下）。
const CACHE: &str = "gfx-cache";
/// 放解出来的库的目录名；`sandbox` 认的就是这个名字。
const LIBS: &str = "extra-libs";

/// Alpine 的 aarch64 仓库。三个镜像轮流试：阿里云最快，官方 CDN 最全，
/// 清华那份缺 `eudev-libs` 的当前版本，所以排最后。
const MIRRORS: [&str; 3] = [
    "https://mirrors.aliyun.com/alpine/edge/main/aarch64",
    "https://dl-cdn.alpinelinux.org/alpine/edge/main/aarch64",
    "https://mirrors.tuna.tsinghua.edu.cn/alpine/edge/main/aarch64",
];

/// 一次下载尝试的等待上限。
const DOWNLOAD_RETRIES: u32 = 3;

/// 一个 apk 里要的一个文件：包内路径、落地到 `extra-libs` 的名字、sha256。
///
/// 落地名必须是运行时真正 `dlopen` 的那个 soname（`libudev.so.1`，不是
/// `libudev.so.1.6.3`）：`ChildMounts` 按文件名平铺挂进 `/usr/lib`，软链
/// 保留不下来。
struct Wanted {
    /// apk 里 tar 成员的路径（不带前导 `/`）。
    member: &'static str,
    /// 落进 `extra-libs` 的文件名。
    name: &'static str,
    /// 落地文件的 sha256。
    sha256: &'static str,
}

/// 一个要下载的 apk。
struct Package {
    /// 文件名，同时也是镜像路径的最后一段。
    apk: &'static str,
    /// apk 的字节数，用来在下载前估进度。
    size: u64,
    /// apk 的 sha256。
    sha256: &'static str,
    /// 这个包里要的文件。
    wants: &'static [Wanted],
}

const PACKAGES: [Package; 9] = [
    Package {
        apk: "mesa-vulkan-swrast-26.3.1-r0.apk",
        size: 2_674_996,
        sha256: "8809c7478004ff9de80a895912857b048605d2add4c524c3fa138460acb975e9",
        wants: &[
            Wanted {
                member: "usr/lib/libvulkan_lvp.so",
                name: "libvulkan_lvp.so",
                sha256: "0c2061c8b59a1916d9441e5d774daa42c5be7270331398bf67adfed9445bc45b",
            },
            Wanted {
                member: "usr/share/vulkan/icd.d/lvp_icd.aarch64.json",
                name: "lvp_icd.aarch64.json",
                sha256: "57498054ca327013beec0c1c51d95656ac735a2bc86f67b3697b73c1eaf9c75f",
            },
        ],
    },
    Package {
        apk: "llvm23-libs-23.1.6-r0.apk",
        size: 64_343_823,
        sha256: "bc2f897ab95575e6dea889da77873cc2d734e6a3ed23802db39340a5ea2394df",
        wants: &[Wanted {
            member: "usr/lib/libLLVM.so.23.1",
            name: "libLLVM.so.23.1",
            sha256: "866d77c3fd350dba0b575e4782ee11ec68caad62ec21c0c8cfe7514033adfdc4",
        }],
    },
    Package {
        apk: "spirv-tools-1.4.357.0-r0.apk",
        size: 1_928_924,
        sha256: "e43ca5cd475f20d420fffcc8c066bbd8eee36adfe7a397210fad2064f6995990",
        wants: &[Wanted {
            member: "usr/lib/libSPIRV-Tools.so",
            name: "libSPIRV-Tools.so",
            sha256: "e04afa3bf0638bf32b727ae1379c07ec3b1c6db9639884b37e4230207e4affb1",
        }],
    },
    Package {
        apk: "libxcb-1.17.0-r2.apk",
        size: 261_275,
        sha256: "a7c15a9808e6158505ef3484b7371854b49ef9da6cb18d208e70f28d1261422b",
        wants: &[
            Wanted {
                member: "usr/lib/libxcb-randr.so.0.1.0",
                name: "libxcb-randr.so.0",
                sha256: "b7cd4d5aa230015f762ec7c5f8366ac712576aa4681f9de8723424e4b6ba42a9",
            },
            Wanted {
                member: "usr/lib/libxcb-dri3.so.0.1.0",
                name: "libxcb-dri3.so.0",
                sha256: "7a13ee62bb6ba1e255c97a22a34638f832ef8fb8c71ec999859834531d94d65c",
            },
            Wanted {
                member: "usr/lib/libxcb-present.so.0.0.0",
                name: "libxcb-present.so.0",
                sha256: "ed512cfb90b32b803dea50c67032370847f54e2727e70c7efc02c5069e74684a",
            },
            Wanted {
                member: "usr/lib/libxcb-xfixes.so.0.0.0",
                name: "libxcb-xfixes.so.0",
                sha256: "b6f5aafd8faf8d8aca1f148670306e774fed60a5f3287a5ea8be48f6a65ca94d",
            },
            Wanted {
                member: "usr/lib/libxcb-sync.so.1.0.0",
                name: "libxcb-sync.so.1",
                sha256: "d78a86bc197196399f8536d0b532673c9f96d673a7f8a5fa7dcda8fe67b9c5a4",
            },
        ],
    },
    Package {
        apk: "libx11-1.8.14-r0.apk",
        size: 869_459,
        sha256: "ef3636ac63a5151ec4d7a0d8af732b30a098aab64b9b38c93da137fa2e0251f5",
        wants: &[Wanted {
            member: "usr/lib/libX11-xcb.so.1.0.0",
            name: "libX11-xcb.so.1",
            sha256: "6b021dedffdff5f6c8b440ac79a8124ffea42cbfff339659415852ff94b45af6",
        }],
    },
    Package {
        apk: "libxshmfence-1.3.3-r0.apk",
        size: 4_281,
        sha256: "5c6cf151457d89bc396bb23e7d174c5da1d164d23042fd223c23fdf2f0498102",
        wants: &[Wanted {
            member: "usr/lib/libxshmfence.so.1.0.0",
            name: "libxshmfence.so.1",
            sha256: "d216be171827869d4562474e67049fa2f28304c83662d4b1b8a572cb01374b36",
        }],
    },
    Package {
        apk: "wayland-libs-client-1.26.0-r0.apk",
        size: 23_616,
        sha256: "8a31a094b379198ca621ff6f62be2faba0d000b715e5b634154e3ff326d4114a",
        wants: &[Wanted {
            member: "usr/lib/libwayland-client.so.0.26.0",
            name: "libwayland-client.so.0",
            sha256: "e64dc6929fda884045ba28e1b453859afeb9b8892ffd092a43f73d4d17e37718",
        }],
    },
    Package {
        apk: "libdisplay-info-0.3.0-r1.apk",
        size: 80_147,
        sha256: "cc792a5b9331272ee66362366ec4960c50232a2fe017f5265129b72f19b6ee78",
        wants: &[Wanted {
            member: "usr/lib/libdisplay-info.so.0.3.0",
            name: "libdisplay-info.so.3",
            sha256: "87c7bc8536685b37399ca0aa2aef0d6614db51ee9e1cbd43e657a43858c3f108",
        }],
    },
    Package {
        apk: "eudev-libs-3.2.14-r8.apk",
        size: 26_471,
        sha256: "accc2534393cc2e04cdf341dbbf2fa7946c45c9322a8d2c46f2dd12e042c98bf",
        wants: &[Wanted {
            member: "usr/lib/libudev.so.1.6.3",
            name: "libudev.so.1",
            sha256: "5de02214757d638ce3f7f6a76ef80b417b27b627d67758ea221779699fef61d2",
        }],
    },
];

/// 准备好的进度，给界面画一行字用。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GfxStage {
    /// 先看 data 上是不是已经解好了。
    Checking,
    /// 正在取第 `package` 个包（0 起），已下 `done` / 共 `total` 字节。
    Downloading { package: usize, done: u64, total: u64 },
    /// 正在往 `extra-libs` 里落文件。
    Unpacking,
}

/// 一共要取几个包（界面上的「第几个 / 共几个」用）。
pub fn package_count() -> usize {
    PACKAGES.len()
}

/// 确保 `work_dir/extra-libs` 里躺着整套 lavapipe，返回它的路径。
///
/// 已经齐了就直接返回，不联网；缺什么补什么，补完才算数（每个文件都按
/// 上面的 sha256 核对过，被截断或者被换掉的库不会拿去跑）。
pub fn ensure_extra_libs(
    work_dir: &Path,
    servers: &Servers,
    stop: &AtomicBool,
    on_stage: &mut dyn FnMut(GfxStage),
) -> Result<PathBuf> {
    let libs = work_dir.join(LIBS);
    on_stage(GfxStage::Checking);
    if ready(&libs) {
        return Ok(libs);
    }

    let cache = work_dir.join(CACHE);
    fs::create_dir_all(&cache).with_context(|| format!("make {}", cache.display()))?;
    fs::create_dir_all(&libs).with_context(|| format!("make {}", libs.display()))?;

    for (index, package) in PACKAGES.iter().enumerate() {
        if stop.load(Ordering::Relaxed) {
            bail!("the browser was closed while its software renderer was being fetched");
        }
        if package.wants.iter().all(|want| file_is(&libs.join(want.name), want.sha256)) {
            continue;
        }
        let apk = cache.join(package.apk);
        if !apk_is(&apk, package.sha256) {
            let _ = fs::remove_file(&apk);
            fetch_package(servers, package, &apk, index, stop, on_stage)?;
        }
        on_stage(GfxStage::Unpacking);
        for want in package.wants {
            let dest = libs.join(want.name);
            if file_is(&dest, want.sha256) {
                continue;
            }
            let _ = fs::remove_file(&dest);
            extract(&apk, want, &dest, stop)
                .with_context(|| format!("take {} out of {}", want.name, package.apk))?;
        }
        // apk 只是中间产物，落地文件核对过就可以扔掉，省 data 的空间。
        let _ = fs::remove_file(&apk);
    }

    ensure!(ready(&libs), "the software renderer did not come out whole");
    Ok(libs)
}

#[cfg(any(test, target_os = "android"))]
pub(crate) fn library_names() -> impl Iterator<Item = &'static str> {
    PACKAGES.iter().flat_map(|package| package.wants).map(|want| want.name)
}

fn ready(libs: &Path) -> bool {
    PACKAGES.iter().flat_map(|package| package.wants).all(|want| file_is(&libs.join(want.name), want.sha256))
}

fn apk_is(path: &Path, sha256: &str) -> bool {
    file_is(path, sha256)
}

/// 一个文件的 sha256 是不是这个值（不存在、读不动都算不是）。
fn file_is(path: &Path, sha256: &str) -> bool {
    if !path.symlink_metadata().is_ok_and(|meta| meta.is_file()) { return false; }
    let Ok(file) = File::open(path) else {
        return false;
    };
    let mut reader = BufReader::with_capacity(1 << 20, file);
    let mut hash = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => hash.update(&buf[..n]),
            Err(_) => return false,
        }
    }
    hex::encode(hash.finalize()) == sha256
}

/// 取一个 apk：三个镜像挨个试，每个镜像再按 `DOWNLOAD_RETRIES` 重试。
fn fetch_package(
    servers: &Servers,
    package: &Package,
    dest: &Path,
    index: usize,
    stop: &AtomicBool,
    on_stage: &mut dyn FnMut(GfxStage),
) -> Result<()> {
    let sum = Sum::Sha256(package.sha256.to_string());
    let mut last = None;
    for mirror in MIRRORS {
        let url = format!("{mirror}/{}", package.apk);
        for attempt in 1..=DOWNLOAD_RETRIES {
            if stop.load(Ordering::Relaxed) {
                bail!("the browser was closed while its software renderer was being fetched");
            }
            let agent = http::agent(servers.clone());
            let res = download::fetch(&agent, &url, dest, &sum, stop, &mut |p| match p {
                Progress::Checking { done, total } | Progress::Downloading { done, total } => {
                    on_stage(GfxStage::Downloading {
                        package: index,
                        done,
                        total: if total == 0 { package.size } else { total },
                    });
                }
            });
            match res {
                Ok(()) => return Ok(()),
                Err(e) => {
                    let _ = fs::remove_file(download::partial(dest));
                    last = Some(format!("{url} (attempt {attempt}): {e:#}"));
                    if attempt < DOWNLOAD_RETRIES {
                        std::thread::sleep(std::time::Duration::from_secs(2));
                    }
                }
            }
        }
    }
    bail!(
        "could not fetch {}: {}",
        package.apk,
        last.unwrap_or_else(|| "no mirror answered".into())
    )
}

/// 从 apk 的 tar 数据块里取出一个成员，边写边算摘要。
///
/// Alpine 的 apk 是一个 gzip 流包着 tar，`tar` 成员路径不带前导 `/`；
/// 里面大量是软链，我们只认普通文件，所以按后缀匹配而不是精确相等。
fn extract(apk: &Path, want: &Wanted, dest: &Path, stop: &AtomicBool) -> Result<()> {
    let file = File::open(apk).with_context(|| format!("open {}", apk.display()))?;
    let mut archive = tar::Archive::new(MultiGzDecoder::new(BufReader::new(file)));
    let mut buf = vec![0u8; 1 << 20];
    for entry in archive.entries().context("read the apk's tar")? {
        let mut entry = entry.context("read a tar member")?;
        let path = entry.path().context("a tar member's name")?.to_string_lossy().into_owned();
        if !entry.header().entry_type().is_file() || path.trim_start_matches("./") != want.member {
            continue;
        }
        let mut out = File::create_new(dest).with_context(|| format!("make {}", dest.display()))?;
        let mut hash = Sha256::new();
        loop {
            if stop.load(Ordering::Relaxed) {
                drop(out);
                let _ = fs::remove_file(dest);
                bail!("the browser was closed while its software renderer was being unpacked");
            }
            let n = entry.read(&mut buf).context("read a tar member's bytes")?;
            if n == 0 {
                break;
            }
            hash.update(&buf[..n]);
            out.write_all(&buf[..n]).with_context(|| format!("write {}", dest.display()))?;
        }
        out.flush()?;
        let got = hex::encode(hash.finalize());
        if got != want.sha256 {
            drop(out);
            let _ = fs::remove_file(dest);
            bail!("{} came out as {got}, wanted {}", want.name, want.sha256);
        }
        return Ok(());
    }
    bail!("{} does not hold {}", apk.display(), want.member)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires SKYWARD_GFX_APKS containing the nine pinned packages"]
    fn unpack_cached_packages() -> Result<()> {
        let cache = PathBuf::from(std::env::var_os("SKYWARD_GFX_APKS").expect("set SKYWARD_GFX_APKS"));
        let temp = tempfile::tempdir()?;
        let stop = AtomicBool::new(false);
        for package in &PACKAGES {
            let apk = cache.join(package.apk);
            ensure!(apk_is(&apk, package.sha256), "bad package {}", apk.display());
            for want in package.wants {
                extract(&apk, want, &temp.path().join(want.name), &stop)?;
            }
        }
        assert!(ready(temp.path()));
        Ok(())
    }

    #[test]
    fn every_library_lands_under_the_name_the_runtime_asks_for() {
        for package in PACKAGES.iter() {
            for want in package.wants {
                assert!(
                    want.name.contains(".so") || want.name.ends_with(".json"),
                    "{} is neither a library nor an ICD description",
                    want.name
                );
                assert!(
                    !want.name.contains('/'),
                    "{} would be mounted flat, so it cannot hold a path",
                    want.name
                );
                assert_eq!(want.sha256.len(), 64, "{} wants a sha256", want.name);
                assert!(want.member.starts_with("usr/"), "{} names a path in the apk", want.member);
            }
        }
    }

    #[test]
    fn the_set_covers_what_lavapipe_needs_and_nothing_more() {
        let names: Vec<&str> = library_names().collect();
        assert_eq!(names.len(), 14, "fourteen files, got {names:?}");
        // 运行时自带的不该再下一份：带了就是白白多几十 MB。
        for have in [
            "libz.so.1",
            "libzstd.so.1",
            "libdrm.so.2",
            "libexpat.so.1",
            "libxcb.so.1",
            "libxcb-shm.so.0",
            "libstdc++.so.6",
            "libgcc_s.so.1",
            "libffi.so.8",
            "libxml2.so.2",
        ] {
            assert!(!names.contains(&have), "{have} already ships with the runtime");
        }
    }

    #[test]
    fn the_icd_description_is_what_points_the_loader_at_lavapipe() {
        let icd = PACKAGES
            .iter()
            .flat_map(|p| p.wants.iter())
            .find(|w| w.name.ends_with(".json"))
            .expect("one ICD description");
        assert_eq!(icd.name, "lvp_icd.aarch64.json");
        assert_eq!(
            icd.member, "usr/share/vulkan/icd.d/lvp_icd.aarch64.json",
            "the sandbox mounts .json files into that folder by name"
        );
    }
}
