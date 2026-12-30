use std::{fmt::Write as _, io::Write};

use ratatui::layout::Rect;

/// Kitty graphics z-index below `INT32_MIN / 2` (-1,073,741,824):
/// draws images underneath both terminal text AND non-default cell backgrounds,
/// so opaque modals cleanly occlude inline graphics while default-background
/// cells (`Color::Reset`) reveal them.
const KITTY_Z_BELOW_BG: i32 = (i32::MIN / 2) - 1;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum KittySupport {
    #[default]
    None,
    Direct,
    DirectCompressed,
    SharedMemory,
    Sixel,
    ITerm2,
}

impl KittySupport {
    pub const fn label(self) -> &'static str {
        match self {
            Self::None => "Off",
            Self::Direct => "Kitty Direct",
            Self::DirectCompressed => "Kitty Zlib",
            Self::SharedMemory => "Kitty SHM",
            Self::Sixel => "Sixel",
            Self::ITerm2 => "iTerm2",
        }
    }

    pub const fn is_available(self) -> bool {
        !matches!(self, Self::None)
    }

    pub const fn is_kitty(self) -> bool {
        matches!(
            self,
            Self::Direct | Self::DirectCompressed | Self::SharedMemory
        )
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CellPixelSize {
    pub width: u16,
    pub height: u16,
    pub win_width: u16,
    pub win_height: u16,
    pub win_cols: u16,
    pub win_rows: u16,
}

impl CellPixelSize {
    pub const fn is_valid(self) -> bool {
        self.width > 0 && self.height > 0
    }

    pub fn pixel_dims(self, area: Rect) -> Option<(u32, u32)> {
        if !self.is_valid() || area.width == 0 || area.height == 0 {
            return None;
        }
        let (w, h) = if self.win_width > 0
            && self.win_height > 0
            && self.win_cols > 0
            && self.win_rows > 0
        {
            let cols = u32::from(self.win_cols);
            let rows = u32::from(self.win_rows);
            let w = (u32::from(area.width) * u32::from(self.win_width) + cols / 2) / cols;
            let h = (u32::from(area.height) * u32::from(self.win_height) + rows / 2) / rows;
            (w.max(1), h.max(1))
        } else {
            let w = u32::from(area.width).checked_mul(u32::from(self.width))?;
            let h = u32::from(area.height).checked_mul(u32::from(self.height))?;
            (w, h)
        };
        Some((w.min(4096), h.min(4096)))
    }

    pub fn pixel_dims_capped(self, area: Rect, max_pixels: u32) -> Option<(u32, u32)> {
        let (w, h) = self.pixel_dims(area)?;
        let total = w.saturating_mul(h);
        if max_pixels == 0 || total <= max_pixels {
            return Some((w, h));
        }
        let scale = (f64::from(max_pixels) / f64::from(total)).sqrt();
        let sw = ((f64::from(w) * scale).floor() as u32).max(1).min(w);
        let sh = ((f64::from(h) * scale).floor() as u32).max(1).min(h);
        Some((sw, sh))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum GraphicSlot {
    DeckXyScope = 1,
    MainPlot = 2,
    Inspector = 3,
    ChannelGrid = 4,
    DeckCenter = 5,
    ChassisChamfer = 6,
    DashPane0 = 7,
    DashPane1 = 8,
    DashPane2 = 9,
    DashPane3 = 10,
    CropTop = 11,
    CropBottom = 12,
    CropLeft = 13,
    CropRight = 14,
}

impl GraphicSlot {
    pub const fn id(self) -> u32 {
        self as u32
    }
}

#[derive(Debug, Clone)]
pub struct GraphicPlacement {
    pub slot: GraphicSlot,
    pub area: Rect,
    pub content_hash: u64,
    pub width: u32,
    pub height: u32,
    pub opaque: bool,
    pub rgba: Vec<u8>,
}

pub type GraphicsFrame = Vec<GraphicPlacement>;

pub struct PixelTarget<'a> {
    pub cell_px: CellPixelSize,
    pub kitty_support: KittySupport,
    pub quality: crate::persistence::GraphicsQuality,
    pub theme: crate::persistence::Theme,
    pub transparent_bg: bool,
    pub scale_pct: u8,
    pub slot: GraphicSlot,
    pub budget_div: u32,
    pub frame_gfx: &'a mut GraphicsFrame,
}

impl PixelTarget<'_> {
    fn scaled_budget(&self, base_pixels: u32) -> u32 {
        use crate::persistence::GraphicsQuality;
        let base_pixels = base_pixels / self.budget_div.max(1);
        let floor = match self.quality {
            GraphicsQuality::Native if self.kitty_support == KittySupport::SharedMemory => 100,
            GraphicsQuality::Native => 75,
            GraphicsQuality::Balanced => 65,
            GraphicsQuality::Performance => 25,
        };
        let pct = u32::from(self.scale_pct.clamp(floor, 100));
        if pct >= 100 {
            return base_pixels;
        }
        ((base_pixels as u64 * u64::from(pct * pct)) / 10_000)
            .max(16_384)
            .min(u64::from(base_pixels)) as u32
    }

    /// Pixel dimensions for large plots/visualizers, capped by transport bandwidth and quality.
    pub fn plot_pixel_dims(&self, area: Rect) -> Option<(u32, u32)> {
        use crate::persistence::GraphicsQuality;
        let base_max = match (self.quality, self.kitty_support) {
            (_, KittySupport::None) => return None,
            (GraphicsQuality::Native, KittySupport::SharedMemory) => 8_300_000,
            (GraphicsQuality::Native, KittySupport::DirectCompressed | KittySupport::ITerm2) => {
                2_000_000
            }
            (GraphicsQuality::Native, KittySupport::Sixel | KittySupport::Direct) => 600_000,
            (GraphicsQuality::Balanced, KittySupport::SharedMemory) => 2_200_000,
            (GraphicsQuality::Balanced, KittySupport::DirectCompressed | KittySupport::ITerm2) => {
                800_000
            }
            (GraphicsQuality::Balanced, KittySupport::Sixel | KittySupport::Direct) => 320_000,
            (GraphicsQuality::Performance, KittySupport::SharedMemory) => 1_200_000,
            (GraphicsQuality::Performance, KittySupport::DirectCompressed) => 260_000,
            (GraphicsQuality::Performance, KittySupport::ITerm2) => 360_000,
            (GraphicsQuality::Performance, KittySupport::Sixel) => 160_000,
            (GraphicsQuality::Performance, KittySupport::Direct) => 120_000,
        };
        let max_pixels = self.scaled_budget(base_max);
        self.cell_px.pixel_dims_capped(area, max_pixels)
    }

    /// Pixel dimensions for spectrogram plots (300x64 underlying grid).
    pub fn spectrogram_pixel_dims(&self, area: Rect) -> Option<(u32, u32)> {
        use crate::persistence::GraphicsQuality;
        let base_max = match (self.quality, self.kitty_support) {
            (_, KittySupport::None) => return None,
            (GraphicsQuality::Native, KittySupport::SharedMemory) => 1_200_000,
            (GraphicsQuality::Native, KittySupport::DirectCompressed | KittySupport::ITerm2) => {
                600_000
            }
            (GraphicsQuality::Native, KittySupport::Direct | KittySupport::Sixel) => 300_000,
            (GraphicsQuality::Balanced, KittySupport::SharedMemory) => 400_000,
            (GraphicsQuality::Balanced, KittySupport::DirectCompressed | KittySupport::ITerm2) => {
                260_000
            }
            (GraphicsQuality::Balanced, KittySupport::Direct | KittySupport::Sixel) => 160_000,
            (GraphicsQuality::Performance, KittySupport::SharedMemory) => 153_600,
            (
                GraphicsQuality::Performance,
                KittySupport::DirectCompressed | KittySupport::ITerm2,
            ) => 120_000,
            (GraphicsQuality::Performance, KittySupport::Direct | KittySupport::Sixel) => 96_000,
        };
        let max_pixels = self.scaled_budget(base_max);
        self.cell_px.pixel_dims_capped(area, max_pixels)
    }
}

pub fn encode_base64(input: &[u8], out: &mut Vec<u8>) {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let needed = input.len().div_ceil(3) * 4;
    out.reserve(needed);
    let (chunks, rem) = input.as_chunks::<3>();
    for &[b0, b1, b2] in chunks {
        let n = (u32::from(b0) << 16) | (u32::from(b1) << 8) | u32::from(b2);
        out.push(TABLE[((n >> 18) & 0x3F) as usize]);
        out.push(TABLE[((n >> 12) & 0x3F) as usize]);
        out.push(TABLE[((n >> 6) & 0x3F) as usize]);
        out.push(TABLE[(n & 0x3F) as usize]);
    }
    match rem {
        [b0] => {
            let n = u32::from(*b0) << 16;
            out.push(TABLE[((n >> 18) & 0x3F) as usize]);
            out.push(TABLE[((n >> 12) & 0x3F) as usize]);
            out.push(b'=');
            out.push(b'=');
        }
        [b0, b1] => {
            let n = (u32::from(*b0) << 16) | (u32::from(*b1) << 8);
            out.push(TABLE[((n >> 18) & 0x3F) as usize]);
            out.push(TABLE[((n >> 12) & 0x3F) as usize]);
            out.push(TABLE[((n >> 6) & 0x3F) as usize]);
            out.push(b'=');
        }
        _ => {}
    }
}

/// Base64-encodes RGB bytes directly from an RGBA buffer, dropping the alpha channel.
pub fn encode_base64_rgb_from_rgba(rgba: &[u8], out: &mut Vec<u8>) {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let (pixels, _) = rgba.as_chunks::<4>();
    out.reserve(pixels.len() * 4);
    for &[r, g, b, _] in pixels {
        let n = (u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(b);
        out.push(TABLE[((n >> 18) & 0x3F) as usize]);
        out.push(TABLE[((n >> 12) & 0x3F) as usize]);
        out.push(TABLE[((n >> 6) & 0x3F) as usize]);
        out.push(TABLE[(n & 0x3F) as usize]);
    }
}

pub fn write_delete_all(out: &mut Vec<u8>) {
    out.extend_from_slice(b"\x1b_Ga=d,d=A,q=2\x1b\\");
}

pub fn write_delete_id(out: &mut Vec<u8>, id: u32) {
    let _ = write!(StringBuf(out), "\x1b_Ga=d,d=I,i={id},q=2\x1b\\");
}

struct StringBuf<'a>(&'a mut Vec<u8>);

impl std::fmt::Write for StringBuf<'_> {
    fn write_str(&mut self, s: &str) -> std::fmt::Result {
        self.0.extend_from_slice(s.as_bytes());
        Ok(())
    }
}

