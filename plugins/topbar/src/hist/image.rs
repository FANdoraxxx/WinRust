//! Validate packed clipboard DIBs before touching pixels. No on-disk clipboard cache.
use windows_sys::Win32::Graphics::Gdi::*;

#[derive(Debug, PartialEq)]
pub(super) struct Picture {
    pub w: usize,
    pub h: usize,
    pub dib: Vec<u8>,
    offset: usize,
    stride: usize,
    bpp: usize,
    inverted: bool,
}

impl Picture {
    pub fn read(data: &[u8]) -> Option<Self> {
        if !(40..=super::BUDGET).contains(&data.len()) { return None; }
        let field = |i| u32::from_le_bytes(data[i..i + 4].try_into().unwrap()) as usize;
        let (header, w, height) = (field(0), field(4), field(8) as i32);
        let h = height.unsigned_abs() as usize;
        let depth = field(12) >> 16;
        if !matches!(header, 40 | 52 | 56 | 108 | 124) || w == 0 || h == 0 || w.max(h) > 65536
            || field(12) & 65535 != 1 || !matches!(depth, 24 | 32) || !matches!(field(16), 0 | 3) { return None; }
        let bpp = depth / 8;
        let stride = (w * bpp).next_multiple_of(4);
        let masks = if header == 40 && field(16) == 3 { 12 } else { 0 };
        let offset = (header + masks).checked_add(field(32).checked_mul(4)?)?;
        if offset.checked_add(stride.checked_mul(h)?)? > data.len() { return None; }
        Some(Self { w, h, dib: data.to_vec(), offset, stride, bpp, inverted: height > 0 })
    }

    pub fn preview(&self) -> Preview {
        let scale = (self.w as f64 / 112.).max(self.h as f64 / 64.).max(1.);
        let w = (self.w as f64 / scale).round().max(1.) as usize;
        let h = (self.h as f64 / scale).round().max(1.) as usize;
        let mut pixels = Vec::with_capacity(w * h);
        for y in 0..h {
            let row = y * self.h / h;
            let start = self.offset + (if self.inverted { self.h - 1 - row } else { row }) * self.stride;
            for x in 0..w {
                let i = start + (x * self.w / w) * self.bpp;
                pixels.push([self.dib[i], self.dib[i + 1], self.dib[i + 2], 0]);
            }
        }
        Preview { pixels, w: w as i32, h: h as i32 }
    }
}

pub(crate) struct Preview {
    pixels: Vec<[u8; 4]>,
    w: i32,
    h: i32,
}

impl Preview {
    pub fn draw(&self, dc: HDC, x: i32, middle: i32, width: i32, height: i32) {
        let ratio = (width as f64 / self.w as f64).min(height as f64 / self.h as f64);
        let w = ((self.w as f64 * ratio) as i32).max(1);
        let h = ((self.h as f64 * ratio) as i32).max(1);
        let info = BITMAPINFO { bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: self.w, biHeight: -self.h,
            biPlanes: 1, biBitCount: 32, ..Default::default()
        }, ..Default::default() };
        unsafe {
            StretchDIBits(dc, x + (width - w) / 2, middle - h / 2, w, h, 0, 0, self.w, self.h,
                self.pixels.as_ptr().cast(), &info, DIB_RGB_COLORS, SRCCOPY);
        }
    }
}

#[test]
fn padded_rows_both_orientations_and_truncation() {
    let mut b = [0u8; 48];
    b[0] = 40; b[4] = 1; b[8] = 2; b[12] = 1; b[14] = 24;
    b[40] = 7; b[44] = 9;
    assert_eq!(Picture::read(&b).unwrap().preview().pixels[0][0], 9);
    b[8..12].copy_from_slice(&(-2i32).to_le_bytes());
    assert_eq!(Picture::read(&b).unwrap().preview().pixels[0][0], 7);
    assert!(Picture::read(&b[..47]).is_none());
    b[32..36].fill(255);
    assert!(Picture::read(&b).is_none());
}
