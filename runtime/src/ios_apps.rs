//! Live `ios-root` application scanner and localhost IPC bridge.
//!
//! Single source of truth for installed iOS applications:
//! - System apps: `<ios_root>/Applications/*.app`
//! - User apps:   `<ios_root>/private/var/containers/Bundle/Application/<UUID>/*.app`
//!
//! No persistent JSON registry is written or maintained; every query scans the
//! real `ios-root` filesystem (transparently following `HMHOSTLINK` virtual
//! host-binds) and parses each bundle's `Info.plist` directly.

use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::ffi::{c_char, CStr, CString};
use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

pub const IOS_APP_BRIDGE_PORT: u16 = 48491;
const HM_HOST_LINK_MAGIC: &[u8] = b"\x7fHMHOSTLINK\n";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IosRootApp {
    pub name: String,
    pub bundle_id: String,
    pub version: String,
    /// `"user"` (from `/private/var/containers/Bundle/Application`) or
    /// `"system"` (from `/Applications`).
    pub category: String,
    /// Guest-visible path inside `ios-root`, e.g. `/Applications/Preferences.app`
    /// or `/private/var/containers/Bundle/Application/<UUID>/App.app`.
    pub app_path: String,
    /// Container UUID for user apps (`""` for system apps).
    pub container_uuid: String,
    /// Associated HarmonyOS `guest_*` feature module name if backed by a guest HAP.
    pub module_name: String,
    /// Deterministic `Guest_<8hex>Ability` when `module_name` is non-empty.
    pub ability_name: String,
    /// Host path to a cached standard (non-CgBI) PNG icon if available.
    pub icon_path: String,
    /// `true` for user apps under `/private/var/containers/Bundle/Application`,
    /// `false` for system apps under `/Applications`.
    pub removable: bool,
}

fn sha256_bytes(data: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut msg = Vec::with_capacity((data.len() + 9 + 63) & !63);
    msg.extend_from_slice(data);
    msg.push(0x80);
    while (msg.len() % 64) != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in msg.chunks_exact(64) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }
    let mut out = [0u8; 32];
    for (i, word) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

pub fn make_ability_name(bundle_id: &str) -> String {
    let digest = sha256_bytes(bundle_id.as_bytes());
    format!(
        "Guest_{:02x}{:02x}{:02x}{:02x}Ability",
        digest[0], digest[1], digest[2], digest[3]
    )
}

fn read_host_bind_target(path: &Path) -> Option<String> {
    let meta = fs::symlink_metadata(path).ok()?;
    if meta.file_type().is_symlink() {
        return fs::read_link(path)
            .ok()
            .map(|p| p.to_string_lossy().into_owned());
    }
    if !meta.file_type().is_file()
        || meta.len() < HM_HOST_LINK_MAGIC.len() as u64
        || meta.len() > 2048
    {
        return None;
    }
    let bytes = fs::read(path).ok()?;
    let target = bytes.strip_prefix(HM_HOST_LINK_MAGIC)?;
    std::str::from_utf8(target)
        .ok()
        .map(|s| s.trim_end_matches(['\n', '\r', '\0']).to_string())
}

fn extract_guest_module_from_host_path(host_path: &str) -> Option<String> {
    let marker = "/haps/";
    let pos = host_path.find(marker)?;
    let rest = &host_path[pos + marker.len()..];
    let mod_name = rest.split('/').next()?;
    if mod_name.starts_with("guest_") && !mod_name.is_empty() {
        Some(mod_name.to_string())
    } else {
        None
    }
}

const PNG_SIG: &[u8; 8] = b"\x89PNG\r\n\x1a\n";

fn is_standard_png(bytes: &[u8]) -> bool {
    bytes.len() >= 24 && &bytes[0..8] == PNG_SIG && &bytes[12..16] != b"CgBI"
}

fn crc32_ieee(data: &[u8]) -> u32 {
    let mut crc: u32 = 0xFFFF_FFFF;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            if (crc & 1) != 0 {
                crc = (crc >> 1) ^ 0xEDB8_8320;
            } else {
                crc >>= 1;
            }
        }
    }
    !crc
}

fn adler32_bytes(data: &[u8]) -> u32 {
    const MOD_ADLER: u32 = 65521;
    let mut a: u32 = 1;
    let mut b: u32 = 0;
    for &byte in data {
        a = (a + byte as u32) % MOD_ADLER;
        b = (b + a) % MOD_ADLER;
    }
    (b << 16) | a
}

fn append_png_chunk(out: &mut Vec<u8>, ctype: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let start = out.len();
    out.extend_from_slice(ctype);
    out.extend_from_slice(data);
    let crc = crc32_ieee(&out[start..]);
    out.extend_from_slice(&crc.to_be_bytes());
}

fn paeth_predictor(a: u8, b: u8, c: u8) -> u8 {
    let a = a as i32;
    let b = b as i32;
    let c = c as i32;
    let p = a + b - c;
    let pa = (p - a).abs();
    let pb = (p - b).abs();
    let pc = (p - c).abs();
    if pa <= pb && pa <= pc {
        a as u8
    } else if pb <= pc {
        b as u8
    } else {
        c as u8
    }
}

struct BitReader<'a> {
    data: &'a [u8],
    pos: usize,
    bit_buf: u64,
    bit_cnt: u8,
}

