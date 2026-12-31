use sha2::{Digest, Sha256};
use std::io::{self, Read};
use std::path::Path;

pub fn digest(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

// Tauri signs nested executables after compiling the parent. Ignore only the
// signature blob and the Mach-O lengths updated by codesign, never code/data.
pub fn executable(path: &Path) -> io::Result<String> {
    let mut file = std::fs::File::open(path)?;
    let mut buf = vec![0; 64 * 1024];
    file.read_exact(&mut buf)?;
    let u32_at = |b: &[u8], i| u32::from_le_bytes(b[i..i + 4].try_into().unwrap()) as usize;
    let mut len = file.metadata()?.len();
    if u32_at(&buf, 0) == 0xfeedfacf {
        let mut pos = 32;
        let commands = u32_at(&buf, 16);
        let command_bytes = u32_at(&buf, 20);
        for i in 0..commands {
            if pos + 72 > buf.len() {
                return Err(io::ErrorKind::InvalidData.into());
            }
            let size = u32_at(&buf, pos + 4);
            if size < 8 || pos + size > buf.len() {
                return Err(io::ErrorKind::InvalidData.into());
            }
            match u32_at(&buf, pos) {
                0x19 if &buf[pos + 8..pos + 19] == b"__LINKEDIT\0" => {
                    buf[pos + 32..pos + 40].fill(0);
                    buf[pos + 48..pos + 56].fill(0);
                }
                0x1d => {
                    let start = u32_at(&buf, pos + 8) as u64;
                    if start + u32_at(&buf, pos + 12) as u64 != len || start < buf.len() as u64 {
                        return Err(io::ErrorKind::InvalidData.into());
                    }
                    len = start;
                    // The upstream Intel file has no signature command.
                    // codesign appends it in the existing header padding.
                    if size != 16 || i + 1 != commands || pos + size != 32 + command_bytes {
                        return Err(io::ErrorKind::InvalidData.into());
                    }
                    buf[16..20].copy_from_slice(&(i as u32).to_le_bytes());
                    buf[20..24].copy_from_slice(&((command_bytes - size) as u32).to_le_bytes());
                    buf[pos..pos + size].fill(0);
                }
                _ => {}
            }
            pos += size;
        }
    }
    let mut hash = Sha256::new();
    hash.update(&buf);
    len -= buf.len() as u64;
    while len > 0 {
        let size = buf.len().min(len as usize);
        file.read_exact(&mut buf[..size])?;
        hash.update(&buf[..size]);
        len -= size as u64;
    }
    Ok(hex(&hash.finalize()))
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        write!(&mut out, "{b:02x}").unwrap();
    }
    out
}
