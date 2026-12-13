# PLC110 移植笔记

> OnePlus Ace 5 Ultra（PLC110，MT6991 天玑 9400+，ColorOS 16）移植过程中的关键结论。
> 每条都是实测踩出来的，供后续适配其他 MTK 机型参考。

## 分区与启动

- 无独立 recovery 分区：Skyward 打包成 **vendor_boot 替换镜像**，`fastboot flash vendor_boot_b`。
  原厂 vendor_boot 96 MiB、boot 64 MiB，A/B 槽位，日常系统在另一槽，可互刷回退。
- **MTK dtb 头里的 size 字段是大端**，且长度按「0x40 头 + FDT 整块」计算（PLC110 实测
  540944）。修正位置：`crates/skyward-bootimg/src/vendor.rs`。
- **lk 的 vendor_ramdisk 上限约 64 MB**：全量 MiSans（20 MB）塞进去直接黑屏。
  解法是把 UI 文案 + GB2312 一级汉字 + ASCII 子集化到 2.4 MB（`scripts/subset_font.py`）。
- 背光节点探测做双路径 + `normal_max` 回退（`crates/skyward/src/ui.rs`）。
- `ro.build.version.release` 等系统属性在 recovery 环境设不上，**允许失败**，不要让
  启动步骤因此中断（`crates/skyward/src/main.rs`）。

## 解密 / TEE

- 原厂 recovery 的 init 里**没有任何 Trustonic 服务**，且 `import /vendor/etc/init/*.rc`
  不可用——init 解析 rc 时 `/vendor` 还没挂载。
- 解法：把 `tee.rc` / `trustonic.rc` 的**内容内联**进 ramdisk 的
  `init.recovery.mt6991.rc`（`crates/skyward-pack/src/main.rs`），并给每条服务
  `seclabel u:r:recovery:s0`——`/vendor` 的文件在 recovery 策略下标签是 `rootfs`，
  没有 seclabel init 会拒绝启动。
- keymint / gatekeeper 由 Skyward 的 `[[service]]` 启动，保证进 VINTF 描述。

## WiFi（MT6653）

- 原厂 `cfg80211.ko` 与自编译内核 CRC 不匹配 → **用回原厂内核**即可。
- 模块搜索路径：`rfkill` 在 `/system_dlkm/lib/modules`（不是上游写的 flatten 目录）。
- `[modules] sources` 顺序必须是 `system_dlkm, vendor, vendor_dlkm, vendor_boot`。
- `wmt_loader` **不能标 `oneshot`**（不退出，会卡 logo），也不能不启动。
- `/dev/wmtWifi` 写 `1` 上电（`devices/plc110.toml` 的 `writes`）。
- `wlan_assistant` 需要 `inet` 组 → `crates/skyward-sys/src/ueventd.rs` 的 `ACCOUNTS`
  补 `("inet", 3003)`。

## 杂项

- `/vendor/lib64` 优先会加载错 `libbinder_ndk.so` → 链接路径 **system 优先**。
- init.rc 只 `class_start default`，自定义服务要放 default class 或显式 start。
- `Ramdisk::find/replace` 是字符串精确匹配，路径**不带前导 `/`**；重编码 ramdisk 会丢
  文件（实测 PLATFORM 658→627），尽量别重编码。
- `/sdcard` 需要解锁（`ro.crypto.state=encrypted`），且原厂导出的文件夹名可能是
  `" 1"`（前导空格）。
- `trackpoint_event_work` 每毫秒刷 dmesg，会把 skyward 日志冲掉——调试时用
  `dmesg -w | grep` 实时抓。`dmesg -c` 需要 root，shell 清不掉。

## AERA browser worker 的权限检查

`aera-browser-worker`（musl，动态链 `libWPEWebKit-2.0.so.1`）在 `main` 入口做自检，
不满足即以 `EX_CONFIG (78)` 退出。完整检查清单（对 `0x18964` 处检查函数的完整反汇编结果，
此前只被发现了一半）：

