//! RFB rectangle decoding (M7-06): Raw, CopyRect, RRE, Hextile, ZRLE and Tight (without JPEG,
//! which is never asked for), into an RGBA framebuffer. Every count and length from the server
//! is checked against the rectangle and the limits below before anything is allocated.

use std::io;

use flate2::{Decompress, FlushDecompress, Status};
use tokio::io::{AsyncRead, AsyncReadExt};

pub const RAW: i32 = 0;
pub const COPY_RECT: i32 = 1;
pub const RRE: i32 = 2;
pub const HEXTILE: i32 = 5;
pub const TIGHT: i32 = 7;
pub const ZRLE: i32 = 16;
pub const DESKTOP_SIZE: i32 = -223;

/// The largest desktop accepted: 16384 on a side and 32 Mpixels (128 MiB of RGBA).
pub const MAX_SIDE: u16 = 16384;
pub const MAX_PIXELS: usize = 32 << 20;
/// The most compressed data one rectangle may carry.
pub const MAX_COMPRESSED: usize = 64 << 20;

pub fn bad(m: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, m.into())
}

/// The desktop as RGBA, row by row.
pub struct Framebuffer {
    pub w: u16,
    pub h: u16,
    pub px: Vec<u8>,
}

impl Framebuffer {
    pub fn new(w: u16, h: u16) -> io::Result<Self> {
        if w > MAX_SIDE || h > MAX_SIDE || usize::from(w) * usize::from(h) > MAX_PIXELS {
            return Err(bad(format!(
                "a {w}×{h} desktop is larger than Terminax shows"
            )));
        }
        Ok(Framebuffer {
            w,
            h,
            px: vec![0; usize::from(w) * usize::from(h) * 4],
        })
    }

    fn at(&self, x: usize, y: usize) -> usize {
        (y * usize::from(self.w) + x) * 4
    }

    fn fill(&mut self, x: usize, y: usize, w: usize, h: usize, c: [u8; 4]) {
        for row in y..y + h {
            let i = self.at(x, row);
            for p in self.px[i..i + w * 4].as_chunks_mut::<4>().0.iter_mut() {
                p.copy_from_slice(&c);
            }
        }
    }

    /// The RGBA pixels of a region, for the UI.
    pub fn region(&self, x: u16, y: u16, w: u16, h: u16) -> Vec<u8> {
        let (x, y, w, h) = (
            usize::from(x),
            usize::from(y),
            usize::from(w),
            usize::from(h),
        );
        let mut out = Vec::with_capacity(w * h * 4);
        for row in y..y + h {
            let i = self.at(x, row);
            out.extend_from_slice(&self.px[i..i + w * 4]);
        }
        out
    }
}

/// RGBA from a 4-byte PIXEL in the format asked for (32 bpp, little-endian, R G B at 0 8 16).
fn px4(b: &[u8]) -> [u8; 4] {
    [b[0], b[1], b[2], 255]
}

/// RGBA from a 3-byte CPIXEL (ZRLE) or TPIXEL (Tight): R G B.
fn px3(b: &[u8]) -> [u8; 4] {
    [b[0], b[1], b[2], 255]
}

async fn u8_<R: AsyncRead + Unpin>(r: &mut R) -> io::Result<u8> {
    r.read_u8().await
}

async fn bytes<R: AsyncRead + Unpin>(r: &mut R, n: usize) -> io::Result<Vec<u8>> {
    let mut v = vec![0; n];
    r.read_exact(&mut v).await?;
    Ok(v)
}

/// The rectangle's area inside the framebuffer, or why not.
#[derive(Clone, Copy)]
pub struct Area {
    pub x: usize,
    pub y: usize,
    pub w: usize,
    pub h: usize,
}

pub struct Decoder {
    pub fb: Framebuffer,
    zrle: Decompress,
    tight: [Decompress; 4],
}

/// What a rectangle changed.
#[derive(Debug, PartialEq)]
pub enum Change {
    Pixels,
    Resized,
}

