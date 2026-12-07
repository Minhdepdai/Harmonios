//! Zero-`hdiutil`, cross-platform IPSW / UDIF DMG / read-only APFS reader
//! plus dual-source (IPSW + auto-detected Xcode Simulator) system resource extractor.
//!
//! Eliminates both macOS `hdiutil` and hardcoded Xcode Simulator paths while still
//! letting developers optionally accelerate font/CoreEmoji/`default.metallib`
//! extraction from locally installed Xcode Simulators when present.

use super::Result;
use flate2::read::ZlibDecoder;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

/// System resources that can come from either an IPSW firmware image or an
/// installed Xcode Simulator RuntimeRoot of the matching iOS major version.
pub const COMMON_SYSTEM_RESOURCE_FILES: &[&str] = &[
    "System/Library/PrivateFrameworks/FontServices.framework/CorePrivate/PingFangUI.ttc",
    "System/Library/Fonts/Core/SFUI.ttf",
    "System/Library/Fonts/CoreAddition/AppleColorEmoji-160px.ttc",
    "System/Library/PrivateFrameworks/CoreEmoji.framework/Info.plist",
    "System/Library/PrivateFrameworks/CoreEmoji.framework/Emoticons.dat",
    "System/Library/PrivateFrameworks/CoreEmoji.framework/LocaleData-en.dat",
    "System/Library/PrivateFrameworks/CoreEmoji.framework/emoji.bitmap",
    "System/Library/PrivateFrameworks/CoreEmoji.framework/emoji.dat",
    "System/Library/PrivateFrameworks/CoreEmoji.framework/emojimeta.dat",
    "System/Library/PrivateFrameworks/CoreEmoji.framework/equivalences.plist",
    "System/Library/PrivateFrameworks/CoreEmoji.framework/monochrome_symbol.dat",
    "System/Library/PrivateFrameworks/CoreEmoji.framework/monochrome_symbolmeta.dat",
    "System/Library/Frameworks/QuartzCore.framework/default.metallib",
];

/// Build-locked firmware resources that MUST match the exact `ProductBuildVersion`
/// of the guest `dyld_shared_cache` (staging mismatched SFSymbols stalls scene bring-up).
pub const BUILD_LOCKED_RESOURCE_FILES: &[&str] = &[
    "usr/lib/dyld",
    "usr/lib/libobjc-trampolines.dylib",
    "System/Library/CoreServices/SystemVersion.plist",
    "System/Cryptexes/OS/System/Library/Caches/com.apple.dyld/dyld_shared_cache_arm64e",
    "System/Library/PrivateFrameworks/CoreUI.framework/Info.plist",
    "System/Library/PrivateFrameworks/SFSymbols.framework/Info.plist",
    "usr/share/langid/langid.inv",
    "System/Library/PrivateFrameworks/SFSymbols.framework/Localizable.loctable",
    "System/Library/PrivateFrameworks/SFSymbols.framework/metadata/index.plist",
    "System/Library/PrivateFrameworks/SFSymbols.framework/metadata/metadata.store",
    "System/Library/PrivateFrameworks/SFSymbols.framework/_CodeSignature/CodeResources",
];

pub const BUILD_LOCKED_RESOURCE_TREES: &[&str] = &[
    "System/Library/PrivateFrameworks/CoreUI.framework/DesignLibrary-iOS.bundle",
    "System/Library/PrivateFrameworks/UIKitCore.framework/Artwork.bundle",
    "System/Library/PrivateFrameworks/UIKitCore.framework/BoundingPathData.bundle",
    "System/Library/PrivateFrameworks/SFSymbols.framework/CoreGlyphs.bundle",
    "System/Library/PrivateFrameworks/SFSymbols.framework/CoreGlyphsPriority.bundle",
    "System/Library/PrivateFrameworks/SFSymbols.framework/CoreGlyphsPrivate.bundle",
];

/// Core dyld shared cache and standalone loader paths inside an iOS IPSW SystemOS/RamDisk.
pub const CACHE_SEARCH_DIRS: &[&str] = &[
    "System/Cryptexes/OS/System/Library/Caches/com.apple.dyld",
    "System/Library/Caches/com.apple.dyld",
    "System/Library/dyld",
];

fn u16le(b: &[u8], off: usize) -> Result<u16> {
    let s = b.get(off..off + 2).ok_or("truncated u16le")?;
    Ok(u16::from_le_bytes(s.try_into().unwrap()))
}
fn u32le(b: &[u8], off: usize) -> Result<u32> {
    let s = b.get(off..off + 4).ok_or("truncated u32le")?;
    Ok(u32::from_le_bytes(s.try_into().unwrap()))
}
fn u64le(b: &[u8], off: usize) -> Result<u64> {
    let s = b.get(off..off + 8).ok_or("truncated u64le")?;
    Ok(u64::from_le_bytes(s.try_into().unwrap()))
}
fn u32be(b: &[u8], off: usize) -> Result<u32> {
    let s = b.get(off..off + 4).ok_or("truncated u32be")?;
    Ok(u32::from_be_bytes(s.try_into().unwrap()))
}
fn u64be(b: &[u8], off: usize) -> Result<u64> {
    let s = b.get(off..off + 8).ok_or("truncated u64be")?;
    Ok(u64::from_be_bytes(s.try_into().unwrap()))
}

// ============================================================================
// 1. UDIF DMG Reader (Zero-`hdiutil`, supports Raw + UDIF koly/blkx zlib/zero/raw)
// ============================================================================

#[derive(Clone, Debug)]
struct BlkxChunk {
    entry_type: u32,
    sector_start: u64,
    sector_count: u64,
    comp_offset: u64,
    comp_length: u64,
}

#[derive(Clone, Debug)]
struct BlkxPartition {
    #[allow(dead_code)]
    name: String,
    first_sector: u64,
    sector_count: u64,
    chunks: Vec<BlkxChunk>,
}

/// Random-access block image over either a raw filesystem/GPT image or a UDIF `.dmg`.
pub struct DiskImage {
    file: File,
    file_len: u64,
    data_fork_offset: u64,
    partitions: Vec<BlkxPartition>,
    is_udif: bool,
}

impl DiskImage {
    pub fn open(path: &Path) -> Result<Self> {
        let mut file = File::open(path).map_err(|e| format!("open {}: {e}", path.display()))?;
        let file_len = file.metadata().map_err(|e| e.to_string())?.len();
        if file_len >= 512 {
            file.seek(SeekFrom::Start(file_len - 512))
                .map_err(|e| e.to_string())?;
            let mut koly = [0u8; 512];
            file.read_exact(&mut koly).map_err(|e| e.to_string())?;
            if &koly[0..4] == b"koly" {
                let data_fork_offset = u64be(&koly, 24)?;
                let xml_offset = u64be(&koly, 216)?;
                let xml_length = u64be(&koly, 224)?;
                if xml_length == 0 || xml_offset + xml_length > file_len {
                    return Err("invalid UDIF koly XML plist bounds".into());
                }
                file.seek(SeekFrom::Start(xml_offset))
                    .map_err(|e| e.to_string())?;
                let mut xml_bytes = vec![0u8; xml_length as usize];
                file.read_exact(&mut xml_bytes).map_err(|e| e.to_string())?;
                let partitions = parse_udif_blkx(&xml_bytes)?;
                return Ok(Self {
                    file,
                    file_len,
                    data_fork_offset,
                    partitions,
                    is_udif: true,
                });
            }
        }
        Ok(Self {
            file,
            file_len,
            data_fork_offset: 0,
            partitions: Vec::new(),
            is_udif: false,
        })
    }

    pub fn is_udif(&self) -> bool {
        self.is_udif
    }

    pub fn logical_size(&self) -> u64 {
        if !self.is_udif {
            return self.file_len;
        }
        self.partitions
            .iter()
            .map(|p| (p.first_sector + p.sector_count) * 512)
            .max()
            .unwrap_or(0)
    }

