//! 云原神：在沙箱里跑 WebKit（aera-browser-worker），从共享内存收画面帧，
//! 直接铺到屏幕上，触摸按网页视口换算成坐标回传。

use crate::input::{Event, Inputs};
use anyhow::{Context, Result, ensure};
use skyward_browser::gfx::GfxStage;
use skyward_browser::protocol::{HEIGHT, Kind, Message, WIDTH};
use skyward_browser::runtime::{self, PrepareStage};
use skyward_browser::sandbox::{BrowserSession, LaunchConfig};
use skyward_net::http::Servers;
use skyward_ui::app::{Key, Touch};
use skyward_ui::{Canvas, Fonts, Rgba, Surface};
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

/// 云原神的手机版页面。
const HOME_URL: &str = "https://ys.mihoyo.com/cloud/";

fn work_dir() -> Result<&'static Path> {
    let data = Path::new("/data");
    let work = Path::new("/data/local/tmp/skyward-browser");
    if skyward_block::mount::is_mount_point(data)?
        && skyward_block::mount::space(data).is_ok_and(|space| space.available > 0)
        && std::fs::create_dir_all(work).is_ok()
        && std::fs::metadata(work).is_ok_and(|meta| !meta.permissions().readonly())
    {
        return Ok(work);
    }
    let temporary = Path::new("/tmp/skyward-browser");
    match std::fs::DirBuilder::new().mode(0o700).create(temporary) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            let meta = temporary.symlink_metadata()?;
            ensure!(meta.is_dir() && meta.uid() == 0 && meta.mode() & 0o077 == 0, "临时浏览器目录权限异常");
        }
        Err(error) => return Err(error.into()),
    }
    Ok(temporary)
}

/// 网页视口大小（`skyward_browser::protocol::{VIEW_WIDTH, VIEW_HEIGHT}`）。
const VIEW_W: f32 = 360.0;
const VIEW_H: f32 = 700.0;

/// 没有新帧时的等待节拍。
const TICK: Duration = Duration::from_millis(8);

pub fn run(surface: &mut impl Surface, inputs: &mut Inputs, fonts: &Fonts, servers: &Servers) -> Result<()> {
    let (w, h) = surface.size();
    let stop = AtomicBool::new(false);
    let work = work_dir().context("准备浏览器缓存目录")?;
    let _ = skyward_sys::kmsg(&format!("browser: work directory {}", work.display()));

    message(surface, fonts, "正在准备云原神…")?;
    let rootfs = {
        let preload = work.join("runtime.xz");
        let cache = preload.is_file().then_some(preload.as_path());
        let mut on_stage = |_s: PrepareStage| {};
        runtime::prepare_runtime(cache, work, servers.clone(), &stop, &mut on_stage).context("准备云原神运行时")?
    };
    if stop.load(Ordering::Relaxed) {
        return Ok(());
    }

    message(surface, fonts, "正在准备渲染后端…")?;
    {
        let mut on_stage = |stage: GfxStage| {
            let text = match stage {
                GfxStage::Checking => None,
                GfxStage::Downloading { package, done, total } => {
                    let pct = (done * 100).checked_div(total).map_or(0, |p| p.min(100));
                    Some(format!(
                        "正在下载渲染后端 {}/{}（{pct}%）",
                        package + 1,
                        skyward_browser::gfx::package_count()
                    ))
                }
                GfxStage::Unpacking => Some("正在解出渲染后端…".to_string()),
            };
            if let Some(text) = text {
                let _ = message(surface, fonts, &text);
            }
        };
        skyward_browser::gfx::ensure_extra_libs(work, servers, &stop, &mut on_stage)
            .context("准备渲染后端")?;
    }
    if stop.load(Ordering::Relaxed) {
        return Ok(());
    }

    message(surface, fonts, "正在启动网页引擎…")?;
    let dns = servers.lock().expect("DNS servers lock not poisoned").clone();
    ensure!(!dns.is_empty(), "请先连接 WiFi，等它拿到 DNS");
    let mut session = BrowserSession::spawn(&LaunchConfig {
        rootfs,
        work_dir: work.to_path_buf(),
        downloads_dir: None,
        profile_dir: None,
        dns_servers: dns,
    })
    .context("启动网页引擎")?;

    session.send(&Message::with_text(Kind::Open, HOME_URL)?)?;

    let mut canvas = Canvas::new(w, h);
    let mut last_touch: Option<(i32, i32)> = None;

    loop {
        if stop.load(Ordering::Relaxed) {
            break;
        }

        for event in inputs.read()? {
            match event {
                Event::Key(Key::Back, true) => stop.store(true, Ordering::Relaxed),
                Event::Touch(Touch::Down(x, y), _) => {
                    let (px, py) = to_view(x, y, w, h);
                    last_touch = Some((px, py));
                    session.send(&touch(Kind::TouchDown, px, py))?;
                }
                Event::Touch(Touch::Move(x, y), _) => {
                    let (px, py) = to_view(x, y, w, h);
                    if last_touch != Some((px, py)) {
                        last_touch = Some((px, py));
                        session.send(&touch(Kind::TouchMove, px, py))?;
                    }
                }
                Event::Touch(Touch::Up, _) => {
                    let (px, py) = last_touch.unwrap_or((0, 0));
                    session.send(&touch(Kind::TouchUp, px, py))?;
                }
                _ => {}
            }
        }

        let mut latest: Option<u32> = None;
        while let Some(msg) = session.try_recv()? {
            if matches!(msg.kind(), Some(Kind::Frame)) {
                latest = Some(msg.sequence);
            }
        }
        if let Some(seq) = latest {
            let frame = session.frame(seq);
            let direct = surface.present_bgra(frame, WIDTH, HEIGHT)?;
            if !direct {
                blit(&mut canvas, frame, w, h);
            }
            let mut ack = Message::new(Kind::Ack);
            ack.sequence = seq;
            session.send(&ack)?;
            if direct {
                surface.flush()?;
            } else {
                surface.present(&canvas)?;
            }
        } else {
            thread::sleep(TICK);
        }

        session.drain_stderr();
        if let Some(code) = session.poll_exit() {
            let log = session.take_stderr();
            ensure!(code == 0, "网页引擎退出了（{code}）：{log}");
            break;
        }
    }

    let _ = session.send(&Message::new(Kind::Close));
    Ok(())
}