impl Decoder {
    pub fn new(w: u16, h: u16) -> io::Result<Self> {
        Ok(Decoder {
            fb: Framebuffer::new(w, h)?,
            zrle: Decompress::new(true),
            tight: std::array::from_fn(|_| Decompress::new(true)),
        })
    }

    /// Decodes one rectangle of a FramebufferUpdate.
    pub async fn rect<R: AsyncRead + Unpin>(
        &mut self,
        r: &mut R,
        (x, y, w, h): (u16, u16, u16, u16),
        encoding: i32,
    ) -> io::Result<Change> {
        if encoding == DESKTOP_SIZE {
            self.fb = Framebuffer::new(w, h)?;
            return Ok(Change::Resized);
        }
        let (x, y, w, h) = (
            usize::from(x),
            usize::from(y),
            usize::from(w),
            usize::from(h),
        );
        if x + w > usize::from(self.fb.w) || y + h > usize::from(self.fb.h) {
            return Err(bad("a rectangle lies outside the desktop"));
        }
        let a = Area { x, y, w, h };
        match encoding {
            RAW => {
                for row in y..y + h {
                    let line = bytes(r, w * 4).await?;
                    let i = self.fb.at(x, row);
                    for (d, s) in self.fb.px[i..i + w * 4]
                        .as_chunks_mut::<4>()
                        .0
                        .iter_mut()
                        .zip(line.as_chunks::<4>().0.iter())
                    {
                        d.copy_from_slice(&px4(s));
                    }
                }
            }
            COPY_RECT => {
                let sx = usize::from(r.read_u16().await?);
                let sy = usize::from(r.read_u16().await?);
                if sx + w > usize::from(self.fb.w) || sy + h > usize::from(self.fb.h) {
                    return Err(bad("CopyRect from outside the desktop"));
                }
                let src = self.fb.region(sx as u16, sy as u16, w as u16, h as u16);
                // An empty rectangle copies nothing (and chunks of 0 would panic).
                for (row, line) in src.chunks_exact(w.max(1) * 4).enumerate() {
                    let i = self.fb.at(x, y + row);
                    self.fb.px[i..i + w * 4].copy_from_slice(line);
                }
            }
            RRE => self.rre(r, a).await?,
            HEXTILE => self.hextile(r, a).await?,
            ZRLE => {
                let data = compressed(r).await?;
                // The most a rectangle's tiles can inflate to: raw pixels plus each tile's palette.
                let tiles = w.div_ceil(64) * h.div_ceil(64);
                let cap = w * h * 4 + tiles * (1 + 127 * 3) + 1024;
                let plain = inflate_upto(&mut self.zrle, &data, cap)?;
                zrle(&mut self.fb, a, &plain)?;
            }
            TIGHT => self.tight(r, a).await?,
            e => {
                return Err(bad(format!(
                    "the server used encoding {e}, which was not asked for"
                )));
            }
        }
        Ok(Change::Pixels)
    }

    async fn rre<R: AsyncRead + Unpin>(&mut self, r: &mut R, a: Area) -> io::Result<()> {
        let n = r.read_u32().await? as usize;
        if n > a.w * a.h {
            return Err(bad("RRE: more subrectangles than pixels"));
        }
        let bg = px4(&bytes(r, 4).await?);
        self.fb.fill(a.x, a.y, a.w, a.h, bg);
        // 12 bytes may paint the whole rectangle: the total painted is capped.
        let mut painted = 0usize;
        for _ in 0..n {
            let b = bytes(r, 12).await?;
            let c = px4(&b);
            let [sx, sy, sw, sh] =
                [4, 6, 8, 10].map(|i| usize::from(u16::from_be_bytes([b[i], b[i + 1]])));
            if sx + sw > a.w || sy + sh > a.h {
                return Err(bad("RRE: a subrectangle lies outside its rectangle"));
            }
            painted += sw * sh;
            if painted > 16 * a.w * a.h {
                return Err(bad("RRE: subrectangles overlap far beyond their rectangle"));
            }
            self.fb.fill(a.x + sx, a.y + sy, sw, sh, c);
        }
        Ok(())
    }

