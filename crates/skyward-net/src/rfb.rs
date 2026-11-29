//! Local display transport for the optional Chromium userspace.
//! Only RFB 3.8, no authentication, and raw true-colour rectangles are used.
//! The server must be bound to loopback; this is not a remote desktop listener.
use anyhow::{bail, ensure, Context, Result};
use std::io::{Read, Write};
use std::net::{Shutdown, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

pub struct Picture {
    pub width: u16,
    pub height: u16,
    pub rgba: Vec<u8>,
    pub generation: u64,
    pub ended: Option<String>,
}

pub struct Display {
    writer: Arc<Mutex<TcpStream>>,
    pub picture: Arc<Mutex<Picture>>,
    reader: Option<JoinHandle<()>>,
}

fn number(input: &mut impl Read) -> Result<u16> {
    let mut b = [0; 2];
    input.read_exact(&mut b)?;
    Ok(u16::from_be_bytes(b))
}

fn request(writer: &mut impl Write, w: u16, h: u16, incremental: bool) -> Result<()> {
    let mut b = vec![3, u8::from(incremental), 0, 0, 0, 0];
    b.extend(w.to_be_bytes());
    b.extend(h.to_be_bytes());
    writer.write_all(&b)?;
    Ok(())
}

impl Display {
    pub fn connect(port: u16) -> Result<Self> {
        let mut stream = TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_secs(2))?;
        stream.set_nodelay(true)?;
        stream.set_read_timeout(Some(Duration::from_secs(5)))?;
        stream.set_write_timeout(Some(Duration::from_secs(2)))?;
        let mut version = [0; 12];
        stream.read_exact(&mut version)?;
        ensure!(&version == b"RFB 003.008\n", "unsupported local display version");
        stream.write_all(b"RFB 003.008\n")?;
        let mut count = [0];
        stream.read_exact(&mut count)?;
        ensure!(count[0] > 0, "display rejected connection");
        let mut security = vec![0; count[0] as usize];
        stream.read_exact(&mut security)?;
        ensure!(security.contains(&1), "local display requires authentication");
        stream.write_all(&[1])?;
        let mut status = [0; 4];
        stream.read_exact(&mut status)?;
        ensure!(status == [0; 4], "display authentication failed");
        stream.write_all(&[1])?; // shared
        let width = number(&mut stream)?;
        let height = number(&mut stream)?;
        ensure!(width > 0 && height > 0 && width <= 4096 && height <= 4096, "invalid display dimensions");
        let mut format_and_length = [0; 20];
        stream.read_exact(&mut format_and_length)?;
        let n = u32::from_be_bytes(format_and_length[16..20].try_into()?) as usize;
        ensure!(n <= 65536, "display name too long");
        let mut name = vec![0; n];
        stream.read_exact(&mut name)?;
        // Little-endian 32-bit pixels: B, G, R, padding.
        stream.write_all(&[0, 0, 0, 0, 32, 24, 0, 1, 0, 255, 0, 255, 0, 255, 16, 8, 0, 0, 0, 0])?;
        stream.write_all(&[2, 0, 0, 1, 0, 0, 0, 0])?; // raw only
        request(&mut stream, width, height, false)?;
        stream.set_read_timeout(None)?;
        let writer = Arc::new(Mutex::new(stream.try_clone()?));
        let picture = Arc::new(Mutex::new(Picture {
            width, height, rgba: vec![0; width as usize * height as usize * 4], generation: 0, ended: None,
        }));
        let (out, frame) = (writer.clone(), picture.clone());
        let reader = std::thread::spawn(move || {
            let result = (|| -> Result<()> {
                loop {
                    read_message(&mut stream, &frame)?;
                    std::thread::sleep(Duration::from_millis(40));
                    request(&mut *out.lock().unwrap(), width, height, true)?;
                }
            })();
            if let Err(e) = result {
                frame.lock().unwrap().ended = Some(format!("{e:#}"));
            }
        });
        Ok(Self { writer, picture, reader: Some(reader) })
    }

    pub fn pointer(&self, x: u16, y: u16, buttons: u8) -> Result<()> {
        let mut b = vec![5, buttons];
        b.extend(x.to_be_bytes());
        b.extend(y.to_be_bytes());
        self.writer.lock().unwrap().write_all(&b).context("send browser touch")
    }

    pub fn key(&self, keysym: u32, down: bool) -> Result<()> {
        let mut b = vec![4, u8::from(down), 0, 0];
        b.extend(keysym.to_be_bytes());
        self.writer.lock().unwrap().write_all(&b).context("send browser key")
    }

    pub fn press(&self, keysym: u32) -> Result<()> {
        self.key(keysym, true)?;
        self.key(keysym, false)
    }
}