impl<'a> BitReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            pos: 0,
            bit_buf: 0,
            bit_cnt: 0,
        }
    }

    fn ensure(&mut self, n: u8) -> bool {
        while self.bit_cnt < n && self.pos < self.data.len() {
            self.bit_buf |= (self.data[self.pos] as u64) << self.bit_cnt;
            self.pos += 1;
            self.bit_cnt += 8;
        }
        self.bit_cnt >= n
    }

    fn read_bits(&mut self, n: u8) -> Option<u32> {
        if n == 0 {
            return Some(0);
        }
        if !self.ensure(n) {
            return None;
        }
        let val = (self.bit_buf & ((1u64 << n) - 1)) as u32;
        self.bit_buf >>= n;
        self.bit_cnt -= n;
        Some(val)
    }

    fn align_byte(&mut self) {
        let drop = self.bit_cnt % 8;
        self.bit_buf >>= drop;
        self.bit_cnt -= drop;
    }

    fn read_aligned_u16_le(&mut self) -> Option<u16> {
        let lo = self.read_bits(8)? as u16;
        let hi = self.read_bits(8)? as u16;
        Some(lo | (hi << 8))
    }

    fn read_aligned_bytes(&mut self, len: usize, out: &mut Vec<u8>) -> Option<()> {
        for _ in 0..len {
            out.push(self.read_bits(8)? as u8);
        }
        Some(())
    }
}

struct HuffTable {
    counts: [u16; 16],
    symbols: Vec<u16>,
}

impl HuffTable {
    fn from_lengths(lengths: &[u8]) -> Option<Self> {
        let mut counts = [0u16; 16];
        for &len in lengths {
            if (len as usize) >= counts.len() {
                return None;
            }
            if len > 0 {
                counts[len as usize] += 1;
            }
        }
        let mut offsets = [0u16; 16];
        let mut total = 0u16;
        for bits in 1..16 {
            offsets[bits] = total;
            total = total.checked_add(counts[bits])?;
        }
        let mut symbols = vec![0u16; total as usize];
        for (sym, &len) in lengths.iter().enumerate() {
            if len > 0 {
                let idx = offsets[len as usize] as usize;
                offsets[len as usize] += 1;
                symbols[idx] = sym as u16;
            }
        }
        Some(Self { counts, symbols })
    }

    fn decode(&self, br: &mut BitReader<'_>) -> Option<u16> {
        let mut code: i32 = 0;
        let mut first: i32 = 0;
        let mut index: i32 = 0;
        for bits in 1..16 {
            code |= br.read_bits(1)? as i32;
            let count = self.counts[bits] as i32;
            if code - count < first {
                return self.symbols.get((index + (code - first)) as usize).copied();
            }
            index += count;
            first = (first + count) << 1;
            code <<= 1;
        }
        None
    }
}

/// Pure-Rust RFC 1951 raw DEFLATE decompressor (used for Apple CgBI PNG IDAT streams).
fn inflate_raw_deflate(input: &[u8], max_output: usize) -> Option<Vec<u8>> {
    const LEN_BASE: [usize; 29] = [
        3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115,
        131, 163, 195, 227, 258,
    ];
    const LEN_EXTRA: [u8; 29] = [
        0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
    ];
    const DIST_BASE: [usize; 30] = [
        1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
        2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
    ];
    const DIST_EXTRA: [u8; 30] = [
        0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12,
        13, 13,
    ];
    const CLEN_ORDER: [usize; 19] = [
        16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
    ];

    let mut br = BitReader::new(input);
    let mut out = Vec::with_capacity(max_output.min(65536));

    loop {
        let bfinal = br.read_bits(1)?;
        let btype = br.read_bits(2)?;
        match btype {
            0 => {
                br.align_byte();
                let len = br.read_aligned_u16_le()? as usize;
                let nlen = br.read_aligned_u16_le()? as usize;
                if (len ^ 0xFFFF) != nlen {
                    return None;
                }
                if out.len().saturating_add(len) > max_output {
                    return None;
                }
                br.read_aligned_bytes(len, &mut out)?;
            }
            1 | 2 => {
                let (litlen_tbl, dist_tbl) = if btype == 1 {
                    let mut ll = [0u8; 288];
                    ll[0..144].fill(8);
                    ll[144..256].fill(9);
                    ll[256..280].fill(7);
                    ll[280..288].fill(8);
                    let dl = [5u8; 32];
                    (HuffTable::from_lengths(&ll)?, HuffTable::from_lengths(&dl)?)
                } else {
                    let hlit = br.read_bits(5)? as usize + 257;
                    let hdist = br.read_bits(5)? as usize + 1;
                    let hclen = br.read_bits(4)? as usize + 4;
                    if hlit > 286 || hdist > 30 {
                        return None;
                    }
                    let mut clen = [0u8; 19];
                    for i in 0..hclen {
                        clen[CLEN_ORDER[i]] = br.read_bits(3)? as u8;
                    }
                    let clen_tbl = HuffTable::from_lengths(&clen)?;
                    let total = hlit + hdist;
                    let mut lens = Vec::with_capacity(total);
                    while lens.len() < total {
                        let sym = clen_tbl.decode(&mut br)?;
                        match sym {
                            0..=15 => lens.push(sym as u8),
                            16 => {
                                let prev = *lens.last()?;
                                let rep = br.read_bits(2)? as usize + 3;
                                if lens.len() + rep > total {
                                    return None;
                                }
                                lens.resize(lens.len() + rep, prev);
                            }
                            17 => {
                                let rep = br.read_bits(3)? as usize + 3;
                                if lens.len() + rep > total {
                                    return None;
                                }
                                lens.resize(lens.len() + rep, 0);
                            }
                            18 => {
                                let rep = br.read_bits(7)? as usize + 11;
                                if lens.len() + rep > total {
                                    return None;
                                }
                                lens.resize(lens.len() + rep, 0);
                            }
                            _ => return None,
                        }
                    }
                    (
                        HuffTable::from_lengths(&lens[..hlit])?,
                        HuffTable::from_lengths(&lens[hlit..])?,
                    )
                };

                loop {
                    let sym = litlen_tbl.decode(&mut br)? as usize;
                    if sym < 256 {
                        if out.len() >= max_output {
                            return None;
                        }
                        out.push(sym as u8);
                    } else if sym == 256 {
                        break;
                    } else if sym <= 285 {
                        let lidx = sym - 257;
                        let length = LEN_BASE[lidx] + br.read_bits(LEN_EXTRA[lidx])? as usize;
                        let dsym = dist_tbl.decode(&mut br)? as usize;
                        if dsym >= 30 {
                            return None;
                        }
                        let dist = DIST_BASE[dsym] + br.read_bits(DIST_EXTRA[dsym])? as usize;
                        if dist == 0 || dist > out.len() || out.len().saturating_add(length) > max_output {
                            return None;
                        }
                        for _ in 0..length {
                            let b = out[out.len() - dist];
                            out.push(b);
                        }
                    } else {
                        return None;
                    }
                }
            }
            _ => return None,
        }
        if bfinal != 0 {
            break;
        }
    }
    Some(out)
}