fn write_cup(out: &mut Vec<u8>, area: Rect) {
    let _ = write!(
        StringBuf(out),
        "\x1b[{};{}H",
        area.y.saturating_add(1),
        area.x.saturating_add(1)
    );
}

pub fn write_transmit_direct(
    out: &mut Vec<u8>,
    placement: &GraphicPlacement,
    b64_scratch: &mut Vec<u8>,
) {
    b64_scratch.clear();
    let expected_rgba = (placement.width as usize)
        .saturating_mul(placement.height as usize)
        .saturating_mul(4);
    let use_rgb = placement.opaque && placement.rgba.len() == expected_rgba;
    let format = if use_rgb {
        encode_base64_rgb_from_rgba(&placement.rgba, b64_scratch);
        24
    } else {
        encode_base64(&placement.rgba, b64_scratch);
        32
    };
    write_cup(out, placement.area);

    const CHUNK: usize = 4096;
    if b64_scratch.len() <= CHUNK {
        let _ = write!(
            StringBuf(out),
            "\x1b_Ga=T,t=d,i={},p=1,f={format},s={},v={},c={},r={},z={KITTY_Z_BELOW_BG},C=1,q=2;",
            placement.slot.id(),
            placement.width,
            placement.height,
            placement.area.width,
            placement.area.height,
        );
        out.extend_from_slice(b64_scratch);
        out.extend_from_slice(b"\x1b\\");
        return;
    }

    let total_chunks = b64_scratch.len().div_ceil(CHUNK);
    for (idx, chunk) in b64_scratch.chunks(CHUNK).enumerate() {
        let more = u8::from(idx + 1 < total_chunks);
        if idx == 0 {
            let _ = write!(
                StringBuf(out),
                "\x1b_Ga=T,t=d,i={},p=1,f={format},s={},v={},c={},r={},z={KITTY_Z_BELOW_BG},C=1,q=2,m={more};",
                placement.slot.id(),
                placement.width,
                placement.height,
                placement.area.width,
                placement.area.height,
            );
        } else {
            let _ = write!(StringBuf(out), "\x1b_Gm={more},q=2;");
        }
        out.extend_from_slice(chunk);
        out.extend_from_slice(b"\x1b\\");
    }
}

