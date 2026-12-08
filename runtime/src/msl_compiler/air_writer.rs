//! Pure-Rust LLVM Bitcode v2 (AIR v28) writer for runtime MSL compilation.
//!
//! Emits standard LLVM Bitcode v2 streams (`BC 0xC0DE` + `IDENTIFICATION_BLOCK` +
//! `MODULE_BLOCK` + `STRTAB_BLOCK`) using opaque pointers (`ptr addrspace(n)`) and
//! Apple AIR metadata (`!air.vertex`, `!air.fragment`, `!air.buffer`, `!air.texture`,
//! `!air.sampler`, `!air.vertex_input`, `!air.vertex_output`, `!air.fragment_input`,
//! `!air.render_target`, `!air.position`). Output is fed directly into
//! `metal2vulkan::library::Library::from_air`.

use std::collections::HashMap;

// ---- Bitstream constants ----
const END_BLOCK: u64 = 0;
const ENTER_SUBBLOCK: u64 = 1;
const DEFINE_ABBREV: u64 = 2;
const UNABBREV_RECORD: u64 = 3;

// ---- Block IDs ----
const MODULE_BLOCK: u32 = 8;
const CONSTANTS_BLOCK: u32 = 11;
const FUNCTION_BLOCK: u32 = 12;
const IDENTIFICATION_BLOCK: u32 = 13;
const METADATA_BLOCK: u32 = 15;
const TYPE_BLOCK: u32 = 17;
const STRTAB_BLOCK: u32 = 23;

// ---- Record codes ----
const IDENTIFICATION_STRING: u32 = 1;
const IDENTIFICATION_EPOCH: u32 = 2;

const MODULE_VERSION: u32 = 1;
const MODULE_TRIPLE: u32 = 2;
const MODULE_DATALAYOUT: u32 = 3;
const MODULE_FUNCTION: u32 = 8;

const TYPE_NUMENTRY: u32 = 1;
const TYPE_VOID: u32 = 2;
const TYPE_FLOAT: u32 = 3;
const TYPE_INTEGER: u32 = 7;
const TYPE_HALF: u32 = 10;
const TYPE_ARRAY: u32 = 11;
const TYPE_VECTOR: u32 = 12;
const TYPE_STRUCT_ANON: u32 = 18;
const TYPE_FUNCTION: u32 = 21;
const TYPE_OPAQUE_POINTER: u32 = 25;

const CST_SETTYPE: u32 = 1;
const CST_NULL: u32 = 2;
const CST_UNDEF: u32 = 3;
const CST_INTEGER: u32 = 4;
const CST_FLOAT: u32 = 6;
const CST_AGGREGATE: u32 = 7;
const CST_POISON: u32 = 26;

const METADATA_VALUE: u32 = 2;
const METADATA_NODE: u32 = 3;
const METADATA_NAME: u32 = 4;
const METADATA_NAMED_NODE: u32 = 10;
const METADATA_STRINGS: u32 = 35;

const FUNC_DECLAREBLOCKS: u32 = 1;
const FUNC_BINOP: u32 = 2;
const FUNC_CAST: u32 = 3;
const FUNC_EXTRACTELT: u32 = 6;
const FUNC_INSERTELT: u32 = 7;
const FUNC_SHUFFLEVEC: u32 = 8;
const FUNC_RET: u32 = 10;
const FUNC_BR: u32 = 11;
const FUNC_ALLOCA: u32 = 19;
const FUNC_LOAD: u32 = 20;
const FUNC_EXTRACTVAL: u32 = 26;
const FUNC_INSERTVAL: u32 = 27;
const FUNC_CMP2: u32 = 28;
const FUNC_VSELECT: u32 = 29;
const FUNC_CALL: u32 = 34;
const FUNC_GEP: u32 = 43;
const FUNC_STORE: u32 = 44;
const FUNC_UNOP: u32 = 56;

const STRTAB_BLOB: u32 = 1;

const CALL_EXPLICIT_TYPE: u64 = 1 << 15;
const ALLOCA_EXPLICIT_TYPE: u64 = 1 << 6;

const AIR_DATALAYOUT: &str = "e-p:64:64:64-i1:8:8-i8:8:8-i16:16:16-i32:32:32-i64:64:64-f32:32:32-f64:64:64-v16:16:16-v24:32:32-v32:32:32-v48:64:64-v64:64:64-v96:128:128-v128:128:128-v192:256:256-v256:256:256-v512:512:512-v1024:1024:1024-n8:16:32";
const AIR_TRIPLE: &str = "air64_v28-apple-macosx26.0.0";

// ---- Low-level Bitstream Writer ----

struct BitWriter {
    bytes: Vec<u8>,
    bit_pos: usize,
    abbrev_widths: Vec<u32>,
    block_len_patches: Vec<usize>,
}