fn zlib_wrap_stored(raw: &[u8]) -> Vec<u8> {
    let chunk_max = 65535usize;
    let num_blocks = raw.len().div_ceil(chunk_max).max(1);
    let mut out = Vec::with_capacity(2 + raw.len() + num_blocks * 5 + 4);
    out.extend_from_slice(&[0x78, 0x01]);
    if raw.is_empty() {
        out.extend_from_slice(&[0x01, 0x00, 0x00, 0xFF, 0xFF]);
    } else {
        let mut off = 0usize;
        while off < raw.len() {
            let end = (off + chunk_max).min(raw.len());
            let slice = &raw[off..end];
            let bfinal: u8 = if end == raw.len() { 1 } else { 0 };
            let len = slice.len() as u16;
            out.push(bfinal);
            out.extend_from_slice(&len.to_le_bytes());
            out.extend_from_slice(&(!len).to_le_bytes());
            out.extend_from_slice(slice);
            off = end;
        }
    }
    out.extend_from_slice(&adler32_bytes(raw).to_be_bytes());
    out
}

/// Normalize an Apple CgBI PNG (raw DEFLATE IDAT + premultiplied BGRA) into a
/// standard PNG readable by HarmonyOS `Image` / libpng. Standard non-CgBI PNGs
/// are returned unchanged.
pub fn normalize_png_bytes_if_cgbi(bytes: &[u8]) -> Option<Vec<u8>> {
    if bytes.len() < 24 || &bytes[0..8] != PNG_SIG {
        return None;
    }
    let mut is_cgbi = false;
    let mut ihdr: Option<&[u8]> = None;
    let mut idat = Vec::new();
    let mut ancillary: Vec<([u8; 4], &[u8])> = Vec::new();
    let mut off = 8usize;
    while off + 12 <= bytes.len() {
        let len = u32::from_be_bytes(bytes[off..off + 4].try_into().ok()?) as usize;
        let ctype: [u8; 4] = bytes[off + 4..off + 8].try_into().ok()?;
        let data_start = off + 8;
        let data_end = data_start.checked_add(len)?;
        let next = data_end.checked_add(4)?;
        if next > bytes.len() {
            return None;
        }
        let data = &bytes[data_start..data_end];
        match &ctype {
            b"CgBI" => is_cgbi = true,
            b"iDOT" => {}
            b"IHDR" => ihdr = Some(data),
            b"IDAT" => idat.extend_from_slice(data),
            b"IEND" => break,
            b"sRGB" | b"gAMA" | b"cHRM" => ancillary.push((ctype, data)),
            _ => {}
        }
        off = next;
    }
    if !is_cgbi {
        return Some(bytes.to_vec());
    }
    let ihdr = ihdr?;
    if ihdr.len() != 13 || idat.is_empty() {
        return None;
    }
    let width = u32::from_be_bytes(ihdr[0..4].try_into().ok()?) as usize;
    let height = u32::from_be_bytes(ihdr[4..8].try_into().ok()?) as usize;
    let bit_depth = ihdr[8];
    let color_type = ihdr[9];
    let interlace = ihdr[12];
    if width == 0 || height == 0 || width > 2048 || height > 2048 || bit_depth != 8 || interlace != 0 {
        return None;
    }
    let bpp = match color_type {
        6 => 4usize,
        2 => 3usize,
        _ => return None,
    };
    let row_bytes = width.checked_mul(bpp)?;
    let stride = row_bytes.checked_add(1)?;
    let expected = height.checked_mul(stride)?;
    let inflated = inflate_raw_deflate(&idat, expected.saturating_add(4096))?;
    if inflated.len() < expected {
        return None;
    }

    let mut prev = vec![0u8; row_bytes];
    let mut curr = vec![0u8; row_bytes];
    let mut rebuilt = Vec::with_capacity(expected);
    for y in 0..height {
        let row = &inflated[y * stride..(y + 1) * stride];
        let filter = row[0];
        let src = &row[1..];
        match filter {
            0 => curr.copy_from_slice(src),
            1 => {
                for x in 0..row_bytes {
                    let left = if x >= bpp { curr[x - bpp] } else { 0 };
                    curr[x] = src[x].wrapping_add(left);
                }
            }
            2 => {
                for x in 0..row_bytes {
                    curr[x] = src[x].wrapping_add(prev[x]);
                }
            }
            3 => {
                for x in 0..row_bytes {
                    let left = if x >= bpp { curr[x - bpp] as u16 } else { 0 };
                    let up = prev[x] as u16;
                    curr[x] = src[x].wrapping_add(((left + up) / 2) as u8);
                }
            }
            4 => {
                for x in 0..row_bytes {
                    let a = if x >= bpp { curr[x - bpp] } else { 0 };
                    let b = prev[x];
                    let c = if x >= bpp { prev[x - bpp] } else { 0 };
                    curr[x] = src[x].wrapping_add(paeth_predictor(a, b, c));
                }
            }
            _ => return None,
        }
        prev.copy_from_slice(&curr);
        rebuilt.push(0); // Filter None
        if bpp == 4 {
            for px in curr.chunks_exact(4) {
                let (b, g, r, a) = (px[0], px[1], px[2], px[3]);
                if a == 0 {
                    rebuilt.extend_from_slice(&[0, 0, 0, 0]);
                } else if a == 255 {
                    rebuilt.extend_from_slice(&[r, g, b, 255]);
                } else {
                    let a32 = a as u32;
                    let r_out = ((r as u32 * 255 + a32 / 2) / a32).min(255) as u8;
                    let g_out = ((g as u32 * 255 + a32 / 2) / a32).min(255) as u8;
                    let b_out = ((b as u32 * 255 + a32 / 2) / a32).min(255) as u8;
                    rebuilt.extend_from_slice(&[r_out, g_out, b_out, a]);
                }
            }
        } else {
            for px in curr.chunks_exact(3) {
                rebuilt.extend_from_slice(&[px[2], px[1], px[0]]);
            }
        }
    }

    let zlib_idat = zlib_wrap_stored(&rebuilt);
    let mut out = Vec::with_capacity(zlib_idat.len() + 128);
    out.extend_from_slice(PNG_SIG);
    append_png_chunk(&mut out, b"IHDR", ihdr);
    for (ctype, data) in ancillary {
        append_png_chunk(&mut out, &ctype, data);
    }
    append_png_chunk(&mut out, b"IDAT", &zlib_idat);
    append_png_chunk(&mut out, b"IEND", &[]);
    Some(out)
}