    async fn hextile<R: AsyncRead + Unpin>(&mut self, r: &mut R, a: Area) -> io::Result<()> {
        let (mut bg, mut fg) = ([0, 0, 0, 255], [255; 4]);
        for ty in (a.y..a.y + a.h).step_by(16) {
            for tx in (a.x..a.x + a.w).step_by(16) {
                let tw = 16.min(a.x + a.w - tx);
                let th = 16.min(a.y + a.h - ty);
                let sub = u8_(r).await?;
                if sub & 1 != 0 {
                    let raw = bytes(r, tw * th * 4).await?;
                    for (row, line) in raw.chunks_exact(tw * 4).enumerate() {
                        let i = self.fb.at(tx, ty + row);
                        for (d, s) in self.fb.px[i..i + tw * 4]
                            .as_chunks_mut::<4>()
                            .0
                            .iter_mut()
                            .zip(line.as_chunks::<4>().0.iter())
                        {
                            d.copy_from_slice(&px4(s));
                        }
                    }
                    continue;
                }
                if sub & 2 != 0 {
                    bg = px4(&bytes(r, 4).await?);
                }
                if sub & 4 != 0 {
                    fg = px4(&bytes(r, 4).await?);
                }
                self.fb.fill(tx, ty, tw, th, bg);
                if sub & 8 != 0 {
                    let n = usize::from(u8_(r).await?);
                    let coloured = sub & 16 != 0;
                    let each = if coloured { 6 } else { 2 };
                    let subs = bytes(r, n * each).await?;
                    for s in subs.chunks_exact(each) {
                        let (c, xy, wh) = if coloured {
                            (px4(s), s[4], s[5])
                        } else {
                            (fg, s[0], s[1])
                        };
                        let (sx, sy) = (usize::from(xy >> 4), usize::from(xy & 15));
                        let (sw, sh) = (usize::from(wh >> 4) + 1, usize::from(wh & 15) + 1);
                        if sx + sw > tw || sy + sh > th {
                            return Err(bad("Hextile: a subrectangle lies outside its tile"));
                        }
                        self.fb.fill(tx + sx, ty + sy, sw, sh, c);
                    }
                }
            }
        }
        Ok(())
    }

    async fn tight<R: AsyncRead + Unpin>(&mut self, r: &mut R, a: Area) -> io::Result<()> {
        let ctrl = u8_(r).await?;
        for (i, z) in self.tight.iter_mut().enumerate() {
            if ctrl & (1 << i) != 0 {
                *z = Decompress::new(true);
            }
        }
        match ctrl >> 4 {
            8 => {
                let c = px3(&bytes(r, 3).await?);
                self.fb.fill(a.x, a.y, a.w, a.h, c);
                Ok(())
            }
            9 => Err(bad("Tight JPEG, which was not asked for")),
            t if t & 8 == 0 => {
                let stream = usize::from(t & 3);
                let filter = if t & 4 != 0 { u8_(r).await? } else { 0 };
                let (palette, size) = match filter {
                    0 | 2 => (Vec::new(), a.w * a.h * 3),
                    1 => {
                        let n = usize::from(u8_(r).await?) + 1;
                        let pal: Vec<[u8; 4]> = bytes(r, n * 3)
                            .await?
                            .as_chunks::<3>()
                            .0
                            .iter()
                            .map(|c| px3(c))
                            .collect();
                        let size = if n == 2 {
                            a.w.div_ceil(8) * a.h
                        } else {
                            a.w * a.h
                        };
                        (pal, size)
                    }
                    f => return Err(bad(format!("Tight: unknown filter {f}"))),
                };
                let data = if size < 12 {
                    bytes(r, size).await?
                } else {
                    let len = compact_len(r).await?;
                    if len > MAX_COMPRESSED {
                        return Err(bad("Tight: compressed data too large"));
                    }
                    let z = bytes(r, len).await?;
                    let out = inflate_upto(&mut self.tight[stream], &z, size)?;
                    if out.len() != size {
                        return Err(bad("Tight: the data ended early"));
                    }
                    out
                };
                tight_pixels(&mut self.fb, a, filter, &palette, &data)
            }
            t => Err(bad(format!("Tight: unknown compression {t}"))),
        }
    }
}