    pub fn read_at(&mut self, offset: u64, len: usize) -> Result<Vec<u8>> {
        if !self.is_udif {
            let mut out = vec![0u8; len];
            self.file
                .seek(SeekFrom::Start(offset))
                .map_err(|e| e.to_string())?;
            self.file
                .read_exact(&mut out)
                .map_err(|e| format!("raw image read at {offset:#x}: {e}"))?;
            return Ok(out);
        }

        let mut out = vec![0u8; len];
        let mut remaining = len;
        let mut dst_pos = 0usize;
        let mut cur_off = offset;

        while remaining > 0 {
            let sector = cur_off / 512;
            let in_sector = (cur_off % 512) as usize;

            let Some(part) = self
                .partitions
                .iter()
                .find(|p| sector >= p.first_sector && sector < p.first_sector + p.sector_count)
            else {
                // Unmapped gap -> zero fill one sector step
                let step = remaining.min(512 - in_sector);
                cur_off += step as u64;
                dst_pos += step;
                remaining -= step;
                continue;
            };

            let rel_sector = sector - part.first_sector;
            let Some(chunk) = part.chunks.iter().find(|c| {
                rel_sector >= c.sector_start && rel_sector < c.sector_start + c.sector_count
            }) else {
                let step = remaining.min(512 - in_sector);
                cur_off += step as u64;
                dst_pos += step;
                remaining -= step;
                continue;
            };

            let chunk_byte_offset = ((rel_sector - chunk.sector_start) * 512) as usize + in_sector;
            let chunk_total_bytes = (chunk.sector_count * 512) as usize;
            let avail = chunk_total_bytes.saturating_sub(chunk_byte_offset);
            let step = remaining.min(avail);

            match chunk.entry_type {
                // Zero-fill / comment / ignore
                0x0000_0000 | 0x0000_0002 | 0x7fff_fffe | 0xffff_ffff => {
                    // `out` is already zero-initialized
                }
                // Raw uncompressed copy
                0x0000_0001 => {
                    let foff =
                        self.data_fork_offset + chunk.comp_offset + chunk_byte_offset as u64;
                    self.file
                        .seek(SeekFrom::Start(foff))
                        .map_err(|e| e.to_string())?;
                    self.file
                        .read_exact(&mut out[dst_pos..dst_pos + step])
                        .map_err(|e| format!("UDIF raw chunk read: {e}"))?;
                }
                // Zlib compressed chunk
                0x8000_0005 => {
                    let foff = self.data_fork_offset + chunk.comp_offset;
                    self.file
                        .seek(SeekFrom::Start(foff))
                        .map_err(|e| e.to_string())?;
                    let mut compressed = vec![0u8; chunk.comp_length as usize];
                    self.file
                        .read_exact(&mut compressed)
                        .map_err(|e| format!("UDIF zlib chunk read: {e}"))?;
                    let mut decoder = ZlibDecoder::new(&compressed[..]);
                    let mut decompressed = Vec::with_capacity(chunk_total_bytes);
                    decoder
                        .read_to_end(&mut decompressed)
                        .map_err(|e| format!("UDIF zlib inflate: {e}"))?;
                    if chunk_byte_offset + step > decompressed.len() {
                        return Err("UDIF zlib chunk shorter than sector count".into());
                    }
                    out[dst_pos..dst_pos + step]
                        .copy_from_slice(&decompressed[chunk_byte_offset..chunk_byte_offset + step]);
                }
                other => {
                    return Err(format!(
                        "unsupported UDIF blkx compression type {other:#x} (raw/zero/zlib supported natively)"
                    ));
                }
            }

            cur_off += step as u64;
            dst_pos += step;
            remaining -= step;
        }
        Ok(out)
    }
}

fn parse_udif_blkx(xml_bytes: &[u8]) -> Result<Vec<BlkxPartition>> {
    let val = plist::Value::from_reader(std::io::Cursor::new(xml_bytes))
        .map_err(|e| format!("parse UDIF plist: {e}"))?;
    let blkx = val
        .as_dictionary()
        .and_then(|d| d.get("resource-fork"))
        .and_then(plist::Value::as_dictionary)
        .and_then(|d| d.get("blkx"))
        .and_then(plist::Value::as_array)
        .ok_or("UDIF plist missing resource-fork/blkx array")?;

    let mut partitions = Vec::new();
    for entry in blkx {
        let Some(dict) = entry.as_dictionary() else {
            continue;
        };
        let name = dict
            .get("Name")
            .and_then(plist::Value::as_string)
            .unwrap_or("")
            .to_string();
        let Some(data) = dict.get("Data").and_then(plist::Value::as_data) else {
            continue;
        };
        if data.len() < 204 || &data[0..4] != b"mish" {
            continue;
        }
        let first_sector = u64be(data, 8)?;
        let sector_count = u64be(data, 16)?;
        let chunk_count = u32be(data, 200)? as usize;
        let mut chunks = Vec::with_capacity(chunk_count);
        for i in 0..chunk_count {
            let off = 204 + i * 40;
            if off + 40 > data.len() {
                break;
            }
            let entry_type = u32be(data, off)?;
            let sector_start = u64be(data, off + 8)?;
            let c_sector_count = u64be(data, off + 16)?;
            let comp_offset = u64be(data, off + 24)?;
            let comp_length = u64be(data, off + 32)?;
            if entry_type == 0xffff_ffff {
                break;
            }
            chunks.push(BlkxChunk {
                entry_type,
                sector_start,
                sector_count: c_sector_count,
                comp_offset,
                comp_length,
            });
        }
        partitions.push(BlkxPartition {
            name,
            first_sector,
            sector_count,
            chunks,
        });
    }
    Ok(partitions)
}

// ============================================================================
// 2. Pure-Rust Read-Only APFS Container & Volume Reader (Zero `hdiutil`/`mount`)
// ============================================================================

/// Apple APFS GPT partition type GUID in mixed-endian GPT layout:
/// `7C3457EF-0000-11AA-AA11-00306543ECAC`
const APFS_GPT_GUID: [u8; 16] = [
    0xef, 0x57, 0x34, 0x7c, 0x00, 0x00, 0xaa, 0x11, 0xaa, 0x11, 0x00, 0x30, 0x65, 0x43, 0xec, 0xac,
];

const BTNODE_ROOT: u16 = 0x0001;
const BTNODE_LEAF: u16 = 0x0002;
const BTNODE_FIXED_KV_SIZE: u16 = 0x0004;

const APFS_OBJ_ID_MASK: u64 = 0x0fff_ffff_ffff_ffff;
const APFS_OBJ_TYPE_SHIFT: u32 = 60;
const APFS_TYPE_INODE: u8 = 3;
const APFS_TYPE_FILE_EXTENT: u8 = 8;
const APFS_TYPE_DIR_REC: u8 = 9;
const APFS_ROOT_DIR_INO: u64 = 2;

#[derive(Clone, Debug)]
pub struct ApfsVolumeInfo {
    pub index: usize,
    pub name: String,
    pub omap_paddr: u64,
    pub root_tree_oid: u64,
}

#[derive(Clone, Debug)]
pub struct ApfsDirEntry {
    pub name: String,
    pub inode: u64,
    pub is_dir: bool,
    pub is_symlink: bool,
}

pub struct ApfsReader {
    image: DiskImage,
    container_offset: u64,
    block_size: u64,
    nx_omap_tree_paddr: u64,
    volumes: Vec<ApfsVolumeInfo>,
}

