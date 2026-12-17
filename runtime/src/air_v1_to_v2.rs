//! Upgrade LLVM Bitcode v1 AIR modules inside Apple Metal 1.x/2.x `MTLB`
//! containers (such as Flutter Impeller's prebuilt `Flutter.framework`
//! shaders) to LLVM Bitcode v2 (`STRTAB_BLOCK` + `MODULE_VERSION = 2`) so
//! `metal2vulkan` can compile them without modifying `external_refs/`.

use std::collections::HashMap;

const BLOCKINFO_BLOCK: u32 = 0;
const MODULE_BLOCK: u32 = 8;
const IDENTIFICATION_BLOCK: u32 = 13;
const VALUE_SYMTAB_BLOCK: u32 = 14;
const METADATA_BLOCK: u32 = 15;
const TYPE_BLOCK: u32 = 17;
const METADATA_KIND_BLOCK: u32 = 22;
const STRTAB_BLOCK: u32 = 23;

const TYPE_NUMENTRY: u32 = 1;
const TYPE_VOID: u32 = 2;
const TYPE_METADATA: u32 = 16;
const TYPE_STRUCT_NAME: u32 = 19;

const METADATA_STRING_OLD: u32 = 1;
const METADATA_VALUE: u32 = 2;
const METADATA_NODE: u32 = 3;
const METADATA_DISTINCT_NODE: u32 = 5;
const METADATA_KIND: u32 = 6;
const METADATA_OLD_NODE: u32 = 8;
const METADATA_STRINGS: u32 = 35;

const MODULE_VERSION: u32 = 1;
const MODULE_GLOBALVAR: u32 = 7;
const MODULE_FUNCTION: u32 = 8;
const MODULE_ALIAS_OLD: u32 = 9;
const MODULE_VSTOFFSET: u32 = 13;
const MODULE_ALIAS: u32 = 14;
const MODULE_IFUNC: u32 = 19;

const BLOCKINFO_SETBID: u32 = 1;
const VST_ENTRY: u32 = 1;
const VST_FNENTRY: u32 = 3;
const STRTAB_BLOB: u32 = 1;

const MAX_ABBREV_OPS: usize = 64;
const MAX_ABBREV_DEPTH: usize = 16;
const MAX_RECORD_OPS: usize = 65_536;
const MAX_BLOB_BYTES: usize = 32 * 1024 * 1024;

const CHAR6: &[u8; 64] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789._";

#[derive(Clone, Debug)]
enum AbbrevOp {
    Lit(u64),
    Fixed(u32),
    Vbr(u32),
    Array(Box<AbbrevOp>),
    Char6,
    Blob,
}

struct BitReader<'a> {
    data: &'a [u8],
    bit: usize,
}

impl<'a> BitReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, bit: 0 }
    }

    fn total_bits(&self) -> usize {
        self.data.len() * 8
    }

    #[inline]
    fn read(&mut self, width: u32) -> Option<u64> {
        if width == 0 {
            return Some(0);
        }
        if width > 64 || self.bit.checked_add(width as usize)? > self.total_bits() {
            return None;
        }
        let byte_off = self.bit >> 3;
        let bit_off = (self.bit & 7) as u32;
        let bytes_needed = ((bit_off + width + 7) >> 3) as usize;
        let mut raw = 0u128;
        for (idx, &byte) in self.data[byte_off..byte_off + bytes_needed].iter().enumerate() {
            raw |= u128::from(byte) << (idx * 8);
        }
        let mask = if width == 64 {
            u64::MAX
        } else {
            (1u64 << width) - 1
        };
        self.bit += width as usize;
        Some(((raw >> bit_off) as u64) & mask)
    }

    fn vbr(&mut self, width: u32) -> Option<u64> {
        if !(2..=32).contains(&width) {
            return None;
        }
        let mut out = 0u64;
        let mut shift = 0u32;
        let payload_bits = width - 1;
        let mask = (1u64 << payload_bits) - 1;
        loop {
            let chunk = self.read(width)?;
            if shift < 64 {
                out |= (chunk & mask).wrapping_shl(shift);
            }
            if (chunk & (1u64 << payload_bits)) == 0 {
                return Some(out);
            }
            shift = shift.checked_add(payload_bits)?;
            if shift > 70 {
                return None;
            }
        }
    }

    fn align32(&mut self) {
        let rem = self.bit & 31;
        if rem != 0 {
            self.bit += 32 - rem;
        }
    }

    fn read_abbrev_def(&mut self) -> Option<Vec<AbbrevOp>> {
        let count = self.vbr(5)? as usize;
        if count > MAX_ABBREV_OPS {
            return None;
        }
        let mut ops = Vec::with_capacity(count);
        let mut i = 0;
        while i < count {
            let op = self.read_one_abbrev_op(&mut i, count, 0)?;
            ops.push(op);
        }
        Some(ops)
    }

    fn read_one_abbrev_op(
        &mut self,
        i: &mut usize,
        count: usize,
        depth: usize,
    ) -> Option<AbbrevOp> {
        if depth >= MAX_ABBREV_DEPTH {
            return None;
        }
        *i += 1;
        let is_lit = self.read(1)?;
        if is_lit != 0 {
            return Some(AbbrevOp::Lit(self.vbr(8)?));
        }
        match self.read(3)? {
            1 => Some(AbbrevOp::Fixed(self.vbr(5)? as u32)),
            2 => Some(AbbrevOp::Vbr(self.vbr(5)? as u32)),
            3 => {
                if *i >= count {
                    return None;
                }
                let elem = self.read_one_abbrev_op(i, count, depth + 1)?;
                Some(AbbrevOp::Array(Box::new(elem)))
            }
            4 => Some(AbbrevOp::Char6),
            5 => Some(AbbrevOp::Blob),
            _ => None,
        }
    }

    fn read_abbrev_scalar(&mut self, op: &AbbrevOp) -> Option<u64> {
        match op {
            AbbrevOp::Lit(v) => Some(*v),
            AbbrevOp::Fixed(w) => self.read(*w),
            AbbrevOp::Vbr(w) => self.vbr(*w),
            AbbrevOp::Char6 => {
                let idx = self.read(6)? as usize;
                Some(u64::from(*CHAR6.get(idx)?))
            }
            _ => None,
        }
    }

    fn read_abbrev_record(&mut self, abbrev: &[AbbrevOp]) -> Option<(u32, Vec<u64>, Option<Vec<u8>>)> {
        let mut vals = Vec::new();
        let mut blob = None;
        for op in abbrev {
            match op {
                AbbrevOp::Array(elem) => {
                    let count = usize::try_from(self.vbr(6)?).ok()?;
                    let rem_bits = self.total_bits().saturating_sub(self.bit);
                    if count > MAX_RECORD_OPS || count > rem_bits {
                        return None;
                    }
                    vals.reserve(count);
                    for _ in 0..count {
                        vals.push(self.read_abbrev_scalar(elem)?);
                    }
                }
                AbbrevOp::Blob => {
                    let len = usize::try_from(self.vbr(6)?).ok()?;
                    if len > MAX_BLOB_BYTES {
                        return None;
                    }
                    self.align32();
                    let byte_start = self.bit / 8;
                    let byte_end = byte_start.checked_add(len)?;
                    blob = Some(self.data.get(byte_start..byte_end)?.to_vec());
                    self.bit = byte_end * 8;
                    self.align32();
                }
                other => vals.push(self.read_abbrev_scalar(other)?),
            }
        }
        let code = u32::try_from(*vals.first()?).ok()?;
        Some((code, vals[1..].to_vec(), blob))
    }
}

