//! Pure-Rust standard Linux EROFS v1 (`FLAT_PLAIN` + `FLAT_INLINE`, 4 KiB block)
//! read-only filesystem reader.
//!
//! Directly compatible with `rootfs.erofs` produced by
//! `tools/converter/src/toolkit/rootfs_pack.rs` and `native/platform/rootfs_pack.cpp`.
//! Supports zero-copy reads directly from an `mmap`-backed image so desktop and
//! mobile hosts never need to unpack hundreds of thousands of small iOS files.

use std::ffi::c_void;
use std::fs::File;
use std::os::fd::AsRawFd;
use std::path::Path;

pub const EROFS_SUPER_MAGIC_V1: u32 = 0xE0F5_E1E2;
pub const EROFS_SUPER_OFFSET: usize = 1024;
pub const EROFS_ISLOT_BITS: u64 = 5; // 32 bytes per nid slot
pub const EROFS_DIRENT_SIZE: usize = 12;

pub const EROFS_FT_REG_FILE: u8 = 1;
pub const EROFS_FT_DIR: u8 = 2;
pub const EROFS_FT_SYMLINK: u8 = 7;

#[derive(Clone, Debug)]
pub struct ErofsInode {
    pub nid: u64,
    pub ino: u32,
    pub mode: u16,
    pub nlink: u32,
    pub size: u64,
    pub mtime: u64,
    pub data_off: usize,
    pub inline_off: usize,
    pub is_flat_inline: bool,
}

impl ErofsInode {
    pub fn is_dir(&self) -> bool {
        (self.mode & 0o170000) == 0o040000
    }

    pub fn is_file(&self) -> bool {
        (self.mode & 0o170000) == 0o100000
    }

    pub fn is_symlink(&self) -> bool {
        (self.mode & 0o170000) == 0o120000
    }
}

#[derive(Clone, Debug)]
pub struct ErofsDirent {
    pub nid: u64,
    pub file_type: u8,
    pub name: String,
}

pub struct ErofsImage {
    base: *const u8,
    len: usize,
    pub blksz: usize,
    pub root_nid: u64,
    pub inos: u64,
    pub meta_blkaddr: u32,
    pub blocks: u32,
}

unsafe impl Send for ErofsImage {}
unsafe impl Sync for ErofsImage {}