#[cfg(all(unix, target_os = "linux"))]
fn write_shm_payload(fd: rustix::fd::OwnedFd, data: &[u8]) -> std::io::Result<()> {
    let mut file = std::fs::File::from(fd);
    file.write_all(data)
}

#[cfg(all(unix, not(target_os = "linux")))]
#[allow(unsafe_code)]
fn write_shm_payload(fd: rustix::fd::OwnedFd, data: &[u8]) -> std::io::Result<()> {
    if !data.is_empty() {
        // SAFETY: `fd` is sized to `data.len()` bytes; mapping `data.len()` bytes with PROT_WRITE | MAP_SHARED is valid.
        let ptr = unsafe {
            rustix::mm::mmap(
                std::ptr::null_mut(),
                data.len(),
                rustix::mm::ProtFlags::READ | rustix::mm::ProtFlags::WRITE,
                rustix::mm::MapFlags::SHARED,
                &fd,
                0,
            )
        }?;
        // SAFETY: `ptr` points to a writable shared mapping of `data.len()` bytes.
        unsafe {
            std::ptr::copy_nonoverlapping(data.as_ptr(), ptr.cast::<u8>(), data.len());
            let _ = rustix::mm::munmap(ptr, data.len());
        }
    }
    Ok(())
}

#[cfg(unix)]
fn write_shm_object(name: &std::ffi::CStr, data: &[u8]) -> std::io::Result<()> {
    let mode = rustix::fs::Mode::from_bits_truncate(0o600);
    let fd = rustix::shm::open(
        name,
        rustix::shm::OFlags::CREATE | rustix::shm::OFlags::EXCL | rustix::shm::OFlags::RDWR,
        mode,
    )?;

    let len = u64::try_from(data.len())
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidInput, "shm size overflow"))?;
    let result = rustix::fs::ftruncate(&fd, len)
        .map_err(std::io::Error::from)
        .and_then(|()| write_shm_payload(fd, data));

    if result.is_err() {
        let _ = rustix::shm::unlink(name);
    }
    result
}

#[cfg(unix)]
pub fn write_transmit_shm(
    out: &mut Vec<u8>,
    placement: &GraphicPlacement,
    counter: &mut u64,
    b64_scratch: &mut Vec<u8>,
) {
    *counter = counter.wrapping_add(1);
    let pid = std::process::id();
    let shm_name = format!("/modtrak-gfx-{pid}-{}", *counter);
    let Ok(c_name) = std::ffi::CString::new(shm_name.as_str()) else {
        write_transmit_direct(out, placement, b64_scratch);
        return;
    };
    if write_shm_object(&c_name, &placement.rgba).is_err() {
        write_transmit_direct(out, placement, b64_scratch);
        return;
    }

    b64_scratch.clear();
    encode_base64(shm_name.as_bytes(), b64_scratch);
    write_cup(out, placement.area);
    let _ = write!(
        StringBuf(out),
        "\x1b_Ga=T,t=s,i={},p=1,f=32,s={},v={},c={},r={},z={KITTY_Z_BELOW_BG},C=1,q=2;",
        placement.slot.id(),
        placement.width,
        placement.height,
        placement.area.width,
        placement.area.height,
    );
    out.extend_from_slice(b64_scratch);
    out.extend_from_slice(b"\x1b\\");
}

pub fn write_transmit_direct_compressed(
    out: &mut Vec<u8>,
    placement: &GraphicPlacement,
    raw_scratch: &mut Vec<u8>,
    zlib_scratch: &mut Vec<u8>,
    b64_scratch: &mut Vec<u8>,
) {
    let expected_rgba = (placement.width as usize)
        .saturating_mul(placement.height as usize)
        .saturating_mul(4);
    let use_rgb = placement.opaque && placement.rgba.len() == expected_rgba;
    let (format, payload): (u8, &[u8]) = if use_rgb {
        raw_scratch.clear();
        let (pixels, _) = placement.rgba.as_chunks::<4>();
        raw_scratch.reserve(pixels.len() * 3);
        for &[r, g, b, _] in pixels {
            raw_scratch.extend_from_slice(&[r, g, b]);
        }
        (24, raw_scratch.as_slice())
    } else {
        (32, placement.rgba.as_slice())
    };

    zlib_scratch.clear();
    let mut encoder =
        flate2::write::ZlibEncoder::new(&mut *zlib_scratch, flate2::Compression::fast());
    if encoder.write_all(payload).is_err() || encoder.finish().is_err() {
        write_transmit_direct(out, placement, b64_scratch);
        return;
    }

    b64_scratch.clear();
    encode_base64(zlib_scratch, b64_scratch);
    write_cup(out, placement.area);

    const CHUNK: usize = 4096;
    if b64_scratch.len() <= CHUNK {
        let _ = write!(
            StringBuf(out),
            "\x1b_Ga=T,t=d,i={},p=1,f={format},o=z,s={},v={},c={},r={},z={KITTY_Z_BELOW_BG},C=1,q=2;",
            placement.slot.id(),
            placement.width,
            placement.height,
            placement.area.width,
            placement.area.height,
        );
        out.extend_from_slice(b64_scratch);
        out.extend_from_slice(b"\x1b\\");
        return;
    }

    let total_chunks = b64_scratch.len().div_ceil(CHUNK);
    for (idx, chunk) in b64_scratch.chunks(CHUNK).enumerate() {
        let more = u8::from(idx + 1 < total_chunks);
        if idx == 0 {
            let _ = write!(
                StringBuf(out),
                "\x1b_Ga=T,t=d,i={},p=1,f={format},o=z,s={},v={},c={},r={},z={KITTY_Z_BELOW_BG},C=1,q=2,m={more};",
                placement.slot.id(),
                placement.width,
                placement.height,
                placement.area.width,
                placement.area.height,
            );
        } else {
            let _ = write!(StringBuf(out), "\x1b_Gm={more},q=2;");
        }
        out.extend_from_slice(chunk);
        out.extend_from_slice(b"\x1b\\");
    }
}

fn da1_reports_sixel(buf: &[u8]) -> bool {
    let mut idx = 0usize;
    while idx + 4 <= buf.len() {
        if &buf[idx..idx + 3] == b"\x1b[?" {
            let mut cursor = idx + 3;
            let start = cursor;
            while cursor < buf.len() {
                let b = buf[cursor];
                if b == b'c' && cursor > start {
                    let params = &buf[start..cursor];
                    if params.split(|&byte| byte == b';').any(|tok| tok == b"4") {
                        return true;
                    }
                    break;
                }
                if !(b.is_ascii_digit() || b == b';') {
                    break;
                }
                cursor += 1;
            }
        }
        idx += 1;
    }
    false
}