fn sanitize_icon_filename(bundle_id: &str) -> String {
    let mut out = String::with_capacity(bundle_id.len() + 4);
    for ch in bundle_id.chars() {
        if ch.is_ascii_alphanumeric() || ch == '.' || ch == '_' || ch == '-' {
            out.push(ch);
        } else {
            out.push('_');
        }
    }
    out.push_str(".png");
    out
}

fn score_icon_filename(name: &str) -> i32 {
    let lower = name.to_ascii_lowercase();
    if !lower.ends_with(".png") {
        return -1;
    }
    if lower.contains("doc_icon")
        || lower.contains("documenticon")
        || lower.contains("noicon")
        || lower.contains("extensionicon")
        || lower.contains("launchimage")
        || lower.contains("spotlight")
        || lower.contains("starkcanvas")
        || lower.starts_with("default")
    {
        return -1;
    }
    let is_home_size = lower.contains("60x60")
        || lower.contains("76x76")
        || lower.contains("83.5x83.5")
        || lower.contains("120")
        || lower.contains("180");
    let mut score = if lower.starts_with("appicon") {
        1000
    } else if lower.contains("icon") {
        400
    } else if is_home_size {
        300
    } else {
        return -1;
    };
    if lower.contains("60x60@3x") || lower.contains("180") {
        score += 500;
    } else if lower.contains("83.5x83.5@2x") || lower.contains("167") {
        score += 450;
    } else if lower.contains("76x76@2x") || lower.contains("152") {
        score += 400;
    } else if lower.contains("60x60@2x") || lower.contains("120") {
        score += 350;
    }
    if !lower.contains("~ipad") {
        score += 10;
    }
    score
}

fn collect_icon_candidates_from_plist(dict: &plist::Dictionary) -> Vec<String> {
    let mut out = Vec::new();
    for key in ["CFBundleIcons", "CFBundleIcons~iphone", "CFBundleIcons~ipad"] {
        if let Some(primary) = dict
            .get(key)
            .and_then(plist::Value::as_dictionary)
            .and_then(|d| d.get("CFBundlePrimaryIcon"))
            .and_then(plist::Value::as_dictionary)
        {
            if let Some(files) = primary
                .get("CFBundleIconFiles")
                .and_then(plist::Value::as_array)
            {
                for item in files {
                    if let Some(s) = item.as_string() {
                        out.push(s.to_string());
                    }
                }
            }
            if let Some(name) = primary
                .get("CFBundleIconName")
                .and_then(plist::Value::as_string)
            {
                out.push(name.to_string());
            }
        }
    }
    if let Some(files) = dict.get("CFBundleIconFiles").and_then(plist::Value::as_array) {
        for item in files {
            if let Some(s) = item.as_string() {
                out.push(s.to_string());
            }
        }
    }
    if let Some(s) = dict.get("CFBundleIconFile").and_then(plist::Value::as_string) {
        out.push(s.to_string());
    }
    if let Some(s) = dict.get("CFBundleIconName").and_then(plist::Value::as_string) {
        out.push(s.to_string());
    }
    out
}