impl ErofsImage {
    /// Open and `mmap` a read-only standard Linux EROFS v1 image.
    pub fn open(path: &Path) -> Result<Self, String> {
        let file = File::open(path).map_err(|e| format!("open {}: {e}", path.display()))?;
        let len = file
            .metadata()
            .map_err(|e| format!("stat {}: {e}", path.display()))?
            .len() as usize;
        if len < EROFS_SUPER_OFFSET + 128 {
            return Err("EROFS image too small for superblock".into());
        }
        let mapped = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                len,
                libc::PROT_READ,
                libc::MAP_PRIVATE,
                file.as_raw_fd(),
                0,
            )
        };
        if mapped == libc::MAP_FAILED {
            return Err(format!("mmap {}: {}", path.display(), std::io::Error::last_os_error()));
        }
        let base = mapped as *const u8;
        let bytes = unsafe { std::slice::from_raw_parts(base, len) };
        let sb = &bytes[EROFS_SUPER_OFFSET..EROFS_SUPER_OFFSET + 128];
        let magic = u32_le(sb, 0);
        if magic != EROFS_SUPER_MAGIC_V1 {
            unsafe { libc::munmap(mapped, len) };
            return Err(format!("bad EROFS magic {magic:#x}"));
        }
        let blkszbits = sb[12];
        if blkszbits < 9 || blkszbits > 16 {
            unsafe { libc::munmap(mapped, len) };
            return Err(format!("unsupported EROFS blkszbits {blkszbits}"));
        }
        let blksz = 1usize << blkszbits;
        let root_nid = u16_le(sb, 14) as u64;
        let inos = u64_le(sb, 16);
        let blocks = u32_le(sb, 36);
        let meta_blkaddr = u32_le(sb, 40);

        Ok(Self {
            base,
            len,
            blksz,
            root_nid,
            inos,
            meta_blkaddr,
            blocks,
        })
    }

    #[inline]
    fn bytes(&self) -> &[u8] {
        unsafe { std::slice::from_raw_parts(self.base, self.len) }
    }

    #[inline]
    fn nid_offset(&self, nid: u64) -> usize {
        (self.meta_blkaddr as usize) * self.blksz + ((nid as usize) << EROFS_ISLOT_BITS)
    }

    /// Parse an EROFS compact (32B) or extended (64B) inode by `nid`.
    pub fn read_inode(&self, nid: u64) -> Result<ErofsInode, String> {
        let bytes = self.bytes();
        let off = self.nid_offset(nid);
        if off + 32 > bytes.len() {
            return Err(format!("inode nid {nid} out of bounds"));
        }
        let i_format = u16_le(bytes, off);
        let is_extended = (i_format & 1) != 0;
        let datalayout = (i_format >> 1) & 0x7;
        let is_flat_inline = datalayout == 2;

        if is_extended {
            if off + 64 > bytes.len() {
                return Err(format!("extended inode nid {nid} out of bounds"));
            }
            let xattr_icount = u16_le(bytes, off + 2) as usize;
            let mode = u16_le(bytes, off + 4);
            let size = u64_le(bytes, off + 8);
            let raw_blkaddr = u32_le(bytes, off + 16);
            let ino = u32_le(bytes, off + 20);
            let mtime = u64_le(bytes, off + 32);
            let nlink = u32_le(bytes, off + 44);
            let xattr_bytes = if xattr_icount == 0 {
                0
            } else {
                12 + (xattr_icount - 1) * 4
            };
            Ok(ErofsInode {
                nid,
                ino,
                mode,
                nlink,
                size,
                mtime,
                data_off: (raw_blkaddr as usize).saturating_mul(self.blksz),
                inline_off: off + 64 + xattr_bytes,
                is_flat_inline,
            })
        } else {
            let xattr_icount = u16_le(bytes, off + 2) as usize;
            let mode = u16_le(bytes, off + 4);
            let nlink = u16_le(bytes, off + 6) as u32;
            let size = u32_le(bytes, off + 8) as u64;
            let raw_blkaddr = u32_le(bytes, off + 16);
            let ino = u32_le(bytes, off + 20);
            let xattr_bytes = if xattr_icount == 0 {
                0
            } else {
                12 + (xattr_icount - 1) * 4
            };
            Ok(ErofsInode {
                nid,
                ino,
                mode,
                nlink,
                size,
                mtime: 0,
                data_off: (raw_blkaddr as usize).saturating_mul(self.blksz),
                inline_off: off + 32 + xattr_bytes,
                is_flat_inline,
            })
        }
    }

    /// Read the full byte payload of an inode (regular file or symlink target).
    pub fn read_inode_data(&self, inode: &ErofsInode) -> Result<Vec<u8>, String> {
        let mut out = vec![0u8; inode.size as usize];
        self.read_inode_at(inode, 0, &mut out)?;
        Ok(out)
    }

    /// Read bytes from `inode` starting at `offset` into `dst`.
    pub fn read_inode_at(&self, inode: &ErofsInode, offset: u64, dst: &mut [u8]) -> Result<usize, String> {
        if offset >= inode.size || dst.is_empty() {
            return Ok(0);
        }
        let bytes = self.bytes();
        let avail = (inode.size - offset) as usize;
        let to_read = dst.len().min(avail);
        if inode.is_flat_inline {
            let full_blocks_bytes = ((inode.size as usize) / self.blksz) * self.blksz;
            let mut written = 0usize;
            while written < to_read {
                let pos = offset as usize + written;
                if pos < full_blocks_bytes {
                    let src_off = inode.data_off + pos;
                    let chunk = (full_blocks_bytes - pos).min(to_read - written);
                    if src_off + chunk > bytes.len() {
                        return Err("EROFS data out of bounds".into());
                    }
                    dst[written..written + chunk].copy_from_slice(&bytes[src_off..src_off + chunk]);
                    written += chunk;
                } else {
                    let tail_pos = pos - full_blocks_bytes;
                    let src_off = inode.inline_off + tail_pos;
                    let chunk = to_read - written;
                    if src_off + chunk > bytes.len() {
                        return Err("EROFS inline tail out of bounds".into());
                    }
                    dst[written..written + chunk].copy_from_slice(&bytes[src_off..src_off + chunk]);
                    written += chunk;
                }
            }
            Ok(written)
        } else {
            let src_off = inode.data_off + offset as usize;
            if src_off + to_read > bytes.len() {
                return Err("EROFS FLAT_PLAIN data out of bounds".into());
            }
            dst[..to_read].copy_from_slice(&bytes[src_off..src_off + to_read]);
            Ok(to_read)
        }
    }

    /// List all directory entries of a directory inode.
    pub fn readdir(&self, inode: &ErofsInode) -> Result<Vec<ErofsDirent>, String> {
        if !inode.is_dir() {
            return Err("not a directory".into());
        }
        let raw = self.read_inode_data(inode)?;
        let mut entries = Vec::new();
        let mut blk_off = 0usize;
        while blk_off < raw.len() {
            let blk_end = (blk_off + self.blksz).min(raw.len());
            let blk = &raw[blk_off..blk_end];
            if blk.len() < EROFS_DIRENT_SIZE {
                break;
            }
            let first_nameoff = u16_le(blk, 8) as usize;
            if first_nameoff < EROFS_DIRENT_SIZE || first_nameoff > blk.len() {
                break;
            }
            let count = first_nameoff / EROFS_DIRENT_SIZE;
            for i in 0..count {
                let d_off = i * EROFS_DIRENT_SIZE;
                let nid = u64_le(blk, d_off);
                let nameoff = u16_le(blk, d_off + 8) as usize;
                let file_type = blk[d_off + 10];
                let name_end = if i + 1 < count {
                    u16_le(blk, (i + 1) * EROFS_DIRENT_SIZE + 8) as usize
                } else {
                    blk.len()
                };
                if nameoff > name_end || name_end > blk.len() {
                    continue;
                }
                let mut name_bytes = &blk[nameoff..name_end];
                if let Some(nul) = name_bytes.iter().position(|&b| b == 0) {
                    name_bytes = &name_bytes[..nul];
                }
                if name_bytes.is_empty() {
                    continue;
                }
                entries.push(ErofsDirent {
                    nid,
                    file_type,
                    name: String::from_utf8_lossy(name_bytes).into_owned(),
                });
            }
            blk_off += self.blksz;
        }
        Ok(entries)
    }

    /// Resolve a canonical absolute guest path to its inode.
    pub fn lookup(&self, path: &str) -> Result<ErofsInode, String> {
        let mut current = self.read_inode(self.root_nid)?;
        for component in path.split('/').filter(|s| !s.is_empty() && *s != ".") {
            let entries = self.readdir(&current)?;
            let next = entries
                .into_iter()
                .find(|e| e.name == component)
                .ok_or_else(|| format!("ENOENT: {path}"))?;
            current = self.read_inode(next.nid)?;
        }
        Ok(current)
    }

    /// Read a symlink target string.
    pub fn readlink(&self, path: &str) -> Result<String, String> {
        let inode = self.lookup(path)?;
        if !inode.is_symlink() {
            return Err(format!("EINVAL: {path} is not a symlink"));
        }
        let data = self.read_inode_data(&inode)?;
        Ok(String::from_utf8_lossy(&data).into_owned())
    }
}