struct BitWriter {
    bytes: Vec<u8>,
    bit_buf: u64,
    bit_count: u32,
    bit_len: usize,
}

impl BitWriter {
    fn new() -> Self {
        Self {
            bytes: Vec::new(),
            bit_buf: 0,
            bit_count: 0,
            bit_len: 0,
        }
    }

    #[inline]
    fn write(&mut self, value: u64, width: u32) {
        if width == 0 {
            return;
        }
        let masked = if width >= 64 {
            value
        } else {
            value & ((1u64 << width) - 1)
        };
        if self.bit_count + width <= 64 {
            self.bit_buf |= masked << self.bit_count;
            self.bit_count += width;
        } else {
            let first = 64 - self.bit_count;
            self.bit_buf |= (masked & ((1u64 << first) - 1)) << self.bit_count;
            self.bytes.extend_from_slice(&self.bit_buf.to_le_bytes());
            self.bit_buf = masked >> first;
            self.bit_count = width - first;
        }
        while self.bit_count >= 8 {
            self.bytes.push(self.bit_buf as u8);
            self.bit_buf >>= 8;
            self.bit_count -= 8;
        }
        self.bit_len += width as usize;
    }

    fn vbr(&mut self, mut value: u64, width: u32) {
        let payload_bits = width - 1;
        let mask = (1u64 << payload_bits) - 1;
        let cont = 1u64 << payload_bits;
        loop {
            let chunk = value & mask;
            value >>= payload_bits;
            if value == 0 {
                self.write(chunk, width);
                break;
            }
            self.write(chunk | cont, width);
        }
    }

    fn align32(&mut self) {
        let rem = self.bit_len & 31;
        if rem != 0 {
            self.write(0, (32 - rem) as u32);
        }
    }

    fn enter_subblock(&mut self, parent_width: u32, block_id: u32, new_width: u32) -> usize {
        self.write(1, parent_width);
        self.vbr(u64::from(block_id), 8);
        self.vbr(u64::from(new_width), 4);
        self.align32();
        let len_word_byte_pos = self.bit_len / 8;
        self.write(0, 32); // placeholder block length in 32-bit words
        len_word_byte_pos
    }

    fn end_subblock(&mut self, block_width: u32, len_word_byte_pos: usize) {
        self.write(0, block_width);
        self.align32();
        let words = ((self.bit_len / 8) - (len_word_byte_pos + 4)) / 4;
        self.bytes[len_word_byte_pos..len_word_byte_pos + 4]
            .copy_from_slice(&(words as u32).to_le_bytes());
    }

    fn write_raw_subblock(&mut self, parent_width: u32, block_id: u32, new_width: u32, payload: &[u8]) {
        self.write(1, parent_width);
        self.vbr(u64::from(block_id), 8);
        self.vbr(u64::from(new_width), 4);
        self.align32();
        let words = (payload.len() / 4) as u32;
        self.write(u64::from(words), 32);
        self.bytes.extend_from_slice(payload);
        self.bit_len += payload.len() * 8;
    }

    fn write_unabbrev(&mut self, block_width: u32, code: u32, ops: &[u64]) {
        self.write(3, block_width);
        self.vbr(u64::from(code), 6);
        self.vbr(ops.len() as u64, 6);
        for &op in ops {
            self.vbr(op, 6);
        }
    }