impl ApfsReader {
    /// Open an APFS container inside a raw partition, GPT disk image, or UDIF `.dmg`.
    pub fn open(path: &Path) -> Result<Self> {
        let mut image = DiskImage::open(path)?;
        let container_offset = find_apfs_container_offset(&mut image)?;
        let nx_block = image.read_at(container_offset, 4096)?;
        if nx_block.get(32..36) != Some(b"NXSB") {
            return Err("APFS NXSB container superblock magic mismatch".into());
        }
        let block_size = u32le(&nx_block, 36)? as u64;
        if !(4096..=65536).contains(&block_size) || !block_size.is_power_of_two() {
            return Err(format!("unsupported APFS block size: {block_size}"));
        }
        let nx_omap_oid = u64le(&nx_block, 160)?;
        let nx_omap_blk = read_apfs_block(&mut image, container_offset, block_size, nx_omap_oid)?;
        let nx_omap_tree_paddr = u64le(&nx_omap_blk, 48)?;

        // Read volume OIDs at nx_fs_oid[100] (offset 184 in nx_superblock_t)
        let mut volumes = Vec::new();
        for i in 0..100usize {
            let vol_oid = u64le(&nx_block, 184 + i * 8)?;
            if vol_oid == 0 {
                break;
            }
            let Some(vol_paddr) = omap_lookup(
                &mut image,
                container_offset,
                block_size,
                nx_omap_tree_paddr,
                vol_oid,
            )?
            else {
                continue;
            };
            let vol_blk = read_apfs_block(&mut image, container_offset, block_size, vol_paddr)?;
            if vol_blk.get(32..36) != Some(b"APSB") {
                continue;
            }
            let vol_omap_oid = u64le(&vol_blk, 128)?;
            let root_tree_oid = u64le(&vol_blk, 136)?;
            let vol_omap_blk =
                read_apfs_block(&mut image, container_offset, block_size, vol_omap_oid)?;
            let vol_omap_tree_paddr = u64le(&vol_omap_blk, 48)?;

            // Volume name at offset 704 (256 bytes, NUL-terminated UTF-8)
            let name = vol_blk
                .get(704..960)
                .map(|s| {
                    let end = s.iter().position(|&b| b == 0).unwrap_or(s.len());
                    String::from_utf8_lossy(&s[..end]).into_owned()
                })
                .unwrap_or_default();

            volumes.push(ApfsVolumeInfo {
                index: i,
                name,
                omap_paddr: vol_omap_tree_paddr,
                root_tree_oid,
            });
        }

        if volumes.is_empty() {
            return Err("APFS container has no readable volumes".into());
        }
        Ok(Self {
            image,
            container_offset,
            block_size,
            nx_omap_tree_paddr,
            volumes,
        })
    }

    pub fn volumes(&self) -> &[ApfsVolumeInfo] {
        &self.volumes
    }

    /// List entries inside a directory inode of `vol_idx`.
    pub fn list_dir_inode(&mut self, vol_idx: usize, parent_ino: u64) -> Result<Vec<ApfsDirEntry>> {
        let vol = self
            .volumes
            .get(vol_idx)
            .ok_or("APFS volume index out of range")?
            .clone();
        let records = collect_fs_records_for_oid(
            &mut self.image,
            self.container_offset,
            self.block_size,
            vol.omap_paddr,
            vol.root_tree_oid,
            parent_ino,
            APFS_TYPE_DIR_REC,
        )?;

        let mut entries = Vec::new();
        for (key, val) in records {
            // j_drec_hashed_key_t: hdr(8) + name_len_and_hash(4) + name bytes
            // j_drec_key_t (unhashed): hdr(8) + name_len(2) + name bytes
            if key.len() < 12 || val.len() < 18 {
                continue;
            }
            let name_len = (u32le(&key, 8)? & 0x3ff) as usize;
            let raw_name = if 12 + name_len <= key.len() {
                &key[12..12 + name_len]
            } else {
                &key[12..]
            };
            let end = raw_name
                .iter()
                .position(|&b| b == 0)
                .unwrap_or(raw_name.len());
            let name = String::from_utf8_lossy(&raw_name[..end]).into_owned();
            let file_id = u64le(&val, 0)?;
            let flags = u16le(&val, 16)?;
            let dtype = flags & 0x000f;
            entries.push(ApfsDirEntry {
                name,
                inode: file_id,
                is_dir: dtype == 4,     // DT_DIR
                is_symlink: dtype == 10, // DT_LNK
            });
        }
        Ok(entries)
    }

    /// Resolve a relative POSIX path (e.g. `System/Library/CoreServices/SystemVersion.plist`)
    /// inside `vol_idx` and return its `(inode, is_dir)`.
    pub fn resolve_path(&mut self, vol_idx: usize, rel_path: &str) -> Result<Option<(u64, bool)>> {
        let mut cur_ino = APFS_ROOT_DIR_INO;
        let mut is_dir = true;
        for part in rel_path.split('/').filter(|p| !p.is_empty()) {
            if !is_dir {
                return Ok(None);
            }
            let entries = self.list_dir_inode(vol_idx, cur_ino)?;
            let Some(hit) = entries.into_iter().find(|e| e.name == part) else {
                return Ok(None);
            };
            cur_ino = hit.inode;
            is_dir = hit.is_dir;
        }
        Ok(Some((cur_ino, is_dir)))
    }

    /// Read the full contents of a regular file at `rel_path` in `vol_idx`.
    pub fn read_file(&mut self, vol_idx: usize, rel_path: &str) -> Result<Option<Vec<u8>>> {
        let Some((ino, is_dir)) = self.resolve_path(vol_idx, rel_path)? else {
            return Ok(None);
        };
        if is_dir {
            return Err(format!("APFS path is a directory: {rel_path}"));
        }
        let vol = self.volumes[vol_idx].clone();

        // Read inode to get private_id (extent key OID) and logical file size
        let inodes = collect_fs_records_for_oid(
            &mut self.image,
            self.container_offset,
            self.block_size,
            vol.omap_paddr,
            vol.root_tree_oid,
            ino,
            APFS_TYPE_INODE,
        )?;
        let (_, ino_val) = inodes
            .first()
            .ok_or_else(|| format!("APFS inode {ino} missing for {rel_path}"))?;
        if ino_val.len() < 92 {
            return Err("truncated APFS inode value".into());
        }
        let private_id = u64le(ino_val, 8)?;
        let logical_size = parse_inode_uncompressed_size(ino_val);

        // Read extents keyed by private_id (or ino)
        let mut extents = collect_fs_records_for_oid(
            &mut self.image,
            self.container_offset,
            self.block_size,
            vol.omap_paddr,
            vol.root_tree_oid,
            private_id,
            APFS_TYPE_FILE_EXTENT,
        )?;
        if extents.is_empty() && private_id != ino {
            extents = collect_fs_records_for_oid(
                &mut self.image,
                self.container_offset,
                self.block_size,
                vol.omap_paddr,
                vol.root_tree_oid,
                ino,
                APFS_TYPE_FILE_EXTENT,
            )?;
        }

        let mut max_end = 0u64;
        let mut parsed = Vec::new();
        for (k, v) in extents {
            if k.len() < 16 || v.len() < 16 {
                continue;
            }
            let logical_addr = u64le(&k, 8)?;
            let len_and_flags = u64le(&v, 0)?;
            let ext_len = len_and_flags & 0x00ff_ffff_ffff_ffff;
            let phys_block = u64le(&v, 8)?;
            max_end = max_end.max(logical_addr + ext_len);
            parsed.push((logical_addr, ext_len, phys_block));
        }

        let out_size = logical_size.unwrap_or(max_end) as usize;
        let mut out = vec![0u8; out_size];
        for (logical_addr, ext_len, phys_block) in parsed {
            if phys_block == 0 || logical_addr as usize >= out.len() {
                continue;
            }
            let copy_len = (ext_len as usize).min(out.len() - logical_addr as usize);
            let phys_off = self.container_offset + phys_block * self.block_size;
            let bytes = self.image.read_at(phys_off, copy_len)?;
            out[logical_addr as usize..logical_addr as usize + copy_len].copy_from_slice(&bytes);
        }
        Ok(Some(out))
    }