impl Drop for ErofsImage {
    fn drop(&mut self) {
        if !self.base.is_null() && self.len > 0 {
            unsafe { libc::munmap(self.base as *mut c_void, self.len) };
        }
    }
}

#[inline]
fn u16_le(buf: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([buf[off], buf[off + 1]])
}

#[inline]
fn u32_le(buf: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]])
}

#[inline]
fn u64_le(buf: &[u8], off: usize) -> u64 {
    u64::from_le_bytes([
        buf[off],
        buf[off + 1],
        buf[off + 2],
        buf[off + 3],
        buf[off + 4],
        buf[off + 5],
        buf[off + 6],
        buf[off + 7],
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_synthetic_erofs_inline_file() {
        let blksz = 4096usize;
        let mut img = vec![0u8; 4 * blksz];
        // Superblock at offset 1024
        let sb = &mut img[EROFS_SUPER_OFFSET..EROFS_SUPER_OFFSET + 128];
        sb[0..4].copy_from_slice(&EROFS_SUPER_MAGIC_V1.to_le_bytes());
        sb[12] = 12; // 4096
        sb[14..16].copy_from_slice(&0u16.to_le_bytes()); // root_nid = 0
        sb[16..24].copy_from_slice(&2u64.to_le_bytes()); // inos = 2
        sb[36..40].copy_from_slice(&4u32.to_le_bytes()); // blocks = 4
        sb[40..44].copy_from_slice(&2u32.to_le_bytes()); // meta_blkaddr = 2

        // Root dir block at block 1
        let dblk = &mut img[blksz..2 * blksz];
        dblk[0..8].copy_from_slice(&2u64.to_le_bytes()); // nid = 2
        dblk[8..10].copy_from_slice(&12u16.to_le_bytes()); // nameoff = 12
        dblk[10] = EROFS_FT_REG_FILE;
        dblk[12..17].copy_from_slice(b"hello");

        // Root extended inode at nid 0 (block 2, offset 0)
        let root = &mut img[2 * blksz..2 * blksz + 64];
        root[0..2].copy_from_slice(&1u16.to_le_bytes()); // extended, FLAT_PLAIN
        root[4..6].copy_from_slice(&0o040755u16.to_le_bytes());
        root[8..16].copy_from_slice(&17u64.to_le_bytes()); // size
        root[16..20].copy_from_slice(&1u32.to_le_bytes()); // raw_blkaddr = 1
        root[20..24].copy_from_slice(&1u32.to_le_bytes()); // ino

        // File extended inline inode at nid 2 (block 2, offset 64)
        let foff = 2 * blksz + 64;
        let payload = b"harmonios-erofs!";
        let fino = &mut img[foff..foff + 64];
        fino[0..2].copy_from_slice(&(1u16 | (2 << 1)).to_le_bytes()); // extended, FLAT_INLINE
        fino[4..6].copy_from_slice(&0o100644u16.to_le_bytes());
        fino[8..16].copy_from_slice(&(payload.len() as u64).to_le_bytes());
        fino[20..24].copy_from_slice(&2u32.to_le_bytes());
        img[foff + 64..foff + 64 + payload.len()].copy_from_slice(payload);

        let path = std::env::temp_dir().join(format!("hm-erofs-test-{}.erofs", std::process::id()));
        std::fs::write(&path, &img).unwrap();
        let erofs = ErofsImage::open(&path).unwrap();
        let _ = std::fs::remove_file(&path);

        let inode = erofs.lookup("/hello").unwrap();
        assert!(inode.is_file());
        assert_eq!(erofs.read_inode_data(&inode).unwrap(), payload);
    }
}