/// 屏幕坐标换成网页视口坐标。
fn to_view(x: f32, y: f32, w: u32, h: u32) -> (i32, i32) {
    let vx = (x / w as f32 * VIEW_W).round().clamp(0.0, VIEW_W) as i32;
    let rows = shown_rows(w, h);
    let top = (h - rows) / 2;
    let vy = ((y - top as f32) / rows as f32 * VIEW_H).round().clamp(0.0, VIEW_H) as i32;
    (vx, vy)
}

fn touch(kind: Kind, x: i32, y: i32) -> Message {
    let mut m = Message::new(kind);
    m.x = x;
    m.y = y;
    m
}

fn shown_rows(width: u32, height: u32) -> u32 {
    ((HEIGHT as f32 * (width as f32 / WIDTH as f32)).round() as u32).min(height)
}

fn blit(canvas: &mut Canvas, frame: &[u8], width: u32, height: u32) {
    let rows = shown_rows(width, height);
    let top = (height - rows) / 2;
    canvas.clear(Rgba { r: 0, g: 0, b: 0, a: 255 });
    for row in 0..rows {
        let source = row * HEIGHT / rows * WIDTH;
        for column in 0..width {
            let offset = ((source + column * WIDTH / width) * 4) as usize;
            let dest = (((top + row) * width + column) * 4) as usize;
            canvas.data[dest..dest + 4].copy_from_slice(&[frame[offset + 2], frame[offset + 1], frame[offset], 255]);
        }
    }
}

/// 启动过程中的提示帧。
fn message(surface: &mut impl Surface, fonts: &Fonts, text: &str) -> Result<()> {
    let (w, h) = surface.size();
    let mut canvas = Canvas::new(w, h);
    canvas.clear(Rgba { r: 8, g: 10, b: 14, a: 255 });
    canvas.text_center(&fonts.body, text, w as f32 / 2.0, h as f32 / 2.0, 28.0, Rgba { r: 220, g: 226, b: 236, a: 255 });
    surface.present(&canvas)?;
    surface.settle()
}