    fn write_strtab_block(&mut self, parent_width: u32, strtab: &[u8]) {
        let w = 3u32;
        let len_pos = self.enter_subblock(parent_width, STRTAB_BLOCK, w);
        // DEFINE_ABBREV #4: [LIT(STRTAB_BLOB), BLOB]
        self.write(2, w);
        self.vbr(2, 5); // 2 operands
        self.write(1, 1); // literal
        self.vbr(u64::from(STRTAB_BLOB), 8);
        self.write(0, 1); // non-literal
        self.write(5, 3); // Blob encoding
        // Emit abbrev #4
        self.write(4, w);
        self.vbr(strtab.len() as u64, 6);
        self.align32();
        self.bytes.extend_from_slice(strtab);
        self.bit_len += strtab.len() * 8;
        self.align32();
        self.end_subblock(w, len_pos);
    }

    fn finish(mut self) -> Vec<u8> {
        self.align32();
        self.bytes
    }
}

enum ModuleItem<'a> {
    Record { code: u32, ops: Vec<u64> },
    RawSubBlock { id: u32, abbrev_width: u32, payload: &'a [u8] },
    OwnedSubBlock { id: u32, abbrev_width: u32, payload: Vec<u8> },
}

/// Scan `TYPE_BLOCK (17)` to find the type indices of `void` (`TYPE_VOID = 2`)
/// and `metadata` (`TYPE_METADATA = 16`), needed to upgrade legacy
/// `METADATA_OLD_NODE (8)` records.
fn scan_type_block(
    r: &mut BitReader<'_>,
    width: u32,
    end_bit: usize,
    global_abbrevs: &HashMap<u32, Vec<Vec<AbbrevOp>>>,
) -> Option<(Option<u64>, Option<u64>)> {
    let mut abbrevs: Vec<Vec<AbbrevOp>> = global_abbrevs
        .get(&TYPE_BLOCK)
        .cloned()
        .unwrap_or_default();
    let mut next_ty: u64 = 0;
    let mut void_ty: Option<u64> = None;
    let mut meta_ty: Option<u64> = None;

    while r.bit < end_bit {
        let code = r.read(width)?;
        let rc = match code {
            0 => {
                r.align32();
                break;
            }
            1 => return Some((void_ty, meta_ty)),
            2 => {
                abbrevs.push(r.read_abbrev_def()?);
                continue;
            }
            3 => {
                let rc = r.vbr(6)? as u32;
                let n = usize::try_from(r.vbr(6)?).ok()?;
                for _ in 0..n {
                    let _ = r.vbr(6)?;
                }
                rc
            }
            c if c >= 4 => {
                let ab = abbrevs.get((c - 4) as usize)?;
                let (rc, _, _) = r.read_abbrev_record(ab)?;
                rc
            }
            _ => return None,
        };
        if rc == TYPE_NUMENTRY || rc == TYPE_STRUCT_NAME {
            continue;
        }
        if rc == TYPE_VOID && void_ty.is_none() {
            void_ty = Some(next_ty);
        } else if rc == TYPE_METADATA && meta_ty.is_none() {
            meta_ty = Some(next_ty);
        }
        next_ty += 1;
    }
    Some((void_ty, meta_ty))
}