async fn compressed<R: AsyncRead + Unpin>(r: &mut R) -> io::Result<Vec<u8>> {
    let n = r.read_u32().await? as usize;
    if n > MAX_COMPRESSED {
        return Err(bad("compressed data too large"));
    }
    bytes(r, n).await
}

/// Tight's 1-3 byte length, 7 bits a byte, low bits first.
async fn compact_len<R: AsyncRead + Unpin>(r: &mut R) -> io::Result<usize> {
    let mut n = 0usize;
    for i in 0..3 {
        let b = u8_(r).await?;
        if i == 2 {
            return Ok(n | (usize::from(b) << 14));
        }
        n |= usize::from(b & 0x7f) << (7 * i);
        if b & 0x80 == 0 {
            break;
        }
    }
    Ok(n)
}

/// Feeds `input` to a zlib stream kept across rectangles; more than `cap` bytes out is refused.
fn inflate_upto(z: &mut Decompress, input: &[u8], cap: usize) -> io::Result<Vec<u8>> {
    let mut out = Vec::with_capacity(cap.min(1 << 20));
    let mut pos = 0;
    loop {
        if out.len() == out.capacity() {
            if out.len() >= cap {
                // Full: the input must be used up, else the server sent more than it may.
                if pos < input.len() {
                    return Err(bad("compressed data inflates past the rectangle"));
                }
                break;
            }
            out.reserve((cap - out.len()).min(1 << 20));
        }
        let (bi, bo) = (z.total_in(), z.total_out());
        let st = z
            .decompress_vec(&input[pos..], &mut out, FlushDecompress::Sync)
            .map_err(|e| bad(format!("zlib: {e}")))?;
        pos += (z.total_in() - bi) as usize;
        let progressed = z.total_in() != bi || z.total_out() != bo;
        if st == Status::StreamEnd
            || (pos >= input.len() && out.len() < out.capacity())
            || !progressed
        {
            break;
        }
    }
    if out.len() > cap {
        return Err(bad("compressed data inflates past the rectangle"));
    }
    Ok(out)
}