    /// Recursively extract a directory tree from APFS into `dest_dir`.
    pub fn extract_tree(&mut self, vol_idx: usize, rel_root: &str, dest_dir: &Path) -> Result<usize> {
        let Some((root_ino, is_dir)) = self.resolve_path(vol_idx, rel_root)? else {
            return Ok(0);
        };
        if !is_dir {
            return Err(format!("expected APFS directory: {rel_root}"));
        }
        let mut count = 0usize;
        let mut stack = vec![(root_ino, rel_root.to_string(), dest_dir.to_path_buf())];
        while let Some((dir_ino, cur_rel, cur_dest)) = stack.pop() {
            std::fs::create_dir_all(&cur_dest).map_err(|e| e.to_string())?;
            for entry in self.list_dir_inode(vol_idx, dir_ino)? {
                if entry.name == "." || entry.name == ".." || entry.is_symlink {
                    continue;
                }
                let child_rel = format!("{cur_rel}/{}", entry.name);
                let child_dest = cur_dest.join(&entry.name);
                if entry.is_dir {
                    stack.push((entry.inode, child_rel, child_dest));
                } else if let Some(bytes) = self.read_file(vol_idx, &child_rel)? {
                    std::fs::write(&child_dest, bytes).map_err(|e| e.to_string())?;
                    count += 1;
                }
            }
        }
        Ok(count)
    }

    #[allow(dead_code)]
    pub fn container_omap_tree(&self) -> u64 {
        self.nx_omap_tree_paddr
    }
}

fn parse_inode_uncompressed_size(ino_val: &[u8]) -> Option<u64> {
    // Extended fields follow the 92-byte fixed j_inode_val_t header:
    // xf_blob_t { u16 xf_num_exts; u16 xf_used_data; x_field_t[num_exts] }
    if ino_val.len() < 96 {
        return None;
    }
    let num_exts = u16le(ino_val, 92).ok()? as usize;
    let table_end = 96 + num_exts * 4;
    if table_end > ino_val.len() {
        return None;
    }
    let mut data_off = table_end;
    for i in 0..num_exts {
        let x_type = ino_val[96 + i * 4];
        let x_size = u16le(ino_val, 96 + i * 4 + 2).ok()? as usize;
        if x_type == 8 && x_size >= 8 && data_off + 8 <= ino_val.len() {
            // INO_EXT_TYPE_DSTREAM (8): j_dstream_t starts with u64 size
            return u64le(ino_val, data_off).ok();
        }
        data_off += (x_size + 7) & !7;
    }
    None
}

fn find_apfs_container_offset(image: &mut DiskImage) -> Result<u64> {
    // Direct APFS container at offset 0?
    let head = image.read_at(0, 4096)?;
    if head.get(32..36) == Some(b"NXSB") {
        return Ok(0);
    }
    // Check GPT at sector 1 (512B sectors) or block 1 (4096B sectors)
    for sector_size in [512u64, 4096u64] {
        let gpt_hdr = image.read_at(sector_size, 92)?;
        if gpt_hdr.get(0..8) != Some(b"EFI PART") {
            continue;
        }
        let entries_lba = u64le(&gpt_hdr, 72)?;
        let num_entries = u32le(&gpt_hdr, 80)? as usize;
        let entry_size = u32le(&gpt_hdr, 84)? as usize;
        if entry_size < 128 || num_entries == 0 || num_entries > 1024 {
            continue;
        }
        let entries_bytes = image.read_at(entries_lba * sector_size, num_entries * entry_size)?;
        for i in 0..num_entries {
            let e = &entries_bytes[i * entry_size..(i + 1) * entry_size];
            if e[0..16] == APFS_GPT_GUID {
                let first_lba = u64le(e, 32)?;
                return Ok(first_lba * sector_size);
            }
        }
    }
    Err("no APFS container (NXSB or APFS GPT partition) found in image".into())
}

fn read_apfs_block(
    image: &mut DiskImage,
    container_offset: u64,
    block_size: u64,
    paddr: u64,
) -> Result<Vec<u8>> {
    image.read_at(container_offset + paddr * block_size, block_size as usize)
}

fn btree_entries(block: &[u8]) -> Result<(u16, Vec<(&[u8], &[u8])>)> {
    if block.len() < 56 {
        return Err("truncated APFS btree node".into());
    }
    let flags = u16le(block, 32)?;
    let nkeys = u32le(block, 36)? as usize;
    let toc_off = u16le(block, 40)? as usize;
    let toc_len = u16le(block, 42)? as usize;
    let is_root = flags & BTNODE_ROOT != 0;
    let fixed_kv = flags & BTNODE_FIXED_KV_SIZE != 0;

    let key_area_base = 56 + toc_off + toc_len;
    let val_area_end = if is_root {
        block.len().checked_sub(40).ok_or("truncated btree root info")?
    } else {
        block.len()
    };

    let mut out = Vec::with_capacity(nkeys);
    let toc_base = 56 + toc_off;
    for i in 0..nkeys {
        let (k_off, k_len, v_off, v_len) = if fixed_kv {
            let p = toc_base + i * 4;
            let ko = u16le(block, p)? as usize;
            let vo = u16le(block, p + 2)? as usize;
            // Fixed sizes for omap nodes: key=16 bytes (oid+xid), val=16 (leaf) or 8 (internal)
            let is_leaf = flags & BTNODE_LEAF != 0;
            (ko, 16usize, vo, if is_leaf { 16usize } else { 8usize })
        } else {
            let p = toc_base + i * 8;
            let ko = u16le(block, p)? as usize;
            let kl = u16le(block, p + 2)? as usize;
            let vo = u16le(block, p + 4)? as usize;
            let vl = u16le(block, p + 6)? as usize;
            (ko, kl, vo, vl)
        };
        let ks = key_area_base + k_off;
        let ke = ks + k_len;
        let vs = val_area_end.checked_sub(v_off).ok_or("btree val underflow")?;
        let ve = vs + v_len;
        if ke <= block.len() && ve <= block.len() {
            out.push((&block[ks..ke], &block[vs..ve]));
        }
    }
    Ok((flags, out))
}

fn omap_lookup(
    image: &mut DiskImage,
    container_offset: u64,
    block_size: u64,
    tree_paddr: u64,
    target_oid: u64,
) -> Result<Option<u64>> {
    let mut cur_paddr = tree_paddr;
    for _depth in 0..16 {
        let blk = read_apfs_block(image, container_offset, block_size, cur_paddr)?;
        let (flags, entries) = btree_entries(&blk)?;
        let is_leaf = flags & BTNODE_LEAF != 0;
        if is_leaf {
            // Find highest xid matching target_oid
            let mut best: Option<(u64, u64)> = None;
            for (k, v) in entries {
                if k.len() < 16 || v.len() < 16 {
                    continue;
                }
                let oid = u64le(k, 0)?;
                let xid = u64le(k, 8)?;
                if oid == target_oid {
                    let paddr = u64le(v, 8)?;
                    if best.is_none_or(|(bx, _)| xid >= bx) {
                        best = Some((xid, paddr));
                    }
                }
            }
            return Ok(best.map(|(_, p)| p));
        } else {
            // Internal node: pick last child whose key.oid <= target_oid
            let mut chosen = None;
            for (k, v) in entries {
                if k.len() < 8 || v.len() < 8 {
                    continue;
                }
                let oid = u64le(k, 0)?;
                if oid <= target_oid {
                    chosen = Some(u64le(v, 0)?);
                } else {
                    break;
                }
            }
            match chosen {
                Some(next) => cur_paddr = next,
                None => return Ok(None),
            }
        }
    }
    Err("APFS omap B-tree exceeded max depth".into())
}