/// Upgrade a Bitcode v1 `METADATA_BLOCK` (block 15) in-place:
/// - Converts legacy `METADATA_STRING_OLD (1)` records into v2 `METADATA_STRINGS (35)`
///   (preserving exact sequential metadata IDs).
/// - Converts legacy `METADATA_OLD_NODE (8)` `[ty, val, ...]` records into v2
///   `METADATA_NODE (3)` records in the same metadata ID slot, appending any
///   non-metadata `(ty, val)` operands at the end of the block as `METADATA_VALUE (2)`
///   records so all existing metadata IDs remain unchanged.
/// - Moves any legacy inline `METADATA_KIND (6)` records into a separate
///   `METADATA_KIND_BLOCK (22)`.
/// Returns `Some(None)` if the block contains no legacy records and can be copied verbatim.
fn upgrade_metadata_block(
    r: &mut BitReader<'_>,
    width: u32,
    end_bit: usize,
    global_abbrevs: &HashMap<u32, Vec<Vec<AbbrevOp>>>,
    void_ty: Option<u64>,
    meta_ty: Option<u64>,
) -> Option<Option<(u32, Vec<u8>, Option<Vec<u8>>)>> {
    let mut abbrevs: Vec<Vec<AbbrevOp>> = global_abbrevs
        .get(&METADATA_BLOCK)
        .cloned()
        .unwrap_or_default();
    let global_count = abbrevs.len();
    let mut records: Vec<(u32, Vec<u64>, Option<Vec<u8>>)> = Vec::new();
    let mut needs_upgrade = false;
    let mut orig_md_count: u64 = 0;

    while r.bit < end_bit {
        let code = r.read(width)?;
        let (rc, ops, blob) = match code {
            0 => {
                r.align32();
                break;
            }
            1 => {
                // Nested subblock inside METADATA_BLOCK (unexpected); bail to verbatim.
                return Some(None);
            }
            2 => {
                abbrevs.push(r.read_abbrev_def()?);
                continue;
            }
            3 => {
                let rc = r.vbr(6)? as u32;
                let n = usize::try_from(r.vbr(6)?).ok()?;
                let rem_bits = end_bit.saturating_sub(r.bit);
                if n > MAX_RECORD_OPS || n.saturating_mul(6) > rem_bits {
                    return None;
                }
                let mut ops = Vec::with_capacity(n);
                for _ in 0..n {
                    ops.push(r.vbr(6)?);
                }
                (rc, ops, None)
            }
            c if c >= 4 => {
                let ab = abbrevs.get((c - 4) as usize)?;
                r.read_abbrev_record(ab)?
            }
            _ => return None,
        };
        if rc == METADATA_STRING_OLD || rc == METADATA_KIND || rc == METADATA_OLD_NODE {
            needs_upgrade = true;
        }
        match rc {
            METADATA_STRING_OLD
            | METADATA_VALUE
            | METADATA_NODE
            | METADATA_DISTINCT_NODE
            | METADATA_OLD_NODE
            | 12..=34 => {
                orig_md_count += 1;
            }
            METADATA_STRINGS => {
                if let Some(&cnt) = ops.first() {
                    orig_md_count = orig_md_count.saturating_add(cnt);
                }
            }
            _ => {}
        }
        records.push((rc, ops, blob));
    }

    if !needs_upgrade {
        return Some(None);
    }

    let abbrev_id = 4u32.checked_add(global_count as u32)?;
    let out_w = (32 - abbrev_id.leading_zeros()).max(3);
    let mut w = BitWriter::new();
    // Define local abbrev #abbrev_id: [LIT(METADATA_STRINGS), VBR(6), VBR(6), Blob]
    w.write(2, out_w);
    w.vbr(4, 5);
    w.write(1, 1);
    w.vbr(u64::from(METADATA_STRINGS), 8);
    w.write(0, 1);
    w.write(2, 3);
    w.vbr(6, 5);
    w.write(0, 1);
    w.write(2, 3);
    w.vbr(6, 5);
    w.write(0, 1);
    w.write(5, 3);

    let mut kind_records: Vec<Vec<u64>> = Vec::new();
    let mut appended_values: Vec<(u64, u64)> = Vec::new();
    for (rc, ops, blob) in records {
        if rc == METADATA_STRING_OLD {
            let bytes: Vec<u8> = match blob {
                Some(b) => b,
                None => ops.iter().map(|&v| v as u8).collect(),
            };
            let mut lb = BitWriter::new();
            lb.vbr(bytes.len() as u64, 6);
            if lb.bit_count > 0 {
                lb.bytes.push(lb.bit_buf as u8);
            }
            let len_bytes = lb.bytes;
            let offset = len_bytes.len() as u64;
            let blob_len = (len_bytes.len() + bytes.len()) as u64;
            w.write(u64::from(abbrev_id), out_w);
            w.vbr(1, 6);
            w.vbr(offset, 6);
            w.vbr(blob_len, 6);
            w.align32();
            w.bytes.extend_from_slice(&len_bytes);
            w.bytes.extend_from_slice(&bytes);
            w.bit_len += (len_bytes.len() + bytes.len()) * 8;
            w.align32();
        } else if rc == METADATA_OLD_NODE {
            let mut node_ops = Vec::with_capacity(ops.len() / 2);
            let mut i = 0;
            while i + 1 < ops.len() {
                let ty = ops[i];
                let val = ops[i + 1];
                i += 2;
                if Some(ty) == void_ty {
                    node_ops.push(0);
                } else if Some(ty) == meta_ty {
                    node_ops.push(val.saturating_add(1));
                } else {
                    let new_id = orig_md_count + appended_values.len() as u64;
                    appended_values.push((ty, val));
                    node_ops.push(new_id.saturating_add(1));
                }
            }
            w.write_unabbrev(out_w, METADATA_NODE, &node_ops);
        } else if rc == METADATA_KIND {
            kind_records.push(ops);
        } else if rc == METADATA_STRINGS {
            if let (Some(b), true) = (blob, ops.len() >= 2) {
                w.write(u64::from(abbrev_id), out_w);
                w.vbr(ops[0], 6);
                w.vbr(ops[1], 6);
                w.vbr(b.len() as u64, 6);
                w.align32();
                w.bytes.extend_from_slice(&b);
                w.bit_len += b.len() * 8;
                w.align32();
            } else {
                w.write_unabbrev(out_w, rc, &ops);
            }
        } else {
            w.write_unabbrev(out_w, rc, &ops);
        }
    }
    for (ty, val) in appended_values {
        w.write_unabbrev(out_w, METADATA_VALUE, &[ty, val]);
    }
    w.write(0, out_w);
    w.align32();
    let meta_payload = w.bytes;

    let kind_payload = if kind_records.is_empty() {
        None
    } else {
        let mut kw = BitWriter::new();
        for kops in kind_records {
            kw.write_unabbrev(3, METADATA_KIND, &kops);
        }
        kw.write(0, 3);
        kw.align32();
        Some(kw.bytes)
    };

    Some(Some((out_w, meta_payload, kind_payload)))
}

fn parse_blockinfo(
    r: &mut BitReader<'_>,
    width: u32,
    end_bit: usize,
    global_abbrevs: &mut HashMap<u32, Vec<Vec<AbbrevOp>>>,
) -> Option<()> {
    let mut cur_bid: Option<u32> = None;
    while r.bit < end_bit {
        let code = r.read(width)?;
        match code {
            0 => {
                r.align32();
                return Some(());
            }
            2 => {
                let def = r.read_abbrev_def()?;
                if let Some(bid) = cur_bid {
                    global_abbrevs.entry(bid).or_default().push(def);
                }
            }
            3 => {
                let rc = r.vbr(6)? as u32;
                let n = usize::try_from(r.vbr(6)?).ok()?;
                let rem_bits = end_bit.saturating_sub(r.bit);
                if n > MAX_RECORD_OPS || n.saturating_mul(6) > rem_bits {
                    return None;
                }
                let mut ops = Vec::with_capacity(n);
                for _ in 0..n {
                    ops.push(r.vbr(6)?);
                }
                if rc == BLOCKINFO_SETBID {
                    cur_bid = Some(*ops.first()? as u32);
                }
            }
            _ => return None,
        }
    }
    Some(())
}