fn find_and_normalize_png_icon(app_dir: &Path, dict: &plist::Dictionary) -> Option<Vec<u8>> {
    // 1. Check sibling `icon.png` if staged next to `.app`.
    if let Some(parent) = app_dir.parent() {
        let sibling = parent.join("icon.png");
        if let Ok(bytes) = fs::read(&sibling) {
            if let Some(norm) = normalize_png_bytes_if_cgbi(&bytes) {
                return Some(norm);
            }
        }
    }

    // 2. Check explicit Info.plist icon prefixes (preferring @3x then @2x then bare).
    for base in collect_icon_candidates_from_plist(dict) {
        let trimmed = base.trim_end_matches(".png");
        for suffix in [
            "60x60@3x.png",
            "60x60@2x.png",
            "@3x.png",
            "@2x.png",
            ".png",
            "~iphone.png",
            "@2x~iphone.png",
        ] {
            let cand = app_dir.join(format!("{trimmed}{suffix}"));
            if let Ok(bytes) = fs::read(&cand) {
                if let Some(norm) = normalize_png_bytes_if_cgbi(&bytes) {
                    return Some(norm);
                }
            }
        }
    }

    // 3. Scan top-level `.png` files in the `.app` directory by icon priority score.
    let Ok(rd) = fs::read_dir(app_dir) else {
        return None;
    };
    let mut scored: Vec<(i32, PathBuf)> = Vec::new();
    for entry in rd.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(fname) = entry.file_name().to_str().map(str::to_string) else {
            continue;
        };
        let sc = score_icon_filename(&fname);
        if sc >= 0 {
            scored.push((sc, path));
        }
    }
    scored.sort_by(|a, b| b.0.cmp(&a.0));
    for (_, path) in scored {
        if let Ok(bytes) = fs::read(&path) {
            if let Some(norm) = normalize_png_bytes_if_cgbi(&bytes) {
                return Some(norm);
            }
        }
    }
    None
}

fn cache_icon_for_app(
    app_dir: &Path,
    dict: &plist::Dictionary,
    bundle_id: &str,
    icon_cache_dir: Option<&Path>,
) -> String {
    let Some(cache_dir) = icon_cache_dir else {
        return String::new();
    };
    let _ = fs::create_dir_all(cache_dir);
    let dst = cache_dir.join(sanitize_icon_filename(bundle_id));
    if fs::metadata(&dst).map(|m| m.len() > 24).unwrap_or(false) {
        return dst.to_string_lossy().into_owned();
    }
    if let Some(bytes) = find_and_normalize_png_icon(app_dir, dict) {
        if fs::write(&dst, &bytes).is_ok() {
            return dst.to_string_lossy().into_owned();
        }
    }
    String::new()
}

/// Determine whether a system `.app` under `/Applications` is a user-facing
/// iOS system application using standard Apple `Info.plist` visibility keys
/// (excluding hidden ViewServices, LaunchAngels, background services, and
/// sticker-only hosts).
pub fn is_visible_system_app_plist(dict: &plist::Dictionary) -> bool {
    if dict
        .get("LSBackgroundOnly")
        .and_then(plist::Value::as_boolean)
        == Some(true)
    {
        return false;
    }
    if dict
        .get("LSApplicationLaunchProhibited")
        .and_then(plist::Value::as_boolean)
        == Some(true)
    {
        return false;
    }
    if dict
        .get("SBIconVisibilityDefaultVisible")
        .and_then(plist::Value::as_boolean)
        == Some(false)
    {
        return false;
    }
    if dict
        .get("SBIconVisibilitySetByAppPreference")
        .and_then(plist::Value::as_boolean)
        == Some(true)
    {
        return false;
    }
    if dict
        .get("UIApplicationIsOpaqueViewService")
        .and_then(plist::Value::as_boolean)
        == Some(true)
    {
        return false;
    }
    if dict.contains_key("NSExtension") {
        return false;
    }
    if let Some(tags) = dict.get("SBAppTags").and_then(plist::Value::as_array) {
        if tags.iter().any(|v| {
            v.as_string()
                .is_some_and(|s| s.eq_ignore_ascii_case("hidden"))
        }) {
            return false;
        }
    }
    let has_icon = dict.contains_key("CFBundleIcons")
        || dict.contains_key("CFBundleIcons~ipad")
        || dict.contains_key("CFBundleIconFiles")
        || dict.contains_key("CFBundleIconFile")
        || dict.contains_key("CFBundleIconName");
    has_icon
}

fn parse_app_bundle_dir(
    real_app_dir: &Path,
    guest_app_path: String,
    category: &str,
    container_uuid: String,
    module_name: String,
    icon_cache_dir: Option<&Path>,
) -> Option<IosRootApp> {
    let info_plist_path = real_app_dir.join("Info.plist");
    let plist::Value::Dictionary(dict) = plist::Value::from_file(&info_plist_path).ok()? else {
        return None;
    };
    let bundle_id = dict
        .get("CFBundleIdentifier")
        .and_then(plist::Value::as_string)
        .map(str::trim)
        .filter(|s| !s.is_empty())?
        .to_string();
    let executable = dict
        .get("CFBundleExecutable")
        .and_then(plist::Value::as_string)
        .map(str::trim)
        .filter(|s| !s.is_empty())?;
    if fs::symlink_metadata(real_app_dir.join(executable)).is_err() {
        return None;
    }
    if category == "system" && !is_visible_system_app_plist(&dict) {
        return None;
    }

    let fallback_stem = real_app_dir
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(&bundle_id);
    let name = dict
        .get("CFBundleDisplayName")
        .and_then(plist::Value::as_string)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            dict.get("CFBundleName")
                .and_then(plist::Value::as_string)
                .map(str::trim)
                .filter(|s| !s.is_empty())
        })
        .unwrap_or(fallback_stem)
        .to_string();

    let version = dict
        .get("CFBundleShortVersionString")
        .and_then(plist::Value::as_string)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            dict.get("CFBundleVersion")
                .and_then(plist::Value::as_string)
                .map(str::trim)
                .filter(|s| !s.is_empty())
        })
        .unwrap_or("1.0")
        .to_string();

    let ability_name = if !module_name.is_empty() {
        make_ability_name(&bundle_id)
    } else {
        String::new()
    };
    let icon_path = cache_icon_for_app(real_app_dir, &dict, &bundle_id, icon_cache_dir);

    Some(IosRootApp {
        name,
        bundle_id,
        version,
        category: category.to_string(),
        app_path: guest_app_path,
        container_uuid,
        module_name,
        ability_name,
        icon_path,
        removable: category == "user",
    })
}