impl BitWriter {
    fn new() -> Self {
        let mut w = Self {
            bytes: Vec::with_capacity(4096),
            bit_pos: 0,
            abbrev_widths: vec![2],
            block_len_patches: Vec::new(),
        };
        // LLVM bitcode magic: 'B', 'C', 0xC0, 0xDE
        w.bytes.extend_from_slice(&[0x42, 0x43, 0xC0, 0xDE]);
        w.bit_pos = 32;
        w
    }

    fn cur_width(&self) -> u32 {
        *self.abbrev_widths.last().unwrap_or(&2)
    }

    fn write_bits(&mut self, mut val: u64, width: u32) {
        for _ in 0..width {
            let byte_idx = self.bit_pos / 8;
            let bit_off = self.bit_pos % 8;
            if byte_idx == self.bytes.len() {
                self.bytes.push(0);
            }
            if (val & 1) != 0 {
                self.bytes[byte_idx] |= 1u8 << bit_off;
            }
            val >>= 1;
            self.bit_pos += 1;
        }
    }

    fn write_vbr(&mut self, mut val: u64, width: u32) {
        let threshold = 1u64 << (width - 1);
        loop {
            if val < threshold {
                self.write_bits(val, width);
                break;
            }
            self.write_bits((val & (threshold - 1)) | threshold, width);
            val >>= width - 1;
        }
    }

    fn align32(&mut self) {
        let rem = self.bit_pos % 32;
        if rem != 0 {
            self.write_bits(0, (32 - rem) as u32);
        }
    }

    fn enter_subblock(&mut self, block_id: u32, new_abbrev_width: u32) {
        let w = self.cur_width();
        self.write_bits(ENTER_SUBBLOCK, w);
        self.write_vbr(block_id as u64, 8);
        self.write_vbr(new_abbrev_width as u64, 4);
        self.align32();
        let len_byte_offset = self.bit_pos / 8;
        self.write_bits(0, 32); // placeholder for word count
        self.block_len_patches.push(len_byte_offset);
        self.abbrev_widths.push(new_abbrev_width);
    }

    fn end_block(&mut self) {
        let w = self.cur_width();
        self.write_bits(END_BLOCK, w);
        self.align32();
        self.abbrev_widths.pop();
        if let Some(len_byte_offset) = self.block_len_patches.pop() {
            let end_byte = self.bit_pos / 8;
            let words = ((end_byte - (len_byte_offset + 4)) / 4) as u32;
            self.bytes[len_byte_offset..len_byte_offset + 4].copy_from_slice(&words.to_le_bytes());
        }
    }

    fn emit_record(&mut self, code: u32, ops: &[u64]) {
        let w = self.cur_width();
        self.write_bits(UNABBREV_RECORD, w);
        self.write_vbr(code as u64, 6);
        self.write_vbr(ops.len() as u64, 6);
        for &op in ops {
            self.write_vbr(op, 6);
        }
    }

    /// Define an abbreviation (id = 4) with `[Lit(code), Vbr(6) * n_vbr, Blob]` and emit one record.
    fn define_blob_abbrev(&mut self, code: u32, n_vbr_ops: usize) {
        let w = self.cur_width();
        self.write_bits(DEFINE_ABBREV, w);
        let num_ops = 1 + n_vbr_ops + 1;
        self.write_vbr(num_ops as u64, 5);
        // Op 0: Literal(code)
        self.write_bits(1, 1); // is_literal = 1
        self.write_vbr(code as u64, 8);
        // Ops 1..=n_vbr_ops: VBR(6)
        for _ in 0..n_vbr_ops {
            self.write_bits(0, 1); // is_literal = 0
            self.write_bits(2, 3); // encoding = VBR
            self.write_vbr(6, 5);  // width = 6
        }
        // Final op: Blob (encoding = 5)
        self.write_bits(0, 1);
        self.write_bits(5, 3);
    }

    fn emit_blob_record(&mut self, abbrev_id: u64, vbr_ops: &[u64], blob: &[u8]) {
        let w = self.cur_width();
        self.write_bits(abbrev_id, w);
        for &op in vbr_ops {
            self.write_vbr(op, 6);
        }
        self.write_vbr(blob.len() as u64, 6);
        self.align32();
        self.bytes.extend_from_slice(blob);
        self.bit_pos += blob.len() * 8;
        self.align32();
    }

    fn finish(mut self) -> Vec<u8> {
        self.align32();
        self.bytes
    }
}

fn encode_signed_vbr(val: i64) -> u64 {
    if val >= 0 {
        (val as u64) << 1
    } else {
        (((-val) as u64) << 1) | 1
    }
}

fn str_to_u64s(s: &str) -> Vec<u64> {
    s.bytes().map(u64::from).collect()
}