fn parse_value_symtab(
    r: &mut BitReader<'_>,
    width: u32,
    end_bit: usize,
    global_abbrevs: &HashMap<u32, Vec<Vec<AbbrevOp>>>,
    names: &mut HashMap<u64, Vec<u8>>,
) -> Option<()> {
    let mut abbrevs: Vec<Vec<AbbrevOp>> = global_abbrevs
        .get(&VALUE_SYMTAB_BLOCK)
        .cloned()
        .unwrap_or_default();
    while r.bit < end_bit {
        let code = r.read(width)?;
        match code {
            0 => {
                r.align32();
                return Some(());
            }
            2 => {
                abbrevs.push(r.read_abbrev_def()?);
            }
            3 => {
                let rc = r.vbr(6)? as u32;
                let n = usize::try_from(r.vbr(6)?).ok()?;
                let rem_bits = end_bit.saturating_sub(r.bit);
                if n > MAX_RECORD_OPS || n.saturating_mul(6) > rem_bits {
                    return None;
                }
                let mut ops = Vec::with_capacity(n);
                for _ in 0..n {
                    ops.push(r.vbr(6)?);
                }
                record_vst(rc, &ops, names);
            }
            c if c >= 4 => {
                let ab = abbrevs.get((c - 4) as usize)?;
                let (rc, ops, _) = r.read_abbrev_record(ab)?;
                record_vst(rc, &ops, names);
            }
            _ => return None,
        }
    }
    Some(())
}

fn record_vst(rc: u32, ops: &[u64], names: &mut HashMap<u64, Vec<u8>>) {
    match rc {
        VST_ENTRY if !ops.is_empty() => {
            let vid = ops[0];
            let name: Vec<u8> = ops[1..].iter().map(|&v| v as u8).collect();
            names.insert(vid, name);
        }
        VST_FNENTRY if ops.len() >= 2 => {
            let vid = ops[0];
            let name: Vec<u8> = ops[2..].iter().map(|&v| v as u8).collect();
            names.insert(vid, name);
        }
        _ => {}
    }
}