/// Scan `ios_root` live for installed applications:
/// - User apps from `<ios_root>/private/var/containers/Bundle/Application/<UUID>/*.app`
/// - System apps from `<ios_root>/Applications/*.app`
pub fn scan_ios_root_apps(ios_root: &Path, icon_cache_dir: Option<&Path>) -> Vec<IosRootApp> {
    let mut apps: Vec<IosRootApp> = Vec::new();
    let mut seen_bundles: HashSet<String> = HashSet::new();

    // 1. User apps: <ios_root>/private/var/containers/Bundle/Application/<UUID>/*.app
    let user_containers_dir = ios_root.join("private/var/containers/Bundle/Application");
    if let Ok(uuids) = fs::read_dir(&user_containers_dir) {
        for uuid_ent in uuids.flatten() {
            let uuid_path = uuid_ent.path();
            if !uuid_path.is_dir() {
                continue;
            }
            let Some(uuid) = uuid_ent.file_name().to_str().map(str::to_string) else {
                continue;
            };
            if uuid.starts_with('.') {
                continue;
            }
            let Ok(children) = fs::read_dir(&uuid_path) else {
                continue;
            };
            for child in children.flatten() {
                let Some(app_name) = child.file_name().to_str().map(str::to_string) else {
                    continue;
                };
                if app_name.starts_with('.')
                    || !app_name.ends_with(".app")
                    || app_name == "HarmoniosHome.app"
                {
                    continue;
                }
                let child_path = child.path();
                let (real_app_dir, module_name) = if let Some(target) = read_host_bind_target(&child_path) {
                    let mod_name = extract_guest_module_from_host_path(&target).unwrap_or_default();
                    (PathBuf::from(target), mod_name)
                } else if child_path.is_dir() {
                    (child_path, String::new())
                } else {
                    continue;
                };
                if !real_app_dir.is_dir() {
                    continue;
                }
                let guest_path =
                    format!("/private/var/containers/Bundle/Application/{uuid}/{app_name}");
                if let Some(app) = parse_app_bundle_dir(
                    &real_app_dir,
                    guest_path,
                    "user",
                    uuid.clone(),
                    module_name,
                    icon_cache_dir,
                ) {
                    if seen_bundles.insert(app.bundle_id.clone()) {
                        apps.push(app);
                    }
                }
            }
        }
    }

    // 2. System apps: <ios_root>/Applications/*.app
    let system_apps_dir = ios_root.join("Applications");
    if let Ok(entries) = fs::read_dir(&system_apps_dir) {
        for entry in entries.flatten() {
            let Some(app_name) = entry.file_name().to_str().map(str::to_string) else {
                continue;
            };
            if app_name.starts_with('.')
                || !app_name.ends_with(".app")
                || app_name == "HarmoniosHome.app"
            {
                continue;
            }
            let entry_path = entry.path();
            let (real_app_dir, module_name) = if let Some(target) = read_host_bind_target(&entry_path) {
                let mod_name = extract_guest_module_from_host_path(&target).unwrap_or_default();
                (PathBuf::from(target), mod_name)
            } else if entry_path.is_dir() {
                (entry_path, String::new())
            } else {
                continue;
            };
            if !real_app_dir.is_dir() {
                continue;
            }
            let guest_path = format!("/Applications/{app_name}");
            if let Some(app) = parse_app_bundle_dir(
                &real_app_dir,
                guest_path,
                "system",
                String::new(),
                module_name,
                icon_cache_dir,
            ) {
                if seen_bundles.insert(app.bundle_id.clone()) {
                    apps.push(app);
                }
            }
        }
    }

    apps.sort_by(|a, b| {
        let cat_ord = (a.category != "user").cmp(&(b.category != "user"));
        cat_ord
            .then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()))
            .then_with(|| a.bundle_id.cmp(&b.bundle_id))
    });
    apps
}

struct BridgeConfig {
    ios_root: PathBuf,
    icon_cache_dir: Option<PathBuf>,
}

static BRIDGE_CONFIG: OnceLock<Mutex<BridgeConfig>> = OnceLock::new();
static BRIDGE_STARTED: OnceLock<bool> = OnceLock::new();

fn write_http_response(stream: &mut TcpStream, status: &str, content_type: &str, body: &[u8]) {
    let header = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(header.as_bytes());
    let _ = stream.write_all(body);
    let _ = stream.flush();
}