| # | 检查 | 不满足时的结果 |
|---|---|---|
| 1 | `argc == 2` 且 `argv[1] == "--isolated-ipc-v1"` | 78 |
| 2 | `getuid/geteuid/getgid/getegid == 99090` | 78 |
| 3 | `prctl(PR_GET_NO_NEW_PRIVS) == 1` | 78 |
| 4 | `prctl(PR_GET_SECCOMP) == 2`（filter 模式） | 78 |
| 5 | `getenv("WEBKIT_DISABLE_SANDBOX_THIS_IS_DANGEROUS") == NULL` | 78 |
| 6 | `capset`（V3，pid=0，全零，syscall 90）必须成功 | 78 |
| 7 | `PR_CAPBSET_READ(0..40)` 全部返回 0（bounding set 全清；注意 **READ=23**，不是 DROP=24） | 78 |
| 8 | `stat("/")`：`st_uid == 0` 且 `mode & 0777 == 0755`（检查路径就是 `"/"`，字符串在 rodata 0x49be） | 78 |
| 9 | `statfs("/")`：`f_type` 必须是 **TMPFS(0x1021994) 或 RAMFS(0x858458f6)** | 78 |
| 10 | `statvfs("/")`：`f_flag` 必须带 **ST_RDONLY** | 78 |
| 11 | `lstat("/data" "/dev/block" "/sys" "/proc/1")` 全部 ENOENT（指针表 0x2a230，PIE 重定位 addend） | 78 |
| 12 | worker 自己 `prctl(PR_SET_DUMPABLE, 0)`（PR_SET_DUMPABLE=4，无需 launcher 参与） | — |

后续 fd 检查（不满足走另一错误分支，非 78）：fd 3 必须 `fstat` 为普通文件且
`st_size == 0x114DB00`（1080×2100 RGBA 双帧槽），fd 4 必须 `SOCK_SEQPACKET`
（`getsockopt SO_TYPE == 5`），`fcntl(4, F_SETFD, FD_CLOEXEC)` 必须成功。

## 沙箱实现要点（crates/skyward-browser/src/sandbox.rs）

- **`/` 必须是只读 tmpfs**：jail 目录挂 `mode=0755,uid=0,gid=0,size=16m` 的 tmpfs，
  runtime（解压在 /data 上）顶层目录（etc/lib/usr）逐个 bind 进去并各自 remount ro，
  最后 jail 根统一 `MS_BIND|MS_REMOUNT|MS_RDONLY`。从 /data 整体 bind 当 `/` 时
  f_type 是 ext4/f2fs，第 9/10 条检查必挂——这就是 78 的根因。
- fd 搬运：`dup2(memfd, 3)` / `dup2(sock, 4)` 之后**原 fd 不能连 3/4 一起关**
  （socketpair 的那一端很可能本来就叫 4，`dup2(4,4)` 是空操作，再 close(4) 就把
  worker 的 IPC 端关了）。
- jail 内没有 `/dev/kmsg`：chroot 之后的诊断输出走**父进程的 stderr pipe**
  （父进程 `take_stderr` 能读出来）；chroot 之前的失败可以直接 `fail_child` 带 errno。
- **extra-libs** 只安装清单中的 14 个文件。校验 SHA-256 后，在挂载只读目录前将库硬链接到
  rootfs 的 `usr/lib`，ICD 描述放入 `usr/share/vulkan/icd.d`。跨文件系统时改用复制。
- C16 的两个 ramdisk 分片使用相同的 `sepolicy`。用 libsepol 解析此版本后，确认 recovery
  类型编号为 1149，process 类编号为 2，execmem 权限编号为 26。打包器校验完整策略摘要后，
  只修改这条 allow 记录的第 25 位（从零计）。其他版本需要重新核对。
- 用 `SKYWARD_GFX_APKS=/path/to/apks cargo test --release -p skyward-browser unpack_cached_packages -- --ignored`
  可离线验证 9 个包和 14 个解出文件的摘要。
- runtime（AERA 官方 v1.5.6）是**高通专用栈**：freedreno ICD + kgsl/ion。MTK 机型
  硬件 Vulkan 不存在，软渲染用 Alpine 的 lavapipe（同为 musl，兼容）。