fn zrle(fb: &mut Framebuffer, a: Area, d: &[u8]) -> io::Result<()> {
    let mut p = 0usize;
    let mut take = |n: usize| -> io::Result<&[u8]> {
        let s = d
            .get(p..p + n)
            .ok_or_else(|| bad("ZRLE: the data ended early"))?;
        p += n;
        Ok(s)
    };
    let mut tile = Vec::with_capacity(64 * 64);
    for ty in (a.y..a.y + a.h).step_by(64) {
        for tx in (a.x..a.x + a.w).step_by(64) {
            let tw = 64.min(a.x + a.w - tx);
            let th = 64.min(a.y + a.h - ty);
            let n = tw * th;
            tile.clear();
            let sub = take(1)?[0];
            match sub {
                0 => tile.extend(take(n * 3)?.as_chunks::<3>().0.iter().map(|c| px3(c))),
                1 => {
                    let c = px3(take(3)?);
                    tile.resize(n, c);
                }
                2..=16 => {
                    let pal: Vec<[u8; 4]> = take(usize::from(sub) * 3)?
                        .as_chunks::<3>()
                        .0
                        .iter()
                        .map(|c| px3(c))
                        .collect();
                    let bits = match sub {
                        2 => 1,
                        3 | 4 => 2,
                        _ => 4,
                    };
                    let row = (tw * bits).div_ceil(8);
                    let packed = take(row * th)?;
                    for y in 0..th {
                        for x in 0..tw {
                            let bit = x * bits;
                            let byte = packed[y * row + bit / 8];
                            let i = usize::from((byte >> (8 - bits - bit % 8)) & ((1 << bits) - 1));
                            tile.push(
                                *pal.get(i)
                                    .ok_or_else(|| bad("ZRLE: palette index out of range"))?,
                            );
                        }
                    }
                }
                128 | 130..=255 => {
                    let pal: Vec<[u8; 4]> = if sub == 128 {
                        Vec::new()
                    } else {
                        take(usize::from(sub - 128) * 3)?
                            .as_chunks::<3>()
                            .0
                            .iter()
                            .map(|c| px3(c))
                            .collect()
                    };
                    while tile.len() < n {
                        let (c, run) = if sub == 128 {
                            (px3(take(3)?), true)
                        } else {
                            let i = take(1)?[0];
                            let c = *pal
                                .get(usize::from(i & 127))
                                .ok_or_else(|| bad("ZRLE: palette index out of range"))?;
                            (c, i & 128 != 0)
                        };
                        let mut len = 1;
                        if run {
                            loop {
                                let b = take(1)?[0];
                                len += usize::from(b);
                                if b != 255 {
                                    break;
                                }
                                if len > n {
                                    return Err(bad("ZRLE: a run longer than its tile"));
                                }
                            }
                        }
                        if tile.len() + len > n {
                            return Err(bad("ZRLE: a run longer than its tile"));
                        }
                        tile.resize(tile.len() + len, c);
                    }
                }
                s => return Err(bad(format!("ZRLE: unknown subencoding {s}"))),
            }
            for (row, line) in tile.chunks_exact(tw).enumerate() {
                let i = fb.at(tx, ty + row);
                for (d, c) in fb.px[i..i + tw * 4]
                    .as_chunks_mut::<4>()
                    .0
                    .iter_mut()
                    .zip(line)
                {
                    d.copy_from_slice(c);
                }
            }
        }
    }
    Ok(())
}

fn tight_pixels(
    fb: &mut Framebuffer,
    a: Area,
    filter: u8,
    pal: &[[u8; 4]],
    d: &[u8],
) -> io::Result<()> {
    let mut put = |x: usize, y: usize, c: [u8; 4]| {
        let i = fb.at(a.x + x, a.y + y);
        fb.px[i..i + 4].copy_from_slice(&c);
    };
    match filter {
        0 => {
            for (i, c) in d.as_chunks::<3>().0.iter().enumerate() {
                put(i % a.w, i / a.w, px3(c));
            }
        }
        1 if pal.len() == 2 => {
            let row = a.w.div_ceil(8);
            for y in 0..a.h {
                for x in 0..a.w {
                    let bit = (d[y * row + x / 8] >> (7 - x % 8)) & 1;
                    put(x, y, pal[usize::from(bit)]);
                }
            }
        }
        1 => {
            for (i, &ix) in d.iter().enumerate() {
                let c = *pal
                    .get(usize::from(ix))
                    .ok_or_else(|| bad("Tight: palette index out of range"))?;
                put(i % a.w, i / a.w, c);
            }
        }
        _ => {
            // Gradient: each channel predicted from left + above - above-left, clamped.
            let mut prev = vec![[0u8; 3]; a.w];
            let mut cur = vec![[0u8; 3]; a.w];
            for y in 0..a.h {
                for x in 0..a.w {
                    let i = (y * a.w + x) * 3;
                    for c in 0..3 {
                        let left = if x > 0 { i32::from(cur[x - 1][c]) } else { 0 };
                        let up = i32::from(prev[x][c]);
                        let ul = if x > 0 { i32::from(prev[x - 1][c]) } else { 0 };
                        let pred = (left + up - ul).clamp(0, 255) as u8;
                        cur[x][c] = d[i + c].wrapping_add(pred);
                    }
                    put(x, y, [cur[x][0], cur[x][1], cur[x][2], 255]);
                }
                std::mem::swap(&mut prev, &mut cur);
            }
        }
    }
    Ok(())
}