fn parse_query_param(query: &str, key: &str) -> Option<String> {
    for pair in query.split('&') {
        let (k, v) = pair.split_once('=')?;
        if k == key {
            return Some(percent_decode(v));
        }
    }
    None
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(val) = u8::from_str_radix(hex, 16) {
                    out.push(val);
                    i += 3;
                    continue;
                }
            }
        } else if bytes[i] == b'+' {
            out.push(b' ');
            i += 1;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn handle_bridge_client(mut stream: TcpStream) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    let mut buf = [0u8; 4096];
    let Ok(n) = stream.read(&mut buf) else {
        return;
    };
    if n == 0 {
        return;
    }
    let req = String::from_utf8_lossy(&buf[..n]);
    let first_line = req.lines().next().unwrap_or("");
    let mut parts = first_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let target = parts.next().unwrap_or("");
    if method != "GET" {
        write_http_response(
            &mut stream,
            "405 Method Not Allowed",
            "application/json",
            br#"{"ok":false,"error":"method not allowed"}"#,
        );
        return;
    }
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let Some(cfg_lock) = BRIDGE_CONFIG.get() else {
        write_http_response(
            &mut stream,
            "503 Service Unavailable",
            "application/json",
            br#"{"ok":false,"error":"bridge not configured"}"#,
        );
        return;
    };
    let (ios_root, icon_cache_dir) = {
        let Ok(guard) = cfg_lock.lock() else {
            return;
        };
        (guard.ios_root.clone(), guard.icon_cache_dir.clone())
    };

    match path {
        "/v1/ping" => {
            let ready = ios_root.join("sbin/launchd").is_file();
            let body = serde_json::json!({
                "ok": true,
                "iosRootReady": ready,
            })
            .to_string();
            write_http_response(&mut stream, "200 OK", "application/json", body.as_bytes());
        }
        "/v1/apps" => {
            let apps = scan_ios_root_apps(&ios_root, icon_cache_dir.as_deref());
            let body = serde_json::json!({
                "ok": true,
                "apps": apps,
            })
            .to_string();
            write_http_response(&mut stream, "200 OK", "application/json", body.as_bytes());
        }
        "/v1/icon" => {
            let Some(bundle_id) = parse_query_param(query, "bundleId") else {
                write_http_response(
                    &mut stream,
                    "400 Bad Request",
                    "application/json",
                    br#"{"ok":false,"error":"missing bundleId"}"#,
                );
                return;
            };
            if let Some(ref cache_dir) = icon_cache_dir {
                let candidate = cache_dir.join(sanitize_icon_filename(&bundle_id));
                if let Ok(bytes) = fs::read(&candidate) {
                    if is_standard_png(&bytes) {
                        write_http_response(&mut stream, "200 OK", "image/png", &bytes);
                        return;
                    }
                }
            }
            // Fallback: scan live in case icon wasn't cached yet.
            let apps = scan_ios_root_apps(&ios_root, icon_cache_dir.as_deref());
            let by_bid: HashMap<String, String> = apps
                .into_iter()
                .map(|a| (a.bundle_id, a.icon_path))
                .collect();
            if let Some(icon_path) = by_bid.get(&bundle_id).filter(|p| !p.is_empty()) {
                if let Ok(bytes) = fs::read(icon_path) {
                    if is_standard_png(&bytes) {
                        write_http_response(&mut stream, "200 OK", "image/png", &bytes);
                        return;
                    }
                }
            }
            write_http_response(
                &mut stream,
                "404 Not Found",
                "application/json",
                br#"{"ok":false,"error":"icon not found"}"#,
            );
        }
        _ => {
            write_http_response(
                &mut stream,
                "404 Not Found",
                "application/json",
                br#"{"ok":false,"error":"not found"}"#,
            );
        }
    }
}

/// Start (or update config for) the loopback `127.0.0.1:48491` IPC server inside
/// `fun.oboard.harmonios` so `ohos-installer` can query live `ios-root` apps &
/// icons directly from Harmonios without any persistent JSON app list.
pub fn start_ios_app_bridge_server(ios_root: PathBuf, icon_cache_dir: Option<PathBuf>) -> bool {
    let lock = BRIDGE_CONFIG.get_or_init(|| {
        Mutex::new(BridgeConfig {
            ios_root: ios_root.clone(),
            icon_cache_dir: icon_cache_dir.clone(),
        })
    });
    if let Ok(mut guard) = lock.lock() {
        guard.ios_root = ios_root;
        guard.icon_cache_dir = icon_cache_dir;
    }

    *BRIDGE_STARTED.get_or_init(|| {
        let addr = format!("127.0.0.1:{IOS_APP_BRIDGE_PORT}");
        let Ok(listener) = TcpListener::bind(&addr) else {
            return false;
        };
        std::thread::Builder::new()
            .name("hm-ios-app-bridge".into())
            .spawn(move || {
                for incoming in listener.incoming() {
                    if let Ok(stream) = incoming {
                        handle_bridge_client(stream);
                    }
                }
            })
            .is_ok()
    })
}

fn cstr_to_string(ptr: *const c_char) -> String {
    if ptr.is_null() {
        return String::new();
    }
    unsafe { CStr::from_ptr(ptr).to_string_lossy().into_owned() }
}

/// # Safety
/// `ios_root` must be a valid NUL-terminated UTF-8 C string; `icon_cache_dir`
/// may be null or a valid NUL-terminated UTF-8 C string. The returned string
/// must be freed with `hm_ios_apps_free_str`.
#[no_mangle]
pub unsafe extern "C" fn hm_scan_ios_root_apps(
    ios_root: *const c_char,
    icon_cache_dir: *const c_char,
) -> *mut c_char {
    let root_str = cstr_to_string(ios_root);
    let icon_str = cstr_to_string(icon_cache_dir);
    let icon_path = if icon_str.is_empty() {
        None
    } else {
        Some(PathBuf::from(icon_str))
    };
    let apps = if root_str.is_empty() {
        Vec::new()
    } else {
        scan_ios_root_apps(Path::new(&root_str), icon_path.as_deref())
    };
    let json = serde_json::to_string(&apps).unwrap_or_else(|_| "[]".into());
    CString::new(json.replace('\0', " "))
        .unwrap_or_else(|_| CString::new("[]").unwrap())
        .into_raw()
}

/// # Safety
/// `ios_root` must be a valid NUL-terminated UTF-8 C string; `icon_cache_dir`
/// may be null or a valid NUL-terminated UTF-8 C string.
#[no_mangle]
pub unsafe extern "C" fn hm_start_ios_app_bridge_server(
    ios_root: *const c_char,
    icon_cache_dir: *const c_char,
) -> i32 {
    let root_str = cstr_to_string(ios_root);
    if root_str.is_empty() {
        return 0;
    }
    let icon_str = cstr_to_string(icon_cache_dir);
    let icon_path = if icon_str.is_empty() {
        None
    } else {
        Some(PathBuf::from(icon_str))
    };
    if start_ios_app_bridge_server(PathBuf::from(root_str), icon_path) {
        1
    } else {
        0
    }
}