impl Drop for Display {
    fn drop(&mut self) {
        // Do not wait for a writer mutex held by a blocked network write.
        if let Ok(s) = self.writer.lock() { let _ = s.shutdown(Shutdown::Both); }
        if let Some(reader) = self.reader.take() { let _ = reader.join(); }
    }
}

fn rectangle(input: &mut impl Read, picture: &mut Picture) -> Result<()> {
    let x = number(input)? as usize;
    let y = number(input)? as usize;
    let w = number(input)? as usize;
    let h = number(input)? as usize;
    let mut encoding = [0; 4];
    input.read_exact(&mut encoding)?;
    ensure!(encoding == [0; 4], "unsupported browser display encoding");
    let stride = picture.width as usize;
    ensure!(x + w <= stride && y + h <= picture.height as usize, "browser rectangle outside display");
    let mut row = vec![0; w * 4];
    for yy in y..y + h {
        input.read_exact(&mut row)?;
        for (src, dst) in row.chunks_exact(4).zip(picture.rgba[(yy * stride + x) * 4..][..w * 4].chunks_exact_mut(4)) {
            dst.copy_from_slice(&[src[2], src[1], src[0], 255]);
        }
    }
    Ok(())
}

fn read_message(input: &mut impl Read, shared: &Mutex<Picture>) -> Result<()> {
    let mut tag = [0];
    input.read_exact(&mut tag)?;
    match tag[0] {
        0 => {
            input.read_exact(&mut [0])?;
            let count = number(input)?;
            // Network reads must not hold the shared picture lock: an idle
            // or stalled server must never freeze the recovery's Back button.
            let (width, height) = { let p = shared.lock().unwrap(); (p.width, p.height) };
            let mut next = Picture { width, height, rgba: shared.lock().unwrap().rgba.clone(), generation: 0, ended: None };
            for _ in 0..count { rectangle(input, &mut next)?; }
            if count > 0 {
                let mut p = shared.lock().unwrap();
                p.rgba = next.rgba;
                p.generation += 1;
            }
        }
        2 => {}, // bell
        3 => {
            let mut header = [0; 7];
            input.read_exact(&mut header)?;
            let n = u32::from_be_bytes(header[3..7].try_into()?) as usize;
            ensure!(n <= 1024 * 1024, "clipboard too large");
            std::io::copy(&mut input.take(n as u64), &mut std::io::sink())?;
        }
        tag => bail!("unsupported browser display message {tag}"),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn raw_rectangles_convert_bgr_and_respect_offsets() {
        let mut p = Picture { width: 3, height: 2, rgba: vec![0; 24], generation: 0, ended: None };
        let bytes = [0,1, 0,1, 0,2, 0,1, 0,0,0,0, 7,8,9,0, 10,11,12,0];
        rectangle(&mut bytes.as_slice(), &mut p).unwrap();
        assert_eq!(&p.rgba[16..], &[9,8,7,255, 12,11,10,255]);
        assert_eq!(&p.rgba[..16], &[0;16]);
    }
    #[test]
    fn malformed_rectangles_are_rejected_before_allocation_or_reading() {
        let mut p = Picture { width: 2, height: 2, rgba: vec![0; 16], generation: 0, ended: None };
        for bytes in [[0,1,0,0,255,255,0,1,0,0,0,0], [0,0,0,0,0,1,0,1,0,0,0,1]] {
            assert!(rectangle(&mut bytes.as_slice(), &mut p).is_err());
        }
    }
}