fn is_iterm2_term_program(term_program: &str) -> bool {
    let lower = term_program.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "iterm.app" | "wezterm" | "mintty" | "tabby" | "hyper"
    )
}

fn rgb6_index(r: u8, g: u8, b: u8) -> usize {
    let qr = (usize::from(r) * 5 + 127) / 255;
    let qg = (usize::from(g) * 5 + 127) / 255;
    let qb = (usize::from(b) * 5 + 127) / 255;
    qr * 36 + qg * 6 + qb
}

/// Encode RGBA pixels into a RLE-compressed Sixel DCS stream (`\x1bP0;1q...\x1b\\`).
pub fn encode_sixel(rgba: &[u8], width: u32, height: u32) -> Vec<u8> {
    let w = width as usize;
    let h = height as usize;
    if w == 0 || h == 0 || rgba.len() < w.saturating_mul(h).saturating_mul(4) {
        return Vec::new();
    }
    let mut indices = vec![0_u8; w * h];
    let mut active_colors = [false; 216];
    for (idx_pos, px) in rgba[..w * h * 4].as_chunks::<4>().0.iter().enumerate() {
        if px[3] < 64 {
            indices[idx_pos] = 255;
        } else {
            let ci = rgb6_index(px[0], px[1], px[2]) as u8;
            indices[idx_pos] = ci;
            active_colors[usize::from(ci)] = true;
        }
    }

    let mut out = Vec::with_capacity(w * h / 2 + 256);
    let _ = write!(StringBuf(&mut out), "\x1bP0;1q\"1;1;{w};{h}");
    for (ci, &used) in active_colors.iter().enumerate() {
        if !used {
            continue;
        }
        let r = ((ci / 36) * 20) as u8;
        let g = (((ci / 6) % 6) * 20) as u8;
        let b = ((ci % 6) * 20) as u8;
        let _ = write!(StringBuf(&mut out), "#{ci};2;{r};{g};{b}");
    }

    let mut band_row = 0usize;
    while band_row < h {
        let band_h = (h - band_row).min(6);
        let mut band_used = [false; 216];
        for dy in 0..band_h {
            let row_start = (band_row + dy) * w;
            for &ci in &indices[row_start..row_start + w] {
                if ci != 255 {
                    band_used[usize::from(ci)] = true;
                }
            }
        }
        let mut first_in_band = true;
        for (ci, &used) in band_used.iter().enumerate() {
            if !used {
                continue;
            }
            if !first_in_band {
                out.push(b'$');
            }
            first_in_band = false;
            let _ = write!(StringBuf(&mut out), "#{ci}");
            let mut x = 0usize;
            let ci_u8 = ci as u8;
            while x < w {
                let mut mask = 0_u8;
                for dy in 0..band_h {
                    if indices[(band_row + dy) * w + x] == ci_u8 {
                        mask |= 1_u8 << dy;
                    }
                }
                let ch = mask + 63;
                let mut run = 1usize;
                while x + run < w {
                    let mut next_mask = 0_u8;
                    for dy in 0..band_h {
                        if indices[(band_row + dy) * w + x + run] == ci_u8 {
                            next_mask |= 1_u8 << dy;
                        }
                    }
                    if next_mask != mask {
                        break;
                    }
                    run += 1;
                }
                if run >= 4 {
                    let _ = write!(StringBuf(&mut out), "!{run}{}", ch as char);
                } else {
                    for _ in 0..run {
                        out.push(ch);
                    }
                }
                x += run;
            }
        }
        band_row += 6;
        if band_row < h {
            out.push(b'-');
        }
    }
    out.extend_from_slice(b"\x1b\\");
    out
}

fn crc32_ieee(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFF_u32;
    for &byte in data {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            let mask = 0_u32.wrapping_sub(crc & 1);
            crc = (crc >> 1) ^ (0xEDB8_8320_u32 & mask);
        }
    }
    !crc
}

fn push_png_chunk(out: &mut Vec<u8>, tag: &[u8; 4], payload: &[u8]) {
    out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    let start = out.len();
    out.extend_from_slice(tag);
    out.extend_from_slice(payload);
    let crc = crc32_ieee(&out[start..]);
    out.extend_from_slice(&crc.to_be_bytes());
}

/// Encode RGBA pixels into an uncompressed-filter PNG image using `flate2` zlib compression.
pub fn encode_png(
    rgba: &[u8],
    width: u32,
    height: u32,
    opaque: bool,
    raw_scratch: &mut Vec<u8>,
    zlib_scratch: &mut Vec<u8>,
) -> Vec<u8> {
    let w = width as usize;
    let h = height as usize;
    if w == 0 || h == 0 || rgba.len() < w.saturating_mul(h).saturating_mul(4) {
        return Vec::new();
    }
    raw_scratch.clear();
    let row_bytes = w * if opaque { 3 } else { 4 };
    raw_scratch.reserve((row_bytes + 1) * h);
    for y in 0..h {
        raw_scratch.push(0); // filter type 0 (None)
        let row_src = &rgba[y * w * 4..(y + 1) * w * 4];
        if opaque {
            for px in row_src.as_chunks::<4>().0 {
                raw_scratch.extend_from_slice(&px[..3]);
            }
        } else {
            raw_scratch.extend_from_slice(row_src);
        }
    }

    zlib_scratch.clear();
    let mut encoder =
        flate2::write::ZlibEncoder::new(&mut *zlib_scratch, flate2::Compression::fast());
    if encoder.write_all(raw_scratch).is_err() || encoder.finish().is_err() {
        return Vec::new();
    }

    let mut png = Vec::with_capacity(64 + zlib_scratch.len());
    png.extend_from_slice(b"\x89PNG\r\n\x1a\n");
    let mut ihdr = [0_u8; 13];
    ihdr[0..4].copy_from_slice(&width.to_be_bytes());
    ihdr[4..8].copy_from_slice(&height.to_be_bytes());
    ihdr[8] = 8; // bit depth
    ihdr[9] = if opaque { 2 } else { 6 }; // RGB or RGBA
    push_png_chunk(&mut png, b"IHDR", &ihdr);
    push_png_chunk(&mut png, b"IDAT", zlib_scratch);
    push_png_chunk(&mut png, b"IEND", &[]);
    png
}