fn collect_fs_records_for_oid(
    image: &mut DiskImage,
    container_offset: u64,
    block_size: u64,
    vol_omap_paddr: u64,
    node_oid: u64,
    target_oid: u64,
    target_type: u8,
) -> Result<Vec<(Vec<u8>, Vec<u8>)>> {
    let mut out = Vec::new();
    let mut stack = vec![node_oid];
    let mut visited = 0usize;

    while let Some(oid) = stack.pop() {
        visited += 1;
        if visited > 4096 {
            return Err("APFS catalog traversal limit exceeded".into());
        }
        let Some(paddr) = omap_lookup(image, container_offset, block_size, vol_omap_paddr, oid)?
        else {
            continue;
        };
        let blk = read_apfs_block(image, container_offset, block_size, paddr)?;
        let (flags, entries) = btree_entries(&blk)?;
        let is_leaf = flags & BTNODE_LEAF != 0;

        if is_leaf {
            for (k, v) in entries {
                if k.len() < 8 {
                    continue;
                }
                let hdr = u64le(k, 0)?;
                let rec_oid = hdr & APFS_OBJ_ID_MASK;
                let rec_type = (hdr >> APFS_OBJ_TYPE_SHIFT) as u8;
                if rec_oid == target_oid && rec_type == target_type {
                    out.push((k.to_vec(), v.to_vec()));
                }
            }
        } else {
            // Internal catalog node: descend into any child whose key range can contain target_oid
            let mut keys_meta = Vec::with_capacity(entries.len());
            for (k, v) in entries {
                if k.len() < 8 || v.len() < 8 {
                    continue;
                }
                let hdr = u64le(k, 0)?;
                let rec_oid = hdr & APFS_OBJ_ID_MASK;
                let child_oid = u64le(v, 0)?;
                keys_meta.push((rec_oid, child_oid));
            }
            for i in 0..keys_meta.len() {
                let low = keys_meta[i].0;
                let high = keys_meta.get(i + 1).map(|x| x.0).unwrap_or(u64::MAX);
                if target_oid >= low && target_oid <= high {
                    stack.push(keys_meta[i].1);
                }
            }
        }
    }
    Ok(out)
}

