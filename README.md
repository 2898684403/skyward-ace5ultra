<p align="center">
  <img src="assets/hero.jpg" width="420" alt="Skyward Recovery">
</p>

# Skyward · OnePlus Ace 5 Ultra (PLC110)

**English:** A port of [Skyward](#致谢) — a recovery written in Rust from scratch — to the
OnePlus Ace 5 Ultra (PLC110, MediaTek Dimensity 9400+), plus a fully sandboxed
implementation of the cloud-Genshin browser runtime (AERA / WPE WebKit).

简体中文说明见下。

---

## 简介

本仓库是 Skyward recovery 在 **OnePlus Ace 5 Ultra（PLC110 / 一加 Ace 5 至尊版）** 上的移植，
并新增了 **「云原神」浏览器**：在 recovery 环境里以强沙箱方式运行 AERA 浏览器运行时
（WPE WebKit），画面经共享内存直铺屏幕，触摸按网页视口换算回传，不需要 X11，也不往
data 分区装几百 MB 的 Chromium。

| 项 | 值 |
|---|---|
| 设备 | OnePlus Ace 5 Ultra（PLC110 / OP60EDL1） |
| SoC | MediaTek 天玑 9400+（MT6991），GPU Immortalis-G925 |
| WiFi | MT6653 |
| 原厂系统 | ColorOS 16（`PLC110_16.0.8.300(CN01)`），内核 6.6.118 |
| 槽位 | A/B，无独立 recovery 分区（recovery 装在 `vendor_boot`） |

## 当前状态

### ✅ 已实现（实测通过）

- **启动链**：vendor_boot 替换方式启动；MTK dtb 大端尺寸修正；lk vendor_ramdisk 64 MB
  上限下的字体子集化（20 MB → 2.4 MB）；背光双路径探测
- **数据解密**：Trustonic TEE（`tee.rc` / `trustonic.rc`）内联进 recovery ramdisk，
  keymint / gatekeeper 经 VINTF 正常拉起，锁屏密码可解 `/data`
- **WiFi**：MT6653 全链路（`system_dlkm`/`vendor`/`vendor_dlkm`/`vendor_boot` 模块链、
  `wmt_loader`、`/dev/wmtWifi` 上电、`inet` 组），实测 DHCP + 外网连通
- **recovery 常规能力**：沿用上游 Skyward（双系统、备份恢复、文件管理器、终端、MTP 等）
- **云原神浏览器沙箱**：完整重写了 AERA `aera-browser-worker` 的启动沙箱
  （`crates/skyward-browser`）——
  - mount namespace jail + chroot，`/` 为 **root 属主 0755 的只读 tmpfs**，
    runtime 内容逐目录 bind 并 remount ro
  - `uid/gid = 99090`，`NO_NEW_PRIVS=1`，seccomp filter，capability bounding set 全清
  - 通过 worker 自检的全部 11 项安全检查（详见
    [移植笔记](docs/porting-notes-plc110.md#aera-browser-worker-的权限检查)）
  - fd 3 = 共享内存 memfd（`0x114DB00`，双帧槽）、fd 4 = `SOCK_SEQPACKET` IPC
  - `LD_PRELOAD` hook 调整导航策略；stderr 全量回传用于诊断
- **诊断设施**：子进程 stderr 捕获、jail 内探测行（uid/nnp/seccomp/dumpable/fd 状态）、
  dev 节点 bind 失败带 errno 上报

### ColorOS 16 软渲染移植（待真机验证）

从 `skyward-ace5ultra-main-src-20261202.tar.gz` 的 ColorOS 17 版本移植了 Zink + lavapipe、
KMS 直写和触摸坐标换算。保留原有云原神入口、C16 设备配置、WiFi 和解密流程。
目前已完成 ARM64 编译、镜像打包和本地依赖解包验证。真机首帧、触摸和持续播放仍需测试。

首次启动浏览器需要联网获取 9 个固定版本的 Alpine 包。也可以提前将这些包放入
`/data/local/tmp/skyward-browser/gfx-cache/`。文件名与 SHA-256 见 `crates/skyward-browser/src/gfx.rs`。
镜像站若下架旧版本，请使用匹配的离线包。运行时和图形库均可复用。

### ❌ 未实现 / 待办

- 硬件 GPU 加速：MTK DRM 未暴露 render node（`/dev/dri/renderD128` 不存在），
  需要内核侧支持；Mali 用户态（panvk）亦不在 runtime 内
- 硬件视频解码（当前openh264 软解；云原神本身是服务端渲染的视频流，软解可用但占 CPU）
- 音频输出（AERA 运行时的 speaker 通路未接）
- 下载目录 / cookie / profile 持久化（`downloads_dir` / `profile_dir` 尚未接真实存储）
- 软渲染性能调优（1080×2100 软渲帧率有限）
- recovery 常规功能（备份/恢复/MTP/OTA 安装）在 PLC110 上的全面回归测试
- 上游支持的其他设备未在真机验证（`devices/*.toml` 沿用上游）

## 构建

环境：Linux 或 WSL2 Ubuntu、Rust（`rust-toolchain.toml` 钉住 1.100.0）、
`cargo-ndk`、Android NDK（默认假定 `~/build/ndk`，可用 `ANDROID_NDK_HOME` 覆盖）、
一台同型号设备的 **原厂 `vendor_boot` 镜像**（打包基底，假定 `~/build/vb.img`，可用
`STOCK_VB` 覆盖）。

```bash
scripts/build.sh            # 产物 out/plc110-*.img（vendor_boot 替换镜像）
```

`scripts/build.sh` 默认启用 `--plc110-render`。打包器只对已核对的 C16 原厂策略增加
`recovery` 域的 `execmem` 权限，供 Mesa JIT 使用。权限覆盖该域的所有进程。
策略摘要不匹配时构建会停止。设置 `PLC110_RENDER=0` 可保留原厂策略，软渲染可能无法启动。

字体子集再生成（换 UI 文案后）：

```bash
scripts/subset_font.py      # MiSansVF.ttf → MiSans-subset.ttf（UI 文案 + GB2312 一级汉字 + ASCII）
```

## 刷入与恢复

```bash
# 刷入 Skyward（vendor_boot_b；P 正常、O 用于日常系统）
adb reboot bootloader
fastboot flash vendor_boot_b out/plc110-*.img
fastboot reboot recovery

# 恢复原厂 recovery：刷回原厂 vendor_boot
# 恢复原厂内核：刷回原厂 boot（64 MB）
```

fastboot 不可用时走 BROM 深刷（`mtkclient`）：

```bash
python mtk.py w vendor_boot_b out/plc110-*.img
```

> ⚠️ **刷机有风险**：请确认镜像版本与设备匹配后再操作。本仓库作者不对变砖负责，
> 但 PLC110 支持 BROM 深刷救砖。

## 设备移植笔记

PLC110 逆向/移植过程中的关键结论（MTK dtb 大端、lk ramdisk 上限、Trustonic 内联、
WiFi 模块链、AERA worker 11 项权限检查等）整理在
[docs/porting-notes-plc110.md](docs/porting-notes-plc110.md)。

## 目录结构

```
├── crates/
│   ├── skyward/             # recovery 主程序（含云原神入口 src/browser.rs）
│   ├── skyward-browser/     # AERA 浏览器运行时：runtime 下载/沙箱/IPC 协议/hook
│   ├── skyward-pack/        # 镜像打包（recovery/vendor_boot）
│   ├── skyward-bootimg/     # bootimg/vendor_boot 解包重组（含 MTK dtb 修正）
│   ├── skyward-sys/         # 系统底层（ueventd、挂载、服务）
│   └── …                    # 上游其余 crate（备份、加密、MTP、UI 等 26 个）
├── devices/plc110.toml      # PLC110 设备描述（分区、服务、模块、TEE）
├── resources/fonts/         # MiSans（含 ramdisk 子集）+ KirkMono（OFL）
├── scripts/                 # 构建 / 字体子集脚本
├── docs/                    # PLC110 移植笔记
└── .github/                 # 上游 CI
```

## 致谢

- **Skyward** —— 本仓库基于的上游 recovery 项目（GPL-3.0），地址见上游发布渠道
- [AERA-Plugins/browser](https://github.com/AERA-Plugins/browser) —— 云原神浏览器运行时
- 小米 MiSans 字体、KirkMono 字体（SIL OFL）

## 许可

GPL-3.0-or-later，见 [LICENSE](LICENSE)。MiSans 字体版权归小米所有，遵循其官方许可使用。