fn write_transmit_sixel(out: &mut Vec<u8>, placement: &GraphicPlacement) {
    let sixel = encode_sixel(&placement.rgba, placement.width, placement.height);
    if sixel.is_empty() {
        return;
    }
    let _ = write!(
        StringBuf(out),
        "\x1b[{};{}H",
        placement.area.y.saturating_add(1),
        placement.area.x.saturating_add(1),
    );
    out.extend_from_slice(&sixel);
}

fn write_transmit_iterm2(
    out: &mut Vec<u8>,
    placement: &GraphicPlacement,
    raw_scratch: &mut Vec<u8>,
    zlib_scratch: &mut Vec<u8>,
    b64_scratch: &mut Vec<u8>,
) {
    let png = encode_png(
        &placement.rgba,
        placement.width,
        placement.height,
        placement.opaque,
        raw_scratch,
        zlib_scratch,
    );
    if png.is_empty() {
        return;
    }
    b64_scratch.clear();
    encode_base64(&png, b64_scratch);
    let _ = write!(
        StringBuf(out),
        "\x1b[{};{}H\x1b]1337;File=inline=1;size={};width={};height={};preserveAspectRatio=0:",
        placement.area.y.saturating_add(1),
        placement.area.x.saturating_add(1),
        png.len(),
        placement.area.width,
        placement.area.height,
    );
    out.extend_from_slice(b64_scratch);
    out.push(0x07);
}

pub fn write_transmit(
    out: &mut Vec<u8>,
    placement: &GraphicPlacement,
    support: KittySupport,
    shm_counter: &mut u64,
    raw_scratch: &mut Vec<u8>,
    zlib_scratch: &mut Vec<u8>,
    b64_scratch: &mut Vec<u8>,
) {
    if support == KittySupport::Sixel {
        write_transmit_sixel(out, placement);
        return;
    }
    if support == KittySupport::ITerm2 {
        write_transmit_iterm2(out, placement, raw_scratch, zlib_scratch, b64_scratch);
        return;
    }
    #[cfg(unix)]
    if support == KittySupport::SharedMemory {
        write_transmit_shm(out, placement, shm_counter, b64_scratch);
        return;
    }
    #[cfg(not(unix))]
    let _ = shm_counter;
    if support == KittySupport::DirectCompressed {
        write_transmit_direct_compressed(out, placement, raw_scratch, zlib_scratch, b64_scratch);
        return;
    }
    write_transmit_direct(out, placement, b64_scratch);
}

#[cfg(unix)]
pub fn query_cell_pixel_size() -> Option<CellPixelSize> {
    let ws = crossterm::terminal::window_size().ok()?;
    if ws.columns == 0 || ws.rows == 0 || ws.width == 0 || ws.height == 0 {
        return None;
    }
    let width = (ws.width / ws.columns).clamp(1, 256);
    let height = (ws.height / ws.rows).clamp(1, 256);
    Some(CellPixelSize {
        width,
        height,
        win_width: ws.width,
        win_height: ws.height,
        win_cols: ws.columns,
        win_rows: ws.rows,
    })
}

#[cfg(not(unix))]
pub fn query_cell_pixel_size() -> Option<CellPixelSize> {
    None
}

pub fn has_da1_terminator(buf: &[u8]) -> bool {
    let mut idx = 0usize;
    while idx + 2 < buf.len() {
        if buf[idx] == 0x1b && buf[idx + 1] == b'[' && buf[idx + 2] == b'?' {
            let mut j = idx + 3;
            while j < buf.len() && (buf[j].is_ascii_digit() || buf[j] == b';') {
                j += 1;
            }
            if j < buf.len() && buf[j] == b'c' {
                return true;
            }
        }
        idx += 1;
    }
    false
}

pub fn parse_probe_with_term(buf: &[u8], term_program: Option<&str>) -> KittySupport {
    let has_shm = buf.windows(12).any(|w| w == b"\x1b_Gi=32;OK\x1b\\");
    if has_shm {
        return KittySupport::SharedMemory;
    }
    let has_zlib = buf.windows(12).any(|w| w == b"\x1b_Gi=33;OK\x1b\\");
    if has_zlib {
        return KittySupport::DirectCompressed;
    }
    let has_direct = buf.windows(12).any(|w| w == b"\x1b_Gi=31;OK\x1b\\");
    if has_direct {
        return KittySupport::Direct;
    }
    if da1_reports_sixel(buf) {
        return KittySupport::Sixel;
    }
    if term_program.is_some_and(is_iterm2_term_program) {
        return KittySupport::ITerm2;
    }
    KittySupport::None
}

pub fn parse_probe_response(buf: &[u8]) -> KittySupport {
    let term_prog = std::env::var("TERM_PROGRAM").ok();
    parse_probe_with_term(buf, term_prog.as_deref())
}

#[cfg(unix)]
pub fn probe_kitty_support(skip_shm: bool) -> KittySupport {
    let mut stdout = std::io::stdout().lock();
    let mut query = Vec::with_capacity(256);
    query.extend_from_slice(b"\x1b_Gi=31,s=1,v=1,a=q,t=d,f=24;AAAA\x1b\\");

    let mut zlib_enc = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    if zlib_enc.write_all(&[0, 0, 0]).is_ok()
        && let Ok(compressed) = zlib_enc.finish()
    {
        let mut b64 = Vec::new();
        encode_base64(&compressed, &mut b64);
        query.extend_from_slice(b"\x1b_Gi=33,s=1,v=1,a=q,t=d,f=24,o=z;");
        query.extend_from_slice(&b64);
        query.extend_from_slice(b"\x1b\\");
    }

    let shm_probe_name = if !skip_shm {
        let name = format!("/modtrak-probe-{}", std::process::id());
        if let Ok(c_name) = std::ffi::CString::new(name.as_str()) {
            if write_shm_object(&c_name, &[0, 0, 0]).is_ok() {
                let mut b64 = Vec::new();
                encode_base64(name.as_bytes(), &mut b64);
                query.extend_from_slice(b"\x1b_Gi=32,s=1,v=1,a=q,t=s,f=24;");
                query.extend_from_slice(&b64);
                query.extend_from_slice(b"\x1b\\");
                Some(c_name)
            } else {
                None
            }
        } else {
            None
        }
    } else {
        None
    };

    query.extend_from_slice(b"\x1b[c");
    if stdout.write_all(&query).is_err() || stdout.flush().is_err() {
        if let Some(ref c_name) = shm_probe_name {
            let _ = rustix::shm::unlink(c_name.as_c_str());
        }
        return KittySupport::None;
    }
    drop(stdout);

    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(80);
    let mut response = Vec::with_capacity(128);
    let mut chunk = [0_u8; 256];
    let stdin = rustix::stdio::stdin();
    loop {
        let rem = deadline.saturating_duration_since(std::time::Instant::now());
        if rem.is_zero() {
            break;
        }
        let timeout = rustix::event::Timespec {
            tv_sec: rem.as_secs().try_into().unwrap_or(0),
            tv_nsec: i64::from(rem.subsec_nanos()).max(1_000_000),
        };
        let mut fds = [rustix::event::PollFd::new(
            &stdin,
            rustix::event::PollFlags::IN,
        )];
        let Ok(ready) = rustix::event::poll(&mut fds, Some(&timeout)) else {
            break;
        };
        if ready == 0 || !fds[0].revents().contains(rustix::event::PollFlags::IN) {
            break;
        }
        let Ok(n) = rustix::io::read(stdin, &mut chunk) else {
            break;
        };
        if n == 0 {
            break;
        }
        response.extend_from_slice(&chunk[..n]);
        if has_da1_terminator(&response) || response.len() >= 2048 {
            break;
        }
    }

    if let Some(ref c_name) = shm_probe_name {
        let _ = rustix::shm::unlink(c_name.as_c_str());
    }

    parse_probe_response(&response)
}