/// # Safety
/// `ptr` must be a pointer previously returned by `hm_scan_ios_root_apps` or null.
#[no_mangle]
pub unsafe extern "C" fn hm_ios_apps_free_str(ptr: *mut c_char) {
    if !ptr.is_null() {
        let _ = CString::from_raw(ptr);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_test_app(dir: &Path, bid: &str, display: &str, ver: &str, extra: &[(&str, plist::Value)]) {
        fs::create_dir_all(dir).unwrap();
        let exec = "AppBin";
        fs::write(dir.join(exec), b"fake-macho").unwrap();
        let mut dict = plist::Dictionary::new();
        dict.insert("CFBundleIdentifier".into(), plist::Value::String(bid.into()));
        dict.insert("CFBundleDisplayName".into(), plist::Value::String(display.into()));
        dict.insert("CFBundleShortVersionString".into(), plist::Value::String(ver.into()));
        dict.insert("CFBundleExecutable".into(), plist::Value::String(exec.into()));
        dict.insert("CFBundleIconName".into(), plist::Value::String("AppIcon".into()));
        for (k, v) in extra {
            dict.insert((*k).into(), v.clone());
        }
        plist::Value::Dictionary(dict)
            .to_file_binary(dir.join("Info.plist"))
            .unwrap();
    }

    #[test]
    fn sha256_and_ability_name_match_expected_vectors() {
        let d = sha256_bytes(b"abc");
        let hex: String = d.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(
            hex,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(make_ability_name("com.apple.Preferences"), "Guest_f15a02c6Ability");
    }

    #[test]
    fn scans_user_and_system_apps_from_ios_root_locations() {
        let base = std::env::temp_dir().join(format!("hm_ios_apps_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let ios_root = base.join("files/ios-root");
        let guest_app = base.join("haps/guest_demo_12345678/files/apps/Demo.app");
        write_test_app(&guest_app, "com.example.demo", "Demo App", "2.1", &[]);

        // User app container with HMHOSTLINK -> guest HAP .app
        let user_container =
            ios_root.join("private/var/containers/Bundle/Application/11111111-2222-5333-8444-555555555555");
        fs::create_dir_all(&user_container).unwrap();
        let mut link = Vec::from(HM_HOST_LINK_MAGIC);
        link.extend_from_slice(guest_app.to_string_lossy().as_bytes());
        fs::write(user_container.join("Demo.app"), &link).unwrap();

        // Visible system app under /Applications
        write_test_app(
            &ios_root.join("Applications/Preferences.app"),
            "com.apple.Preferences",
            "Settings",
            "1.0",
            &[],
        );
        // Hidden ViewService under /Applications (must be excluded)
        write_test_app(
            &ios_root.join("Applications/AAUIViewService.app"),
            "com.apple.AAUIViewService",
            "AAUIViewService",
            "1.0",
            &[(
                "SBAppTags",
                plist::Value::Array(vec![plist::Value::String("hidden".into())]),
            )],
        );

        let apps = scan_ios_root_apps(&ios_root, None);
        assert_eq!(apps.len(), 2, "got: {apps:?}");
        assert_eq!(apps[0].category, "user");
        assert_eq!(apps[0].bundle_id, "com.example.demo");
        assert_eq!(apps[0].module_name, "guest_demo_12345678");
        assert!(apps[0].removable);
        assert_eq!(
            apps[0].container_uuid,
            "11111111-2222-5333-8444-555555555555"
        );

        assert_eq!(apps[1].category, "system");
        assert_eq!(apps[1].bundle_id, "com.apple.Preferences");
        assert_eq!(apps[1].name, "Settings");
        assert!(!apps[1].removable);
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn normalizes_cgbi_png_to_standard_png() {
        // Construct a minimal 2x1 RGBA CgBI PNG with raw DEFLATE stored block:
        // pixel 0: BGRA = (10, 20, 30, 255) -> RGBA = (30, 20, 10, 255)
        // pixel 1: BGRA premul = (50, 100, 128, 128) -> RGBA straight ~= (255, 199, 100, 128)
        let mut ihdr = Vec::new();
        ihdr.extend_from_slice(&2u32.to_be_bytes());
        ihdr.extend_from_slice(&1u32.to_be_bytes());
        ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
        let scanline: [u8; 9] = [0, 10, 20, 30, 255, 50, 100, 128, 128];
        let mut raw_deflate = vec![0x01u8]; // BFINAL=1, BTYPE=00 (stored)
        let len = scanline.len() as u16;
        raw_deflate.extend_from_slice(&len.to_le_bytes());
        raw_deflate.extend_from_slice(&(!len).to_le_bytes());
        raw_deflate.extend_from_slice(&scanline);

        let mut cgbi = Vec::from(PNG_SIG.as_slice());
        append_png_chunk(&mut cgbi, b"CgBI", &[0x50, 0x00, 0x20, 0x06]);
        append_png_chunk(&mut cgbi, b"IHDR", &ihdr);
        append_png_chunk(&mut cgbi, b"iDOT", &[0u8; 28]);
        append_png_chunk(&mut cgbi, b"IDAT", &raw_deflate);
        append_png_chunk(&mut cgbi, b"IEND", &[]);

        assert!(!is_standard_png(&cgbi));
        let norm = normalize_png_bytes_if_cgbi(&cgbi).expect("should decode CgBI PNG");
        assert!(is_standard_png(&norm));
        assert!(!norm.windows(4).any(|w| w == b"CgBI" || w == b"iDOT"));
        // Verify pixel 0 was unswapped from BGRA (10,20,30,255) to RGBA (30,20,10,255)
        assert!(norm.windows(5).any(|w| w == [0, 30, 20, 10, 255]));
    }
}