// ---- High-level AIR IR Builder ----

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum AirType {
    Void,
    Half,
    Float,
    Int(u32),
    Vector(u32, u32), // (len, elem_ty_idx)
    Array(u64, u32),  // (len, elem_ty_idx)
    Struct { packed: bool, fields: Vec<u32> },
    Function { ret: u32, params: Vec<u32> },
    Ptr(u32), // opaque pointer in addrspace
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum AirConst {
    Null(u32),
    Undef(u32),
    Poison(u32),
    Int(u32, i64),
    Float32(u32, u32), // (ty_idx, f32::to_bits())
    Half16(u32, u16),  // (ty_idx, f16 bits)
    Aggregate(u32, Vec<u32>), // (ty_idx, element module/const value IDs)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BinOpCode {
    Add = 0,
    Sub = 1,
    Mul = 2,
    UDiv = 3,
    SDiv = 4,
    URem = 5,
    SRem = 6,
    Shl = 7,
    LShr = 8,
    AShr = 9,
    And = 10,
    Or = 11,
    Xor = 12,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CastOpCode {
    Trunc = 0,
    ZExt = 1,
    SExt = 2,
    FPToUI = 3,
    FPToSI = 4,
    UIToFP = 5,
    SIToFP = 6,
    FPTrunc = 7,
    FPExt = 8,
    Bitcast = 11,
    AddrSpaceCast = 12,
}

/// LLVM FCmp (0..15) and ICmp (32..41) predicate codes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CmpPred {
    FCmpOeq = 1,
    FCmpOgt = 2,
    FCmpOge = 3,
    FCmpOlt = 4,
    FCmpOle = 5,
    FCmpOne = 6,
    ICmpEq = 32,
    ICmpNe = 33,
    ICmpUgt = 34,
    ICmpUge = 35,
    ICmpUlt = 36,
    ICmpUle = 37,
    ICmpSgt = 38,
    ICmpSge = 39,
    ICmpSlt = 40,
    ICmpSle = 41,
}

#[derive(Clone, Debug)]
pub enum AirInst {
    BinOp { op: BinOpCode, lhs: u32, rhs: u32 },
    FNeg { val: u32 },
    Cast { op: CastOpCode, val: u32, to_ty: u32 },
    Alloca { ty: u32, count_ty: u32, count_val: u32, align_log2_plus_1: u64 },
    Load { ptr: u32, ty: u32, align_log2_plus_1: u64 },
    Store { ptr: u32, val: u32, align_log2_plus_1: u64 },
    Gep { inbounds: bool, src_ty: u32, base: u32, indices: Vec<u32> },
    ExtractElement { vec: u32, idx: u32 },
    InsertElement { vec: u32, elt: u32, idx: u32 },
    ShuffleVector { a: u32, b: u32, mask_const: u32 },
    ExtractValue { agg: u32, indices: Vec<u32> },
    InsertValue { agg: u32, val: u32, indices: Vec<u32> },
    Cmp { pred: CmpPred, lhs: u32, rhs: u32 },
    Select { cond: u32, true_val: u32, false_val: u32 },
    Call { fn_ty: u32, callee: u32, args: Vec<u32>, is_void: bool },
    Br { dest_bb: u32 },
    CondBr { cond: u32, true_bb: u32, false_bb: u32 },
    Ret { val: Option<u32> },
}

impl AirInst {
    pub fn produces_value(&self) -> bool {
        match self {
            AirInst::Store { .. } | AirInst::Br { .. } | AirInst::CondBr { .. } | AirInst::Ret { .. } => false,
            AirInst::Call { is_void, .. } => !is_void,
            _ => true,
        }
    }
}

#[derive(Clone, Debug)]
pub struct AirFunction {
    pub name: String,
    pub fn_ty: u32,
    pub is_proto: bool,
    pub num_blocks: u32,
    pub local_consts: Vec<AirConst>,
    pub insts: Vec<AirInst>,
}

#[derive(Clone, Debug)]
pub enum MdEntry {
    Value { ty_idx: u32, val_id: u32 },
    Node(Vec<Option<u32>>),
}

pub struct AirModule {
    types: Vec<AirType>,
    type_map: HashMap<AirType, u32>,
    funcs: Vec<AirFunction>,
    global_consts: Vec<AirConst>,
    global_const_map: HashMap<AirConst, u32>,
    md_strings: Vec<String>,
    md_string_map: HashMap<String, u32>,
    md_entries: Vec<MdEntry>,
    named_md: Vec<(String, Vec<u32>)>,
}

impl AirModule {
    pub fn new() -> Self {
        Self {
            types: Vec::new(),
            type_map: HashMap::new(),
            funcs: Vec::new(),
            global_consts: Vec::new(),
            global_const_map: HashMap::new(),
            md_strings: Vec::new(),
            md_string_map: HashMap::new(),
            md_entries: Vec::new(),
            named_md: Vec::new(),
        }
    }

    pub fn intern_type(&mut self, ty: AirType) -> u32 {
        if let Some(&id) = self.type_map.get(&ty) {
            return id;
        }
        let id = self.types.len() as u32;
        self.types.push(ty.clone());
        self.type_map.insert(ty, id);
        id
    }

    pub fn ty_void(&mut self) -> u32 { self.intern_type(AirType::Void) }
    pub fn ty_half(&mut self) -> u32 { self.intern_type(AirType::Half) }
    pub fn ty_float(&mut self) -> u32 { self.intern_type(AirType::Float) }
    pub fn ty_i1(&mut self) -> u32 { self.intern_type(AirType::Int(1)) }
    pub fn ty_i8(&mut self) -> u32 { self.intern_type(AirType::Int(8)) }
    pub fn ty_i16(&mut self) -> u32 { self.intern_type(AirType::Int(16)) }
    pub fn ty_i32(&mut self) -> u32 { self.intern_type(AirType::Int(32)) }
    pub fn ty_vec(&mut self, len: u32, elem: u32) -> u32 { self.intern_type(AirType::Vector(len, elem)) }
    pub fn ty_array(&mut self, len: u64, elem: u32) -> u32 { self.intern_type(AirType::Array(len, elem)) }
    pub fn ty_struct(&mut self, packed: bool, fields: Vec<u32>) -> u32 {
        self.intern_type(AirType::Struct { packed, fields })
    }
    pub fn ty_fn(&mut self, ret: u32, params: Vec<u32>) -> u32 {
        self.intern_type(AirType::Function { ret, params })
    }
    pub fn ty_ptr(&mut self, addrspace: u32) -> u32 {
        self.intern_type(AirType::Ptr(addrspace))
    }

    /// Add a function declaration or definition. Returns its module value ID (= index in `funcs`,
    /// since we emit all functions before module constants).
    pub fn add_function(&mut self, f: AirFunction) -> u32 {
        let id = self.funcs.len() as u32;
        self.funcs.push(f);
        id
    }

    pub fn func_count(&self) -> u32 {
        self.funcs.len() as u32
    }

    pub fn global_const_count(&self) -> u32 {
        self.global_consts.len() as u32
    }

    pub fn func_mut(&mut self, idx: u32) -> &mut AirFunction {
        &mut self.funcs[idx as usize]
    }

    /// Intern a module-level constant. MUST be called AFTER all `add_function` calls so
    /// module value IDs (`funcs.len() + const_idx`) stay stable!
    pub fn intern_global_const(&mut self, c: AirConst) -> u32 {
        if let Some(&id) = self.global_const_map.get(&c) {
            return id;
        }
        let id = self.funcs.len() as u32 + self.global_consts.len() as u32;
        self.global_consts.push(c.clone());
        self.global_const_map.insert(c, id);
        id
    }

    pub fn md_string(&mut self, s: &str) -> u32 {
        if let Some(&id) = self.md_string_map.get(s) {
            return id;
        }
        let id = self.md_strings.len() as u32;
        self.md_strings.push(s.to_owned());
        self.md_string_map.insert(s.to_owned(), id);
        id
    }

    /// Add a metadata node or value entry. Note: metadata IDs are `md_strings.len() + entry_idx`
    /// at emit time, so `md_node` / `md_value` return a temporary entry index offset by a high bit
    /// (`0x8000_0000 | idx`), resolved cleanly during `emit()`.
    pub fn md_value(&mut self, ty_idx: u32, val_id: u32) -> u32 {
        let idx = self.md_entries.len() as u32;
        self.md_entries.push(MdEntry::Value { ty_idx, val_id });
        0x8000_0000 | idx
    }

    pub fn md_node(&mut self, ops: Vec<Option<u32>>) -> u32 {
        let idx = self.md_entries.len() as u32;
        self.md_entries.push(MdEntry::Node(ops));
        0x8000_0000 | idx
    }

    pub fn add_named_md(&mut self, name: &str, nodes: Vec<u32>) {
        self.named_md.push((name.to_owned(), nodes));
    }

    fn resolve_md_id(&self, raw: u32) -> u32 {
        if (raw & 0x8000_0000) != 0 {
            self.md_strings.len() as u32 + (raw & 0x7FFF_FFFF)
        } else {
            raw
        }
    }

    /// Serialize this AIR module to valid LLVM Bitcode v2 bytes.
    pub fn emit(&self) -> Vec<u8> {
        let mut w = BitWriter::new();

        // 1. IDENTIFICATION_BLOCK
        w.enter_subblock(IDENTIFICATION_BLOCK, 4);
        w.emit_record(IDENTIFICATION_STRING, &str_to_u64s("Apple LLVM"));
        w.emit_record(IDENTIFICATION_EPOCH, &[0]);
        w.end_block();

        // Build STRTAB for function names
        let mut strtab: Vec<u8> = Vec::new();
        let mut fn_name_spans: Vec<(u64, u64)> = Vec::with_capacity(self.funcs.len());
        for f in &self.funcs {
            let off = strtab.len() as u64;
            strtab.extend_from_slice(f.name.as_bytes());
            fn_name_spans.push((off, f.name.len() as u64));
        }

        // 2. MODULE_BLOCK
        w.enter_subblock(MODULE_BLOCK, 4);
        w.emit_record(MODULE_VERSION, &[2]);
        w.emit_record(MODULE_TRIPLE, &str_to_u64s(AIR_TRIPLE));
        w.emit_record(MODULE_DATALAYOUT, &str_to_u64s(AIR_DATALAYOUT));

        // 2a. TYPE_BLOCK
        w.enter_subblock(TYPE_BLOCK, 4);
        w.emit_record(TYPE_NUMENTRY, &[self.types.len() as u64]);
        for ty in &self.types {
            match ty {
                AirType::Void => w.emit_record(TYPE_VOID, &[]),
                AirType::Half => w.emit_record(TYPE_HALF, &[]),
                AirType::Float => w.emit_record(TYPE_FLOAT, &[]),
                AirType::Int(bits) => w.emit_record(TYPE_INTEGER, &[*bits as u64]),
                AirType::Vector(len, elem) => w.emit_record(TYPE_VECTOR, &[*len as u64, *elem as u64]),
                AirType::Array(len, elem) => w.emit_record(TYPE_ARRAY, &[*len, *elem as u64]),
                AirType::Struct { packed, fields } => {
                    let mut ops = Vec::with_capacity(1 + fields.len());
                    ops.push(u64::from(*packed));
                    ops.extend(fields.iter().map(|&f| f as u64));
                    w.emit_record(TYPE_STRUCT_ANON, &ops);
                }
                AirType::Function { ret, params } => {
                    let mut ops = Vec::with_capacity(2 + params.len());
                    ops.push(0); // is_vararg = false
                    ops.push(*ret as u64);
                    ops.extend(params.iter().map(|&p| p as u64));
                    w.emit_record(TYPE_FUNCTION, &ops);
                }
                AirType::Ptr(space) => w.emit_record(TYPE_OPAQUE_POINTER, &[*space as u64]),
            }
        }
        w.end_block();

        // 2b. MODULE_FUNCTION records
        for (i, f) in self.funcs.iter().enumerate() {
            let (name_off, name_len) = fn_name_spans[i];
            // [strtab_offset, strtab_size, type, cconv, isproto, linkage, paramattr,
            //  alignment, section, visibility, gc, unnamed_addr, prologuedata,
            //  dllstorageclass, comdat, prefixdata, personalityfn, preemption_specifier, addrspace]
            w.emit_record(
                MODULE_FUNCTION,
                &[
                    name_off,
                    name_len,
                    f.fn_ty as u64,
                    0, // C calling conv
                    u64::from(f.is_proto),
                    0, // External linkage
                    0, // no paramattr
                    0, // align 0
                    0, // no section
                    0, // default visibility
                    0, // no gc
                    0, // no unnamed_addr
                    0, // no prologue
                    0, // no dllstorage
                    0, // no comdat
                    0, // no prefix
                    0, // no personality
                    0, // dso_preemptable
                    0, // program addrspace 0
                ],
            );
        }

        // 2c. Module CONSTANTS_BLOCK
        if !self.global_consts.is_empty() {
            Self::emit_constants_block(&mut w, &self.global_consts);
        }

        // 2d. METADATA_BLOCK
        if !self.md_strings.is_empty() || !self.md_entries.is_empty() || !self.named_md.is_empty() {
            w.enter_subblock(METADATA_BLOCK, 4);
            if !self.md_strings.is_empty() {
                // Encode lengths as VBR6 bitstream + concatenated bytes in a blob record
                let mut len_bits = BitWriter {
                    bytes: Vec::new(),
                    bit_pos: 0,
                    abbrev_widths: vec![2],
                    block_len_patches: Vec::new(),
                };
                for s in &self.md_strings {
                    len_bits.write_vbr(s.len() as u64, 6);
                }
                let offset = len_bits.bytes.len() as u64;
                let mut blob = len_bits.bytes;
                for s in &self.md_strings {
                    blob.extend_from_slice(s.as_bytes());
                }
                w.define_blob_abbrev(METADATA_STRINGS, 2);
                w.emit_blob_record(4, &[self.md_strings.len() as u64, offset], &blob);
            }
            for entry in &self.md_entries {
                match entry {
                    MdEntry::Value { ty_idx, val_id } => {
                        w.emit_record(METADATA_VALUE, &[*ty_idx as u64, *val_id as u64]);
                    }
                    MdEntry::Node(ops) => {
                        let encoded: Vec<u64> = ops
                            .iter()
                            .map(|opt| match opt {
                                None => 0,
                                Some(raw) => (self.resolve_md_id(*raw) + 1) as u64,
                            })
                            .collect();
                        w.emit_record(METADATA_NODE, &encoded);
                    }
                }
            }
            for (name, nodes) in &self.named_md {
                w.emit_record(METADATA_NAME, &str_to_u64s(name));
                let encoded: Vec<u64> = nodes
                    .iter()
                    .map(|&raw| self.resolve_md_id(raw) as u64)
                    .collect();
                w.emit_record(METADATA_NAMED_NODE, &encoded);
            }
            w.end_block();
        }

        // 2e. FUNCTION_BLOCKs (one per non-proto function, in order)
        let module_val_count = (self.funcs.len() + self.global_consts.len()) as u32;
        for f in &self.funcs {
            if f.is_proto {
                continue;
            }
            let param_count = match &self.types[f.fn_ty as usize] {
                AirType::Function { params, .. } => params.len() as u32,
                _ => 0,
            };
            w.enter_subblock(FUNCTION_BLOCK, 4);
            w.emit_record(FUNC_DECLAREBLOCKS, &[f.num_blocks.max(1) as u64]);
            if !f.local_consts.is_empty() {
                Self::emit_constants_block(&mut w, &f.local_consts);
            }
            let mut next_val = module_val_count + param_count + f.local_consts.len() as u32;
            for inst in &f.insts {
                let rel = |v: u32| -> u64 { next_val.wrapping_sub(v) as u64 };
                match inst {
                    AirInst::BinOp { op, lhs, rhs } => {
                        w.emit_record(FUNC_BINOP, &[rel(*lhs), rel(*rhs), *op as u64]);
                    }
                    AirInst::FNeg { val } => {
                        w.emit_record(FUNC_UNOP, &[rel(*val), 0]);
                    }
                    AirInst::Cast { op, val, to_ty } => {
                        w.emit_record(FUNC_CAST, &[rel(*val), *to_ty as u64, *op as u64]);
                    }
                    AirInst::Alloca { ty, count_ty, count_val, align_log2_plus_1 } => {
                        let rec = ALLOCA_EXPLICIT_TYPE
                            | (align_log2_plus_1 & 0x1F)
                            | (((align_log2_plus_1 >> 5) & 0x7) << 8);
                        w.emit_record(
                            FUNC_ALLOCA,
                            &[*ty as u64, *count_ty as u64, *count_val as u64, rec],
                        );
                    }
                    AirInst::Load { ptr, ty, align_log2_plus_1 } => {
                        w.emit_record(FUNC_LOAD, &[rel(*ptr), *ty as u64, *align_log2_plus_1, 0]);
                    }
                    AirInst::Store { ptr, val, align_log2_plus_1 } => {
                        w.emit_record(FUNC_STORE, &[rel(*ptr), rel(*val), *align_log2_plus_1, 0]);
                    }
                    AirInst::Gep { inbounds, src_ty, base, indices } => {
                        let mut ops = Vec::with_capacity(3 + indices.len());
                        ops.push(u64::from(*inbounds));
                        ops.push(*src_ty as u64);
                        ops.push(rel(*base));
                        for &idx in indices {
                            ops.push(rel(idx));
                        }
                        w.emit_record(FUNC_GEP, &ops);
                    }
                    AirInst::ExtractElement { vec, idx } => {
                        w.emit_record(FUNC_EXTRACTELT, &[rel(*vec), rel(*idx)]);
                    }
                    AirInst::InsertElement { vec, elt, idx } => {
                        w.emit_record(FUNC_INSERTELT, &[rel(*vec), rel(*elt), rel(*idx)]);
                    }
                    AirInst::ShuffleVector { a, b, mask_const } => {
                        w.emit_record(FUNC_SHUFFLEVEC, &[rel(*a), rel(*b), rel(*mask_const)]);
                    }
                    AirInst::ExtractValue { agg, indices } => {
                        let mut ops = Vec::with_capacity(1 + indices.len());
                        ops.push(rel(*agg));
                        ops.extend(indices.iter().map(|&i| i as u64));
                        w.emit_record(FUNC_EXTRACTVAL, &ops);
                    }
                    AirInst::InsertValue { agg, val, indices } => {
                        let mut ops = Vec::with_capacity(2 + indices.len());
                        ops.push(rel(*agg));
                        ops.push(rel(*val));
                        ops.extend(indices.iter().map(|&i| i as u64));
                        w.emit_record(FUNC_INSERTVAL, &ops);
                    }
                    AirInst::Cmp { pred, lhs, rhs } => {
                        w.emit_record(FUNC_CMP2, &[rel(*lhs), rel(*rhs), *pred as u64]);
                    }
                    AirInst::Select { cond, true_val, false_val } => {
                        w.emit_record(FUNC_VSELECT, &[rel(*true_val), rel(*false_val), rel(*cond)]);
                    }
                    AirInst::Call { fn_ty, callee, args, .. } => {
                        let mut ops = Vec::with_capacity(4 + args.len());
                        ops.push(0); // attr_list = 0
                        ops.push(CALL_EXPLICIT_TYPE); // cc = C, explicit_type = 1
                        ops.push(*fn_ty as u64);
                        ops.push(rel(*callee));
                        for &arg in args {
                            ops.push(rel(arg));
                        }
                        w.emit_record(FUNC_CALL, &ops);
                    }
                    AirInst::Br { dest_bb } => {
                        w.emit_record(FUNC_BR, &[*dest_bb as u64]);
                    }
                    AirInst::CondBr { cond, true_bb, false_bb } => {
                        w.emit_record(FUNC_BR, &[*true_bb as u64, *false_bb as u64, rel(*cond)]);
                    }
                    AirInst::Ret { val } => match val {
                        None => w.emit_record(FUNC_RET, &[]),
                        Some(v) => w.emit_record(FUNC_RET, &[rel(*v)]),
                    },
                }
                if inst.produces_value() {
                    next_val += 1;
                }
            }
            w.end_block();
        }

        w.end_block(); // MODULE_BLOCK

        // 3. STRTAB_BLOCK
        w.enter_subblock(STRTAB_BLOCK, 4);
        w.define_blob_abbrev(STRTAB_BLOB, 0);
        w.emit_blob_record(4, &[], &strtab);
        w.end_block();

        w.finish()
    }

    fn emit_constants_block(w: &mut BitWriter, consts: &[AirConst]) {
        w.enter_subblock(CONSTANTS_BLOCK, 4);
        let mut cur_ty: Option<u32> = None;
        for c in consts {
            let ty = match c {
                AirConst::Null(t)
                | AirConst::Undef(t)
                | AirConst::Poison(t)
                | AirConst::Int(t, _)
                | AirConst::Float32(t, _)
                | AirConst::Half16(t, _)
                | AirConst::Aggregate(t, _) => *t,
            };
            if cur_ty != Some(ty) {
                w.emit_record(CST_SETTYPE, &[ty as u64]);
                cur_ty = Some(ty);
            }
            match c {
                AirConst::Null(_) => w.emit_record(CST_NULL, &[]),
                AirConst::Undef(_) => w.emit_record(CST_UNDEF, &[]),
                AirConst::Poison(_) => w.emit_record(CST_POISON, &[]),
                AirConst::Int(_, v) => w.emit_record(CST_INTEGER, &[encode_signed_vbr(*v)]),
                AirConst::Float32(_, bits) => w.emit_record(CST_FLOAT, &[*bits as u64]),
                AirConst::Half16(_, bits) => w.emit_record(CST_FLOAT, &[*bits as u64]),
                AirConst::Aggregate(_, elems) => {
                    let ops: Vec<u64> = elems.iter().map(|&e| e as u64).collect();
                    w.emit_record(CST_AGGREGATE, &ops);
                }
            }
        }
        w.end_block();
    }
}

#[cfg(all(test, feature = "metal-renderer"))]
mod tests {
    use super::*;

    #[test]
    fn emits_valid_air_v2_vertex_and_fragment_for_metal2vulkan() {
        let mut m = AirModule::new();
        let f32_ty = m.ty_float();
        let i32_ty = m.ty_i32();
        let f2_ty = m.ty_vec(2, f32_ty);
        let f4_ty = m.ty_vec(4, f32_ty);
        let vout_ty = m.ty_struct(true, vec![f4_ty, f4_ty]);
        let vfn_ty = m.ty_fn(vout_ty, vec![f2_ty, f4_ty]);
        let ffn_ty = m.ty_fn(f4_ty, vec![f4_ty, f4_ty]);
        let ptr0_ty = m.ty_ptr(0);

        let vfn_id = m.add_function(AirFunction {
            name: "vertexMain".to_owned(),
            fn_ty: vfn_ty,
            is_proto: false,
            num_blocks: 1,
            local_consts: Vec::new(),
            insts: Vec::new(),
        });
        let ffn_id = m.add_function(AirFunction {
            name: "fragmentMain".to_owned(),
            fn_ty: ffn_ty,
            is_proto: false,
            num_blocks: 1,
            local_consts: Vec::new(),
            insts: Vec::new(),
        });

        let c_i32_0 = m.intern_global_const(AirConst::Int(i32_ty, 0));
        let c_i32_1 = m.intern_global_const(AirConst::Int(i32_ty, 1));
        let c_f32_0 = m.intern_global_const(AirConst::Float32(f32_ty, 0.0f32.to_bits()));
        let c_f32_1 = m.intern_global_const(AirConst::Float32(f32_ty, 1.0f32.to_bits()));
        let c_vout_undef = m.intern_global_const(AirConst::Undef(vout_ty));
        let c_f4_undef = m.intern_global_const(AirConst::Undef(f4_ty));

        // Fill vertexMain body:
        // params: pos = module_vals + 0, col = module_vals + 1
        let c_i32_2 = m.intern_global_const(AirConst::Int(i32_ty, 2));
        let c_i32_3 = m.intern_global_const(AirConst::Int(i32_ty, 3));
        let base = m.func_count() + m.global_consts.len() as u32;
        let p_pos = base;
        let p_col = base + 1;
        let mut v_insts = Vec::new();
        let mut cur = base + 2;
        let vx = cur; cur += 1;
        v_insts.push(AirInst::ExtractElement { vec: p_pos, idx: c_i32_0 });
        let vy = cur; cur += 1;
        v_insts.push(AirInst::ExtractElement { vec: p_pos, idx: c_i32_1 });
        let v0 = cur; cur += 1;
        v_insts.push(AirInst::InsertElement { vec: c_f4_undef, elt: vx, idx: c_i32_0 });
        let v1 = cur; cur += 1;
        v_insts.push(AirInst::InsertElement { vec: v0, elt: vy, idx: c_i32_1 });
        let v2 = cur; cur += 1;
        v_insts.push(AirInst::InsertElement { vec: v1, elt: c_f32_0, idx: c_i32_2 });
        let clip = cur; cur += 1;
        v_insts.push(AirInst::InsertElement { vec: v2, elt: c_f32_1, idx: c_i32_3 });
        let out0 = cur; cur += 1;
        v_insts.push(AirInst::InsertValue { agg: c_vout_undef, val: clip, indices: vec![0] });
        let out1 = cur;
        v_insts.push(AirInst::InsertValue { agg: out0, val: p_col, indices: vec![1] });
        v_insts.push(AirInst::Ret { val: Some(out1) });
        m.func_mut(vfn_id).insts = v_insts;

        // Fill fragmentMain body: return param 1 (color)
        let f_col = base + 1;
        m.func_mut(ffn_id).insts = vec![AirInst::Ret { val: Some(f_col) }];

        // Metadata: !air.vertex, !air.fragment
        let s_pos = m.md_string("air.position");
        let s_vout = m.md_string("air.vertex_output");
        let s_vin = m.md_string("air.vertex_input");
        let s_fin = m.md_string("air.fragment_input");
        let s_rt = m.md_string("air.render_target");
        let s_loc = m.md_string("air.location_index");
        let s_tyname = m.md_string("air.arg_type_name");
        let s_argname = m.md_string("air.arg_name");
        let s_center = m.md_string("air.center");
        let s_nopersp = m.md_string("air.no_perspective");
        let s_persp = m.md_string("air.perspective");
        let s_f2 = m.md_string("float2");
        let s_f4 = m.md_string("float4");
        let s_user0 = m.md_string("user(locn0)");
        let s_n_pos = m.md_string("position");
        let s_n_col = m.md_string("color");

        let mv_0 = m.md_value(i32_ty, c_i32_0);
        let mv_1 = m.md_value(i32_ty, c_i32_1);
        let mv_vfn = m.md_value(ptr0_ty, vfn_id);
        let mv_ffn = m.md_value(ptr0_ty, ffn_id);

        let vo0 = m.md_node(vec![Some(s_pos), Some(s_tyname), Some(s_f4), Some(s_argname), Some(s_n_pos)]);
        let vo1 = m.md_node(vec![Some(s_vout), Some(s_user0), Some(s_tyname), Some(s_f4), Some(s_argname), Some(s_n_col)]);
        let vouts = m.md_node(vec![Some(vo0), Some(vo1)]);
        let vi0 = m.md_node(vec![Some(mv_0), Some(s_vin), Some(s_loc), Some(mv_0), Some(mv_1), Some(s_tyname), Some(s_f2), Some(s_argname), Some(s_n_pos)]);
        let vi1 = m.md_node(vec![Some(mv_1), Some(s_vin), Some(s_loc), Some(mv_1), Some(mv_1), Some(s_tyname), Some(s_f4), Some(s_argname), Some(s_n_col)]);
        let vins = m.md_node(vec![Some(vi0), Some(vi1)]);
        let vroot = m.md_node(vec![Some(mv_vfn), Some(vouts), Some(vins)]);
        m.add_named_md("air.vertex", vec![vroot]);

        let fo0 = m.md_node(vec![Some(s_rt), Some(mv_0), Some(mv_0), Some(s_tyname), Some(s_f4)]);
        let fouts = m.md_node(vec![Some(fo0)]);
        let fi0 = m.md_node(vec![Some(mv_0), Some(s_pos), Some(s_center), Some(s_nopersp), Some(s_tyname), Some(s_f4), Some(s_argname), Some(s_n_pos)]);
        let fi1 = m.md_node(vec![Some(mv_1), Some(s_fin), Some(s_user0), Some(s_center), Some(s_persp), Some(s_tyname), Some(s_f4), Some(s_argname), Some(s_n_col)]);
        let fins = m.md_node(vec![Some(fi0), Some(fi1)]);
        let froot = m.md_node(vec![Some(mv_ffn), Some(fouts), Some(fins)]);
        m.add_named_md("air.fragment", vec![froot]);

        let bytes = m.emit();
        let lib = metal2vulkan::library::Library::from_air(&bytes)
            .expect("metal2vulkan must parse our emitted AIR v2 bitcode");
        let names: Vec<&str> = lib.functions().map(|f| f.name).collect();
        assert_eq!(names, vec!["vertexMain", "fragmentMain"]);
    }
}
