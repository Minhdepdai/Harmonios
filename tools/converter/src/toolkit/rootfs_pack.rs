//! Standard Linux EROFS v1 (`flatplain` + `flatinline`, 4 KiB block) streaming writer (`rootfs.erofs`).
//!
//! Produces standard on-disk EROFS images compatible with Linux 5.4+ kernel `mount -t erofs`,
//! `erofs-utils` (`dump.erofs` / `fsck.erofs`), HarmonyOS / Android EROFS tooling, and
//! Harmonios's zero-copy user-space EROFS reader (`native/platform/rootfs_pack.cpp`).
//!
//! Disk layout (4 KiB blocks, `blkszbits = 12`, `EROFS_INODE_LAYOUT_EXTENDED`):
//! - Block 0: Superblock at byte offset 1024 (`magic = 0xE0F5E1E2`, 128 bytes)
//! - Blocks `[1 .. dir_start_blk)`: 4 KiB-aligned `FLAT_PLAIN` payloads (> 4032 B, streamed!)
//! - Blocks `[dir_start_blk .. meta_blkaddr)`: EROFS sorted directory blocks (12B dirents + names)
//! - Blocks `[meta_blkaddr .. total_blocks)`: 64B `erofs_inode_extended` table + `FLAT_INLINE`
//!   small file/symlink payloads (<= 4032 B, 32B-aligned, never crossing a 4 KiB block boundary)

use std::collections::{BTreeMap, HashMap};
use std::fs::{self, File};
use std::io::{BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

pub const EROFS_SUPER_MAGIC_V1: u32 = 0xE0F5_E1E2;
pub const EROFS_SUPER_OFFSET: u64 = 1024;
pub const EROFS_BLKSZ_BITS: u8 = 12;
pub const EROFS_BLKSZ: u64 = 1 << EROFS_BLKSZ_BITS; // 4096
pub const EROFS_ISLOT_BITS: u64 = 5; // 32 bytes per nid slot
pub const EROFS_INODE_EXTENDED_SIZE: usize = 64; // 2 nid slots
pub const EROFS_DIRENT_SIZE: usize = 12;
pub const EROFS_MAX_INLINE_SIZE: usize = (EROFS_BLKSZ as usize) - EROFS_INODE_EXTENDED_SIZE; // 4032

pub const EROFS_INODE_LAYOUT_EXTENDED: u16 = 1; // bit 0 = 1 (64B), bits[3:1] = 0 (FLAT_PLAIN)
pub const EROFS_INODE_LAYOUT_EXTENDED_INLINE: u16 = 1 | (2 << 1); // bit 0 = 1 (64B), bits[3:1] = 2 (FLAT_INLINE)

pub const EROFS_FT_REG_FILE: u8 = 1;
pub const EROFS_FT_DIR: u8 = 2;
pub const EROFS_FT_SYMLINK: u8 = 7;

pub const S_IFDIR: u32 = 0o040000;
pub const S_IFREG: u32 = 0o100000;
pub const S_IFLNK: u32 = 0o120000;

/// Normalize a guest path to canonical POSIX form starting with `/` and
/// without trailing `/` (except `"/"` itself).
pub fn normalize_guest_path(raw: &str) -> Option<String> {
    let mut parts: Vec<&str> = Vec::new();
    let replaced = raw.replace('\\', "/");
    for seg in replaced.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            parts.pop();
            continue;
        }
        parts.push(seg);
    }
    if parts.is_empty() {
        Some("/".to_string())
    } else {
        Some(format!("/{}", parts.join("/")))
    }
}

#[derive(Clone, Debug)]
enum PendingKind {
    Dir,
    FilePlain { raw_blkaddr: u32, size: u64 },
    FileInline { spill_off: u64, size: u32 },
    SymlinkPlain { raw_blkaddr: u32, size: u64 },
    SymlinkInline { spill_off: u64, size: u32 },
}

#[derive(Clone, Debug)]
struct PendingEntry {
    kind: PendingKind,
    mode: u32,
    mtime_sec: u64,
}

#[derive(Clone, Debug)]
pub struct RootfsPackStats {
    pub path: PathBuf,
    pub entry_count: u32,
    pub file_count: u64,
    pub payload_bytes: u64,
    pub total_bytes: u64,
}