fn parse_ascii_u16(bytes: &[u8]) -> Option<u16> {
    if bytes.is_empty() {
        return None;
    }
    let mut val = 0_u32;
    for &b in bytes {
        if !b.is_ascii_digit() {
            return None;
        }
        val = val.checked_mul(10)?.checked_add(u32::from(b - b'0'))?;
        if val > u32::from(u16::MAX) {
            return None;
        }
    }
    u16::try_from(val).ok()
}

/// Parses an XTWINOPS pixel-dimension reply (`\x1b[<kind>;<height>;<width>t`)
/// and returns `(width, height)` when both dimensions are non-zero.
///
/// Used with `kind = 6` (`CSI 16t` cell pixel size) and `kind = 4` (`CSI 14t` text area pixels).
pub fn parse_csi_t_response(buf: &[u8], kind: u8) -> Option<(u16, u16)> {
    let mut idx = 0usize;
    while idx + 2 < buf.len() {
        if buf[idx] == 0x1b && buf[idx + 1] == b'[' {
            let start = idx + 2;
            let mut j = start;
            while j < buf.len() && (buf[j].is_ascii_digit() || buf[j] == b';') {
                j += 1;
            }
            if j < buf.len() && buf[j] == b't' {
                let mut parts = buf[start..j].split(|&b| b == b';');
                if let (Some(p0), Some(p1), Some(p2), None) =
                    (parts.next(), parts.next(), parts.next(), parts.next())
                    && parse_ascii_u16(p0) == Some(u16::from(kind))
                    && let (Some(height), Some(width)) =
                        (parse_ascii_u16(p1), parse_ascii_u16(p2))
                    && width > 0
                    && height > 0
                {
                    return Some((width, height));
                }
            }
        }
        idx += 1;
    }
    None
}

/// Builds a `CellPixelSize` from `CSI 16t` (`6;H;W`) and/or `CSI 14t` (`4;H;W`) responses.
pub fn parse_cell_pixel_size(buf: &[u8], cols: u16, rows: u16) -> Option<CellPixelSize> {
    let cell = parse_csi_t_response(buf, 6);
    let win = parse_csi_t_response(buf, 4);

    if let Some((win_w, win_h)) = win
        && cols > 0
        && rows > 0
        && win_w >= cols
        && win_h >= rows
    {
        let (width, height) = match cell {
            Some((cw, ch)) => (cw.clamp(1, 256), ch.clamp(1, 256)),
            None => ((win_w / cols).clamp(1, 256), (win_h / rows).clamp(1, 256)),
        };
        return Some(CellPixelSize {
            width,
            height,
            win_width: win_w,
            win_height: win_h,
            win_cols: cols,
            win_rows: rows,
        });
    }

    if let Some((cw, ch)) = cell {
        return Some(CellPixelSize {
            width: cw.clamp(1, 256),
            height: ch.clamp(1, 256),
            win_width: 0,
            win_height: 0,
            win_cols: cols,
            win_rows: rows,
        });
    }

    None
}