/// Upgrade a raw `BC\xc0\xde` LLVM Bitcode v1 module to v2 (`STRTAB_BLOCK`).
/// Returns `None` if the module is already v2 or not a recognized v1 bitcode stream.
pub(crate) fn upgrade_bitcode_module_v1_to_v2(raw: &[u8]) -> Option<Vec<u8>> {
    if raw.len() < 8 || &raw[0..4] != b"BC\xc0\xde" {
        return None;
    }
    let mut r = BitReader::new(raw);
    r.bit = 32; // skip magic

    let mut top_ident: Option<(u32, &[u8])> = None;
    let mut module_items: Vec<ModuleItem<'_>> = Vec::new();
    let mut names: HashMap<u64, Vec<u8>> = HashMap::new();
    let mut is_v1 = false;
    let mut saw_module = false;

    while r.bit + 2 <= r.total_bits() {
        let code = r.read(2)?;
        if code == 0 {
            r.align32();
            break;
        }
        if code != 1 {
            return None;
        }
        let bid = r.vbr(8)? as u32;
        let new_w = r.vbr(4)? as u32;
        r.align32();
        let words = r.read(32)? as usize;
        let payload_start = r.bit / 8;
        let payload_end = payload_start.checked_add(words.checked_mul(4)?)?;
        let payload = raw.get(payload_start..payload_end)?;
        let end_bit = payload_end * 8;

        match bid {
            IDENTIFICATION_BLOCK => {
                top_ident = Some((new_w, payload));
                r.bit = end_bit;
            }
            MODULE_BLOCK => {
                saw_module = true;
                let mut global_abbrevs: HashMap<u32, Vec<Vec<AbbrevOp>>> = HashMap::new();
                let mut mod_abbrevs: Vec<Vec<AbbrevOp>> = Vec::new();
                let mut void_ty: Option<u64> = None;
                let mut meta_ty: Option<u64> = None;
                while r.bit < end_bit {
                    let mcode = r.read(new_w)?;
                    match mcode {
                        0 => {
                            r.align32();
                            break;
                        }
                        1 => {
                            let sbid = r.vbr(8)? as u32;
                            let sw = r.vbr(4)? as u32;
                            r.align32();
                            let swords = r.read(32)? as usize;
                            let sstart = r.bit / 8;
                            let send = sstart.checked_add(swords.checked_mul(4)?)?;
                            let spayload = raw.get(sstart..send)?;
                            let send_bit = send * 8;
                            if sbid == BLOCKINFO_BLOCK {
                                let saved = r.bit;
                                parse_blockinfo(&mut r, sw, send_bit, &mut global_abbrevs)?;
                                if let Some(ma) = global_abbrevs.get(&MODULE_BLOCK) {
                                    // Prepend any BLOCKINFO-defined module abbrevs if defined before local ones
                                    if mod_abbrevs.is_empty() {
                                        mod_abbrevs = ma.clone();
                                    }
                                }
                                let _ = saved;
                                module_items.push(ModuleItem::RawSubBlock {
                                    id: sbid,
                                    abbrev_width: sw,
                                    payload: spayload,
                                });
                            } else if sbid == VALUE_SYMTAB_BLOCK {
                                parse_value_symtab(
                                    &mut r,
                                    sw,
                                    send_bit,
                                    &global_abbrevs,
                                    &mut names,
                                )?;
                            } else if sbid == TYPE_BLOCK {
                                let (vt, mt) = scan_type_block(&mut r, sw, send_bit, &global_abbrevs)?;
                                if void_ty.is_none() {
                                    void_ty = vt;
                                }
                                if meta_ty.is_none() {
                                    meta_ty = mt;
                                }
                                module_items.push(ModuleItem::RawSubBlock {
                                    id: sbid,
                                    abbrev_width: sw,
                                    payload: spayload,
                                });
                            } else if sbid == METADATA_BLOCK {
                                if let Some((out_w, meta_payload, kind_payload)) =
                                    upgrade_metadata_block(
                                        &mut r,
                                        sw,
                                        send_bit,
                                        &global_abbrevs,
                                        void_ty,
                                        meta_ty,
                                    )?
                                {
                                    module_items.push(ModuleItem::OwnedSubBlock {
                                        id: METADATA_BLOCK,
                                        abbrev_width: out_w,
                                        payload: meta_payload,
                                    });
                                    if let Some(kp) = kind_payload {
                                        module_items.push(ModuleItem::OwnedSubBlock {
                                            id: METADATA_KIND_BLOCK,
                                            abbrev_width: 3,
                                            payload: kp,
                                        });
                                    }
                                } else {
                                    module_items.push(ModuleItem::RawSubBlock {
                                        id: sbid,
                                        abbrev_width: sw,
                                        payload: spayload,
                                    });
                                }
                            } else {
                                module_items.push(ModuleItem::RawSubBlock {
                                    id: sbid,
                                    abbrev_width: sw,
                                    payload: spayload,
                                });
                            }
                            r.bit = send_bit;
                        }
                        2 => {
                            mod_abbrevs.push(r.read_abbrev_def()?);
                        }
                        3 => {
                            let rc = r.vbr(6)? as u32;
                            let n = usize::try_from(r.vbr(6)?).ok()?;
                            let rem_bits = end_bit.saturating_sub(r.bit);
                            if n > MAX_RECORD_OPS || n.saturating_mul(6) > rem_bits {
                                return None;
                            }
                            let mut ops = Vec::with_capacity(n);
                            for _ in 0..n {
                                ops.push(r.vbr(6)?);
                            }
                            if rc == MODULE_VERSION {
                                if ops.first().copied() != Some(1) {
                                    return None;
                                }
                                is_v1 = true;
                            }
                            module_items.push(ModuleItem::Record { code: rc, ops });
                        }
                        c if c >= 4 => {
                            let ab = mod_abbrevs.get((c - 4) as usize)?;
                            let (rc, ops, _) = r.read_abbrev_record(ab)?;
                            if rc == MODULE_VERSION {
                                if ops.first().copied() != Some(1) {
                                    return None;
                                }
                                is_v1 = true;
                            }
                            module_items.push(ModuleItem::Record { code: rc, ops });
                        }
                        _ => return None,
                    }
                }
                r.bit = end_bit;
            }
            _ => {
                r.bit = end_bit;
            }
        }
    }

    if !saw_module || !is_v1 {
        return None;
    }

    // Build STRTAB and rewrite MODULE_BLOCK with v2 header & strtab (offset, size) prefixes.
    let mut w = BitWriter::new();
    w.bytes.extend_from_slice(b"BC\xc0\xde");
    w.bit_len = 32;

    if let Some((iw, ipayload)) = top_ident {
        w.write_raw_subblock(2, IDENTIFICATION_BLOCK, iw, ipayload);
    }

    let mut strtab: Vec<u8> = Vec::new();
    let mut next_vid: u64 = 0;

    let mod_w = 3u32;
    let mod_len_pos = w.enter_subblock(2, MODULE_BLOCK, mod_w);
    w.write_unabbrev(mod_w, MODULE_VERSION, &[2]);

    for item in module_items {
        match item {
            ModuleItem::RawSubBlock {
                id,
                abbrev_width,
                payload,
            } => {
                w.write_raw_subblock(mod_w, id, abbrev_width, payload);
            }
            ModuleItem::OwnedSubBlock {
                id,
                abbrev_width,
                payload,
            } => {
                w.write_raw_subblock(mod_w, id, abbrev_width, &payload);
            }
            ModuleItem::Record { code, ops } => match code {
                MODULE_VERSION | MODULE_VSTOFFSET => {}
                MODULE_GLOBALVAR | MODULE_FUNCTION | MODULE_ALIAS_OLD | MODULE_ALIAS
                | MODULE_IFUNC => {
                    let name = names.get(&next_vid).map(|v| v.as_slice()).unwrap_or(&[]);
                    let off = strtab.len() as u64;
                    let len = name.len() as u64;
                    strtab.extend_from_slice(name);
                    next_vid += 1;
                    let mut new_ops = Vec::with_capacity(ops.len() + 2);
                    new_ops.push(off);
                    new_ops.push(len);
                    new_ops.extend_from_slice(&ops);
                    w.write_unabbrev(mod_w, code, &new_ops);
                }
                other => {
                    w.write_unabbrev(mod_w, other, &ops);
                }
            },
        }
    }

    w.end_subblock(mod_w, mod_len_pos);
    w.write_strtab_block(2, &strtab);
    Some(w.finish())
}

pub(crate) fn sha256(data: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
        0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
        0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
        0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
        0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
        0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
        0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a,
        0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
    ];
    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut msg = Vec::with_capacity((data.len() + 9).div_ceil(64) * 64);
    msg.extend_from_slice(data);
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in msg.as_chunks::<64>().0 {
        let mut w = [0u32; 64];
        for (i, word) in chunk.as_chunks::<4>().0.iter().enumerate() {
            w[i] = u32::from_be_bytes(*word);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = hh.wrapping_add(s1).wrapping_add(ch).wrapping_add(K[i]).wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        for (slot, delta) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
            *slot = slot.wrapping_add(delta);
        }
    }
    let mut out = [0u8; 32];
    for (i, word) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