/// Streaming sequential writer for standard Linux EROFS v1 (`rootfs.erofs`).
///
/// Small regular files & symlinks (`1..=4032` bytes) are stored as standard EROFS
/// `FLAT_INLINE` right after their 64-byte extended inode (via a sequential temp spill
/// file during streaming, zero RAM bloat), eliminating 4 KiB block padding on ~300k
/// tiny iOS/watchOS files and shrinking the image by ~65–75%.
pub struct RootfsPackWriter {
    path: PathBuf,
    writer: BufWriter<File>,
    inline_spill_path: PathBuf,
    inline_spill: BufWriter<File>,
    inline_spill_off: u64,
    next_blk: u32,
    entries: HashMap<String, PendingEntry>,
    file_count: u64,
    payload_bytes: u64,
}

impl Drop for RootfsPackWriter {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.inline_spill_path);
    }
}

impl RootfsPackWriter {
    pub fn create(path: &Path) -> Result<Self, String> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("create dir {}: {e}", parent.display()))?;
        }
        let file = File::create(path).map_err(|e| format!("create {}: {e}", path.display()))?;
        let mut writer = BufWriter::with_capacity(2 * 1024 * 1024, file);
        // Reserve Block 0 (4096 bytes) for the EROFS Superblock (written at offset 1024 in finish()).
        writer
            .write_all(&[0u8; EROFS_BLKSZ as usize])
            .map_err(|e| format!("reserve superblock {}: {e}", path.display()))?;

        let inline_spill_path = path.with_extension("erofs.inline.tmp");
        let spill_file = File::create(&inline_spill_path)
            .map_err(|e| format!("create inline spill {}: {e}", inline_spill_path.display()))?;
        let inline_spill = BufWriter::with_capacity(1024 * 1024, spill_file);

        let mut entries = HashMap::with_capacity(65536);
        entries.insert(
            "/".to_string(),
            PendingEntry {
                kind: PendingKind::Dir,
                mode: S_IFDIR | 0o755,
                mtime_sec: 0,
            },
        );
        Ok(Self {
            path: path.to_path_buf(),
            writer,
            inline_spill_path,
            inline_spill,
            inline_spill_off: 0,
            next_blk: 1,
            entries,
            file_count: 0,
            payload_bytes: 0,
        })
    }

    fn write_inline_spill(&mut self, data: &[u8]) -> Result<u64, String> {
        let off = self.inline_spill_off;
        self.inline_spill
            .write_all(data)
            .map_err(|e| format!("write EROFS inline spill {}: {e}", self.inline_spill_path.display()))?;
        self.inline_spill_off += data.len() as u64;
        self.payload_bytes += data.len() as u64;
        Ok(off)
    }

    fn ensure_ancestors(&mut self, norm_path: &str) {
        if norm_path == "/" {
            return;
        }
        let mut cur = norm_path;
        while let Some((parent, _)) = cur.rsplit_once('/') {
            let parent_key = if parent.is_empty() { "/" } else { parent };
            if self.entries.contains_key(parent_key) {
                break;
            }
            self.entries.insert(
                parent_key.to_string(),
                PendingEntry {
                    kind: PendingKind::Dir,
                    mode: S_IFDIR | 0o755,
                    mtime_sec: 0,
                },
            );
            if parent_key == "/" {
                break;
            }
            cur = parent_key;
        }
    }

    fn write_aligned_blocks(&mut self, data: &[u8]) -> Result<u32, String> {
        if data.is_empty() {
            return Ok(0);
        }
        let blk = self.next_blk;
        self.writer
            .write_all(data)
            .map_err(|e| format!("write EROFS data {}: {e}", self.path.display()))?;
        let rem = (data.len() as u64) % EROFS_BLKSZ;
        if rem != 0 {
            let pad = (EROFS_BLKSZ - rem) as usize;
            self.writer
                .write_all(&vec![0u8; pad])
                .map_err(|e| format!("pad EROFS block {}: {e}", self.path.display()))?;
        }
        let nblks = (data.len() as u64).div_ceil(EROFS_BLKSZ) as u32;
        self.next_blk = self
            .next_blk
            .checked_add(nblks)
            .ok_or_else(|| "EROFS image exceeded 16 TB block limit".to_string())?;
        self.payload_bytes += data.len() as u64;
        Ok(blk)
    }

    pub fn add_dir(&mut self, guest_path: &str, mode: u32, mtime_sec: u64) -> Result<(), String> {
        let Some(norm) = normalize_guest_path(guest_path) else {
            return Ok(());
        };
        self.ensure_ancestors(&norm);
        let perm = if mode & 0o7777 != 0 { mode & 0o7777 } else { 0o755 };
        self.entries
            .entry(norm)
            .and_modify(|e| {
                if matches!(e.kind, PendingKind::Dir) {
                    e.mode = S_IFDIR | perm;
                    if mtime_sec != 0 {
                        e.mtime_sec = mtime_sec;
                    }
                }
            })
            .or_insert(PendingEntry {
                kind: PendingKind::Dir,
                mode: S_IFDIR | perm,
                mtime_sec,
            });
        Ok(())
    }

    pub fn add_symlink(
        &mut self,
        guest_path: &str,
        target: &str,
        mtime_sec: u64,
    ) -> Result<(), String> {
        let Some(norm) = normalize_guest_path(guest_path) else {
            return Ok(());
        };
        if norm == "/" {
            return Ok(());
        }
        self.ensure_ancestors(&norm);
        let bytes = target.as_bytes();
        let kind = if !bytes.is_empty() && bytes.len() <= EROFS_MAX_INLINE_SIZE {
            let spill_off = self.write_inline_spill(bytes)?;
            PendingKind::SymlinkInline {
                spill_off,
                size: bytes.len() as u32,
            }
        } else {
            let raw_blkaddr = self.write_aligned_blocks(bytes)?;
            PendingKind::SymlinkPlain {
                raw_blkaddr,
                size: bytes.len() as u64,
            }
        };
        self.entries.insert(
            norm,
            PendingEntry {
                kind,
                mode: S_IFLNK | 0o777,
                mtime_sec,
            },
        );
        Ok(())
    }

    pub fn add_file_bytes(
        &mut self,
        guest_path: &str,
        data: &[u8],
        mode: u32,
        mtime_sec: u64,
    ) -> Result<(), String> {
        let Some(norm) = normalize_guest_path(guest_path) else {
            return Ok(());
        };
        if norm == "/" {
            return Ok(());
        }
        // Convert Harmonios virtual symlink files (`\x7fHMSYMLINK1\n<target>`) into native EROFS symlinks.
        if let Some(rest) = data.strip_prefix(b"\x7fHMSYMLINK1\n") {
            let target = String::from_utf8_lossy(rest).trim_end_matches('\0').to_string();
            return self.add_symlink(&norm, &target, mtime_sec);
        }
        self.ensure_ancestors(&norm);
        let kind = if !data.is_empty() && data.len() <= EROFS_MAX_INLINE_SIZE {
            let spill_off = self.write_inline_spill(data)?;
            PendingKind::FileInline {
                spill_off,
                size: data.len() as u32,
            }
        } else {
            let raw_blkaddr = self.write_aligned_blocks(data)?;
            PendingKind::FilePlain {
                raw_blkaddr,
                size: data.len() as u64,
            }
        };
        let perm = if mode & 0o7777 != 0 { mode & 0o7777 } else { 0o644 };
        self.entries.insert(
            norm,
            PendingEntry {
                kind,
                mode: S_IFREG | perm,
                mtime_sec,
            },
        );
        self.file_count += 1;
        Ok(())
    }

    pub fn add_file_from_reader<R: Read>(
        &mut self,
        guest_path: &str,
        reader: &mut R,
        mode: u32,
        mtime_sec: u64,
    ) -> Result<u64, String> {
        let Some(norm) = normalize_guest_path(guest_path) else {
            return Ok(0);
        };
        if norm == "/" {
            return Ok(0);
        }
        self.ensure_ancestors(&norm);
        // Probe first up to `EROFS_MAX_INLINE_SIZE + 1` bytes so small files use `FLAT_INLINE`
        // without wasting a 4 KiB data block, while larger files stream directly as `FLAT_PLAIN`.
        let mut head = [0u8; EROFS_MAX_INLINE_SIZE + 1];
        let mut head_len = 0usize;
        while head_len < head.len() {
            let n = reader
                .read(&mut head[head_len..])
                .map_err(|e| format!("read stream for {norm}: {e}"))?;
            if n == 0 {
                break;
            }
            head_len += n;
        }
        let perm = if mode & 0o7777 != 0 { mode & 0o7777 } else { 0o644 };
        if head_len <= EROFS_MAX_INLINE_SIZE {
            let kind = if head_len == 0 {
                PendingKind::FilePlain {
                    raw_blkaddr: 0,
                    size: 0,
                }
            } else {
                let spill_off = self.write_inline_spill(&head[..head_len])?;
                PendingKind::FileInline {
                    spill_off,
                    size: head_len as u32,
                }
            };
            self.entries.insert(
                norm,
                PendingEntry {
                    kind,
                    mode: S_IFREG | perm,
                    mtime_sec,
                },
            );
            self.file_count += 1;
            return Ok(head_len as u64);
        }

        let start_blk = self.next_blk;
        self.writer
            .write_all(&head[..head_len])
            .map_err(|e| format!("write EROFS stream {}: {e}", self.path.display()))?;
        let mut total = head_len as u64;
        let mut buf = [0u8; 64 * 1024];
        loop {
            let n = reader
                .read(&mut buf)
                .map_err(|e| format!("read stream for {norm}: {e}"))?;
            if n == 0 {
                break;
            }
            self.writer
                .write_all(&buf[..n])
                .map_err(|e| format!("write EROFS stream {}: {e}", self.path.display()))?;
            total += n as u64;
        }
        let rem = total % EROFS_BLKSZ;
        if rem != 0 {
            let pad = (EROFS_BLKSZ - rem) as usize;
            self.writer
                .write_all(&vec![0u8; pad])
                .map_err(|e| format!("pad EROFS stream {}: {e}", self.path.display()))?;
        }
        let nblks = total.div_ceil(EROFS_BLKSZ) as u32;
        self.next_blk = self
            .next_blk
            .checked_add(nblks)
            .ok_or_else(|| "EROFS image exceeded 16 TB block limit".to_string())?;
        self.payload_bytes += total;
        self.entries.insert(
            norm,
            PendingEntry {
                kind: PendingKind::FilePlain {
                    raw_blkaddr: start_blk,
                    size: total,
                },
                mode: S_IFREG | perm,
                mtime_sec,
            },
        );
        self.file_count += 1;
        Ok(total)
    }

    /// Finalize the standard Linux EROFS v1 image:
    /// 1. Assign 32B-aligned `nid`s (root `/` gets `nid = 0`; `FLAT_INLINE` inodes never cross a 4 KiB block boundary).
    /// 2. Emit sorted 4 KiB EROFS directory blocks referencing exact `nid`s.
    /// 3. Emit 64-byte `erofs_inode_extended` metadata table + inline payloads at `meta_blkaddr`.
    /// 4. Seek to byte 1024 and write the 128-byte `erofs_super_block`.
    pub fn finish(mut self) -> Result<RootfsPackStats, String> {
        let sorted: BTreeMap<String, PendingEntry> = std::mem::take(&mut self.entries).into_iter().collect();
        let entry_count = sorted.len() as u32;

        // Place "/" at index 0 -> nid = 0 so `root_nid: u16` never overflows.
        let mut ordered_paths: Vec<String> = Vec::with_capacity(sorted.len());
        let mut ordered_entries: Vec<PendingEntry> = Vec::with_capacity(sorted.len());
        let mut path_to_idx: HashMap<String, usize> = HashMap::with_capacity(sorted.len());

        if let Some(root_ent) = sorted.get("/") {
            path_to_idx.insert("/".to_string(), 0);
            ordered_paths.push("/".to_string());
            ordered_entries.push(root_ent.clone());
        }
        for (p, e) in sorted {
            if p == "/" {
                continue;
            }
            let idx = ordered_paths.len();
            path_to_idx.insert(p.clone(), idx);
            ordered_paths.push(p);
            ordered_entries.push(e);
        }

        // Precompute exact metadata offsets & `nid`s (32-byte slots) ensuring every
        // `FLAT_INLINE` inode + inline data stays strictly within a single 4 KiB block.
        let mut cur_meta_off = 0u64;
        let mut nids: Vec<u64> = Vec::with_capacity(ordered_entries.len());
        let mut pad_before: Vec<usize> = Vec::with_capacity(ordered_entries.len());
        for entry in &ordered_entries {
            let inline_len = match entry.kind {
                PendingKind::FileInline { size, .. } | PendingKind::SymlinkInline { size, .. } => {
                    size as usize
                }
                _ => 0,
            };
            let need = EROFS_INODE_EXTENDED_SIZE + inline_len;
            let off_in_blk = (cur_meta_off % EROFS_BLKSZ) as usize;
            let rem_in_blk = (EROFS_BLKSZ as usize) - off_in_blk;
            let pad = if off_in_blk != 0 && need > rem_in_blk {
                rem_in_blk
            } else {
                0
            };
            cur_meta_off += pad as u64;
            debug_assert_eq!(cur_meta_off % 32, 0);
            nids.push(cur_meta_off >> EROFS_ISLOT_BITS);
            pad_before.push(pad);
            let aligned_need = (need + 31) & !31;
            cur_meta_off += aligned_need as u64;
        }

        // Build direct children lists per directory.
        let mut dir_children: HashMap<usize, Vec<(String, usize)>> = HashMap::new();
        for (idx, path) in ordered_paths.iter().enumerate() {
            if path == "/" {
                continue;
            }
            let (parent, leaf) = match path.rsplit_once('/') {
                Some(("", l)) => ("/", l),
                Some((p, l)) => (p, l),
                None => ("/", path.as_str()),
            };
            if let Some(&pidx) = path_to_idx.get(parent) {
                dir_children
                    .entry(pidx)
                    .or_default()
                    .push((leaf.to_string(), idx));
            }
        }

        // Emit standard EROFS 4 KiB directory data blocks for every directory inode.
        let mut dir_layout: HashMap<usize, (u32, u64, u32)> = HashMap::new(); // idx -> (raw_blkaddr, size, nlink)
        for (idx, entry) in ordered_entries.iter().enumerate() {
            if !matches!(entry.kind, PendingKind::Dir) {
                continue;
            }
            let parent_idx = if idx == 0 {
                0usize
            } else {
                let p = ordered_paths[idx].as_str();
                let parent_path = match p.rsplit_once('/') {
                    Some(("", _)) => "/",
                    Some((pp, _)) => pp,
                    None => "/",
                };
                *path_to_idx.get(parent_path).unwrap_or(&0)
            };

            let mut dirents: Vec<(String, u64, u8)> = Vec::new();
            dirents.push((".".to_string(), nids[idx], EROFS_FT_DIR));
            dirents.push(("..".to_string(), nids[parent_idx], EROFS_FT_DIR));
            let mut subdir_count = 0u32;
            if let Some(children) = dir_children.get(&idx) {
                for (name, cidx) in children {
                    let ft = match ordered_entries[*cidx].kind {
                        PendingKind::Dir => {
                            subdir_count += 1;
                            EROFS_FT_DIR
                        }
                        PendingKind::FilePlain { .. } | PendingKind::FileInline { .. } => {
                            EROFS_FT_REG_FILE
                        }
                        PendingKind::SymlinkPlain { .. } | PendingKind::SymlinkInline { .. } => {
                            EROFS_FT_SYMLINK
                        }
                    };
                    dirents.push((name.clone(), nids[*cidx], ft));
                }
            }
            // EROFS requires dirents within a directory to be strictly sorted by ASCII name.
            dirents.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));

            let dir_start_blk = self.next_blk;
            let mut total_dir_size = 0u64;
            let mut pos = 0usize;
            while pos < dirents.len() {
                // Pack as many dirents as fit into one 4096-byte block:
                // header_bytes = count * 12, name_bytes = sum(name.len())
                let mut end = pos;
                let mut name_bytes = 0usize;
                while end < dirents.len() {
                    let next_count = end - pos + 1;
                    let next_names = name_bytes + dirents[end].0.len();
                    if next_count * EROFS_DIRENT_SIZE + next_names > EROFS_BLKSZ as usize {
                        break;
                    }
                    name_bytes = next_names;
                    end += 1;
                }
                if end == pos {
                    // Single filename > 4084 bytes (impossible in POSIX, skip safely).
                    pos += 1;
                    continue;
                }
                let count = end - pos;
                let mut blk = vec![0u8; EROFS_BLKSZ as usize];
                let mut cur_name_off = count * EROFS_DIRENT_SIZE;
                for (j, (name, nid, ft)) in dirents[pos..end].iter().enumerate() {
                    let off = j * EROFS_DIRENT_SIZE;
                    blk[off..off + 8].copy_from_slice(&nid.to_le_bytes());
                    blk[off + 8..off + 10].copy_from_slice(&(cur_name_off as u16).to_le_bytes());
                    blk[off + 10] = *ft;
                    blk[off + 11] = 0;
                    let nb = name.as_bytes();
                    blk[cur_name_off..cur_name_off + nb.len()].copy_from_slice(nb);
                    cur_name_off += nb.len();
                }
                self.writer
                    .write_all(&blk)
                    .map_err(|e| format!("write EROFS dir block: {e}"))?;
                self.next_blk += 1;
                // EROFS i_size of a directory is full blocks for preceding blocks + exact used bytes in last block.
                if end < dirents.len() {
                    total_dir_size += EROFS_BLKSZ;
                } else {
                    total_dir_size += cur_name_off as u64;
                }
                pos = end;
            }
            dir_layout.insert(idx, (dir_start_blk, total_dir_size, 2 + subdir_count));
        }

        // Flush inline spill writer and open for reading during metadata table emission.
        self.inline_spill
            .flush()
            .map_err(|e| format!("flush EROFS inline spill: {e}"))?;
        let mut spill_reader = File::open(&self.inline_spill_path)
            .map_err(|e| format!("open EROFS inline spill: {e}"))?;
        let mut inline_buf = vec![0u8; EROFS_MAX_INLINE_SIZE];
        let zeros = [0u8; EROFS_BLKSZ as usize];

        // Emit 64-byte `erofs_inode_extended` metadata table + inline payloads starting at `meta_blkaddr`.
        let meta_blkaddr = self.next_blk;
        let mut meta_bytes_written = 0u64;
        for (idx, entry) in ordered_entries.iter().enumerate() {
            let p_before = pad_before[idx];
            if p_before > 0 {
                self.writer
                    .write_all(&zeros[..p_before])
                    .map_err(|e| format!("pad EROFS inode boundary: {e}"))?;
                meta_bytes_written += p_before as u64;
            }
            let (fmt, raw_blkaddr, size, nlink, inline_slice) = match entry.kind {
                PendingKind::Dir => {
                    let (b, s, nl) = *dir_layout.get(&idx).unwrap_or(&(0, 0, 2));
                    (EROFS_INODE_LAYOUT_EXTENDED, b, s, nl, None)
                }
                PendingKind::FilePlain { raw_blkaddr, size } => {
                    (EROFS_INODE_LAYOUT_EXTENDED, raw_blkaddr, size, 1, None)
                }
                PendingKind::SymlinkPlain { raw_blkaddr, size } => {
                    (EROFS_INODE_LAYOUT_EXTENDED, raw_blkaddr, size, 1, None)
                }
                PendingKind::FileInline { spill_off, size }
                | PendingKind::SymlinkInline { spill_off, size } => (
                    EROFS_INODE_LAYOUT_EXTENDED_INLINE,
                    0,
                    size as u64,
                    1,
                    Some((spill_off, size as usize)),
                ),
            };
            let mut inode = [0u8; EROFS_INODE_EXTENDED_SIZE];
            inode[0x00..0x02].copy_from_slice(&fmt.to_le_bytes());
            inode[0x02..0x04].copy_from_slice(&0u16.to_le_bytes()); // i_xattr_icount
            inode[0x04..0x06].copy_from_slice(&(entry.mode as u16).to_le_bytes());
            inode[0x06..0x08].copy_from_slice(&0u16.to_le_bytes()); // i_reserved
            inode[0x08..0x10].copy_from_slice(&size.to_le_bytes());
            inode[0x10..0x14].copy_from_slice(&raw_blkaddr.to_le_bytes());
            inode[0x14..0x18].copy_from_slice(&((idx as u32) + 1).to_le_bytes()); // i_ino
            inode[0x18..0x1C].copy_from_slice(&0u32.to_le_bytes()); // i_uid
            inode[0x1C..0x20].copy_from_slice(&0u32.to_le_bytes()); // i_gid
            inode[0x20..0x28].copy_from_slice(&entry.mtime_sec.to_le_bytes());
            inode[0x28..0x2C].copy_from_slice(&0u32.to_le_bytes()); // i_mtime_nsec
            inode[0x2C..0x30].copy_from_slice(&nlink.to_le_bytes());
            self.writer
                .write_all(&inode)
                .map_err(|e| format!("write EROFS inode: {e}"))?;
            meta_bytes_written += EROFS_INODE_EXTENDED_SIZE as u64;

            if let Some((spill_off, ilen)) = inline_slice {
                spill_reader
                    .seek(SeekFrom::Start(spill_off))
                    .map_err(|e| format!("seek EROFS inline spill: {e}"))?;
                spill_reader
                    .read_exact(&mut inline_buf[..ilen])
                    .map_err(|e| format!("read EROFS inline spill: {e}"))?;
                self.writer
                    .write_all(&inline_buf[..ilen])
                    .map_err(|e| format!("write EROFS inline payload: {e}"))?;
                meta_bytes_written += ilen as u64;
                let align_pad = ((EROFS_INODE_EXTENDED_SIZE + ilen + 31) & !31)
                    - (EROFS_INODE_EXTENDED_SIZE + ilen);
                if align_pad > 0 {
                    self.writer
                        .write_all(&zeros[..align_pad])
                        .map_err(|e| format!("pad EROFS inline slot: {e}"))?;
                    meta_bytes_written += align_pad as u64;
                }
            }
        }
        debug_assert_eq!(meta_bytes_written, cur_meta_off);
        drop(spill_reader);
        let _ = fs::remove_file(&self.inline_spill_path);

        let rem = meta_bytes_written % EROFS_BLKSZ;
        if rem != 0 {
            let pad = (EROFS_BLKSZ - rem) as usize;
            self.writer
                .write_all(&zeros[..pad])
                .map_err(|e| format!("pad EROFS inode table: {e}"))?;
            meta_bytes_written += pad as u64;
        }
        let total_blocks = meta_blkaddr + (meta_bytes_written / EROFS_BLKSZ) as u32;

        // Write 128-byte standard `erofs_super_block` at offset 1024.
        self.writer.flush().map_err(|e| format!("flush EROFS: {e}"))?;
        let file = self.writer.get_mut();
        file.seek(SeekFrom::Start(EROFS_SUPER_OFFSET))
            .map_err(|e| format!("seek superblock: {e}"))?;
        let mut sb = [0u8; 128];
        sb[0x00..0x04].copy_from_slice(&EROFS_SUPER_MAGIC_V1.to_le_bytes());
        sb[0x04..0x08].copy_from_slice(&0u32.to_le_bytes()); // checksum
        sb[0x08..0x0C].copy_from_slice(&0u32.to_le_bytes()); // feature_compat
        sb[0x0C] = EROFS_BLKSZ_BITS; // blkszbits = 12 (4096)
        sb[0x0D] = 0; // sb_extslots
        sb[0x0E..0x10].copy_from_slice(&0u16.to_le_bytes()); // root_nid = 0
        sb[0x10..0x18].copy_from_slice(&(entry_count as u64).to_le_bytes()); // inos
        let now_sec = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        sb[0x18..0x20].copy_from_slice(&now_sec.to_le_bytes());
        sb[0x20..0x24].copy_from_slice(&0u32.to_le_bytes());
        sb[0x24..0x28].copy_from_slice(&total_blocks.to_le_bytes());
        sb[0x28..0x2C].copy_from_slice(&meta_blkaddr.to_le_bytes());
        sb[0x2C..0x30].copy_from_slice(&0u32.to_le_bytes()); // xattr_blkaddr
        let vol = b"harmonios-erofs\0";
        sb[0x40..0x50].copy_from_slice(vol);
        sb[0x50..0x54].copy_from_slice(&0u32.to_le_bytes()); // feature_incompat
        file.write_all(&sb)
            .map_err(|e| format!("write EROFS superblock: {e}"))?;
        file.flush().map_err(|e| format!("flush superblock: {e}"))?;

        let total_bytes = (total_blocks as u64) * EROFS_BLKSZ;
        Ok(RootfsPackStats {
            path: self.path.clone(),
            entry_count,
            file_count: self.file_count,
            payload_bytes: self.payload_bytes,
            total_bytes,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_and_parses_standard_erofs_v1_image() {
        let dir = std::env::temp_dir().join(format!("hm_erofs_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let erofs_path = dir.join("rootfs.erofs");

        let large_blob = vec![0x5Au8; 10_000];
        let mut w = RootfsPackWriter::create(&erofs_path).unwrap();
        w.add_file_bytes("/System/Library/CoreServices/SystemVersion.plist", b"<plist>v1</plist>", 0o644, 100)
            .unwrap();
        // Overwrite same path -> latest wins (FLAT_INLINE)
        w.add_file_bytes("/System/Library/CoreServices/SystemVersion.plist", b"<plist>v2</plist>", 0o644, 200)
            .unwrap();
        // Large file (> 4032 B) -> FLAT_PLAIN
        w.add_file_bytes("/usr/share/large.bin", &large_blob, 0o644, 300)
            .unwrap();
        // Small & virtual symlinks -> FLAT_INLINE
        w.add_symlink("/var", "private/var", 100).unwrap();
        w.add_file_bytes("/etc", b"\x7fHMSYMLINK1\nprivate/etc", 0o644, 100)
            .unwrap();
        let stats = w.finish().unwrap();

        let raw = fs::read(&erofs_path).unwrap();
        assert_eq!(raw.len() as u64, stats.total_bytes);
        assert_eq!(raw.len() % (EROFS_BLKSZ as usize), 0);

        // Parse standard EROFS superblock at offset 1024
        let sb = &raw[1024..1152];
        assert_eq!(u32::from_le_bytes(sb[0..4].try_into().unwrap()), EROFS_SUPER_MAGIC_V1);
        assert_eq!(sb[0x0C], 12);
        let root_nid = u16::from_le_bytes(sb[0x0E..0x10].try_into().unwrap()) as u64;
        let inos = u64::from_le_bytes(sb[0x10..0x18].try_into().unwrap());
        let meta_blkaddr = u32::from_le_bytes(sb[0x28..0x2C].try_into().unwrap()) as u64;
        assert_eq!(root_nid, 0);
        assert_eq!(inos, stats.entry_count as u64);

        // Helper to read extended inode (both FLAT_PLAIN and FLAT_INLINE) & read payload
        let read_inode = |nid: u64| -> (u16, u16, u64, u32, usize) {
            let off = (meta_blkaddr * EROFS_BLKSZ + (nid << EROFS_ISLOT_BITS)) as usize;
            let fmt = u16::from_le_bytes(raw[off..off + 2].try_into().unwrap());
            assert!(fmt == EROFS_INODE_LAYOUT_EXTENDED || fmt == EROFS_INODE_LAYOUT_EXTENDED_INLINE);
            let mode = u16::from_le_bytes(raw[off + 4..off + 6].try_into().unwrap());
            let size = u64::from_le_bytes(raw[off + 8..off + 16].try_into().unwrap());
            let blk = u32::from_le_bytes(raw[off + 16..off + 20].try_into().unwrap());
            (fmt, mode, size, blk, off)
        };
        let read_payload = |nid: u64| -> Vec<u8> {
            let (fmt, _mode, size, blk, off) = read_inode(nid);
            if fmt == EROFS_INODE_LAYOUT_EXTENDED_INLINE {
                // Verify inline data does not cross a 4 KiB block boundary
                assert!((off % EROFS_BLKSZ as usize) + EROFS_INODE_EXTENDED_SIZE + size as usize <= EROFS_BLKSZ as usize);
                raw[off + EROFS_INODE_EXTENDED_SIZE..off + EROFS_INODE_EXTENDED_SIZE + size as usize].to_vec()
            } else {
                let poff = (blk as u64 * EROFS_BLKSZ) as usize;
                raw[poff..poff + size as usize].to_vec()
            }
        };
        let lookup = |dir_nid: u64, target: &str| -> u64 {
            let (_fmt, mode, size, blk, _off) = read_inode(dir_nid);
            assert_eq!(mode as u32 & 0o170000, S_IFDIR);
            let boff = (blk as u64 * EROFS_BLKSZ) as usize;
            let nameoff0 = u16::from_le_bytes(raw[boff + 8..boff + 10].try_into().unwrap()) as usize;
            let count = nameoff0 / EROFS_DIRENT_SIZE;
            for i in 0..count {
                let doff = boff + i * EROFS_DIRENT_SIZE;
                let nid = u64::from_le_bytes(raw[doff..doff + 8].try_into().unwrap());
                let noff = u16::from_le_bytes(raw[doff + 8..doff + 10].try_into().unwrap()) as usize;
                let next_noff = if i + 1 < count {
                    u16::from_le_bytes(raw[doff + 12 + 8..doff + 12 + 10].try_into().unwrap()) as usize
                } else {
                    (size as usize).min(EROFS_BLKSZ as usize)
                };
                let name = std::str::from_utf8(&raw[boff + noff..boff + next_noff])
                    .unwrap()
                    .trim_end_matches('\0');
                if name == target {
                    return nid;
                }
            }
            panic!("not found: {target}");
        };

        let sys_nid = lookup(root_nid, "System");
        let lib_nid = lookup(sys_nid, "Library");
        let cs_nid = lookup(lib_nid, "CoreServices");
        let plist_nid = lookup(cs_nid, "SystemVersion.plist");
        let (pfmt, pmode, _, _, _) = read_inode(plist_nid);
        assert_eq!(pfmt, EROFS_INODE_LAYOUT_EXTENDED_INLINE);
        assert_eq!(pmode as u32 & 0o170000, S_IFREG);
        assert_eq!(read_payload(plist_nid), b"<plist>v2</plist>");

        let usr_nid = lookup(root_nid, "usr");
        let share_nid = lookup(usr_nid, "share");
        let large_nid = lookup(share_nid, "large.bin");
        let (lfmt, lmode, _, _, _) = read_inode(large_nid);
        assert_eq!(lfmt, EROFS_INODE_LAYOUT_EXTENDED);
        assert_eq!(lmode as u32 & 0o170000, S_IFREG);
        assert_eq!(read_payload(large_nid), large_blob);

        let etc_nid = lookup(root_nid, "etc");
        let (efmt, emode, _, _, _) = read_inode(etc_nid);
        assert_eq!(efmt, EROFS_INODE_LAYOUT_EXTENDED_INLINE);
        assert_eq!(emode as u32 & 0o170000, S_IFLNK);
        assert_eq!(read_payload(etc_nid), b"private/etc");

        let _ = fs::remove_dir_all(&dir);
    }
}