/// Parses an `XTVERSION` DCS reply (`\x1bP>|<text>\x1b\\`).
pub fn parse_xtversion(buf: &[u8]) -> Option<&str> {
    const PREFIX: &[u8] = b"\x1bP>|";
    let start = buf.windows(PREFIX.len()).position(|w| w == PREFIX)? + PREFIX.len();
    let rest = &buf[start..];
    let end = rest.windows(2).position(|w| w == b"\x1b\\")?;
    std::str::from_utf8(&rest[..end])
        .ok()
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn windows_terminal_hint(
    xtversion: Option<&str>,
    term_program: Option<&str>,
) -> Option<KittySupport> {
    let xt_token = xtversion
        .and_then(|v| v.split(|c: char| c.is_ascii_whitespace() || c == '(' || c == '/').next())
        .filter(|s| !s.is_empty());

    let classify = |name: &str| -> Option<KittySupport> {
        if name.eq_ignore_ascii_case("rio")
            || name.eq_ignore_ascii_case("ghostty")
            || name.eq_ignore_ascii_case("wintty")
        {
            Some(KittySupport::DirectCompressed)
        } else if name.eq_ignore_ascii_case("wezterm") {
            // WezTerm ignores negative Kitty z-index layering under text/modals (wezterm#7222);
            // iTerm2 provides full 24-bit PNGs with ModTrak's modal-cropping path.
            Some(KittySupport::ITerm2)
        } else {
            None
        }
    };

    xt_token
        .and_then(classify)
        .or_else(|| term_program.and_then(classify))
}

/// Resolves inline graphics support from a native Windows ConPTY VT probe buffer.
///
/// Direct Kitty APC ACKs win first (for fixed ConPTY/non-ConPTY hosts). When ConPTY drops
/// inbound APC ACKs (`microsoft/terminal#20952`), falls back to `XTVERSION` / `TERM_PROGRAM`
/// hints for known Kitty/iTerm2 hosts, then DA1 Sixel (`;4;`), then iTerm2 `TERM_PROGRAM`.
pub fn parse_windows_probe_with_term(buf: &[u8], term_program: Option<&str>) -> KittySupport {
    let has_zlib = buf.windows(12).any(|w| w == b"\x1b_Gi=33;OK\x1b\\");
    if has_zlib {
        return KittySupport::DirectCompressed;
    }
    let has_direct = buf.windows(12).any(|w| w == b"\x1b_Gi=31;OK\x1b\\");
    if has_direct {
        return KittySupport::Direct;
    }
    if let Some(hint) = windows_terminal_hint(parse_xtversion(buf), term_program) {
        return hint;
    }
    if da1_reports_sixel(buf) {
        return KittySupport::Sixel;
    }
    if term_program.is_some_and(is_iterm2_term_program) {
        return KittySupport::ITerm2;
    }
    KittySupport::None
}

#[cfg(windows)]
mod win_probe {
    use std::{
        io::Write,
        time::{Duration, Instant},
    };

    use windows_sys::Win32::{
        Foundation::{HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0},
        System::{
            Console::{
                ENABLE_VIRTUAL_TERMINAL_INPUT, GetConsoleMode, GetNumberOfConsoleInputEvents,
                GetStdHandle, INPUT_RECORD, KEY_EVENT, ReadConsoleInputW, STD_INPUT_HANDLE,
                SetConsoleMode,
            },
            Threading::WaitForSingleObject,
        },
    };

    use super::{
        CellPixelSize, KittySupport, encode_base64, has_da1_terminator, parse_cell_pixel_size,
        parse_windows_probe_with_term,
    };

    struct ConsoleVtInputGuard {
        handle: HANDLE,
        orig_mode: u32,
        changed: bool,
    }

    impl ConsoleVtInputGuard {
        #[allow(unsafe_code)]
        fn enter() -> Option<Self> {
            // SAFETY: `GetStdHandle` is safe to call with `STD_INPUT_HANDLE`.
            let handle = unsafe { GetStdHandle(STD_INPUT_HANDLE) };
            if handle.is_null() || handle == INVALID_HANDLE_VALUE {
                return None;
            }
            let mut orig_mode = 0_u32;
            // SAFETY: `handle` is validated non-null and not `INVALID_HANDLE_VALUE`; `orig_mode` is a valid out-pointer.
            if unsafe { GetConsoleMode(handle, &mut orig_mode) } == 0 {
                return None;
            }
            let changed = (orig_mode & ENABLE_VIRTUAL_TERMINAL_INPUT) == 0;
            if changed {
                // SAFETY: `handle` is a valid console input handle verified by `GetConsoleMode`.
                if unsafe { SetConsoleMode(handle, orig_mode | ENABLE_VIRTUAL_TERMINAL_INPUT) } == 0
                {
                    return None;
                }
            }
            Some(Self {
                handle,
                orig_mode,
                changed,
            })
        }

        fn handle(&self) -> HANDLE {
            self.handle
        }
    }

    impl Drop for ConsoleVtInputGuard {
        #[allow(unsafe_code)]
        fn drop(&mut self) {
            if self.changed {
                // SAFETY: `self.handle` is a valid console input handle captured in `enter()`.
                let _ = unsafe { SetConsoleMode(self.handle, self.orig_mode) };
            }
        }
    }

    #[allow(unsafe_code)]
    pub(super) fn probe_windows_terminal(
        probe_graphics: bool,
        cols: u16,
        rows: u16,
    ) -> (KittySupport, Option<CellPixelSize>) {
        let Some(guard) = ConsoleVtInputGuard::enter() else {
            return (KittySupport::None, None);
        };

        let mut query = Vec::with_capacity(256);
        if probe_graphics {
            query.extend_from_slice(b"\x1b_Gi=31,s=1,v=1,a=q,t=d,f=24;AAAA\x1b\\");
            let mut zlib_enc =
                flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
            if zlib_enc.write_all(&[0, 0, 0]).is_ok()
                && let Ok(compressed) = zlib_enc.finish()
            {
                let mut b64 = Vec::new();
                encode_base64(&compressed, &mut b64);
                query.extend_from_slice(b"\x1b_Gi=33,s=1,v=1,a=q,t=d,f=24,o=z;");
                query.extend_from_slice(&b64);
                query.extend_from_slice(b"\x1b\\");
            }
            query.extend_from_slice(b"\x1b[>0q");
        }
        query.extend_from_slice(b"\x1b[16t\x1b[14t\x1b[c");

        {
            let mut stdout = std::io::stdout().lock();
            if stdout.write_all(&query).is_err() || stdout.flush().is_err() {
                return (KittySupport::None, None);
            }
        }

        let deadline = Instant::now() + Duration::from_millis(150);
        let mut response = Vec::with_capacity(256);
        let mut records = [INPUT_RECORD::default(); 64];
        let mut utf8_buf = [0_u8; 4];

        loop {
            let rem = deadline.saturating_duration_since(Instant::now());
            if rem.is_zero() {
                break;
            }
            let rem_ms = u32::try_from(rem.as_millis()).unwrap_or(u32::MAX).max(1);
            // SAFETY: `guard.handle()` is a valid console input handle.
            let wait = unsafe { WaitForSingleObject(guard.handle(), rem_ms) };
            if wait != WAIT_OBJECT_0 {
                break;
            }

            let mut pending = 0_u32;
            // SAFETY: `guard.handle()` is a valid console input handle and `pending` is a valid out-pointer.
            if unsafe { GetNumberOfConsoleInputEvents(guard.handle(), &mut pending) } == 0
                || pending == 0
            {
                continue;
            }

            let to_read = pending.min(records.len() as u32);
            let mut read_count = 0_u32;
            // SAFETY: `records` has capacity for at least `to_read` `INPUT_RECORD`s and `read_count` is a valid out-pointer.
            if unsafe {
                ReadConsoleInputW(
                    guard.handle(),
                    records.as_mut_ptr(),
                    to_read,
                    &mut read_count,
                )
            } == 0
            {
                break;
            }

            let n = usize::try_from(read_count).unwrap_or(0).min(records.len());
            for rec in &records[..n] {
                if u32::from(rec.EventType) != KEY_EVENT {
                    continue;
                }
                // SAFETY: `EventType == KEY_EVENT` guarantees the `KeyEvent` union variant is initialized.
                let key = unsafe { rec.Event.KeyEvent };
                if key.bKeyDown == 0 {
                    continue;
                }
                // SAFETY: `ReadConsoleInputW` populates `UnicodeChar` on `KEY_EVENT_RECORD_0`.
                let code_unit = unsafe { key.uChar.UnicodeChar };
                if code_unit == 0 {
                    continue;
                }
                if let Some(ch) = char::from_u32(u32::from(code_unit)) {
                    let encoded = ch.encode_utf8(&mut utf8_buf);
                    for _ in 0..key.wRepeatCount.max(1) {
                        response.extend_from_slice(encoded.as_bytes());
                        if response.len() >= 2048 {
                            break;
                        }
                    }
                }
                if response.len() >= 2048 {
                    break;
                }
            }

            if has_da1_terminator(&response) || response.len() >= 2048 {
                break;
            }
        }

        drop(guard);

        let cell_px = parse_cell_pixel_size(&response, cols, rows);
        let support = if probe_graphics {
            let term_prog = std::env::var("TERM_PROGRAM").ok();
            parse_windows_probe_with_term(&response, term_prog.as_deref())
        } else {
            KittySupport::None
        };
        (support, cell_px)
    }
}

/// Runs a single-round-trip startup VT probe on native Windows consoles for graphics protocol
/// capabilities and `CSI 16t`/`14t` cell pixel dimensions.
#[cfg(windows)]
pub fn probe_windows_terminal(
    probe_graphics: bool,
    cols: u16,
    rows: u16,
) -> (KittySupport, Option<CellPixelSize>) {
    win_probe::probe_windows_terminal(probe_graphics, cols, rows)
}

#[cfg(not(unix))]
pub fn probe_kitty_support(_skip_shm: bool) -> KittySupport {
    KittySupport::None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_csi_t_handles_cell_and_window_pixel_responses() {
        let buf = b"\x1b[I\x1b[6;20;10t\x1b[4;800;1200t\x1b[?61;4c";
        assert_eq!(parse_csi_t_response(buf, 6), Some((10, 20)));
        assert_eq!(parse_csi_t_response(buf, 4), Some((1200, 800)));
        assert_eq!(parse_csi_t_response(b"\x1b[6;0;10t", 6), None);
        assert_eq!(parse_csi_t_response(b"\x1b[6;20;0t", 6), None);
        assert_eq!(parse_csi_t_response(b"\x1b[6;20t", 6), None);
        assert_eq!(parse_csi_t_response(b"\x1b[6;99999;10t", 6), None);
    }

    #[test]
    fn parse_cell_pixel_size_combines_16t_and_14t() {
        let both = parse_cell_pixel_size(b"\x1b[6;20;10t\x1b[4;800;1200t\x1b[?61;4c", 120, 40);
        assert_eq!(
            both,
            Some(CellPixelSize {
                width: 10,
                height: 20,
                win_width: 1200,
                win_height: 800,
                win_cols: 120,
                win_rows: 40,
            })
        );

        let only_16t = parse_cell_pixel_size(b"\x1b[6;18;9t\x1b[?61;4c", 120, 40);
        assert_eq!(
            only_16t,
            Some(CellPixelSize {
                width: 9,
                height: 18,
                win_width: 0,
                win_height: 0,
                win_cols: 120,
                win_rows: 40,
            })
        );

        let only_14t = parse_cell_pixel_size(b"\x1b[4;720;1080t\x1b[?61;4c", 120, 40);
        assert_eq!(
            only_14t,
            Some(CellPixelSize {
                width: 9,
                height: 18,
                win_width: 1080,
                win_height: 720,
                win_cols: 120,
                win_rows: 40,
            })
        );

        // Reject bogus 14t smaller than grid cell count and empty responses.
        assert_eq!(parse_cell_pixel_size(b"\x1b[4;10;10t", 120, 40), None);
        assert_eq!(parse_cell_pixel_size(b"\x1b[?61;4c", 120, 40), None);
    }

    #[test]
    fn parse_xtversion_extracts_dcs_payload() {
        assert_eq!(
            parse_xtversion(b"\x1bP>|WezTerm 20240203-110809\x1b\\\x1b[?61;4c"),
            Some("WezTerm 20240203-110809")
        );
        assert_eq!(
            parse_xtversion(b"\x1bP>|ghostty 1.4.0\x1b\\\x1b[?62;22c"),
            Some("ghostty 1.4.0")
        );
        assert_eq!(parse_xtversion(b"\x1bP>|\x1b\\"), None);
        assert_eq!(parse_xtversion(b"\x1b[?61;4c"), None);
    }

    #[test]
    fn parse_windows_probe_resolves_target_terminals() {
        // Real Kitty APC ACKs win first (e.g. fixed ConPTY).
        assert_eq!(
            parse_windows_probe_with_term(b"\x1b_Gi=33;OK\x1b\\\x1b[?61;4c", Some("WezTerm")),
            KittySupport::DirectCompressed
        );
        assert_eq!(
            parse_windows_probe_with_term(b"\x1b_Gi=31;OK\x1b\\\x1b[?61;4c", None),
            KittySupport::Direct
        );

        // Rio / Wintty / Ghostty under ConPTY where APC ACKs are dropped.
        assert_eq!(
            parse_windows_probe_with_term(b"\x1b[?61;4c", Some("rio")),
            KittySupport::DirectCompressed
        );
        assert_eq!(
            parse_windows_probe_with_term(b"\x1bP>|ghostty 1.4.0\x1b\\\x1b[?62;22c", None),
            KittySupport::DirectCompressed
        );
        assert_eq!(
            parse_windows_probe_with_term(b"\x1bP>|wintty 0.2.0\x1b\\\x1b[?62;22c", None),
            KittySupport::DirectCompressed
        );

        // WezTerm prefers iTerm2 on Windows to avoid negative z-index modal glitches.
        assert_eq!(
            parse_windows_probe_with_term(
                b"\x1bP>|WezTerm 20250101\x1b\\\x1b[?65;4c",
                Some("WezTerm")
            ),
            KittySupport::ITerm2
        );

        // Windows Terminal & Contour report Sixel in DA1.
        assert_eq!(
            parse_windows_probe_with_term(b"\x1b[?61;4;6;7;21;22c", None),
            KittySupport::Sixel
        );
        assert_eq!(
            parse_windows_probe_with_term(b"\x1b[?61;4c", Some("contour")),
            KittySupport::Sixel
        );

        // Non-matching XTVERSION word containing "rio" must not falsely match Rio.
        assert_eq!(
            parse_windows_probe_with_term(b"\x1bP>|SuperiorTerm 1.0\x1b\\\x1b[?61;6c", None),
            KittySupport::None
        );

        // Legacy conhost (no Sixel in DA1, no TERM_PROGRAM).
        assert_eq!(
            parse_windows_probe_with_term(b"\x1b[?61;6c", None),
            KittySupport::None
        );
    }
}