/// Upgrade all LLVM Bitcode v1 shader modules inside a normalized `MTLB`
/// container (which already has `ENDT`) to Bitcode v2, rewriting `OFFT`
/// bitcode offsets, `MDSZ` sizes, and the `MTLB` header sizes.
/// Returns `None` if no modules needed upgrading.
pub(crate) fn upgrade_mtlb_bitcode_v1_to_v2(mtlb: &[u8]) -> Option<Vec<u8>> {
    if mtlb.len() < 88 || &mtlb[0..4] != b"MTLB" {
        return None;
    }
    let ver_major = u16::from_le_bytes([mtlb[6], mtlb[7]]);
    let ver_minor = u16::from_le_bytes([mtlb[8], mtlb[9]]);
    // LLVM Bitcode v1 (without STRTAB_BLOCK) only appears in legacy Metal 1.x /
    // early 2.x metallibs (e.g. Flutter Impeller). Metal 2.4+ (including all
    // iOS 27 Metal 2.9 system metallibs) already uses Bitcode v2.
    if ver_major > 2 || (ver_major == 2 && ver_minor >= 4) {
        return None;
    }
    let read_u64 = |off: usize| -> u64 {
        u64::from_le_bytes(mtlb[off..off + 8].try_into().unwrap())
    };
    let fl_off = usize::try_from(read_u64(24)).ok()?;
    let fl_sz = usize::try_from(read_u64(32)).ok()?;
    let bc_off = usize::try_from(read_u64(72)).ok()?;
    let bc_sz = usize::try_from(read_u64(80)).ok()?;
    if fl_off + 4 + fl_sz > mtlb.len() || bc_off + bc_sz > mtlb.len() {
        return None;
    }
    let bc_section = &mtlb[bc_off..bc_off + bc_sz];

    // Parse all function entries in function_list to find (entry_offt_pos, entry_mdsz_pos, entry_hash_pos, old_bc_off, old_mdsz).
    let fn_count = u32::from_le_bytes(mtlb[fl_off..fl_off + 4].try_into().unwrap()) as usize;
    let mut pos = fl_off + 4;
    type PatchEntry = (usize, Option<usize>, Option<usize>, usize, usize);
    let mut patches: Vec<PatchEntry> = Vec::with_capacity(fn_count);
    let mut unique_slices: Vec<(usize, usize)> = Vec::new();
    let mut seen_offsets: HashMap<usize, usize> = HashMap::new();

    for _ in 0..fn_count {
        if pos + 4 > mtlb.len() {
            return None;
        }
        let ent_sz = u32::from_le_bytes(mtlb[pos..pos + 4].try_into().unwrap()) as usize;
        let end = pos.checked_add(ent_sz)?;
        if end > mtlb.len() {
            return None;
        }
        let mut p = pos + 4;
        let mut offt_bc_pos = None;
        let mut mdsz_pos = None;
        let mut hash_pos = None;
        let mut old_bc_off = 0usize;
        let mut old_mdsz = 0usize;
        while p + 4 <= end {
            let tag = &mtlb[p..p + 4];
            p += 4;
            if tag == b"ENDT" {
                break;
            }
            if p + 2 > end {
                return None;
            }
            let tsz = u16::from_le_bytes(mtlb[p..p + 2].try_into().unwrap()) as usize;
            p += 2;
            if p + tsz > end {
                return None;
            }
            if tag == b"OFFT" && tsz == 24 {
                offt_bc_pos = Some(p + 16);
                old_bc_off =
                    usize::try_from(u64::from_le_bytes(mtlb[p + 16..p + 24].try_into().unwrap()))
                        .ok()?;
            } else if tag == b"MDSZ" && tsz == 8 {
                mdsz_pos = Some(p);
                old_mdsz =
                    usize::try_from(u64::from_le_bytes(mtlb[p..p + 8].try_into().unwrap())).ok()?;
            } else if tag == b"HASH" && tsz == 32 {
                hash_pos = Some(p);
            }
            p += tsz;
        }
        let offt_pos = offt_bc_pos?;
        patches.push((offt_pos, mdsz_pos, hash_pos, old_bc_off, old_mdsz));
        if let std::collections::hash_map::Entry::Vacant(e) = seen_offsets.entry(old_bc_off) {
            e.insert(unique_slices.len());
            unique_slices.push((old_bc_off, old_mdsz));
        }
        pos = end;
    }

    // Rebuild bitcode section, upgrading each unique LLVM bitcode wrapper module.
    unique_slices.sort_by_key(|&(off, _)| off);
    let mut new_bc = Vec::with_capacity(bc_section.len() + unique_slices.len() * 256);
    let mut remap: HashMap<usize, (u64, u64, [u8; 32])> = HashMap::new();
    let mut upgraded_any = false;

    for (old_off, old_sz) in unique_slices {
        let slice_end = if old_sz > 0 {
            old_off.checked_add(old_sz)?
        } else {
            return None;
        };
        let slice = bc_section.get(old_off..slice_end)?;
        let new_off = new_bc.len() as u64;
        if slice.len() >= 20 && &slice[0..4] == b"\xde\xc0\x17\x0b" {
            let wrap_off = u32::from_le_bytes(slice[8..12].try_into().unwrap()) as usize;
            let wrap_sz = u32::from_le_bytes(slice[12..16].try_into().unwrap()) as usize;
            if wrap_off >= 20 && wrap_off + wrap_sz <= slice.len() {
                let inner = &slice[wrap_off..wrap_off + wrap_sz];
                if let Some(v2_inner) = upgrade_bitcode_module_v1_to_v2(inner) {
                    upgraded_any = true;
                    let mut hdr = slice[..wrap_off].to_vec();
                    hdr[12..16].copy_from_slice(&(v2_inner.len() as u32).to_le_bytes());
                    let start_idx = new_bc.len();
                    new_bc.extend_from_slice(&hdr);
                    new_bc.extend_from_slice(&v2_inner);
                    let digest = sha256(&new_bc[start_idx..]);
                    let new_sz = (hdr.len() + v2_inner.len()) as u64;
                    remap.insert(old_off, (new_off, new_sz, digest));
                    continue;
                }
            }
        }
        let digest = sha256(slice);
        new_bc.extend_from_slice(slice);
        remap.insert(old_off, (new_off, slice.len() as u64, digest));
    }

    if !upgraded_any {
        return None;
    }

    // Assemble upgraded MTLB (assuming bitcode is the final section, which is standard in Apple MTLB).
    if bc_off + bc_sz != mtlb.len() {
        return None;
    }
    let mut out = Vec::with_capacity(bc_off + new_bc.len());
    out.extend_from_slice(&mtlb[..bc_off]);
    out.extend_from_slice(&new_bc);

    // Patch OFFT bitcode offsets, MDSZ sizes, and SHA-256 HASH digests in function_list.
    for (offt_pos, mdsz_pos, hash_pos, old_off, _) in patches {
        let &(new_off, new_sz, digest) = remap.get(&old_off)?;
        out[offt_pos..offt_pos + 8].copy_from_slice(&new_off.to_le_bytes());
        if let Some(mp) = mdsz_pos {
            out[mp..mp + 8].copy_from_slice(&new_sz.to_le_bytes());
        }
        if let Some(hp) = hash_pos {
            out[hp..hp + 32].copy_from_slice(&digest);
        }
    }

    // Patch MTLB header file_size (+16) and bitcode_size (+80).
    let new_file_size = out.len() as u64;
    let new_bc_size = new_bc.len() as u64;
    out[16..24].copy_from_slice(&new_file_size.to_le_bytes());
    out[80..88].copy_from_slice(&new_bc_size.to_le_bytes());
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skips_metal_2_4_and_newer_metallibs_immediately() {
        let mut hdr = vec![0u8; 88];
        hdr[0..4].copy_from_slice(b"MTLB");
        hdr[4..6].copy_from_slice(&1u16.to_le_bytes()); // platform
        hdr[6..8].copy_from_slice(&2u16.to_le_bytes()); // major = 2
        hdr[8..10].copy_from_slice(&9u16.to_le_bytes()); // minor = 9 (iOS 27)
        assert!(upgrade_mtlb_bitcode_v1_to_v2(&hdr).is_none());
    }

    #[test]
    fn rejects_malformed_oversized_abbrev_and_record_counts_without_panic() {
        // Malformed V1 header with truncated/corrupt abbrev count & oversized VBR
        let mut w = BitWriter::new();
        w.bytes.extend_from_slice(b"BC\xc0\xde");
        w.bit_len = 32;
        let mod_pos = w.enter_subblock(2, MODULE_BLOCK, 3);
        w.write(2, 3); // DEFINE_ABBREV
        w.vbr(100, 5); // exceeds MAX_ABBREV_OPS (64)
        w.end_subblock(3, mod_pos);
        let bytes = w.finish();
        assert!(upgrade_bitcode_module_v1_to_v2(&bytes).is_none());

        // Malformed deeply nested array abbrev
        let mut w2 = BitWriter::new();
        w2.bytes.extend_from_slice(b"BC\xc0\xde");
        w2.bit_len = 32;
        let mod_pos2 = w2.enter_subblock(2, MODULE_BLOCK, 3);
        w2.write(2, 3); // DEFINE_ABBREV
        w2.vbr(30, 5);
        for _ in 0..20 {
            w2.write(0, 1); // non-lit
            w2.write(3, 3); // Array
        }
        w2.end_subblock(3, mod_pos2);
        let bytes2 = w2.finish();
        assert!(upgrade_bitcode_module_v1_to_v2(&bytes2).is_none());
    }

    #[test]
    fn upgrade_and_compile_external_metallib_if_provided() {
        let Ok(path) = std::env::var("HM_TEST_METALLIB") else {
            return;
        };
        let raw = std::fs::read(&path).expect("read metallib");
        let with_endt = crate::metal_objc::normalize_mtlb_extended_header(&raw).unwrap_or(raw);
        let upgraded = upgrade_mtlb_bitcode_v1_to_v2(&with_endt)
            .expect("expected bitcode v1->v2 upgrade");
        let lib = metal2vulkan::library::Library::parse(&upgraded)
            .expect("parse upgraded metallib");
        let desc = metal2vulkan::device::DeviceDescription::new(
            metal2vulkan::vk::ApiVersion::V1_3,
        );
        let dev = metal2vulkan::device::Device::new(
            desc,
            metal2vulkan::device::DevicePolicy::UNTRUSTED,
        )
        .expect("create compile device");
        let mut ok = 0usize;
        let mut errs = Vec::new();
        for info in lib.functions() {
            let func = lib.function(info.name).expect("lookup function");
            let mut fdesc = metal2vulkan::pipeline::FunctionDescriptor::new(func);
            fdesc.constants = metal2vulkan::library::FunctionConstantValues::defaults();
            match dev.compile_function(
                &fdesc,
                &metal2vulkan::pipeline::LoweringInputs::default(),
                &metal2vulkan::Budget::default(),
            ) {
                Ok(_) => ok += 1,
                Err(e) => errs.push((info.name.to_string(), e.to_string())),
            }
        }
        eprintln!(
            "COMPILED {path}: {ok} succeeded, {} failed",
            errs.len()
        );
        for (name, e) in errs.iter().take(10) {
            eprintln!("  FAIL {name}: {e}");
        }
        assert!(ok > 0, "expected shaders to compile");
    }
}