// ============================================================================
// 3. IPSW Archive Inspection + Dual-Source (IPSW & Xcode Simulator) Resolver
// ============================================================================

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SimulatorRuntimeInfo {
    pub path: String,
    pub version: String,
    pub build: String,
    pub has_fonts: bool,
    pub has_metallib: bool,
    pub has_sfsymbols: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IpswSummary {
    pub path: String,
    pub product_version: String,
    pub build_version: String,
    pub system_os_member: Option<String>,
    pub rootfs_member: Option<String>,
    pub ramdisk_member: Option<String>,
    pub file_size: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceResolution {
    pub relative_path: String,
    pub source_kind: String, // "ipsw-apfs" | "local-firmware" | "xcode-simulator" | "missing"
    pub staged_path: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SysrootExtractionReport {
    pub target_build: String,
    pub output_dir: String,
    pub total_files: usize,
    pub from_ipsw: usize,
    pub from_simulator: usize,
    pub missing: Vec<String>,
    pub items: Vec<ResourceResolution>,
}

/// Extract a single ZIP member (such as SystemOS `.dmg` or `.dmg.aea`) from a local `.ipsw`.
pub fn extract_ipsw_member(ipsw_path: &Path, member: &str, out_path: &Path) -> Result<()> {
    use std::io::Write as _;
    let file = File::open(ipsw_path)
        .map_err(|e| format!("open IPSW {}: {e}", ipsw_path.display()))?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| format!("invalid IPSW zip: {e}"))?;
    let mut entry = zip
        .by_name(member)
        .map_err(|e| format!("member '{member}' missing in IPSW: {e}"))?;
    if let Some(parent) = out_path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let tmp = out_path.with_extension("extracting");
    let mut out = File::create(&tmp).map_err(|e| format!("create {}: {e}", tmp.display()))?;
    std::io::copy(&mut entry, &mut out).map_err(|e| format!("extract {member}: {e}"))?;
    out.flush().map_err(|e| e.to_string())?;
    drop(out);
    std::fs::rename(&tmp, out_path).map_err(|e| e.to_string())?;
    Ok(())
}

/// Inspect a local `.ipsw` ZIP file without extracting it to disk.
pub fn inspect_ipsw(path: &Path) -> Result<IpswSummary> {
    let file = File::open(path).map_err(|e| format!("open IPSW {}: {e}", path.display()))?;
    let file_size = file.metadata().map_err(|e| e.to_string())?.len();
    let mut zip = zip::ZipArchive::new(file).map_err(|e| format!("invalid IPSW zip: {e}"))?;

    let mut product_version = String::new();
    let mut build_version = String::new();
    let mut system_os_member = None;
    let mut rootfs_member = None;
    let mut ramdisk_member = None;

    if let Ok(mut mf) = zip.by_name("BuildManifest.plist") {
        let mut bytes = Vec::new();
        mf.read_to_end(&mut bytes).map_err(|e| e.to_string())?;
        if let Ok(val) = plist::Value::from_reader(std::io::Cursor::new(&bytes)) {
            if let Some(dict) = val.as_dictionary() {
                product_version = dict
                    .get("ProductVersion")
                    .and_then(plist::Value::as_string)
                    .unwrap_or("")
                    .to_string();
                build_version = dict
                    .get("ProductBuildVersion")
                    .and_then(plist::Value::as_string)
                    .unwrap_or("")
                    .to_string();
                if let Some(ident) = dict
                    .get("BuildIdentities")
                    .and_then(plist::Value::as_array)
                    .and_then(|a| a.first())
                    .and_then(plist::Value::as_dictionary)
                {
                    if let Some(manifest) = ident.get("Manifest").and_then(plist::Value::as_dictionary)
                    {
                        let pick_path = |key: &str| -> Option<String> {
                            manifest
                                .get(key)
                                .and_then(plist::Value::as_dictionary)
                                .and_then(|m| m.get("Info"))
                                .and_then(plist::Value::as_dictionary)
                                .and_then(|i| i.get("Path"))
                                .and_then(plist::Value::as_string)
                                .map(str::to_string)
                        };
                        system_os_member = pick_path("Cryptex1,SystemOS");
                        rootfs_member = pick_path("OS");
                        ramdisk_member = pick_path("RestoreRamDisk");
                    }
                }
            }
        }
    }

    Ok(IpswSummary {
        path: path.to_string_lossy().into_owned(),
        product_version,
        build_version,
        system_os_member,
        rootfs_member,
        ramdisk_member,
        file_size,
    })
}

/// Dynamically discover all installed Xcode iOS Simulator RuntimeRoots on macOS
/// (no hardcoded build path). Returns an empty list on non-macOS or when Xcode is absent.
pub fn discover_xcode_simulators() -> Vec<SimulatorRuntimeInfo> {
    let mut found = Vec::new();
    let volumes_root = Path::new("/Library/Developer/CoreSimulator/Volumes");
    let Ok(entries) = std::fs::read_dir(volumes_root) else {
        return found;
    };
    for entry in entries.flatten() {
        let profiles = entry.path().join("Library/Developer/CoreSimulator/Profiles/Runtimes");
        let Ok(runtimes) = std::fs::read_dir(profiles) else {
            continue;
        };
        for rt in runtimes.flatten() {
            let root = rt.path().join("Contents/Resources/RuntimeRoot");
            let sv = root.join("System/Library/CoreServices/SystemVersion.plist");
            if !sv.is_file() {
                continue;
            }
            let (version, build) = read_system_version(&sv).unwrap_or_default();
            if version.is_empty() {
                continue;
            }
            let has_fonts = root.join(COMMON_SYSTEM_RESOURCE_FILES[0]).is_file();
            let has_metallib = root
                .join("System/Library/Frameworks/QuartzCore.framework/default.metallib")
                .is_file();
            let has_sfsymbols = root.join(BUILD_LOCKED_RESOURCE_FILES[0]).is_file();
            found.push(SimulatorRuntimeInfo {
                path: root.to_string_lossy().into_owned(),
                version,
                build,
                has_fonts,
                has_metallib,
                has_sfsymbols,
            });
        }
    }
    found.sort_by(|a, b| b.version.cmp(&a.version).then(b.build.cmp(&a.build)));
    found
}

pub fn read_system_version(plist_path: &Path) -> Result<(String, String)> {
    let val = plist::Value::from_file(plist_path).map_err(|e| e.to_string())?;
    let dict = val.as_dictionary().ok_or("SystemVersion.plist not dict")?;
    let version = dict
        .get("ProductVersion")
        .and_then(plist::Value::as_string)
        .unwrap_or("")
        .to_string();
    let build = dict
        .get("ProductBuildVersion")
        .and_then(plist::Value::as_string)
        .unwrap_or("")
        .to_string();
    Ok((version, build))
}

/// Extract required iOS system resources into `output_dir` using dual sources:
/// - `ipsw_dmg`: optional decrypted IPSW RootFS/SystemOS `.dmg` (read via pure-Rust APFS, zero `hdiutil`)
/// - `local_firmware_dir`: optional already-extracted firmware directory
/// - `simulator_root`: optional Xcode Simulator RuntimeRoot (accelerated source for common resources,
///   and build-locked resources ONLY if `sim_build == target_build`).
pub fn extract_sysroot_resources(
    target_build: &str,
    ipsw_dmg: Option<&Path>,
    local_firmware_dir: Option<&Path>,
    simulator_root: Option<&Path>,
    prefer_simulator_for_common: bool,
    output_dir: &Path,
) -> Result<SysrootExtractionReport> {
    std::fs::create_dir_all(output_dir).map_err(|e| e.to_string())?;

    let mut apfs = match ipsw_dmg {
        Some(p) if p.is_file() => Some(ApfsReader::open(p)?),
        _ => None,
    };

    let sim_build = simulator_root
        .and_then(|r| read_system_version(&r.join("System/Library/CoreServices/SystemVersion.plist")).ok())
        .map(|(_, b)| b)
        .unwrap_or_default();
    let sim_matches_build = !target_build.is_empty() && sim_build == target_build;

    let mut items = Vec::new();
    let mut from_ipsw = 0usize;
    let mut from_simulator = 0usize;
    let mut missing = Vec::new();

    // Helper to extract a single relative file from APFS across all volumes
    let try_apfs_file = |apfs: &mut Option<ApfsReader>, rel: &str, dest: &Path| -> Result<bool> {
        let Some(reader) = apfs.as_mut() else {
            return Ok(false);
        };
        for vol_idx in 0..reader.volumes().len() {
            if let Some(bytes) = reader.read_file(vol_idx, rel)? {
                if let Some(parent) = dest.parent() {
                    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
                }
                std::fs::write(dest, bytes).map_err(|e| e.to_string())?;
                return Ok(true);
            }
        }
        Ok(false)
    };

    let try_dir_file = |base: Option<&Path>, rel: &str, dest: &Path| -> Result<bool> {
        let Some(root) = base else {
            return Ok(false);
        };
        let src = root.join(rel);
        if !src.is_file() {
            return Ok(false);
        }
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        std::fs::copy(&src, dest).map_err(|e| e.to_string())?;
        Ok(true)
    };

    // 1. Common resources (fonts, CoreEmoji, QuartzCore default.metallib)
    for &rel in COMMON_SYSTEM_RESOURCE_FILES {
        let dest = output_dir.join(rel);
        let mut resolved = None;
        if prefer_simulator_for_common && try_dir_file(simulator_root, rel, &dest)? {
            resolved = Some("xcode-simulator");
            from_simulator += 1;
        }
        if resolved.is_none() && try_apfs_file(&mut apfs, rel, &dest)? {
            resolved = Some("ipsw-apfs");
            from_ipsw += 1;
        }
        if resolved.is_none() && try_dir_file(local_firmware_dir, rel, &dest)? {
            resolved = Some("local-firmware");
            from_ipsw += 1;
        }
        if resolved.is_none() && !prefer_simulator_for_common && try_dir_file(simulator_root, rel, &dest)? {
            resolved = Some("xcode-simulator");
            from_simulator += 1;
        }
        match resolved {
            Some(kind) => items.push(ResourceResolution {
                relative_path: rel.into(),
                source_kind: kind.into(),
                staged_path: Some(dest.to_string_lossy().into_owned()),
            }),
            None => {
                missing.push(rel.into());
                items.push(ResourceResolution {
                    relative_path: rel.into(),
                    source_kind: "missing".into(),
                    staged_path: None,
                });
            }
        }
    }

    // 2. Build-locked files (SFSymbols metadata, langid.inv)
    for &rel in BUILD_LOCKED_RESOURCE_FILES {
        let dest = output_dir.join(rel);
        let mut resolved = None;
        if try_apfs_file(&mut apfs, rel, &dest)? {
            resolved = Some("ipsw-apfs");
            from_ipsw += 1;
        } else if try_dir_file(local_firmware_dir, rel, &dest)? {
            resolved = Some("local-firmware");
            from_ipsw += 1;
        } else if rel.ends_with("/dyld_shared_cache_arm64e")
            && try_dir_file(local_firmware_dir, "cache/dyld_shared_cache_arm64e", &dest)?
        {
            resolved = Some("local-firmware");
            from_ipsw += 1;
        } else if sim_matches_build && try_dir_file(simulator_root, rel, &dest)? {
            resolved = Some("xcode-simulator");
            from_simulator += 1;
        }
        match resolved {
            Some(kind) => items.push(ResourceResolution {
                relative_path: rel.into(),
                source_kind: kind.into(),
                staged_path: Some(dest.to_string_lossy().into_owned()),
            }),
            None => {
                missing.push(rel.into());
                items.push(ResourceResolution {
                    relative_path: rel.into(),
                    source_kind: "missing".into(),
                    staged_path: None,
                });
            }
        }
    }

    // 3. Build-locked directory trees (UIKitCore Artwork/BoundingPathData, SFSymbols CoreGlyphs)
    for &rel in BUILD_LOCKED_RESOURCE_TREES {
        let dest = output_dir.join(rel);
        let mut extracted_from: Option<&str> = None;
        if let Some(reader) = apfs.as_mut() {
            for vol_idx in 0..reader.volumes().len() {
                if reader.extract_tree(vol_idx, rel, &dest)? > 0 {
                    extracted_from = Some("ipsw-apfs");
                    from_ipsw += 1;
                    break;
                }
            }
        }
        if extracted_from.is_none() {
            if let Some(fw) = local_firmware_dir {
                let src = fw.join(rel);
                if src.is_dir() {
                    copy_tree_recursive(&src, &dest)?;
                    extracted_from = Some("local-firmware");
                    from_ipsw += 1;
                }
            }
        }
        if extracted_from.is_none() && sim_matches_build {
            if let Some(sim) = simulator_root {
                let src = sim.join(rel);
                if src.is_dir() {
                    copy_tree_recursive(&src, &dest)?;
                    extracted_from = Some("xcode-simulator");
                    from_simulator += 1;
                }
            }
        }
        match extracted_from {
            Some(kind) => items.push(ResourceResolution {
                relative_path: rel.into(),
                source_kind: kind.into(),
                staged_path: Some(dest.to_string_lossy().into_owned()),
            }),
            None => {
                missing.push(rel.into());
                items.push(ResourceResolution {
                    relative_path: rel.into(),
                    source_kind: "missing".into(),
                    staged_path: None,
                });
            }
        }
    }

    Ok(SysrootExtractionReport {
        target_build: target_build.into(),
        output_dir: output_dir.to_string_lossy().into_owned(),
        total_files: items.len(),
        from_ipsw,
        from_simulator,
        missing,
        items,
    })
}

/// Extract `dyld_shared_cache_arm64e*`, `/usr/lib/dyld`, and
/// `/usr/lib/libobjc-trampolines.dylib` from a decrypted `.dmg` directly via
/// our pure-Rust APFS reader (zero `hdiutil`!).
pub fn extract_cache_from_dmg_no_hdiutil(dmg: &Path, out_dir: &Path) -> Result<BTreeMap<String, PathBuf>> {
    let mut reader = ApfsReader::open(dmg)?;
    let mut extracted = BTreeMap::new();
    std::fs::create_dir_all(out_dir).map_err(|e| e.to_string())?;

    for vol_idx in 0..reader.volumes().len() {
        for &cache_dir in CACHE_SEARCH_DIRS {
            if let Some((dir_ino, true)) = reader.resolve_path(vol_idx, cache_dir)? {
                let entries = reader.list_dir_inode(vol_idx, dir_ino)?;
                for entry in entries {
                    if !entry.is_dir && entry.name.starts_with("dyld_shared_cache_arm64e") {
                        let rel = format!("{cache_dir}/{}", entry.name);
                        if let Some(bytes) = reader.read_file(vol_idx, &rel)? {
                            let dest = out_dir.join("cache").join(&entry.name);
                            std::fs::create_dir_all(dest.parent().unwrap())
                                .map_err(|e| e.to_string())?;
                            std::fs::write(&dest, bytes).map_err(|e| e.to_string())?;
                            extracted.insert(rel, dest);
                        }
                    }
                }
            }
        }
        for rel in ["usr/lib/dyld", "usr/lib/libobjc-trampolines.dylib"] {
            if extracted.contains_key(rel) {
                continue;
            }
            if let Some(bytes) = reader.read_file(vol_idx, rel)? {
                let dest = out_dir.join(rel);
                std::fs::create_dir_all(dest.parent().unwrap()).map_err(|e| e.to_string())?;
                std::fs::write(&dest, bytes).map_err(|e| e.to_string())?;
                extracted.insert(rel.into(), dest);
            }
        }
    }
    if extracted.is_empty() {
        return Err("no dyld shared cache or usr/lib/dyld found in APFS image".into());
    }
    Ok(extracted)
}

fn copy_tree_recursive(src: &Path, dst: &Path) -> Result<()> {
    std::fs::create_dir_all(dst).map_err(|e| e.to_string())?;
    for entry in std::fs::read_dir(src).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let from = entry.path();
        let to = dst.join(entry.file_name());
        if from.is_dir() {
            copy_tree_recursive(&from, &to)?;
        } else if from.is_file() {
            std::fs::copy(&from, &to).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::{write::ZlibEncoder, Compression};
    use std::io::Write;

    /// Build a minimal valid synthetic APFS container (6 blocks of 4 KiB) containing
    /// one volume with `/usr/lib/dyld` = `b"SYNTHETIC_DYLD"` to verify our pure-Rust
    /// APFS B-tree + extent reader end-to-end without `hdiutil`.
    fn build_synthetic_apfs_image() -> Vec<u8> {
        let bs = 4096usize;
        let mut img = vec![0u8; bs * 8];

        // Helper to write a root leaf fixed-KV omap node at `paddr`
        let write_omap_leaf = |img: &mut [u8], paddr: usize, entries: &[(u64, u64)]| {
            let b = &mut img[paddr * bs..(paddr + 1) * bs];
            b[32..34].copy_from_slice(&(BTNODE_ROOT | BTNODE_LEAF | BTNODE_FIXED_KV_SIZE).to_le_bytes());
            b[36..40].copy_from_slice(&(entries.len() as u32).to_le_bytes());
            let toc_len = entries.len() * 4;
            b[40..42].copy_from_slice(&0u16.to_le_bytes()); // toc_off
            b[42..44].copy_from_slice(&(toc_len as u16).to_le_bytes());
            let key_base = 56 + toc_len;
            let val_end = bs - 40;
            for (i, &(oid, phys)) in entries.iter().enumerate() {
                let k_off = i * 16;
                let v_off = (i + 1) * 16;
                b[56 + i * 4..56 + i * 4 + 2].copy_from_slice(&(k_off as u16).to_le_bytes());
                b[56 + i * 4 + 2..56 + i * 4 + 4].copy_from_slice(&(v_off as u16).to_le_bytes());
                b[key_base + k_off..key_base + k_off + 8].copy_from_slice(&oid.to_le_bytes());
                b[key_base + k_off + 8..key_base + k_off + 16].copy_from_slice(&1u64.to_le_bytes());
                let vs = val_end - v_off;
                b[vs..vs + 4].copy_from_slice(&0u32.to_le_bytes());
                b[vs + 4..vs + 8].copy_from_slice(&4096u32.to_le_bytes());
                b[vs + 8..vs + 16].copy_from_slice(&phys.to_le_bytes());
            }
        };

        // Block 0: NXSB superblock
        img[32..36].copy_from_slice(b"NXSB");
        img[36..40].copy_from_slice(&4096u32.to_le_bytes());
        img[160..168].copy_from_slice(&1u64.to_le_bytes()); // nx_omap_oid = block 1
        img[184..192].copy_from_slice(&100u64.to_le_bytes()); // nx_fs_oid[0] = 100

        // Block 1: Container omap_phys_t -> tree at block 2
        img[bs + 48..bs + 56].copy_from_slice(&2u64.to_le_bytes());
        // Block 2: Container omap B-tree: oid 100 -> block 3 (APSB)
        write_omap_leaf(&mut img, 2, &[(100, 3)]);

        // Block 3: APSB volume superblock
        let voff = 3 * bs;
        img[voff + 32..voff + 36].copy_from_slice(b"APSB");
        img[voff + 128..voff + 136].copy_from_slice(&4u64.to_le_bytes()); // vol omap = block 4
        img[voff + 136..voff + 144].copy_from_slice(&200u64.to_le_bytes()); // root tree oid = 200
        img[voff + 704..voff + 712].copy_from_slice(b"SystemOS");

        // Block 4: Volume omap_phys_t -> tree at block 5
        img[4 * bs + 48..4 * bs + 56].copy_from_slice(&5u64.to_le_bytes());
        // Block 5: Volume omap B-tree: oid 200 -> block 6 (FS catalog leaf)
        write_omap_leaf(&mut img, 5, &[(200, 6)]);

        // Block 7: File payload for `/hello.txt`
        let payload = b"SYNTHETIC_APFS_OK";
        img[7 * bs..7 * bs + payload.len()].copy_from_slice(payload);

        // Block 6: Variable-KV FS catalog root leaf with:
        //   - DIR_REC parent=2, name="hello.txt" -> inode 10
        //   - INODE ino=10 -> private_id=10, dstream size=payload.len()
        //   - FILE_EXTENT oid=10, logical=0 -> len=4096, phys=7
        let mut recs: Vec<(Vec<u8>, Vec<u8>)> = Vec::new();
        {
            let mut k = Vec::new();
            let hdr = ((APFS_TYPE_DIR_REC as u64) << APFS_OBJ_TYPE_SHIFT) | APFS_ROOT_DIR_INO;
            k.extend_from_slice(&hdr.to_le_bytes());
            let name = b"hello.txt\0";
            k.extend_from_slice(&(name.len() as u32).to_le_bytes());
            k.extend_from_slice(name);
            let mut v = Vec::new();
            v.extend_from_slice(&10u64.to_le_bytes()); // file_id
            v.extend_from_slice(&0u64.to_le_bytes()); // date_added
            v.extend_from_slice(&8u16.to_le_bytes()); // DT_REG = 8
            recs.push((k, v));
        }
        {
            let mut k = Vec::new();
            let hdr = ((APFS_TYPE_INODE as u64) << APFS_OBJ_TYPE_SHIFT) | 10;
            k.extend_from_slice(&hdr.to_le_bytes());
            let mut v = vec![0u8; 92];
            v[8..16].copy_from_slice(&10u64.to_le_bytes()); // private_id
            // xf_blob_t: 1 ext, type=8 (DSTREAM), size=8, value=payload.len()
            v.extend_from_slice(&1u16.to_le_bytes());
            v.extend_from_slice(&8u16.to_le_bytes());
            v.push(8); // INO_EXT_TYPE_DSTREAM
            v.push(0);
            v.extend_from_slice(&8u16.to_le_bytes());
            v.extend_from_slice(&(payload.len() as u64).to_le_bytes());
            recs.push((k, v));
        }
        {
            let mut k = Vec::new();
            let hdr = ((APFS_TYPE_FILE_EXTENT as u64) << APFS_OBJ_TYPE_SHIFT) | 10;
            k.extend_from_slice(&hdr.to_le_bytes());
            k.extend_from_slice(&0u64.to_le_bytes()); // logical_addr
            let mut v = Vec::new();
            v.extend_from_slice(&4096u64.to_le_bytes());
            v.extend_from_slice(&7u64.to_le_bytes()); // phys_block = 7
            v.extend_from_slice(&0u64.to_le_bytes());
            recs.push((k, v));
        }
        let b = &mut img[6 * bs..7 * bs];
        b[32..34].copy_from_slice(&(BTNODE_ROOT | BTNODE_LEAF).to_le_bytes());
        b[36..40].copy_from_slice(&(recs.len() as u32).to_le_bytes());
        let toc_len = recs.len() * 8;
        b[40..42].copy_from_slice(&0u16.to_le_bytes());
        b[42..44].copy_from_slice(&(toc_len as u16).to_le_bytes());
        let key_base = 56 + toc_len;
        let val_end = bs - 40;
        let mut k_cur = 0usize;
        let mut v_cur = 0usize;
        for (i, (k, v)) in recs.iter().enumerate() {
            v_cur += v.len();
            b[56 + i * 8..56 + i * 8 + 2].copy_from_slice(&(k_cur as u16).to_le_bytes());
            b[56 + i * 8 + 2..56 + i * 8 + 4].copy_from_slice(&(k.len() as u16).to_le_bytes());
            b[56 + i * 8 + 4..56 + i * 8 + 6].copy_from_slice(&(v_cur as u16).to_le_bytes());
            b[56 + i * 8 + 6..56 + i * 8 + 8].copy_from_slice(&(v.len() as u16).to_le_bytes());
            b[key_base + k_cur..key_base + k_cur + k.len()].copy_from_slice(k);
            b[val_end - v_cur..val_end - v_cur + v.len()].copy_from_slice(v);
            k_cur += k.len();
        }
        img
    }

    #[test]
    fn reads_apfs_through_zlib_udif_dmg_without_hdiutil() {
        let raw_apfs = build_synthetic_apfs_image();
        let sectors = (raw_apfs.len() / 512) as u64;

        // Compress into a UDIF zlib chunk
        let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
        enc.write_all(&raw_apfs).unwrap();
        let comp = enc.finish().unwrap();

        // Build mish table (204 header + 2*40 chunk entries)
        let mut mish = vec![0u8; 204 + 80];
        mish[0..4].copy_from_slice(b"mish");
        mish[8..16].copy_from_slice(&0u64.to_be_bytes());
        mish[16..24].copy_from_slice(&sectors.to_be_bytes());
        mish[200..204].copy_from_slice(&2u32.to_be_bytes());
        // Chunk 0: zlib
        mish[204..208].copy_from_slice(&0x8000_0005u32.to_be_bytes());
        mish[212..220].copy_from_slice(&0u64.to_be_bytes());
        mish[220..228].copy_from_slice(&sectors.to_be_bytes());
        mish[228..236].copy_from_slice(&0u64.to_be_bytes());
        mish[236..244].copy_from_slice(&(comp.len() as u64).to_be_bytes());
        // Chunk 1: terminator
        mish[244..248].copy_from_slice(&0xffff_ffffu32.to_be_bytes());

        let mut blkx_entry = plist::Dictionary::new();
        blkx_entry.insert("Name".into(), plist::Value::String("APFS".into()));
        blkx_entry.insert("Data".into(), plist::Value::Data(mish));
        let mut rfork = plist::Dictionary::new();
        rfork.insert("blkx".into(), plist::Value::Array(vec![plist::Value::Dictionary(blkx_entry)]));
        let mut root_plist = plist::Dictionary::new();
        root_plist.insert("resource-fork".into(), plist::Value::Dictionary(rfork));
        let mut xml = Vec::new();
        plist::Value::Dictionary(root_plist)
            .to_writer_xml(&mut xml)
            .unwrap();

        let mut dmg = Vec::new();
        dmg.extend_from_slice(&comp);
        let xml_off = dmg.len() as u64;
        dmg.extend_from_slice(&xml);
        let mut koly = [0u8; 512];
        koly[0..4].copy_from_slice(b"koly");
        koly[24..32].copy_from_slice(&0u64.to_be_bytes());
        koly[216..224].copy_from_slice(&xml_off.to_be_bytes());
        koly[224..232].copy_from_slice(&(xml.len() as u64).to_be_bytes());
        dmg.extend_from_slice(&koly);

        let dir = std::env::temp_dir().join(format!("hm-apfs-dmg-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let dmg_path = dir.join("test.dmg");
        std::fs::write(&dmg_path, &dmg).unwrap();

        let mut reader = ApfsReader::open(&dmg_path).unwrap();
        assert_eq!(reader.volumes().len(), 1);
        assert_eq!(reader.volumes()[0].name, "SystemOS");
        let bytes = reader.read_file(0, "hello.txt").unwrap().unwrap();
        assert_eq!(bytes, b"SYNTHETIC_APFS_OK");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn dual_source_blocks_mismatched_simulator_build_for_sfsymbols() {
        let dir = std::env::temp_dir().join(format!("hm-dual-src-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let sim = dir.join("sim");
        let out = dir.join("out");
        std::fs::create_dir_all(sim.join("System/Library/CoreServices")).unwrap();
        let mut sv = plist::Dictionary::new();
        sv.insert("ProductVersion".into(), plist::Value::String("27.0".into()));
        sv.insert("ProductBuildVersion".into(), plist::Value::String("24A434".into()));
        plist::Value::Dictionary(sv)
            .to_file_xml(sim.join("System/Library/CoreServices/SystemVersion.plist"))
            .unwrap();

        // Populate one common file and one build-locked file in Simulator
        let font = sim.join(COMMON_SYSTEM_RESOURCE_FILES[0]);
        std::fs::create_dir_all(font.parent().unwrap()).unwrap();
        std::fs::write(&font, b"FONT").unwrap();
        let sfs_rel = "System/Library/PrivateFrameworks/SFSymbols.framework/Info.plist";
        assert!(BUILD_LOCKED_RESOURCE_FILES.contains(&sfs_rel));
        let sfs = sim.join(sfs_rel);
        std::fs::create_dir_all(sfs.parent().unwrap()).unwrap();
        std::fs::write(&sfs, b"SFS_24A434").unwrap();

        // Target build is 24A437 (mismatch!) -> font allowed, SFSymbols rejected
        let rep = extract_sysroot_resources("24A437", None, None, Some(&sim), true, &out).unwrap();
        assert_eq!(rep.from_simulator, 1);
        assert!(out.join(COMMON_SYSTEM_RESOURCE_FILES[0]).is_file());
        assert!(!out.join(sfs_rel).is_file());
        assert!(rep.missing.contains(&sfs_rel.to_string()));

        // Target build matches 24A434 -> font, SFSymbols and the build-locked
        // SystemVersion.plist are all taken from the Simulator
        let out2 = dir.join("out2");
        let rep2 = extract_sysroot_resources("24A434", None, None, Some(&sim), true, &out2).unwrap();
        assert_eq!(rep2.from_simulator, 3);
        assert!(out2.join(sfs_rel).is_file());
        assert!(out2.join("System/Library/CoreServices/SystemVersion.plist").is_file());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
