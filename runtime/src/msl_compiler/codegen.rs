//! MSL AST → LLVM AIR v2 Bitcode code generator.

use std::collections::HashMap;

use super::air_writer::*;
use super::ast::*;
use super::parser::parse_builtin_type;

pub fn generate_air(tu: &TranslationUnit) -> Result<Vec<u8>, String> {
    let mut cg = Codegen::new(tu);
    cg.compile()
}

#[derive(Clone, Debug)]
struct TypedVal {
    val: u32,
    ty: MslType,
}

#[derive(Clone, Debug)]
struct LocalVar {
    ptr: u32,
    ty: MslType,
    is_direct_val: bool, // true for texture/sampler/ref params stored by value directly
}

struct Codegen<'a> {
    tu: &'a TranslationUnit,
    structs: HashMap<String, &'a StructDecl>,
    globals: HashMap<String, &'a GlobalConst>,
    air: AirModule,
    /// Intrinsic declarations: key -> (func_val_id, fn_ty_idx)
    intrinsics: HashMap<String, (u32, u32)>,
    /// User functions: name -> (func_val_id, fn_ty_idx, &FnDecl)
    user_funcs: HashMap<String, (u32, u32, &'a FnDecl)>,
}

/// Per-function compilation state (holds local constants + instructions + basic blocks).
struct FnBuilder {
    fn_idx: u32,
    param_count: u32,
    /// Module value count (funcs + global_consts) — filled after all declarations.
    module_val_base: u32,
    local_consts: Vec<AirConst>,
    local_const_map: HashMap<AirConst, u32>,
    /// Basic blocks: each block is a list of `(orig_inst_id, AirInst)`.
    blocks: Vec<Vec<(Option<u32>, AirInst)>>,
    cur_bb: usize,
    cur_terminated: bool,
    /// Next SSA value ID (relative to function start: `param_count + local_consts_reserved + inst_idx`).
    /// Because local_consts are emitted BEFORE instructions in FUNCTION_BLOCK, we record local_const
    /// references using a sentinel tag `LOCAL_CONST_TAG | const_idx` and remap all IDs in `finalize()`!
    next_inst_val: u32,
    scopes: Vec<HashMap<String, LocalVar>>,
    loop_stack: Vec<(usize, usize)>, // (continue_bb, break_bb)
    ret_msl_ty: MslType,
    ret_is_packed_struct: bool,
    ret_single_field_idx: Option<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
enum ValueTag {
    Module = 0x0000_0000,
    Param = 0x4000_0000,
    LocalConst = 0x8000_0000,
    Inst = 0xC000_0000,
}

impl ValueTag {
    const MASK: u32 = 0xC000_0000;
    const IDX_MASK: u32 = 0x3FFF_FFFF;

    const fn tag(self, idx: u32) -> u32 {
        (self as u32) | idx
    }

    const fn decode(raw: u32) -> (Self, u32) {
        let kind = match raw & Self::MASK {
            0x4000_0000 => Self::Param,
            0x8000_0000 => Self::LocalConst,
            0xC000_0000 => Self::Inst,
            _ => Self::Module,
        };
        (kind, raw & Self::IDX_MASK)
    }
}

impl FnBuilder {
    fn new(
        fn_idx: u32,
        param_count: u32,
        ret_msl_ty: MslType,
        ret_is_packed_struct: bool,
        ret_single_field_idx: Option<usize>,
    ) -> Self {
        Self {
            fn_idx,
            param_count,
            module_val_base: 0,
            local_consts: Vec::new(),
            local_const_map: HashMap::new(),
            blocks: vec![Vec::new()],
            cur_bb: 0,
            cur_terminated: false,
            next_inst_val: 0,
            scopes: vec![HashMap::new()],
            loop_stack: Vec::new(),
            ret_msl_ty,
            ret_is_packed_struct,
            ret_single_field_idx,
        }
    }

    fn param_val(&self, idx: u32) -> u32 {
        ValueTag::Param.tag(idx)
    }

    fn const_val(&mut self, c: AirConst) -> u32 {
        if let Some(&idx) = self.local_const_map.get(&c) {
            return ValueTag::LocalConst.tag(idx);
        }
        let idx = self.local_consts.len() as u32;
        self.local_consts.push(c.clone());
        self.local_const_map.insert(c, idx);
        ValueTag::LocalConst.tag(idx)
    }

    fn emit(&mut self, inst: AirInst) -> u32 {
        if self.cur_terminated {
            // Unreachable dead code after return/break/continue; keep valid SSA numbering
            // by putting it into a fresh unreachable block? Better: skip emitting dead instructions!
            // If caller needs a value, return 0 (never used since block is terminated).
            return 0;
        }
        let produces = inst.produces_value();
        let is_term = matches!(inst, AirInst::Br { .. } | AirInst::CondBr { .. } | AirInst::Ret { .. });
        let orig_id = if produces {
            let id = self.next_inst_val;
            self.next_inst_val += 1;
            Some(id)
        } else {
            None
        };
        self.blocks[self.cur_bb].push((orig_id, inst));
        if is_term {
            self.cur_terminated = true;
        }
        orig_id.map_or(0, |id| ValueTag::Inst.tag(id))
    }

    fn new_block(&mut self) -> usize {
        let id = self.blocks.len();
        self.blocks.push(Vec::new());
        id
    }

    fn switch_to(&mut self, bb: usize) {
        self.cur_bb = bb;
        self.cur_terminated = self.blocks[bb].last().is_some_and(|(_, i)| {
            matches!(i, AirInst::Br { .. } | AirInst::CondBr { .. } | AirInst::Ret { .. })
        });
    }

    fn push_scope(&mut self) {
        self.scopes.push(HashMap::new());
    }

    fn pop_scope(&mut self) {
        self.scopes.pop();
    }

    fn define_var(&mut self, name: String, var: LocalVar) {
        if let Some(s) = self.scopes.last_mut() {
            s.insert(name, var);
        }
    }

    fn lookup_var(&self, name: &str) -> Option<LocalVar> {
        for s in self.scopes.iter().rev() {
            if let Some(v) = s.get(name) {
                return Some(v.clone());
            }
        }
        None
    }

    /// Finalize all tagged value IDs into real LLVM bitcode value IDs once `module_val_base` is known.
    fn finalize(mut self, module_val_base: u32) -> (u32, Vec<AirConst>, Vec<AirInst>) {
        self.module_val_base = module_val_base;
        let param_base = module_val_base;
        let const_base = param_base + self.param_count;
        let inst_base = const_base + self.local_consts.len() as u32;

        // Remap instruction value IDs in flattened block order so arbitrarily nested
        // control flow (if/else/for/while) always produces exact LLVM SSA value IDs.
        let mut inst_remap: Vec<u32> = vec![0; self.next_inst_val as usize];
        let mut flat_next = 0u32;
        for bb in &self.blocks {
            for (orig_id, _) in bb {
                if let Some(oid) = orig_id {
                    inst_remap[*oid as usize] = inst_base + flat_next;
                    flat_next += 1;
                }
            }
        }

        let resolve = |v: u32| -> u32 {
            let (tag, idx) = ValueTag::decode(v);
            match tag {
                ValueTag::Module => v, // module-level value (function or global const)
                ValueTag::Param => param_base + idx,
                ValueTag::LocalConst => const_base + idx,
                ValueTag::Inst => inst_remap[idx as usize],
            }
        };

        // Remap local_consts (Aggregate elements may reference earlier local consts)
        let local_consts: Vec<AirConst> = self
            .local_consts
            .into_iter()
            .map(|c| match c {
                AirConst::Aggregate(ty, elems) => {
                    AirConst::Aggregate(ty, elems.into_iter().map(resolve).collect())
                }
                other => other,
            })
            .collect();

        let num_blocks = self.blocks.len() as u32;
        let mut flat = Vec::new();
        for bb in self.blocks {
            for (_, inst) in bb {
                let mapped = match inst {
                    AirInst::BinOp { op, lhs, rhs } => AirInst::BinOp { op, lhs: resolve(lhs), rhs: resolve(rhs) },
                    AirInst::FNeg { val } => AirInst::FNeg { val: resolve(val) },
                    AirInst::Cast { op, val, to_ty } => AirInst::Cast { op, val: resolve(val), to_ty },
                    AirInst::Alloca { ty, count_ty, count_val, align } => AirInst::Alloca {
                        ty,
                        count_ty,
                        count_val: resolve(count_val),
                        align,
                    },
                    AirInst::Load { ptr, ty, align } => AirInst::Load {
                        ptr: resolve(ptr),
                        ty,
                        align,
                    },
                    AirInst::Store { ptr, val, align } => AirInst::Store {
                        ptr: resolve(ptr),
                        val: resolve(val),
                        align,
                    },
                    AirInst::Gep { inbounds, src_ty, base, indices } => AirInst::Gep {
                        inbounds,
                        src_ty,
                        base: resolve(base),
                        indices: indices.into_iter().map(resolve).collect(),
                    },
                    AirInst::ExtractElement { vec, idx } => AirInst::ExtractElement {
                        vec: resolve(vec),
                        idx: resolve(idx),
                    },
                    AirInst::InsertElement { vec, elt, idx } => AirInst::InsertElement {
                        vec: resolve(vec),
                        elt: resolve(elt),
                        idx: resolve(idx),
                    },
                    AirInst::ShuffleVector { a, b, mask_const } => AirInst::ShuffleVector {
                        a: resolve(a),
                        b: resolve(b),
                        mask_const: resolve(mask_const),
                    },
                    AirInst::ExtractValue { agg, indices } => AirInst::ExtractValue {
                        agg: resolve(agg),
                        indices,
                    },
                    AirInst::InsertValue { agg, val, indices } => AirInst::InsertValue {
                        agg: resolve(agg),
                        val: resolve(val),
                        indices,
                    },
                    AirInst::Cmp { pred, lhs, rhs } => AirInst::Cmp {
                        pred,
                        lhs: resolve(lhs),
                        rhs: resolve(rhs),
                    },
                    AirInst::Select { cond, true_val, false_val } => AirInst::Select {
                        cond: resolve(cond),
                        true_val: resolve(true_val),
                        false_val: resolve(false_val),
                    },
                    AirInst::Call { fn_ty, callee, args, is_void } => AirInst::Call {
                        fn_ty,
                        callee: resolve(callee),
                        args: args.into_iter().map(resolve).collect(),
                        is_void,
                    },
                    AirInst::Br { dest_bb } => AirInst::Br { dest_bb },
                    AirInst::CondBr { cond, true_bb, false_bb } => AirInst::CondBr {
                        cond: resolve(cond),
                        true_bb,
                        false_bb,
                    },
                    AirInst::Ret { val } => AirInst::Ret { val: val.map(resolve) },
                };
                flat.push(mapped);
            }
        }
        (num_blocks, local_consts, flat)
    }
}

/// Flattened parameter descriptor for an entry-point shader.
struct EntryParam {
    air_ty: u32,
    msl_ty: MslType,
    binding: ParamBinding,
    arg_name: String,
}

enum ParamBinding {
    /// Field of a `[[stage_in]]` struct parameter (param_name, field_idx, field_attrs)
    StageInField {
        struct_param_name: String,
        struct_ty: MslType,
        field_idx: usize,
        attrs: Vec<MslAttr>,
    },
    /// Standalone `[[buffer(n)]]`
    Buffer { slot: u32, addr_space: AddrSpace, pointee: MslType },
    /// Standalone `[[texture(n)]]`
    Texture { slot: u32, kind: TextureKind, elem: ScalarTy },
    /// Standalone `[[sampler(n)]]`
    Sampler { slot: u32 },
    /// Builtin like `[[vertex_id]]`, `[[instance_id]]`, `[[front_facing]]`, `[[position]]`
    Builtin { attrs: Vec<MslAttr> },
}

impl<'a> Codegen<'a> {
    fn new(tu: &'a TranslationUnit) -> Self {
        let mut structs = HashMap::new();
        for s in &tu.structs {
            structs.insert(s.name.clone(), s);
        }
        let mut globals = HashMap::new();
        for g in &tu.globals {
            globals.insert(g.name.clone(), g);
        }
        Self {
            tu,
            structs,
            globals,
            air: AirModule::new(),
            intrinsics: HashMap::new(),
            user_funcs: HashMap::new(),
        }
    }

    fn lower_type(&mut self, ty: &MslType) -> Result<u32, String> {
        Ok(match ty {
            MslType::Scalar(sc) => match sc {
                ScalarTy::Void => self.air.ty_void(),
                ScalarTy::Bool => self.air.ty_i1(),
                ScalarTy::Char | ScalarTy::UChar => self.air.ty_i8(),
                ScalarTy::Short | ScalarTy::UShort => self.air.ty_i16(),
                ScalarTy::Int | ScalarTy::UInt => self.air.ty_i32(),
                ScalarTy::Half => self.air.ty_half(),
                ScalarTy::Float => self.air.ty_float(),
            },
            MslType::Vec(sc, n) => {
                let elem = self.lower_type(&MslType::Scalar(*sc))?;
                self.air.ty_vec(*n as u32, elem)
            }
            MslType::Mat(sc, cols, rows) => {
                let col_ty = self.lower_type(&MslType::Vec(*sc, *rows))?;
                self.air.ty_array(*cols as u64, col_ty)
            }
            MslType::Texture(_, _) => self.air.ty_ptr(AddrSpace::Device),
            MslType::Sampler => self.air.ty_ptr(AddrSpace::Constant),
            MslType::Array(elem, n) => {
                let e = self.lower_type(elem)?;
                self.air.ty_array(*n as u64, e)
            }
            MslType::Ptr(space, _) | MslType::Ref(space, _) => self.air.ty_ptr(*space),
            MslType::Struct(name) => {
                let st = *self
                    .structs
                    .get(name)
                    .ok_or_else(|| format!("unknown struct type '{name}'"))?;
                let mut fields = Vec::with_capacity(st.fields.len());
                for f in &st.fields {
                    fields.push(self.lower_type(&f.ty)?);
                }
                self.air.ty_struct(false, fields)
            }
        })
    }

    fn msl_type_name(&self, ty: &MslType) -> String {
        match ty {
            MslType::Scalar(sc) => match sc {
                ScalarTy::Void => "void",
                ScalarTy::Bool => "bool",
                ScalarTy::Char => "char",
                ScalarTy::UChar => "uchar",
                ScalarTy::Short => "short",
                ScalarTy::UShort => "ushort",
                ScalarTy::Int => "int",
                ScalarTy::UInt => "uint",
                ScalarTy::Half => "half",
                ScalarTy::Float => "float",
            }
            .to_owned(),
            MslType::Vec(sc, n) => format!("{}{n}", self.msl_type_name(&MslType::Scalar(*sc))),
            MslType::Mat(sc, c, r) => {
                format!("{}{c}x{r}", self.msl_type_name(&MslType::Scalar(*sc)))
            }
            MslType::Texture(kind, sc) => {
                format!(
                    "{}<{}, sample>",
                    kind.air_prefix(),
                    self.msl_type_name(&MslType::Scalar(*sc))
                )
            }
            MslType::Sampler => "sampler".to_owned(),
            MslType::Struct(n) => n.clone(),
            MslType::Array(e, _) => self.msl_type_name(e),
            MslType::Ptr(_, e) | MslType::Ref(_, e) => self.msl_type_name(e),
        }
    }

    fn msl_type_size_align(&self, ty: &MslType) -> (u32, u32) {
        match ty {
            MslType::Scalar(sc) => match sc {
                ScalarTy::Void => (0, 1),
                ScalarTy::Bool | ScalarTy::Char | ScalarTy::UChar => (1, 1),
                ScalarTy::Short | ScalarTy::UShort | ScalarTy::Half => (2, 2),
                ScalarTy::Int | ScalarTy::UInt | ScalarTy::Float => (4, 4),
            },
            MslType::Vec(sc, n) => {
                let (es, _) = self.msl_type_size_align(&MslType::Scalar(*sc));
                let count = if *n == 3 { 4 } else { *n as u32 };
                (es * count, es * count)
            }
            MslType::Mat(sc, cols, rows) => {
                let (cs, ca) = self.msl_type_size_align(&MslType::Vec(*sc, *rows));
                (cs * (*cols as u32), ca)
            }
            MslType::Array(elem, n) => {
                let (es, ea) = self.msl_type_size_align(elem);
                let stride = (es + ea - 1) & !(ea - 1);
                (stride * (*n as u32), ea)
            }
            MslType::Struct(name) => {
                let Some(st) = self.structs.get(name) else {
                    return (0, 1);
                };
                let mut offset = 0u32;
                let mut max_align = 1u32;
                for f in &st.fields {
                    let (fs, fa) = self.msl_type_size_align(&f.ty);
                    let fa = fa.max(1);
                    max_align = max_align.max(fa);
                    offset = (offset + fa - 1) & !(fa - 1);
                    offset += fs;
                }
                let total = (offset + max_align - 1) & !(max_align - 1);
                (total, max_align)
            }
            MslType::Texture(_, _) | MslType::Sampler | MslType::Ptr(_, _) | MslType::Ref(_, _) => (8, 8),
        }
    }

    fn emit_struct_type_info_md(&mut self, struct_name: &str, i32_ty: u32) -> Option<u32> {
        let st = *self.structs.get(struct_name)?;
        let fields: Vec<(String, MslType)> = st
            .fields
            .iter()
            .map(|f| (f.name.clone(), f.ty.clone()))
            .collect();
        let mut ops: Vec<Option<u32>> = Vec::new();
        let mut offset = 0u32;
        for (fname, fty) in fields {
            let (fs, fa) = self.msl_type_size_align(&fty);
            let fa = fa.max(1);
            offset = (offset + fa - 1) & !(fa - 1);
            let (elem_ty, elem_size, arr_len) = match &fty {
                MslType::Array(inner, n) => {
                    let (es, ea) = self.msl_type_size_align(inner);
                    let stride = (es + ea - 1) & !(ea - 1);
                    (inner.as_ref(), stride, *n as u32)
                }
                other => (other, fs, 0u32),
            };
            if let MslType::Struct(sub_name) = elem_ty {
                if let Some(sub_md) = self.emit_struct_type_info_md(sub_name, i32_ty) {
                    ops.push(Some(self.air.md_string("air.struct_type_info")));
                    ops.push(Some(sub_md));
                }
            }
            let c_off = self.air.intern_global_const(AirConst::Int(i32_ty, offset as i64));
            let c_sz = self.air.intern_global_const(AirConst::Int(i32_ty, elem_size as i64));
            let c_arr = self.air.intern_global_const(AirConst::Int(i32_ty, arr_len as i64));
            ops.push(Some(self.air.md_value(i32_ty, c_off)));
            ops.push(Some(self.air.md_value(i32_ty, c_sz)));
            ops.push(Some(self.air.md_value(i32_ty, c_arr)));
            ops.push(Some(self.air.md_string(&self.msl_type_name(elem_ty))));
            ops.push(Some(self.air.md_string(&fname)));
            offset += fs;
        }
        Some(self.air.md_node(ops))
    }

    fn declare_intrinsic(&mut self, name: &str, ret: u32, params: Vec<u32>) -> (u32, u32) {
        if let Some(&entry) = self.intrinsics.get(name) {
            return entry;
        }
        let fn_ty = self.air.ty_fn(ret, params);
        let id = self.air.add_function(AirFunction {
            name: name.to_owned(),
            fn_ty,
            is_proto: true,
            num_blocks: 0,
            local_consts: Vec::new(),
            insts: Vec::new(),
        });
        self.intrinsics.insert(name.to_owned(), (id, fn_ty));
        (id, fn_ty)
    }

    fn compile(&mut self) -> Result<Vec<u8>, String> {
        // Phase 1: Register all functions (entry points + helpers) and pre-build flattened entry ABIs.
        struct PendingEntry<'a> {
            decl: &'a FnDecl,
            fn_id: u32,
            entry_params: Vec<EntryParam>,
            ret_air_ty: u32,
            ret_packed: bool,
            ret_single_field: Option<usize>,
            out_fields: Vec<(MslType, Vec<MslAttr>, String)>,
        }
        let mut entries: Vec<PendingEntry<'a>> = Vec::new();
        let mut helpers: Vec<(u32, &'a FnDecl)> = Vec::new();

        for f in &self.tu.functions {
            if f.stage == FnStage::Helper {
                let ret_ty = self.lower_type(&f.ret_ty)?;
                let mut param_tys = Vec::new();
                for p in &f.params {
                    param_tys.push(self.lower_type(&p.ty)?);
                }
                let fn_ty = self.air.ty_fn(ret_ty, param_tys);
                let id = self.air.add_function(AirFunction {
                    name: f.name.clone(),
                    fn_ty,
                    is_proto: false,
                    num_blocks: 1,
                    local_consts: Vec::new(),
                    insts: Vec::new(),
                });
                self.user_funcs.insert(f.name.clone(), (id, fn_ty, f));
                helpers.push((id, f));
                continue;
            }

            // Entry point (Vertex or Fragment): flatten [[stage_in]] struct params
            let mut entry_params = Vec::new();
            for p in &f.params {
                let is_stage_in = p.attrs.iter().any(|a| matches!(a, MslAttr::StageIn));
                if is_stage_in {
                    if let MslType::Struct(st_name) = &p.ty {
                        let st = *self
                            .structs
                            .get(st_name)
                            .ok_or_else(|| format!("unknown stage_in struct '{st_name}'"))?;
                        for (fi, field) in st.fields.iter().enumerate() {
                            let air_ty = self.lower_type(&field.ty)?;
                            entry_params.push(EntryParam {
                                air_ty,
                                msl_ty: field.ty.clone(),
                                binding: ParamBinding::StageInField {
                                    struct_param_name: p.name.clone(),
                                    struct_ty: p.ty.clone(),
                                    field_idx: fi,
                                    attrs: field.attrs.clone(),
                                },
                                arg_name: field.name.clone(),
                            });
                        }
                        continue;
                    }
                }
                let air_ty = self.lower_type(&p.ty)?;
                let binding = if let Some(slot) = p.attrs.iter().find_map(|a| match a {
                    MslAttr::Buffer(n) => Some(*n),
                    _ => None,
                }) {
                    let (addr_space, pointee) = match &p.ty {
                        MslType::Ptr(sp, inner) | MslType::Ref(sp, inner) => (*sp, (**inner).clone()),
                        other => (AddrSpace::Constant, other.clone()),
                    };
                    ParamBinding::Buffer { slot, addr_space, pointee }
                } else if let Some(slot) = p.attrs.iter().find_map(|a| match a {
                    MslAttr::Texture(n) => Some(*n),
                    _ => None,
                }) {
                    let (kind, elem) = match &p.ty {
                        MslType::Texture(k, sc) => (*k, *sc),
                        _ => (TextureKind::Tex2D, ScalarTy::Float),
                    };
                    ParamBinding::Texture { slot, kind, elem }
                } else if let Some(slot) = p.attrs.iter().find_map(|a| match a {
                    MslAttr::Sampler(n) => Some(*n),
                    _ => None,
                }) {
                    ParamBinding::Sampler { slot }
                } else {
                    ParamBinding::Builtin { attrs: p.attrs.clone() }
                };
                entry_params.push(EntryParam {
                    air_ty,
                    msl_ty: p.ty.clone(),
                    binding,
                    arg_name: p.name.clone(),
                });
            }

            // Output ABI: packed struct <{ ... }> if multiple output fields, else single field directly
            let mut out_fields: Vec<(MslType, Vec<MslAttr>, String)> = Vec::new();
            let (ret_air_ty, ret_packed, ret_single_field) = match &f.ret_ty {
                MslType::Struct(st_name) => {
                    let st = *self
                        .structs
                        .get(st_name)
                        .ok_or_else(|| format!("unknown return struct '{st_name}'"))?;
                    let mut field_air_tys = Vec::new();
                    for fld in &st.fields {
                        field_air_tys.push(self.lower_type(&fld.ty)?);
                        out_fields.push((fld.ty.clone(), fld.attrs.clone(), fld.name.clone()));
                    }
                    if field_air_tys.len() == 1 {
                        (field_air_tys[0], false, Some(0))
                    } else {
                        (self.air.ty_struct(true, field_air_tys), true, None)
                    }
                }
                other => {
                    let t = self.lower_type(other)?;
                    if *other != MslType::Scalar(ScalarTy::Void) {
                        let mut attrs = f.ret_attrs.clone();
                        if f.stage == FnStage::Fragment && attrs.is_empty() {
                            attrs.push(MslAttr::Color(0));
                        }
                        out_fields.push((other.clone(), attrs, "out".to_owned()));
                    }
                    (t, false, None)
                }
            };

            let param_air_tys: Vec<u32> = entry_params.iter().map(|ep| ep.air_ty).collect();
            let fn_ty = self.air.ty_fn(ret_air_ty, param_air_tys);
            let fn_id = self.air.add_function(AirFunction {
                name: f.name.clone(),
                fn_ty,
                is_proto: false,
                num_blocks: 1,
                local_consts: Vec::new(),
                insts: Vec::new(),
            });
            entries.push(PendingEntry {
                decl: f,
                fn_id,
                entry_params,
                ret_air_ty,
                ret_packed,
                ret_single_field,
                out_fields,
            });
        }

        // Phase 2: Build function bodies (NOTE: building bodies may add intrinsic declarations to
        // `self.air.funcs`, which is why FnBuilder uses tagged IDs and we only compute
        // `module_val_base` AFTER all bodies & intrinsics are created!).
        let mut built_fns: Vec<FnBuilder> = Vec::new();

        for (fn_id, f) in helpers {
            let mut fb = FnBuilder::new(fn_id, f.params.len() as u32, f.ret_ty.clone(), false, None);
            for (i, p) in f.params.iter().enumerate() {
                let pval = fb.param_val(i as u32);
                match &p.ty {
                    MslType::Ptr(_, _) | MslType::Ref(_, _) | MslType::Texture(_, _) | MslType::Sampler => {
                        fb.define_var(
                            p.name.clone(),
                            LocalVar { ptr: pval, ty: p.ty.clone(), is_direct_val: true },
                        );
                    }
                    _ => {
                        let ptr = self.emit_alloca(&mut fb, &p.ty)?;
                        self.emit_store(&mut fb, ptr, pval, &p.ty)?;
                        fb.define_var(
                            p.name.clone(),
                            LocalVar { ptr, ty: p.ty.clone(), is_direct_val: false },
                        );
                    }
                }
            }
            for stmt in &f.body {
                self.emit_stmt(&mut fb, stmt)?;
            }
            if !fb.cur_terminated {
                if f.ret_ty == MslType::Scalar(ScalarTy::Void) {
                    fb.emit(AirInst::Ret { val: None });
                } else {
                    let z = self.emit_zero_const(&mut fb, &f.ret_ty)?;
                    fb.emit(AirInst::Ret { val: Some(z) });
                }
            }
            built_fns.push(fb);
        }

        for entry in &entries {
            let mut fb = FnBuilder::new(
                entry.fn_id,
                entry.entry_params.len() as u32,
                entry.decl.ret_ty.clone(),
                entry.ret_packed,
                entry.ret_single_field,
            );
            // Reassemble any [[stage_in]] structs into local allocas
            let mut stage_in_allocas: HashMap<String, (u32, MslType)> = HashMap::new();
            for (pi, ep) in entry.entry_params.iter().enumerate() {
                let pval = fb.param_val(pi as u32);
                match &ep.binding {
                    ParamBinding::StageInField {
                        struct_param_name,
                        struct_ty,
                        field_idx,
                        ..
                    } => {
                        let (st_ptr, _) = if let Some(pair) = stage_in_allocas.get(struct_param_name) {
                            pair.clone()
                        } else {
                            let ptr = self.emit_alloca(&mut fb, struct_ty)?;
                            stage_in_allocas.insert(struct_param_name.clone(), (ptr, struct_ty.clone()));
                            fb.define_var(
                                struct_param_name.clone(),
                                LocalVar { ptr, ty: struct_ty.clone(), is_direct_val: false },
                            );
                            (ptr, struct_ty.clone())
                        };
                        let st_air_ty = self.lower_type(struct_ty)?;
                        let c0 = self.const_i32(&mut fb, 0);
                        let cfi = self.const_i32(&mut fb, *field_idx as i64);
                        let fptr = fb.emit(AirInst::Gep {
                            inbounds: true,
                            src_ty: st_air_ty,
                            base: st_ptr,
                            indices: vec![c0, cfi],
                        });
                        self.emit_store(&mut fb, fptr, pval, &ep.msl_ty)?;
                    }
                    ParamBinding::Buffer { .. }
                    | ParamBinding::Texture { .. }
                    | ParamBinding::Sampler { .. } => {
                        fb.define_var(
                            ep.arg_name.clone(),
                            LocalVar { ptr: pval, ty: ep.msl_ty.clone(), is_direct_val: true },
                        );
                    }
                    ParamBinding::Builtin { .. } => {
                        let ptr = self.emit_alloca(&mut fb, &ep.msl_ty)?;
                        self.emit_store(&mut fb, ptr, pval, &ep.msl_ty)?;
                        fb.define_var(
                            ep.arg_name.clone(),
                            LocalVar { ptr, ty: ep.msl_ty.clone(), is_direct_val: false },
                        );
                    }
                }
            }
            for stmt in &entry.decl.body {
                self.emit_stmt(&mut fb, stmt)?;
            }
            if !fb.cur_terminated {
                if entry.decl.ret_ty == MslType::Scalar(ScalarTy::Void) {
                    fb.emit(AirInst::Ret { val: None });
                } else {
                    let z = fb.const_val(AirConst::Null(entry.ret_air_ty));
                    fb.emit(AirInst::Ret { val: Some(z) });
                }
            }
            built_fns.push(fb);
        }

        // Phase 3: Now ALL functions & intrinsics are registered! Emit module metadata constants
        // and finalize all function bodies with exact `module_val_base`.
        let i32_ty = self.air.ty_i32();
        let ptr0_ty = self.air.ty_ptr(AddrSpace::Thread);

        let mut vertex_roots = Vec::new();
        let mut fragment_roots = Vec::new();

        for entry in &entries {
            let is_vert = entry.decl.stage == FnStage::Vertex;
            let mv_fn = self.air.md_value(ptr0_ty, entry.fn_id);

            // Outputs metadata
            let mut out_md_nodes = Vec::new();
            for (ft, fattrs, fname) in &entry.out_fields {
                let ty_s = self.air.md_string(&self.msl_type_name(ft));
                let name_s = self.air.md_string(fname);
                let s_tyname = self.air.md_string("air.arg_type_name");
                let s_argname = self.air.md_string("air.arg_name");
                let node = if is_vert {
                    if fattrs.iter().any(|a| matches!(a, MslAttr::Position)) {
                        let s_pos = self.air.md_string("air.position");
                        self.air.md_node(vec![
                            Some(s_pos),
                            Some(s_tyname),
                            Some(ty_s),
                            Some(s_argname),
                            Some(name_s),
                        ])
                    } else if fattrs.iter().any(|a| matches!(a, MslAttr::PointSize)) {
                        let s_ps = self.air.md_string("air.point_size");
                        self.air.md_node(vec![
                            Some(s_ps),
                            Some(s_tyname),
                            Some(ty_s),
                            Some(s_argname),
                            Some(name_s),
                        ])
                    } else {
                        let user_tag = fattrs
                            .iter()
                            .find_map(|a| match a {
                                MslAttr::User(u) => Some(format!("user({u})")),
                                _ => None,
                            })
                            .unwrap_or_else(|| format!("user({fname})"));
                        let s_vout = self.air.md_string("air.vertex_output");
                        let s_user = self.air.md_string(&user_tag);
                        self.air.md_node(vec![
                            Some(s_vout),
                            Some(s_user),
                            Some(s_tyname),
                            Some(ty_s),
                            Some(s_argname),
                            Some(name_s),
                        ])
                    }
                } else {
                    let rt_idx = fattrs
                        .iter()
                        .find_map(|a| match a {
                            MslAttr::Color(n) => Some(*n),
                            _ => None,
                        })
                        .unwrap_or(0);
                    let c_rt = self.air.intern_global_const(AirConst::Int(i32_ty, rt_idx as i64));
                    let c_0 = self.air.intern_global_const(AirConst::Int(i32_ty, 0));
                    let mv_rt = self.air.md_value(i32_ty, c_rt);
                    let mv_0 = self.air.md_value(i32_ty, c_0);
                    let s_rt = self.air.md_string("air.render_target");
                    self.air.md_node(vec![
                        Some(s_rt),
                        Some(mv_rt),
                        Some(mv_0),
                        Some(s_tyname),
                        Some(ty_s),
                    ])
                };
                out_md_nodes.push(Some(node));
            }
            let outs_node = self.air.md_node(out_md_nodes);

            // Inputs metadata
            let mut in_md_nodes = Vec::new();
            for (pi, ep) in entry.entry_params.iter().enumerate() {
                let c_pi = self.air.intern_global_const(AirConst::Int(i32_ty, pi as i64));
                let mv_pi = self.air.md_value(i32_ty, c_pi);
                let s_tyname = self.air.md_string("air.arg_type_name");
                let s_argname = self.air.md_string("air.arg_name");
                let s_loc = self.air.md_string("air.location_index");
                let name_s = self.air.md_string(&ep.arg_name);
                let c_1 = self.air.intern_global_const(AirConst::Int(i32_ty, 1));
                let mv_1 = self.air.md_value(i32_ty, c_1);

                let node = match &ep.binding {
                    ParamBinding::StageInField { attrs, .. } => {
                        let ty_s = self.air.md_string(&self.msl_type_name(&ep.msl_ty));
                        if is_vert {
                            let attr_idx = attrs
                                .iter()
                                .find_map(|a| match a {
                                    MslAttr::Attribute(n) => Some(*n),
                                    _ => None,
                                })
                                .unwrap_or(pi as u32);
                            let c_attr = self.air.intern_global_const(AirConst::Int(i32_ty, attr_idx as i64));
                            let mv_attr = self.air.md_value(i32_ty, c_attr);
                            let s_vin = self.air.md_string("air.vertex_input");
                            self.air.md_node(vec![
                                Some(mv_pi),
                                Some(s_vin),
                                Some(s_loc),
                                Some(mv_attr),
                                Some(mv_1),
                                Some(s_tyname),
                                Some(ty_s),
                                Some(s_argname),
                                Some(name_s),
                            ])
                        } else if attrs.iter().any(|a| matches!(a, MslAttr::Position)) {
                            let s_pos = self.air.md_string("air.position");
                            let s_center = self.air.md_string("air.center");
                            let s_nopersp = self.air.md_string("air.no_perspective");
                            self.air.md_node(vec![
                                Some(mv_pi),
                                Some(s_pos),
                                Some(s_center),
                                Some(s_nopersp),
                                Some(s_tyname),
                                Some(ty_s),
                                Some(s_argname),
                                Some(name_s),
                            ])
                        } else {
                            let user_tag = attrs
                                .iter()
                                .find_map(|a| match a {
                                    MslAttr::User(u) => Some(format!("user({u})")),
                                    _ => None,
                                })
                                .unwrap_or_else(|| format!("user({})", ep.arg_name));
                            let s_fin = self.air.md_string("air.fragment_input");
                            let s_user = self.air.md_string(&user_tag);
                            let is_flat = attrs.iter().any(|a| matches!(a, MslAttr::Flat))
                                || matches!(
                                    ep.msl_ty,
                                    MslType::Scalar(ScalarTy::Int | ScalarTy::UInt | ScalarTy::Short | ScalarTy::UShort | ScalarTy::Bool)
                                        | MslType::Vec(ScalarTy::Int | ScalarTy::UInt | ScalarTy::Short | ScalarTy::UShort | ScalarTy::Bool, _)
                                );
                            let mut ops = vec![Some(mv_pi), Some(s_fin), Some(s_user)];
                            if is_flat {
                                ops.push(Some(self.air.md_string("air.flat")));
                            } else {
                                ops.push(Some(self.air.md_string("air.center")));
                                if attrs.iter().any(|a| matches!(a, MslAttr::NoPerspective)) {
                                    ops.push(Some(self.air.md_string("air.no_perspective")));
                                } else {
                                    ops.push(Some(self.air.md_string("air.perspective")));
                                }
                            }
                            ops.extend([Some(s_tyname), Some(ty_s), Some(s_argname), Some(name_s)]);
                            self.air.md_node(ops)
                        }
                    }
                    ParamBinding::Buffer { slot, addr_space, pointee } => {
                        let c_slot = self.air.intern_global_const(AirConst::Int(i32_ty, *slot as i64));
                        let mv_slot = self.air.md_value(i32_ty, c_slot);
                        let c_sp = self.air.intern_global_const(AirConst::Int(i32_ty, addr_space.as_i64()));
                        let mv_sp = self.air.md_value(i32_ty, c_sp);
                        let s_buf = self.air.md_string("air.buffer");
                        let s_read = self.air.md_string("air.read");
                        let s_as = self.air.md_string("air.address_space");
                        let ty_s = self.air.md_string(&self.msl_type_name(pointee));
                        let (sz, align) = self.msl_type_size_align(pointee);
                        let c_sz = self.air.intern_global_const(AirConst::Int(i32_ty, sz as i64));
                        let mv_sz = self.air.md_value(i32_ty, c_sz);
                        let c_al = self.air.intern_global_const(AirConst::Int(i32_ty, align as i64));
                        let mv_al = self.air.md_value(i32_ty, c_al);
                        let mut ops = vec![
                            Some(mv_pi),
                            Some(s_buf),
                        ];
                        if sz > 0 {
                            ops.push(Some(self.air.md_string("air.buffer_size")));
                            ops.push(Some(mv_sz));
                        }
                        ops.extend([
                            Some(s_loc),
                            Some(mv_slot),
                            Some(mv_1),
                            Some(s_read),
                            Some(s_as),
                            Some(mv_sp),
                        ]);
                        if let MslType::Struct(st_name) = pointee {
                            if let Some(st_md) = self.emit_struct_type_info_md(st_name, i32_ty) {
                                ops.push(Some(self.air.md_string("air.struct_type_info")));
                                ops.push(Some(st_md));
                            }
                        }
                        if sz > 0 {
                            ops.push(Some(self.air.md_string("air.arg_type_size")));
                            ops.push(Some(mv_sz));
                            ops.push(Some(self.air.md_string("air.arg_type_align_size")));
                            ops.push(Some(mv_al));
                        }
                        ops.extend([
                            Some(s_tyname),
                            Some(ty_s),
                            Some(s_argname),
                            Some(name_s),
                        ]);
                        self.air.md_node(ops)
                    }
                    ParamBinding::Texture { slot, kind, elem } => {
                        let c_slot = self.air.intern_global_const(AirConst::Int(i32_ty, *slot as i64));
                        let mv_slot = self.air.md_value(i32_ty, c_slot);
                        let s_tex = self.air.md_string("air.texture");
                        let s_smp = self.air.md_string("air.sample");
                        let ty_s = self.air.md_string(&self.msl_type_name(&MslType::Texture(*kind, *elem)));
                        self.air.md_node(vec![
                            Some(mv_pi),
                            Some(s_tex),
                            Some(s_loc),
                            Some(mv_slot),
                            Some(mv_1),
                            Some(s_smp),
                            Some(s_tyname),
                            Some(ty_s),
                            Some(s_argname),
                            Some(name_s),
                        ])
                    }
                    ParamBinding::Sampler { slot } => {
                        let c_slot = self.air.intern_global_const(AirConst::Int(i32_ty, *slot as i64));
                        let mv_slot = self.air.md_value(i32_ty, c_slot);
                        let s_samp = self.air.md_string("air.sampler");
                        let ty_s = self.air.md_string("sampler");
                        self.air.md_node(vec![
                            Some(mv_pi),
                            Some(s_samp),
                            Some(s_loc),
                            Some(mv_slot),
                            Some(mv_1),
                            Some(s_tyname),
                            Some(ty_s),
                            Some(s_argname),
                            Some(name_s),
                        ])
                    }
                    ParamBinding::Builtin { attrs } => {
                        let ty_s = self.air.md_string(&self.msl_type_name(&ep.msl_ty));
                        let tag = if attrs.iter().any(|a| matches!(a, MslAttr::VertexId)) {
                            "air.vertex_id"
                        } else if attrs.iter().any(|a| matches!(a, MslAttr::InstanceId)) {
                            "air.instance_id"
                        } else if attrs.iter().any(|a| matches!(a, MslAttr::BaseVertex)) {
                            "air.base_vertex"
                        } else if attrs.iter().any(|a| matches!(a, MslAttr::BaseInstance)) {
                            "air.base_instance"
                        } else if attrs.iter().any(|a| matches!(a, MslAttr::FrontFacing)) {
                            "air.front_facing"
                        } else if attrs.iter().any(|a| matches!(a, MslAttr::PointCoord)) {
                            "air.point_coord"
                        } else {
                            "air.position"
                        };
                        let s_tag = self.air.md_string(tag);
                        self.air.md_node(vec![
                            Some(mv_pi),
                            Some(s_tag),
                            Some(s_tyname),
                            Some(ty_s),
                            Some(s_argname),
                            Some(name_s),
                        ])
                    }
                };
                in_md_nodes.push(Some(node));
            }
            let ins_node = self.air.md_node(in_md_nodes);
            let root = self.air.md_node(vec![Some(mv_fn), Some(outs_node), Some(ins_node)]);
            if is_vert {
                vertex_roots.push(root);
            } else {
                fragment_roots.push(root);
            }
        }

        let i32_ty = self.air.ty_i32();
        let c_ver_2 = self.air.intern_global_const(AirConst::Int(i32_ty, 2));
        let c_ver_3 = self.air.intern_global_const(AirConst::Int(i32_ty, 3));
        let c_ver_0 = self.air.intern_global_const(AirConst::Int(i32_ty, 0));
        let mv_ver_2 = self.air.md_value(i32_ty, c_ver_2);
        let mv_ver_3 = self.air.md_value(i32_ty, c_ver_3);
        let mv_ver_0 = self.air.md_value(i32_ty, c_ver_0);
        let air_ver = self.air.md_node(vec![Some(mv_ver_2), Some(mv_ver_3), Some(mv_ver_0)]);
        self.air.add_named_md("air.version", vec![air_ver]);
        let ms_metal = self.air.md_string("Metal");
        let lang_ver = self.air.md_node(vec![
            Some(ms_metal),
            Some(mv_ver_2),
            Some(mv_ver_3),
            Some(mv_ver_0),
        ]);
        self.air.add_named_md("air.language_version", vec![lang_ver]);

        if !vertex_roots.is_empty() {
            self.air.add_named_md("air.vertex", vertex_roots);
        }
        if !fragment_roots.is_empty() {
            self.air.add_named_md("air.fragment", fragment_roots);
        }

        // Compute final module_val_base (all functions + all module constants) and finalize functions
        let module_val_base = self.air.func_count() + self.global_const_count();
        for fb in built_fns {
            let fn_idx = fb.fn_idx;
            let (num_blocks, local_consts, insts) = fb.finalize(module_val_base);
            let f = self.air.func_mut(fn_idx);
            f.num_blocks = num_blocks;
            f.local_consts = local_consts;
            f.insts = insts;
        }

        Ok(self.air.emit())
    }

    fn global_const_count(&self) -> u32 {
        // Compute via AirModule helper
        self.air_global_const_count()
    }

    fn air_global_const_count(&self) -> u32 {
        // We'll expose a method on AirModule for this; for now see below.
        self.air.global_const_count()
    }

    // ---- Helper emitters ----

    fn const_i32(&mut self, fb: &mut FnBuilder, v: i64) -> u32 {
        let ty = self.air.ty_i32();
        fb.const_val(AirConst::Int(ty, v))
    }

    fn const_i1(&mut self, fb: &mut FnBuilder, v: bool) -> u32 {
        let ty = self.air.ty_i1();
        fb.const_val(AirConst::Int(ty, i64::from(v)))
    }

    fn const_f32(&mut self, fb: &mut FnBuilder, v: f32) -> u32 {
        let ty = self.air.ty_float();
        fb.const_val(AirConst::Float32(ty, v.to_bits()))
    }

    fn const_half(&mut self, fb: &mut FnBuilder, v: f32) -> u32 {
        let ty = self.air.ty_half();
        fb.const_val(AirConst::Half16(ty, f32_to_f16_bits(v)))
    }

    fn emit_zero_const(&mut self, fb: &mut FnBuilder, ty: &MslType) -> Result<u32, String> {
        let aty = self.lower_type(ty)?;
        Ok(fb.const_val(AirConst::Null(aty)))
    }

    fn emit_alloca(&mut self, fb: &mut FnBuilder, ty: &MslType) -> Result<u32, String> {
        let aty = self.lower_type(ty)?;
        let i32_ty = self.air.ty_i32();
        let c1 = fb.const_val(AirConst::Int(i32_ty, 1));
        Ok(fb.emit(AirInst::Alloca {
            ty: aty,
            count_ty: i32_ty,
            count_val: c1,
            align: AirAlign::Align4,
        }))
    }

    fn emit_load(&mut self, fb: &mut FnBuilder, ptr: u32, ty: &MslType) -> Result<u32, String> {
        match ty {
            MslType::Mat(sc, cols, rows) => {
                let agg_ty = self.lower_type(ty)?;
                let i32_ty = self.air.ty_i32();
                let c0 = fb.const_val(AirConst::Int(i32_ty, 0));
                let col_ty = MslType::Vec(*sc, *rows);
                let mut agg = fb.const_val(AirConst::Undef(agg_ty));
                for c in 0..*cols {
                    let ci = fb.const_val(AirConst::Int(i32_ty, c as i64));
                    let col_ptr = fb.emit(AirInst::Gep {
                        inbounds: true,
                        src_ty: agg_ty,
                        base: ptr,
                        indices: vec![c0, ci],
                    });
                    let col_val = self.emit_load(fb, col_ptr, &col_ty)?;
                    agg = fb.emit(AirInst::InsertValue {
                        agg,
                        val: col_val,
                        indices: vec![c as u32],
                    });
                }
                Ok(agg)
            }
            MslType::Array(elem, len) => {
                let agg_ty = self.lower_type(ty)?;
                let i32_ty = self.air.ty_i32();
                let c0 = fb.const_val(AirConst::Int(i32_ty, 0));
                let mut agg = fb.const_val(AirConst::Undef(agg_ty));
                for i in 0..*len {
                    let ci = fb.const_val(AirConst::Int(i32_ty, i as i64));
                    let eptr = fb.emit(AirInst::Gep {
                        inbounds: true,
                        src_ty: agg_ty,
                        base: ptr,
                        indices: vec![c0, ci],
                    });
                    let eval = self.emit_load(fb, eptr, elem)?;
                    agg = fb.emit(AirInst::InsertValue {
                        agg,
                        val: eval,
                        indices: vec![i as u32],
                    });
                }
                Ok(agg)
            }
            MslType::Struct(name) => {
                let agg_ty = self.lower_type(ty)?;
                let field_tys: Vec<MslType> = self
                    .structs
                    .get(name)
                    .ok_or_else(|| format!("unknown struct '{name}'"))?
                    .fields
                    .iter()
                    .map(|f| f.ty.clone())
                    .collect();
                let i32_ty = self.air.ty_i32();
                let c0 = fb.const_val(AirConst::Int(i32_ty, 0));
                let mut agg = fb.const_val(AirConst::Undef(agg_ty));
                for (i, fty) in field_tys.iter().enumerate() {
                    let ci = fb.const_val(AirConst::Int(i32_ty, i as i64));
                    let fptr = fb.emit(AirInst::Gep {
                        inbounds: true,
                        src_ty: agg_ty,
                        base: ptr,
                        indices: vec![c0, ci],
                    });
                    let fval = self.emit_load(fb, fptr, fty)?;
                    agg = fb.emit(AirInst::InsertValue {
                        agg,
                        val: fval,
                        indices: vec![i as u32],
                    });
                }
                Ok(agg)
            }
            _ => {
                let aty = self.lower_type(ty)?;
                Ok(fb.emit(AirInst::Load {
                    ptr,
                    ty: aty,
                    align: AirAlign::Align1,
                }))
            }
        }
    }

    fn emit_store(&mut self, fb: &mut FnBuilder, ptr: u32, val: u32, ty: &MslType) -> Result<(), String> {
        match ty {
            MslType::Mat(sc, cols, rows) => {
                let agg_ty = self.lower_type(ty)?;
                let i32_ty = self.air.ty_i32();
                let c0 = fb.const_val(AirConst::Int(i32_ty, 0));
                let col_ty = MslType::Vec(*sc, *rows);
                for c in 0..*cols {
                    let ci = fb.const_val(AirConst::Int(i32_ty, c as i64));
                    let col_ptr = fb.emit(AirInst::Gep {
                        inbounds: true,
                        src_ty: agg_ty,
                        base: ptr,
                        indices: vec![c0, ci],
                    });
                    let col_val = fb.emit(AirInst::ExtractValue {
                        agg: val,
                        indices: vec![c as u32],
                    });
                    self.emit_store(fb, col_ptr, col_val, &col_ty)?;
                }
                Ok(())
            }
            MslType::Array(elem, len) => {
                let agg_ty = self.lower_type(ty)?;
                let i32_ty = self.air.ty_i32();
                let c0 = fb.const_val(AirConst::Int(i32_ty, 0));
                for i in 0..*len {
                    let ci = fb.const_val(AirConst::Int(i32_ty, i as i64));
                    let eptr = fb.emit(AirInst::Gep {
                        inbounds: true,
                        src_ty: agg_ty,
                        base: ptr,
                        indices: vec![c0, ci],
                    });
                    let eval = fb.emit(AirInst::ExtractValue {
                        agg: val,
                        indices: vec![i as u32],
                    });
                    self.emit_store(fb, eptr, eval, elem)?;
                }
                Ok(())
            }
            MslType::Struct(name) => {
                let agg_ty = self.lower_type(ty)?;
                let field_tys: Vec<MslType> = self
                    .structs
                    .get(name)
                    .ok_or_else(|| format!("unknown struct '{name}'"))?
                    .fields
                    .iter()
                    .map(|f| f.ty.clone())
                    .collect();
                let i32_ty = self.air.ty_i32();
                let c0 = fb.const_val(AirConst::Int(i32_ty, 0));
                for (i, fty) in field_tys.iter().enumerate() {
                    let ci = fb.const_val(AirConst::Int(i32_ty, i as i64));
                    let fptr = fb.emit(AirInst::Gep {
                        inbounds: true,
                        src_ty: agg_ty,
                        base: ptr,
                        indices: vec![c0, ci],
                    });
                    let fval = fb.emit(AirInst::ExtractValue {
                        agg: val,
                        indices: vec![i as u32],
                    });
                    self.emit_store(fb, fptr, fval, fty)?;
                }
                Ok(())
            }
            _ => {
                fb.emit(AirInst::Store {
                    ptr,
                    val,
                    align: AirAlign::Align1,
                });
                Ok(())
            }
        }
    }

    // ---- Statements ----

    fn emit_stmt(&mut self, fb: &mut FnBuilder, stmt: &Stmt) -> Result<(), String> {
        if fb.cur_terminated {
            return Ok(());
        }
        match stmt {
            Stmt::Block(stmts) => {
                fb.push_scope();
                for s in stmts {
                    self.emit_stmt(fb, s)?;
                }
                fb.pop_scope();
            }
            Stmt::VarDecl { ty, name, init } => {
                let ptr = self.emit_alloca(fb, ty)?;
                if let Some(expr) = init {
                    let v = self.emit_expr_as(fb, expr, ty)?;
                    self.emit_store(fb, ptr, v.val, ty)?;
                } else {
                    let z = self.emit_zero_const(fb, ty)?;
                    self.emit_store(fb, ptr, z, ty)?;
                }
                fb.define_var(
                    name.clone(),
                    LocalVar { ptr, ty: ty.clone(), is_direct_val: false },
                );
            }
            Stmt::Expr(e) => {
                let _ = self.emit_expr(fb, e)?;
            }
            Stmt::Return(opt) => {
                if let Some(e) = opt {
                    let ret_ty = fb.ret_msl_ty.clone();
                    let v = self.emit_expr_as(fb, e, &ret_ty)?;
                    let ret_val = if fb.ret_is_packed_struct {
                        // Convert non-packed struct value to packed <{ ... }>
                        if let MslType::Struct(st_name) = &ret_ty {
                            let st = *self.structs.get(st_name).ok_or("unknown return struct")?;
                            let mut field_tys = Vec::new();
                            for fld in &st.fields {
                                field_tys.push(self.lower_type(&fld.ty)?);
                            }
                            let packed_ty = self.air.ty_struct(true, field_tys);
                            let mut acc = fb.const_val(AirConst::Undef(packed_ty));
                            for i in 0..st.fields.len() {
                                let fv = fb.emit(AirInst::ExtractValue {
                                    agg: v.val,
                                    indices: vec![i as u32],
                                });
                                acc = fb.emit(AirInst::InsertValue {
                                    agg: acc,
                                    val: fv,
                                    indices: vec![i as u32],
                                });
                            }
                            acc
                        } else {
                            v.val
                        }
                    } else if let Some(fi) = fb.ret_single_field_idx {
                        fb.emit(AirInst::ExtractValue {
                            agg: v.val,
                            indices: vec![fi as u32],
                        })
                    } else {
                        v.val
                    };
                    fb.emit(AirInst::Ret { val: Some(ret_val) });
                } else {
                    fb.emit(AirInst::Ret { val: None });
                }
            }
            Stmt::Discard => {
                let void_ty = self.air.ty_void();
                let (callee, fn_ty) = self.declare_intrinsic("air.discard_fragment", void_ty, vec![]);
                fb.emit(AirInst::Call { fn_ty, callee, args: vec![], is_void: true });
            }
            Stmt::If { cond, then_br, else_br } => {
                let c = self.emit_cond(fb, cond)?;
                let then_bb = fb.new_block();
                if let Some(eb) = else_br {
                    let else_bb = fb.new_block();
                    fb.emit(AirInst::CondBr {
                        cond: c,
                        true_bb: then_bb as u32,
                        false_bb: else_bb as u32,
                    });
                    fb.switch_to(then_bb);
                    self.emit_stmt(fb, then_br)?;
                    let then_end_bb = fb.cur_bb;
                    let then_term = fb.cur_terminated;

                    fb.switch_to(else_bb);
                    self.emit_stmt(fb, eb)?;
                    let else_end_bb = fb.cur_bb;
                    let else_term = fb.cur_terminated;

                    if !then_term || !else_term {
                        let merge_bb = fb.new_block();
                        if !then_term {
                            fb.switch_to(then_end_bb);
                            fb.emit(AirInst::Br { dest_bb: merge_bb as u32 });
                        }
                        if !else_term {
                            fb.switch_to(else_end_bb);
                            fb.emit(AirInst::Br { dest_bb: merge_bb as u32 });
                        }
                        fb.switch_to(merge_bb);
                    }
                } else {
                    // Create merge_bb AFTER emitting then_bb? Wait: CondBr needs false_bb ID now!
                    // Because FnBuilder uses sequential block emission, we only need merge_bb's ID
                    // and then switch_to(merge_bb) after then_bb finishes — no instruction in merge_bb
                    // is emitted before then_bb finishes! Wait: instructions in then_bb will be emitted
                    // into blocks[then_bb], and merge_bb (blocks[merge_bb]) is empty until after then_bb.
                    // In finalize(), blocks[then_bb] comes before blocks[merge_bb] ONLY IF then_bb < merge_bb!
                    // Here then_bb = N, merge_bb = N + 1, so then_bb < merge_bb is guaranteed!
                    let merge_bb = fb.new_block();
                    fb.emit(AirInst::CondBr {
                        cond: c,
                        true_bb: then_bb as u32,
                        false_bb: merge_bb as u32,
                    });
                    fb.switch_to(then_bb);
                    self.emit_stmt(fb, then_br)?;
                    if !fb.cur_terminated {
                        fb.emit(AirInst::Br { dest_bb: merge_bb as u32 });
                    }
                    fb.switch_to(merge_bb);
                }
            }
            Stmt::While { cond, body } => {
                let cond_bb = fb.new_block();
                let body_bb = fb.new_block();
                let exit_bb = fb.new_block();
                fb.emit(AirInst::Br { dest_bb: cond_bb as u32 });

                fb.switch_to(cond_bb);
                let c = self.emit_cond(fb, cond)?;
                fb.emit(AirInst::CondBr {
                    cond: c,
                    true_bb: body_bb as u32,
                    false_bb: exit_bb as u32,
                });

                fb.switch_to(body_bb);
                fb.loop_stack.push((cond_bb, exit_bb));
                self.emit_stmt(fb, body)?;
                fb.loop_stack.pop();
                if !fb.cur_terminated {
                    fb.emit(AirInst::Br { dest_bb: cond_bb as u32 });
                }

                fb.switch_to(exit_bb);
            }
            Stmt::DoWhile { body, cond } => {
                let body_bb = fb.new_block();
                let cond_bb = fb.new_block();
                let exit_bb = fb.new_block();
                fb.emit(AirInst::Br { dest_bb: body_bb as u32 });

                fb.switch_to(body_bb);
                fb.loop_stack.push((cond_bb, exit_bb));
                self.emit_stmt(fb, body)?;
                fb.loop_stack.pop();
                if !fb.cur_terminated {
                    fb.emit(AirInst::Br { dest_bb: cond_bb as u32 });
                }

                fb.switch_to(cond_bb);
                let c = self.emit_cond(fb, cond)?;
                fb.emit(AirInst::CondBr {
                    cond: c,
                    true_bb: body_bb as u32,
                    false_bb: exit_bb as u32,
                });

                fb.switch_to(exit_bb);
            }
            Stmt::Switch { cond, cases } => {
                let cv = self.emit_expr_as(fb, cond, &MslType::Scalar(ScalarTy::Int))?;
                let exit_bb = fb.new_block();
                let case_bbs: Vec<usize> = (0..cases.len()).map(|_| fb.new_block()).collect();
                let mut default_bb = exit_bb;
                for (i, c) in cases.iter().enumerate() {
                    if c.labels.iter().any(|l| l.is_none()) {
                        default_bb = case_bbs[i];
                    }
                }
                for (i, c) in cases.iter().enumerate() {
                    for val in c.labels.iter().flatten() {
                        let next_check = fb.new_block();
                        let k = self.const_i32(fb, *val);
                        let eq = fb.emit(AirInst::Cmp {
                            pred: CmpPred::ICmpEq,
                            lhs: cv.val,
                            rhs: k,
                        });
                        fb.emit(AirInst::CondBr {
                            cond: eq,
                            true_bb: case_bbs[i] as u32,
                            false_bb: next_check as u32,
                        });
                        fb.switch_to(next_check);
                    }
                }
                if !fb.cur_terminated {
                    fb.emit(AirInst::Br { dest_bb: default_bb as u32 });
                }
                let outer_cont = fb.loop_stack.last().map(|&(c, _)| c).unwrap_or(exit_bb);
                fb.loop_stack.push((outer_cont, exit_bb));
                for (i, c) in cases.iter().enumerate() {
                    fb.switch_to(case_bbs[i]);
                    fb.push_scope();
                    for s in &c.body {
                        if fb.cur_terminated {
                            break;
                        }
                        self.emit_stmt(fb, s)?;
                    }
                    fb.pop_scope();
                    if !fb.cur_terminated {
                        let fallthrough = if i + 1 < case_bbs.len() {
                            case_bbs[i + 1]
                        } else {
                            exit_bb
                        };
                        fb.emit(AirInst::Br { dest_bb: fallthrough as u32 });
                    }
                }
                fb.loop_stack.pop();
                fb.switch_to(exit_bb);
            }
            Stmt::For { init, cond, step, body } => {
                fb.push_scope();
                if let Some(i) = init {
                    if let Stmt::Block(stmts) = i.as_ref() {
                        for s in stmts {
                            if fb.cur_terminated {
                                break;
                            }
                            self.emit_stmt(fb, s)?;
                        }
                    } else {
                        self.emit_stmt(fb, i)?;
                    }
                }
                let cond_bb = fb.new_block();
                let body_bb = fb.new_block();
                let step_bb = fb.new_block();
                let exit_bb = fb.new_block();
                fb.emit(AirInst::Br { dest_bb: cond_bb as u32 });

                fb.switch_to(cond_bb);
                if let Some(ce) = cond {
                    let c = self.emit_cond(fb, ce)?;
                    fb.emit(AirInst::CondBr {
                        cond: c,
                        true_bb: body_bb as u32,
                        false_bb: exit_bb as u32,
                    });
                } else {
                    fb.emit(AirInst::Br { dest_bb: body_bb as u32 });
                }

                fb.switch_to(body_bb);
                fb.loop_stack.push((step_bb, exit_bb));
                self.emit_stmt(fb, body)?;
                fb.loop_stack.pop();
                if !fb.cur_terminated {
                    fb.emit(AirInst::Br { dest_bb: step_bb as u32 });
                }

                fb.switch_to(step_bb);
                if let Some(se) = step {
                    let _ = self.emit_expr(fb, se)?;
                }
                if !fb.cur_terminated {
                    fb.emit(AirInst::Br { dest_bb: cond_bb as u32 });
                }

                fb.switch_to(exit_bb);
                fb.pop_scope();
            }
            Stmt::Break => {
                if let Some(&(_, exit_bb)) = fb.loop_stack.last() {
                    fb.emit(AirInst::Br { dest_bb: exit_bb as u32 });
                }
            }
            Stmt::Continue => {
                if let Some(&(cont_bb, _)) = fb.loop_stack.last() {
                    fb.emit(AirInst::Br { dest_bb: cont_bb as u32 });
                }
            }
        }
        Ok(())
    }

    fn emit_cond(&mut self, fb: &mut FnBuilder, expr: &Expr) -> Result<u32, String> {
        let v = self.emit_expr(fb, expr)?;
        self.coerce_to_bool(fb, v)
    }

    fn coerce_to_bool(&mut self, fb: &mut FnBuilder, v: TypedVal) -> Result<u32, String> {
        match &v.ty {
            MslType::Scalar(ScalarTy::Bool) => Ok(v.val),
            MslType::Scalar(ScalarTy::Float) => {
                let z = self.const_f32(fb, 0.0);
                Ok(fb.emit(AirInst::Cmp { pred: CmpPred::FCmpOne, lhs: v.val, rhs: z }))
            }
            MslType::Scalar(ScalarTy::Half) => {
                let z = self.const_half(fb, 0.0);
                Ok(fb.emit(AirInst::Cmp { pred: CmpPred::FCmpOne, lhs: v.val, rhs: z }))
            }
            MslType::Scalar(ScalarTy::Int | ScalarTy::UInt) => {
                let z = self.const_i32(fb, 0);
                Ok(fb.emit(AirInst::Cmp { pred: CmpPred::ICmpNe, lhs: v.val, rhs: z }))
            }
            _ => Err(format!("cannot coerce {:?} to bool", v.ty)),
        }
    }

    // ---- Expressions ----

    fn emit_expr_as(&mut self, fb: &mut FnBuilder, expr: &Expr, target: &MslType) -> Result<TypedVal, String> {
        if let Expr::InitList(items) = expr {
            return self.emit_init_list(fb, items, target);
        }
        let v = self.emit_expr(fb, expr)?;
        self.convert_val(fb, v, target)
    }

    fn emit_init_list(&mut self, fb: &mut FnBuilder, items: &[Expr], target: &MslType) -> Result<TypedVal, String> {
        match target {
            MslType::Struct(st_name) => {
                let st = *self.structs.get(st_name).ok_or_else(|| format!("unknown struct '{st_name}'"))?;
                let aty = self.lower_type(target)?;
                let mut acc = fb.const_val(AirConst::Null(aty));
                for (i, fld) in st.fields.iter().enumerate() {
                    if let Some(item) = items.get(i) {
                        let fv = self.emit_expr_as(fb, item, &fld.ty)?;
                        acc = fb.emit(AirInst::InsertValue { agg: acc, val: fv.val, indices: vec![i as u32] });
                    }
                }
                Ok(TypedVal { val: acc, ty: target.clone() })
            }
            MslType::Array(elem_ty, n) => {
                let aty = self.lower_type(target)?;
                let mut acc = fb.const_val(AirConst::Null(aty));
                for i in 0..*n {
                    if let Some(item) = items.get(i) {
                        let ev = self.emit_expr_as(fb, item, elem_ty)?;
                        acc = fb.emit(AirInst::InsertValue { agg: acc, val: ev.val, indices: vec![i as u32] });
                    }
                }
                Ok(TypedVal { val: acc, ty: target.clone() })
            }
            MslType::Vec(sc, n) => self.emit_vec_ctor(fb, sc, *n, items),
            MslType::Mat(sc, cols, rows) => self.emit_mat_ctor(fb, sc, *cols, *rows, items),
            _ => {
                if let Some(first) = items.first() {
                    self.emit_expr_as(fb, first, target)
                } else {
                    let z = self.emit_zero_const(fb, target)?;
                    Ok(TypedVal { val: z, ty: target.clone() })
                }
            }
        }
    }

    /// Purely inspect whether `expr` is an addressable lvalue and return its pointee type
    /// without emitting any IR instructions or evaluating sub-expressions.
    fn peek_lvalue_type(&self, fb: &FnBuilder, expr: &Expr) -> Option<MslType> {
        match expr {
            Expr::Ident(name) => fb.lookup_var(name).map(|var| match &var.ty {
                MslType::Ptr(_, inner) | MslType::Ref(_, inner) => (**inner).clone(),
                other => other.clone(),
            }),
            Expr::Member(base, field) => {
                let bty = self.peek_lvalue_type(fb, base)?;
                if let MslType::Struct(st_name) = bty {
                    let st = self.structs.get(&st_name)?;
                    st.fields
                        .iter()
                        .find(|f| f.name == *field)
                        .map(|f| f.ty.clone())
                } else {
                    None
                }
            }
            Expr::Index(base, _) => {
                let bty = self.peek_lvalue_type(fb, base)?;
                Some(match bty {
                    MslType::Ptr(_, elem) | MslType::Array(elem, _) => (*elem).clone(),
                    MslType::Mat(sc, _, rows) => MslType::Vec(sc, rows),
                    MslType::Vec(sc, _) => MslType::Scalar(sc),
                    other => other,
                })
            }
            _ => None,
        }
    }

    fn expr_has_side_effects(&self, expr: &Expr) -> bool {
        match expr {
            Expr::Call(_, _)
            | Expr::MethodCall(_, _, _)
            | Expr::Unary(
                UnaryOp::PreInc | UnaryOp::PreDec | UnaryOp::PostInc | UnaryOp::PostDec,
                _,
            )
            | Expr::Binary(
                BinaryOp::Assign
                | BinaryOp::AddAssign
                | BinaryOp::SubAssign
                | BinaryOp::MulAssign
                | BinaryOp::DivAssign
                | BinaryOp::RemAssign,
                _,
                _,
            ) => true,
            Expr::IntLit(_, _) | Expr::FloatLit(_, _) | Expr::BoolLit(_) | Expr::Ident(_) => {
                false
            }
            Expr::Unary(_, e)
            | Expr::Cast(_, e)
            | Expr::Bitcast(_, e)
            | Expr::Member(e, _) => self.expr_has_side_effects(e),
            Expr::Binary(_, l, r) | Expr::Index(l, r) => {
                self.expr_has_side_effects(l) || self.expr_has_side_effects(r)
            }
            Expr::Ternary(c, t, f) => {
                self.expr_has_side_effects(c)
                    || self.expr_has_side_effects(t)
                    || self.expr_has_side_effects(f)
            }
            Expr::StructLit(_, fields) => fields.iter().any(|(_, e)| self.expr_has_side_effects(e)),
            Expr::InitList(items) | Expr::Comma(items) => {
                items.iter().any(|e| self.expr_has_side_effects(e))
            }
        }
    }

    fn infer_expr_type(&self, fb: &FnBuilder, expr: &Expr) -> Option<MslType> {
        match expr {
            Expr::IntLit(_, is_u) => Some(MslType::Scalar(if *is_u {
                ScalarTy::UInt
            } else {
                ScalarTy::Int
            })),
            Expr::FloatLit(_, is_h) => Some(MslType::Scalar(if *is_h {
                ScalarTy::Half
            } else {
                ScalarTy::Float
            })),
            Expr::BoolLit(_) => Some(MslType::Scalar(ScalarTy::Bool)),
            Expr::Ident(name) => {
                if let Some(var) = fb.lookup_var(name) {
                    return Some(match &var.ty {
                        MslType::Ref(_, inner) => (**inner).clone(),
                        other => other.clone(),
                    });
                }
                self.globals.get(name).map(|g| g.ty.clone())
            }
            Expr::Cast(ty, _) | Expr::Bitcast(ty, _) => Some(ty.clone()),
            Expr::StructLit(st, _) => Some(MslType::Struct(st.clone())),
            Expr::Member(base, field) => {
                let bty = self.infer_expr_type(fb, base)?;
                match bty {
                    MslType::Struct(st_name) => self
                        .structs
                        .get(&st_name)?
                        .fields
                        .iter()
                        .find(|f| f.name == *field)
                        .map(|f| f.ty.clone()),
                    MslType::Vec(sc, n) => {
                        let lanes = parse_swizzle(field, n).ok()?;
                        Some(if lanes.len() == 1 {
                            MslType::Scalar(sc)
                        } else {
                            MslType::Vec(sc, lanes.len() as u8)
                        })
                    }
                    MslType::Scalar(sc) => {
                        let lanes = parse_swizzle(field, 1).ok()?;
                        Some(if lanes.len() == 1 {
                            MslType::Scalar(sc)
                        } else {
                            MslType::Vec(sc, lanes.len() as u8)
                        })
                    }
                    _ => None,
                }
            }
            Expr::Index(base, _) => {
                let bty = self.infer_expr_type(fb, base)?;
                match bty {
                    MslType::Ptr(_, elem) | MslType::Array(elem, _) => Some((*elem).clone()),
                    MslType::Mat(sc, _, rows) => Some(MslType::Vec(sc, rows)),
                    MslType::Vec(sc, _) => Some(MslType::Scalar(sc)),
                    _ => None,
                }
            }
            Expr::Unary(op, inner) => {
                if matches!(op, UnaryOp::Not) {
                    Some(MslType::Scalar(ScalarTy::Bool))
                } else {
                    self.infer_expr_type(fb, inner)
                }
            }
            Expr::Binary(op, lhs, rhs) => match op {
                BinaryOp::Assign
                | BinaryOp::AddAssign
                | BinaryOp::SubAssign
                | BinaryOp::MulAssign
                | BinaryOp::DivAssign
                | BinaryOp::RemAssign => self.infer_expr_type(fb, lhs),
                BinaryOp::LogAnd | BinaryOp::LogOr => Some(MslType::Scalar(ScalarTy::Bool)),
                BinaryOp::Lt
                | BinaryOp::Le
                | BinaryOp::Gt
                | BinaryOp::Ge
                | BinaryOp::Eq
                | BinaryOp::Ne => {
                    let lt = self.infer_expr_type(fb, lhs)?;
                    let rt = self.infer_expr_type(fb, rhs)?;
                    let target = common_type(&lt, &rt);
                    Some(match target {
                        MslType::Vec(_, n) => MslType::Vec(ScalarTy::Bool, n),
                        _ => MslType::Scalar(ScalarTy::Bool),
                    })
                }
                _ => {
                    let lt = self.infer_expr_type(fb, lhs)?;
                    let rt = self.infer_expr_type(fb, rhs)?;
                    if *op == BinaryOp::Mul {
                        match (&lt, &rt) {
                            (MslType::Mat(sm, _, rows), MslType::Vec(sv, _)) => {
                                return Some(MslType::Vec(promote_scalar(sm, sv), *rows));
                            }
                            (MslType::Vec(sv, _), MslType::Mat(sm, cols, _)) => {
                                return Some(MslType::Vec(promote_scalar(sm, sv), *cols));
                            }
                            (MslType::Mat(s1, _, r1), MslType::Mat(s2, c2, _)) => {
                                return Some(MslType::Mat(promote_scalar(s1, s2), *c2, *r1));
                            }
                            _ => {}
                        }
                    }
                    Some(common_type(&lt, &rt))
                }
            },
            Expr::Ternary(_, t, f) => {
                let tt = self.infer_expr_type(fb, t)?;
                let ft = self.infer_expr_type(fb, f)?;
                Some(common_type(&tt, &ft))
            }
            Expr::Comma(items) => items.last().and_then(|e| self.infer_expr_type(fb, e)),
            Expr::Call(name, args) => {
                if let Some(ty) = parse_builtin_type(name) {
                    return Some(ty);
                }
                if let Some((_, _, decl)) = self.user_funcs.get(name) {
                    return Some(decl.ret_ty.clone());
                }
                if matches!(
                    name.as_str(),
                    "min" | "max" | "clamp" | "mix" | "step" | "smoothstep" | "fma" | "pow"
                        | "atan2" | "fmod"
                ) && args.len() >= 2
                {
                    let mut ty = self.infer_expr_type(fb, &args[0])?;
                    for arg in &args[1..] {
                        ty = common_type(&ty, &self.infer_expr_type(fb, arg)?);
                    }
                    return Some(ty);
                }
                if matches!(name.as_str(), "select") && args.len() >= 2 {
                    let a = self.infer_expr_type(fb, &args[0])?;
                    let b = self.infer_expr_type(fb, &args[1])?;
                    return Some(common_type(&a, &b));
                }
                args.first().and_then(|a| self.infer_expr_type(fb, a))
            }
            Expr::MethodCall(_, _, _) | Expr::InitList(_) => None,
        }
    }

    /// Resolve an lvalue expression to `(ptr, pointee_ty)` or handle swizzle assignment separately.
    fn emit_lvalue_ptr(&mut self, fb: &mut FnBuilder, expr: &Expr) -> Result<(u32, MslType), String> {
        match expr {
            Expr::Ident(name) => {
                let var = fb
                    .lookup_var(name)
                    .ok_or_else(|| format!("unknown variable '{name}'"))?;
                match &var.ty {
                    MslType::Ptr(_, inner) | MslType::Ref(_, inner) => {
                        Ok((var.ptr, (**inner).clone()))
                    }
                    _ => Ok((var.ptr, var.ty)),
                }
            }
            Expr::Member(base, field) => {
                let (bptr, bty) = self.emit_lvalue_ptr(fb, base)?;
                if let MslType::Struct(st_name) = &bty {
                    let st = *self.structs.get(st_name).ok_or_else(|| format!("unknown struct '{st_name}'"))?;
                    let (fi, fdecl) = st
                        .fields
                        .iter()
                        .enumerate()
                        .find(|(_, f)| f.name == *field)
                        .ok_or_else(|| format!("struct '{st_name}' has no field '{field}'"))?;
                    let st_aty = self.lower_type(&bty)?;
                    let c0 = self.const_i32(fb, 0);
                    let cfi = self.const_i32(fb, fi as i64);
                    let fptr = fb.emit(AirInst::Gep {
                        inbounds: true,
                        src_ty: st_aty,
                        base: bptr,
                        indices: vec![c0, cfi],
                    });
                    return Ok((fptr, fdecl.ty.clone()));
                }
                Err(format!("cannot take field '{field}' lvalue of {:?}", bty))
            }
            Expr::Index(base, idx_expr) => {
                let (bptr, bty) = self.emit_lvalue_ptr(fb, base)?;
                let idx_v = self.emit_expr(fb, idx_expr)?;
                let idx_i32 = self.convert_val(fb, idx_v, &MslType::Scalar(ScalarTy::Int))?;
                match &bty {
                    MslType::Ptr(_, elem_ty) => {
                        let ptr_val = self.emit_load(fb, bptr, &bty)?;
                        let elem_aty = self.lower_type(elem_ty)?;
                        let eptr = fb.emit(AirInst::Gep {
                            inbounds: true,
                            src_ty: elem_aty,
                            base: ptr_val,
                            indices: vec![idx_i32.val],
                        });
                        Ok((eptr, (**elem_ty).clone()))
                    }
                    MslType::Array(elem_ty, _) => {
                        let arr_aty = self.lower_type(&bty)?;
                        let c0 = self.const_i32(fb, 0);
                        let eptr = fb.emit(AirInst::Gep {
                            inbounds: true,
                            src_ty: arr_aty,
                            base: bptr,
                            indices: vec![c0, idx_i32.val],
                        });
                        Ok((eptr, (**elem_ty).clone()))
                    }
                    MslType::Mat(sc, _, rows) => {
                        let mat_aty = self.lower_type(&bty)?;
                        let c0 = self.const_i32(fb, 0);
                        let col_ptr = fb.emit(AirInst::Gep {
                            inbounds: true,
                            src_ty: mat_aty,
                            base: bptr,
                            indices: vec![c0, idx_i32.val],
                        });
                        Ok((col_ptr, MslType::Vec(*sc, *rows)))
                    }
                    MslType::Vec(sc, _) => {
                        let vec_aty = self.lower_type(&bty)?;
                        let c0 = self.const_i32(fb, 0);
                        let eptr = fb.emit(AirInst::Gep {
                            inbounds: true,
                            src_ty: vec_aty,
                            base: bptr,
                            indices: vec![c0, idx_i32.val],
                        });
                        Ok((eptr, MslType::Scalar(*sc)))
                    }
                    _ => {
                        // Pointer indexing `ptr[i]`
                        let elem_aty = self.lower_type(&bty)?;
                        let eptr = fb.emit(AirInst::Gep {
                            inbounds: true,
                            src_ty: elem_aty,
                            base: bptr,
                            indices: vec![idx_i32.val],
                        });
                        Ok((eptr, bty))
                    }
                }
            }
            _ => Err(format!("expression is not assignable: {expr:?}")),
        }
    }

    fn emit_expr(&mut self, fb: &mut FnBuilder, expr: &Expr) -> Result<TypedVal, String> {
        match expr {
            Expr::IntLit(v, is_u) => {
                let c = self.const_i32(fb, *v);
                Ok(TypedVal {
                    val: c,
                    ty: MslType::Scalar(if *is_u { ScalarTy::UInt } else { ScalarTy::Int }),
                })
            }
            Expr::FloatLit(v, is_half) => {
                if *is_half {
                    let c = self.const_half(fb, *v as f32);
                    Ok(TypedVal { val: c, ty: MslType::Scalar(ScalarTy::Half) })
                } else {
                    let c = self.const_f32(fb, *v as f32);
                    Ok(TypedVal { val: c, ty: MslType::Scalar(ScalarTy::Float) })
                }
            }
            Expr::BoolLit(b) => {
                let c = self.const_i1(fb, *b);
                Ok(TypedVal { val: c, ty: MslType::Scalar(ScalarTy::Bool) })
            }
            Expr::Comma(exprs) => {
                let mut last = None;
                for e in exprs {
                    last = Some(self.emit_expr(fb, e)?);
                }
                last.ok_or_else(|| "empty comma expression".to_owned())
            }
            Expr::Ident(name) => {
                if let Some(var) = fb.lookup_var(name) {
                    if var.is_direct_val {
                        match &var.ty {
                            MslType::Ref(_, inner) => {
                                let v = self.emit_load(fb, var.ptr, inner)?;
                                Ok(TypedVal { val: v, ty: (**inner).clone() })
                            }
                            _ => Ok(TypedVal { val: var.ptr, ty: var.ty }),
                        }
                    } else {
                        let v = self.emit_load(fb, var.ptr, &var.ty)?;
                        Ok(TypedVal { val: v, ty: var.ty })
                    }
                } else if let Some(g) = self.globals.get(name).copied() {
                    self.emit_expr_as(fb, &g.init, &g.ty)
                } else {
                    Err(format!("unknown identifier '{name}'"))
                }
            }
            Expr::Cast(to_ty, inner) => {
                let v = self.emit_expr(fb, inner)?;
                self.convert_val(fb, v, to_ty)
            }
            Expr::Bitcast(to_ty, inner) => {
                let v = self.emit_expr(fb, inner)?;
                if v.ty == *to_ty {
                    Ok(v)
                } else {
                    let to_aty = self.lower_type(to_ty)?;
                    let cast = fb.emit(AirInst::Cast {
                        op: CastOpCode::Bitcast,
                        val: v.val,
                        to_ty: to_aty,
                    });
                    Ok(TypedVal {
                        val: cast,
                        ty: to_ty.clone(),
                    })
                }
            }
            Expr::Member(base, field) => {
                // Fast path: if base is a struct lvalue with this field, GEP directly
                // without speculative IR emission on non-struct bases (which could duplicate side effects).
                if let Some(MslType::Struct(st_name)) = self.peek_lvalue_type(fb, base) {
                    let has_field = self
                        .structs
                        .get(&st_name)
                        .is_some_and(|st| st.fields.iter().any(|f| f.name == *field));
                    if has_field {
                        let (bptr, bty) = self.emit_lvalue_ptr(fb, base)?;
                        let st = *self.structs.get(&st_name).ok_or_else(|| format!("unknown struct '{st_name}'"))?;
                        let (fi, fdecl) = st
                            .fields
                            .iter()
                            .enumerate()
                            .find(|(_, f)| f.name == *field)
                            .ok_or_else(|| format!("struct '{st_name}' has no field '{field}'"))?;
                        let st_aty = self.lower_type(&bty)?;
                        let c0 = self.const_i32(fb, 0);
                        let cfi = self.const_i32(fb, fi as i64);
                        let fptr = fb.emit(AirInst::Gep {
                            inbounds: true,
                            src_ty: st_aty,
                            base: bptr,
                            indices: vec![c0, cfi],
                        });
                        let v = self.emit_load(fb, fptr, &fdecl.ty)?;
                        return Ok(TypedVal { val: v, ty: fdecl.ty.clone() });
                    }
                }
                let bv = self.emit_expr(fb, base)?;
                match &bv.ty {
                    MslType::Struct(st_name) => {
                        let st = *self.structs.get(st_name).ok_or_else(|| format!("unknown struct '{st_name}'"))?;
                        let (fi, fdecl) = st
                            .fields
                            .iter()
                            .enumerate()
                            .find(|(_, f)| f.name == *field)
                            .ok_or_else(|| format!("struct '{st_name}' has no field '{field}'"))?;
                        let fv = fb.emit(AirInst::ExtractValue {
                            agg: bv.val,
                            indices: vec![fi as u32],
                        });
                        Ok(TypedVal { val: fv, ty: fdecl.ty.clone() })
                    }
                    MslType::Vec(sc, n) => self.emit_swizzle_read(fb, bv.val, sc, *n, field),
                    MslType::Scalar(sc) => {
                        // Scalar swizzle like `x.xxx`
                        let lanes = parse_swizzle(field, 1)?;
                        if lanes.len() == 1 {
                            Ok(bv)
                        } else {
                            self.splat_scalar(fb, bv.val, sc, lanes.len() as u8)
                        }
                    }
                    _ => Err(format!("cannot access member '{field}' on {:?}", bv.ty)),
                }
            }
            Expr::Index(base, idx_expr) => {
                if matches!(
                    self.peek_lvalue_type(fb, base),
                    Some(MslType::Array(_, _) | MslType::Mat(_, _, _))
                ) {
                    let (eptr, ety) = self.emit_lvalue_ptr(fb, expr)?;
                    let v = self.emit_load(fb, eptr, &ety)?;
                    return Ok(TypedVal { val: v, ty: ety });
                }
                let bv = self.emit_expr(fb, base)?;
                let idx_v = self.emit_expr(fb, idx_expr)?;
                let idx_i32 = self.convert_val(fb, idx_v, &MslType::Scalar(ScalarTy::Int))?;
                match &bv.ty {
                    MslType::Vec(sc, _) => {
                        let elt = fb.emit(AirInst::ExtractElement { vec: bv.val, idx: idx_i32.val });
                        Ok(TypedVal { val: elt, ty: MslType::Scalar(*sc) })
                    }
                    MslType::Mat(sc, _, rows) => {
                        // Constant index fast path on matrix rvalue
                        if let Expr::IntLit(col, _) = idx_expr.as_ref() {
                            let col_v = fb.emit(AirInst::ExtractValue {
                                agg: bv.val,
                                indices: vec![*col as u32],
                            });
                            return Ok(TypedVal { val: col_v, ty: MslType::Vec(*sc, *rows) });
                        }
                        // Dynamic index: spill matrix to temp alloca
                        let ptr = self.emit_alloca(fb, &bv.ty)?;
                        self.emit_store(fb, ptr, bv.val, &bv.ty)?;
                        let mat_aty = self.lower_type(&bv.ty)?;
                        let c0 = self.const_i32(fb, 0);
                        let col_ptr = fb.emit(AirInst::Gep {
                            inbounds: true,
                            src_ty: mat_aty,
                            base: ptr,
                            indices: vec![c0, idx_i32.val],
                        });
                        let col_ty = MslType::Vec(*sc, *rows);
                        let col_v = self.emit_load(fb, col_ptr, &col_ty)?;
                        Ok(TypedVal { val: col_v, ty: col_ty })
                    }
                    MslType::Ptr(_, elem) => {
                        let elem_aty = self.lower_type(elem)?;
                        let eptr = fb.emit(AirInst::Gep {
                            inbounds: true,
                            src_ty: elem_aty,
                            base: bv.val,
                            indices: vec![idx_i32.val],
                        });
                        let v = self.emit_load(fb, eptr, elem)?;
                        Ok(TypedVal { val: v, ty: (**elem).clone() })
                    }
                    _ => Err(format!("cannot index {:?}", bv.ty)),
                }
            }
            Expr::Unary(op, inner) => match op {
                UnaryOp::Neg => {
                    let v = self.emit_expr(fb, inner)?;
                    if is_float_ty(&v.ty) {
                        let neg = fb.emit(AirInst::FNeg { val: v.val });
                        Ok(TypedVal { val: neg, ty: v.ty })
                    } else {
                        let z = self.emit_zero_const(fb, &v.ty)?;
                        let neg = fb.emit(AirInst::BinOp { op: BinOpCode::Sub, lhs: z, rhs: v.val });
                        Ok(TypedVal { val: neg, ty: v.ty })
                    }
                }
                UnaryOp::Not => {
                    let c = self.emit_cond(fb, inner)?;
                    let c1 = self.const_i1(fb, true);
                    let inv = fb.emit(AirInst::BinOp { op: BinOpCode::Xor, lhs: c, rhs: c1 });
                    Ok(TypedVal { val: inv, ty: MslType::Scalar(ScalarTy::Bool) })
                }
                UnaryOp::BitNot => {
                    let v = self.emit_expr(fb, inner)?;
                    let all_ones = self.emit_int_splat(fb, &v.ty, -1)?;
                    let inv = fb.emit(AirInst::BinOp { op: BinOpCode::Xor, lhs: v.val, rhs: all_ones });
                    Ok(TypedVal { val: inv, ty: v.ty })
                }
                UnaryOp::PreInc | UnaryOp::PreDec | UnaryOp::PostInc | UnaryOp::PostDec => {
                    let (ptr, ty) = self.emit_lvalue_ptr(fb, inner)?;
                    let old = self.emit_load(fb, ptr, &ty)?;
                    let one = if is_float_ty(&ty) {
                        self.emit_float_splat(fb, &ty, 1.0)?
                    } else {
                        self.emit_int_splat(fb, &ty, 1)?
                    };
                    let bop = if matches!(op, UnaryOp::PreInc | UnaryOp::PostInc) {
                        BinOpCode::Add
                    } else {
                        BinOpCode::Sub
                    };
                    let new_v = fb.emit(AirInst::BinOp { op: bop, lhs: old, rhs: one });
                    self.emit_store(fb, ptr, new_v, &ty)?;
                    let ret = if matches!(op, UnaryOp::PreInc | UnaryOp::PreDec) { new_v } else { old };
                    Ok(TypedVal { val: ret, ty })
                }
            },
            Expr::Binary(op, lhs, rhs) => self.emit_binary(fb, *op, lhs, rhs),
            Expr::Ternary(cond, t_expr, f_expr) => {
                if self.expr_has_side_effects(t_expr) || self.expr_has_side_effects(f_expr) {
                    if let (Some(tt), Some(ft)) = (
                        self.infer_expr_type(fb, t_expr),
                        self.infer_expr_type(fb, f_expr),
                    ) {
                        let common = common_type(&tt, &ft);
                        let slot = self.emit_alloca(fb, &common)?;
                        let c = self.emit_cond(fb, cond)?;
                        let then_bb = fb.new_block();
                        let else_bb = fb.new_block();
                        let merge_bb = fb.new_block();
                        fb.emit(AirInst::CondBr {
                            cond: c,
                            true_bb: then_bb as u32,
                            false_bb: else_bb as u32,
                        });
                        fb.switch_to(then_bb);
                        let tv = self.emit_expr_as(fb, t_expr, &common)?;
                        if !fb.cur_terminated {
                            self.emit_store(fb, slot, tv.val, &common)?;
                            fb.emit(AirInst::Br { dest_bb: merge_bb as u32 });
                        }
                        fb.switch_to(else_bb);
                        let fv = self.emit_expr_as(fb, f_expr, &common)?;
                        if !fb.cur_terminated {
                            self.emit_store(fb, slot, fv.val, &common)?;
                            fb.emit(AirInst::Br { dest_bb: merge_bb as u32 });
                        }
                        fb.switch_to(merge_bb);
                        let res = self.emit_load(fb, slot, &common)?;
                        return Ok(TypedVal { val: res, ty: common });
                    }
                }
                let cv = self.emit_expr(fb, cond)?;
                let tv = self.emit_expr(fb, t_expr)?;
                let fv = self.emit_expr(fb, f_expr)?;
                let common = common_type(&tv.ty, &fv.ty);
                let tv = self.convert_val(fb, tv, &common)?;
                let fv = self.convert_val(fb, fv, &common)?;
                let c = self.coerce_to_bool(fb, cv)?;
                let res = fb.emit(AirInst::Select { cond: c, true_val: tv.val, false_val: fv.val });
                Ok(TypedVal { val: res, ty: common })
            }
            Expr::Call(name, args) => self.emit_call(fb, name, args),
            Expr::MethodCall(recv, method, args) => self.emit_method_call(fb, recv, method, args),
            Expr::StructLit(st_name, fields) => {
                let st = *self
                    .structs
                    .get(st_name)
                    .ok_or_else(|| format!("unknown struct '{st_name}'"))?;
                let target = MslType::Struct(st_name.clone());
                let aty = self.lower_type(&target)?;
                let mut acc = fb.const_val(AirConst::Null(aty));
                for (pos, (fname, fexpr)) in fields.iter().enumerate() {
                    let (fi, fdecl) = if let Some(name) = fname {
                        st.fields
                            .iter()
                            .enumerate()
                            .find(|(_, f)| f.name == *name)
                            .ok_or_else(|| format!("unknown field '{name}' on struct '{st_name}'"))?
                    } else {
                        st.fields
                            .get(pos)
                            .map(|f| (pos, f))
                            .ok_or_else(|| format!("too many initializers for struct '{st_name}'"))?
                    };
                    let fv = self.emit_expr_as(fb, fexpr, &fdecl.ty)?;
                    acc = fb.emit(AirInst::InsertValue {
                        agg: acc,
                        val: fv.val,
                        indices: vec![fi as u32],
                    });
                }
                Ok(TypedVal { val: acc, ty: target })
            }
            Expr::InitList(_) => Err("untyped initializer list in expression".to_owned()),
        }
    }

    fn emit_binary(&mut self, fb: &mut FnBuilder, op: BinaryOp, lhs: &Expr, rhs: &Expr) -> Result<TypedVal, String> {
        // Assignment & compound assignment (including vector swizzle writes like `v.xy = ...`)
        if matches!(
            op,
            BinaryOp::Assign
                | BinaryOp::AddAssign
                | BinaryOp::SubAssign
                | BinaryOp::MulAssign
                | BinaryOp::DivAssign
                | BinaryOp::RemAssign
        ) {
            // Check swizzle assignment: `base.xy = rhs`
            if let Expr::Member(base, field) = lhs {
                if matches!(self.peek_lvalue_type(fb, base), Some(MslType::Vec(_, _))) {
                    let (bptr, bty) = self.emit_lvalue_ptr(fb, base)?;
                    if let MslType::Vec(sc, n) = &bty {
                        let lanes = parse_swizzle(field, *n)?;
                        let rhs_ty = if lanes.len() == 1 {
                            MslType::Scalar(*sc)
                        } else {
                            MslType::Vec(*sc, lanes.len() as u8)
                        };
                        let cur_vec = self.emit_load(fb, bptr, &bty)?;
                        let rv = if op == BinaryOp::Assign {
                            self.emit_expr_as(fb, rhs, &rhs_ty)?
                        } else {
                            let cur_sub = self.emit_swizzle_read(fb, cur_vec, sc, *n, field)?;
                            let r_raw = self.emit_expr(fb, rhs)?;
                            let sub_op = compound_to_binop(op);
                            let res = self.emit_arith(fb, sub_op, cur_sub, r_raw)?;
                            self.convert_val(fb, res, &rhs_ty)?
                        };
                        let mut updated = cur_vec;
                        for (i, &dst_lane) in lanes.iter().enumerate() {
                            let elt = if lanes.len() == 1 {
                                rv.val
                            } else {
                                let ci = self.const_i32(fb, i as i64);
                                fb.emit(AirInst::ExtractElement { vec: rv.val, idx: ci })
                            };
                            let cdst = self.const_i32(fb, dst_lane as i64);
                            updated = fb.emit(AirInst::InsertElement {
                                vec: updated,
                                elt,
                                idx: cdst,
                            });
                        }
                        self.emit_store(fb, bptr, updated, &bty)?;
                        return Ok(rv);
                    }
                }
            }
            let (ptr, ty) = self.emit_lvalue_ptr(fb, lhs)?;
            let val = if op == BinaryOp::Assign {
                self.emit_expr_as(fb, rhs, &ty)?
            } else {
                let cur = TypedVal { val: self.emit_load(fb, ptr, &ty)?, ty: ty.clone() };
                let rv = self.emit_expr(fb, rhs)?;
                let res = self.emit_arith(fb, compound_to_binop(op), cur, rv)?;
                self.convert_val(fb, res, &ty)?
            };
            self.emit_store(fb, ptr, val.val, &ty)?;
            return Ok(val);
        }

        // Logical AND / OR (true short-circuit evaluation)
        if matches!(op, BinaryOp::LogAnd | BinaryOp::LogOr) {
            let bool_ty = MslType::Scalar(ScalarTy::Bool);
            let slot = self.emit_alloca(fb, &bool_ty)?;
            let lhs_c = self.emit_cond(fb, lhs)?;
            let rhs_bb = fb.new_block();
            let short_bb = fb.new_block();
            let merge_bb = fb.new_block();
            if op == BinaryOp::LogAnd {
                fb.emit(AirInst::CondBr {
                    cond: lhs_c,
                    true_bb: rhs_bb as u32,
                    false_bb: short_bb as u32,
                });
            } else {
                fb.emit(AirInst::CondBr {
                    cond: lhs_c,
                    true_bb: short_bb as u32,
                    false_bb: rhs_bb as u32,
                });
            }
            fb.switch_to(rhs_bb);
            let rhs_c = self.emit_cond(fb, rhs)?;
            if !fb.cur_terminated {
                self.emit_store(fb, slot, rhs_c, &bool_ty)?;
                fb.emit(AirInst::Br { dest_bb: merge_bb as u32 });
            }
            fb.switch_to(short_bb);
            let short_k = self.const_i1(fb, op == BinaryOp::LogOr);
            self.emit_store(fb, slot, short_k, &bool_ty)?;
            fb.emit(AirInst::Br { dest_bb: merge_bb as u32 });
            fb.switch_to(merge_bb);
            let res = self.emit_load(fb, slot, &bool_ty)?;
            return Ok(TypedVal { val: res, ty: bool_ty });
        }

        let lv = self.emit_expr(fb, lhs)?;
        let rv = self.emit_expr(fb, rhs)?;
        self.emit_arith(fb, op, lv, rv)
    }

    fn emit_arith(&mut self, fb: &mut FnBuilder, op: BinaryOp, lv: TypedVal, rv: TypedVal) -> Result<TypedVal, String> {
        // Matrix * Vector, Vector * Matrix, Matrix * Matrix
        if op == BinaryOp::Mul {
            if let (MslType::Mat(sc_m, cols, rows), MslType::Vec(sc_v, vlen)) = (lv.ty.clone(), rv.ty.clone()) {
                if cols == vlen {
                    let sc = promote_scalar(&sc_m, &sc_v);
                    let m = self.convert_val(fb, lv, &MslType::Mat(sc, cols, rows))?;
                    let v = self.convert_val(fb, rv, &MslType::Vec(sc, cols))?;
                    return self.emit_mat_mul_vec(fb, m.val, v.val, &sc, cols, rows);
                }
            }
            if let (MslType::Vec(sc_v, vlen), MslType::Mat(sc_m, cols, rows)) = (lv.ty.clone(), rv.ty.clone()) {
                if rows == vlen {
                    let sc = promote_scalar(&sc_m, &sc_v);
                    let v = self.convert_val(fb, lv, &MslType::Vec(sc, rows))?;
                    let m = self.convert_val(fb, rv, &MslType::Mat(sc, cols, rows))?;
                    return self.emit_vec_mul_mat(fb, v.val, m.val, &sc, cols, rows);
                }
            }
            if let (MslType::Mat(sc1, c1, r1), MslType::Mat(sc2, c2, r2)) = (lv.ty.clone(), rv.ty.clone()) {
                if c1 == r2 {
                    let sc = promote_scalar(&sc1, &sc2);
                    let m1 = self.convert_val(fb, lv, &MslType::Mat(sc, c1, r1))?;
                    let m2 = self.convert_val(fb, rv, &MslType::Mat(sc, c2, r2))?;
                    let out_ty = MslType::Mat(sc, c2, r1);
                    let out_aty = self.lower_type(&out_ty)?;
                    let mut acc = fb.const_val(AirConst::Undef(out_aty));
                    for c in 0..c2 {
                        let col = fb.emit(AirInst::ExtractValue { agg: m2.val, indices: vec![c as u32] });
                        let prod = self.emit_mat_mul_vec(fb, m1.val, col, &sc, c1, r1)?;
                        acc = fb.emit(AirInst::InsertValue { agg: acc, val: prod.val, indices: vec![c as u32] });
                    }
                    return Ok(TypedVal { val: acc, ty: out_ty });
                }
            }
        }

        let target = common_type(&lv.ty, &rv.ty);
        let l = self.convert_val(fb, lv, &target)?;
        let r = self.convert_val(fb, rv, &target)?;
        let is_f = is_float_ty(&target);
        let is_u = is_unsigned_ty(&target);

        // Comparisons
        if matches!(
            op,
            BinaryOp::Lt | BinaryOp::Le | BinaryOp::Gt | BinaryOp::Ge | BinaryOp::Eq | BinaryOp::Ne
        ) {
            let pred = if is_f {
                match op {
                    BinaryOp::Lt => CmpPred::FCmpOlt,
                    BinaryOp::Le => CmpPred::FCmpOle,
                    BinaryOp::Gt => CmpPred::FCmpOgt,
                    BinaryOp::Ge => CmpPred::FCmpOge,
                    BinaryOp::Eq => CmpPred::FCmpOeq,
                    BinaryOp::Ne => CmpPred::FCmpOne,
                    _ => unreachable!(),
                }
            } else if is_u {
                match op {
                    BinaryOp::Lt => CmpPred::ICmpUlt,
                    BinaryOp::Le => CmpPred::ICmpUle,
                    BinaryOp::Gt => CmpPred::ICmpUgt,
                    BinaryOp::Ge => CmpPred::ICmpUge,
                    BinaryOp::Eq => CmpPred::ICmpEq,
                    BinaryOp::Ne => CmpPred::ICmpNe,
                    _ => unreachable!(),
                }
            } else {
                match op {
                    BinaryOp::Lt => CmpPred::ICmpSlt,
                    BinaryOp::Le => CmpPred::ICmpSle,
                    BinaryOp::Gt => CmpPred::ICmpSgt,
                    BinaryOp::Ge => CmpPred::ICmpSge,
                    BinaryOp::Eq => CmpPred::ICmpEq,
                    BinaryOp::Ne => CmpPred::ICmpNe,
                    _ => unreachable!(),
                }
            };
            let res = fb.emit(AirInst::Cmp { pred, lhs: l.val, rhs: r.val });
            let out_ty = match &target {
                MslType::Vec(_, n) => MslType::Vec(ScalarTy::Bool, *n),
                _ => MslType::Scalar(ScalarTy::Bool),
            };
            return Ok(TypedVal { val: res, ty: out_ty });
        }

        let code = match op {
            BinaryOp::Add => BinOpCode::Add,
            BinaryOp::Sub => BinOpCode::Sub,
            BinaryOp::Mul => BinOpCode::Mul,
            BinaryOp::Div => {
                if is_f || !is_u {
                    BinOpCode::SDiv // LLVM uses code 4 for both SDiv and FDiv!
                } else {
                    BinOpCode::UDiv
                }
            }
            BinaryOp::Rem => {
                if is_f || !is_u {
                    BinOpCode::SRem // code 6 for both SRem and FRem
                } else {
                    BinOpCode::URem
                }
            }
            BinaryOp::Shl => BinOpCode::Shl,
            BinaryOp::Shr => if is_u { BinOpCode::LShr } else { BinOpCode::AShr },
            BinaryOp::BitAnd => BinOpCode::And,
            BinaryOp::BitXor => BinOpCode::Xor,
            BinaryOp::BitOr => BinOpCode::Or,
            _ => return Err(format!("unsupported binary op {op:?}")),
        };
        let res = fb.emit(AirInst::BinOp { op: code, lhs: l.val, rhs: r.val });
        Ok(TypedVal { val: res, ty: target })
    }

    fn emit_mat_mul_vec(
        &mut self,
        fb: &mut FnBuilder,
        mat: u32,
        vec: u32,
        sc: &ScalarTy,
        cols: u8,
        rows: u8,
    ) -> Result<TypedVal, String> {
        let out_ty = MslType::Vec(*sc, rows);
        let mut acc: Option<u32> = None;
        for c in 0..cols {
            let col = fb.emit(AirInst::ExtractValue { agg: mat, indices: vec![c as u32] });
            let ci = self.const_i32(fb, c as i64);
            let vc = fb.emit(AirInst::ExtractElement { vec, idx: ci });
            let splat = self.splat_scalar(fb, vc, sc, rows)?;
            let term = fb.emit(AirInst::BinOp { op: BinOpCode::Mul, lhs: col, rhs: splat.val });
            acc = Some(match acc {
                None => term,
                Some(prev) => fb.emit(AirInst::BinOp { op: BinOpCode::Add, lhs: prev, rhs: term }),
            });
        }
        Ok(TypedVal { val: acc.unwrap(), ty: out_ty })
    }

    fn emit_vec_mul_mat(
        &mut self,
        fb: &mut FnBuilder,
        vec: u32,
        mat: u32,
        sc: &ScalarTy,
        cols: u8,
        rows: u8,
    ) -> Result<TypedVal, String> {
        let out_ty = MslType::Vec(*sc, cols);
        let out_aty = self.lower_type(&out_ty)?;
        let mut out = fb.const_val(AirConst::Undef(out_aty));
        for c in 0..cols {
            let col = fb.emit(AirInst::ExtractValue { agg: mat, indices: vec![c as u32] });
            let d = self.emit_dot(fb, vec, col, sc, rows)?;
            let ci = self.const_i32(fb, c as i64);
            out = fb.emit(AirInst::InsertElement { vec: out, elt: d.val, idx: ci });
        }
        Ok(TypedVal { val: out, ty: out_ty })
    }

    fn emit_dot(&mut self, fb: &mut FnBuilder, a: u32, b: u32, sc: &ScalarTy, len: u8) -> Result<TypedVal, String> {
        let prod = fb.emit(AirInst::BinOp { op: BinOpCode::Mul, lhs: a, rhs: b });
        let mut sum: Option<u32> = None;
        for i in 0..len {
            let ci = self.const_i32(fb, i as i64);
            let e = fb.emit(AirInst::ExtractElement { vec: prod, idx: ci });
            sum = Some(match sum {
                None => e,
                Some(prev) => fb.emit(AirInst::BinOp { op: BinOpCode::Add, lhs: prev, rhs: e }),
            });
        }
        Ok(TypedVal { val: sum.unwrap(), ty: MslType::Scalar(*sc) })
    }

    fn emit_method_call(&mut self, fb: &mut FnBuilder, recv: &Expr, method: &str, args: &[Expr]) -> Result<TypedVal, String> {
        let rv = self.emit_expr(fb, recv)?;
        match (&rv.ty, method) {
            (MslType::Texture(kind, elem_sc), "sample") => {
                if args.len() < 2 {
                    return Err("texture.sample requires (sampler, coord)".to_owned());
                }
                let smp = self.emit_expr(fb, &args[0])?;
                let p1 = self.air.ty_ptr(AddrSpace::Device);
                let p2 = self.air.ty_ptr(AddrSpace::Constant);
                let f32_ty = self.air.ty_float();
                let v2f32 = self.air.ty_vec(2, f32_ty);
                let v3f32 = self.air.ty_vec(3, f32_ty);
                let i1_ty = self.air.ty_i1();
                let i8_ty = self.air.ty_i8();
                let i32_ty = self.air.ty_i32();
                let v2i32 = self.air.ty_vec(2, i32_ty);
                let v3i32 = self.air.ty_vec(3, i32_ty);
                let c_false = self.const_i1(fb, false);
                let c_true = self.const_i1(fb, true);
                let c_zero_i32 = self.const_i32(fb, 0);
                let c_one_i32 = self.const_i32(fb, 1);
                let c_zero_f32 = self.const_f32(fb, 0.0);

                // Parse optional level(x) / bias(x) trailing argument
                let extra_start = match kind {
                    TextureKind::Tex2DArray | TextureKind::TexCubeArray | TextureKind::Depth2DArray => 3,
                    _ => 2,
                };
                let mut is_lod = false;
                let mut lod_or_bias = c_zero_f32;
                for extra in args.iter().skip(extra_start) {
                    if let Expr::Call(name, sub) = extra {
                        if name == "level" && !sub.is_empty() {
                            is_lod = true;
                            lod_or_bias = self.emit_expr_as(fb, &sub[0], &MslType::Scalar(ScalarTy::Float))?.val;
                        } else if name == "bias" && !sub.is_empty() {
                            is_lod = false;
                            lod_or_bias = self.emit_expr_as(fb, &sub[0], &MslType::Scalar(ScalarTy::Float))?.val;
                        }
                    }
                }
                let c_is_lod = if is_lod { c_true } else { c_false };
                let (ret_msl, sfx) = if kind.is_depth() {
                    (MslType::Scalar(ScalarTy::Float), "f32")
                } else if *elem_sc == ScalarTy::Half {
                    (MslType::Vec(ScalarTy::Half, 4), "v4f16")
                } else {
                    (MslType::Vec(ScalarTy::Float, 4), "v4f32")
                };
                let ret_aty = self.lower_type(&ret_msl)?;
                let sparse_ret = self.air.ty_struct(false, vec![ret_aty, i8_ty]);

                match kind {
                    TextureKind::Tex2D => {
                        let uv = self.emit_expr_as(fb, &args[1], &MslType::Vec(ScalarTy::Float, 2))?;
                        let intr_name = format!("air.sample_texture_2d.{sfx}");
                        let (callee, fn_ty) = self.declare_intrinsic(
                            &intr_name,
                            sparse_ret,
                            vec![p1, p2, v2f32, i1_ty, v2i32, i1_ty, f32_ty, f32_ty, i32_ty],
                        );
                        let c_zero_off = fb.const_val(AirConst::Null(v2i32));
                        let pair = fb.emit(AirInst::Call {
                            fn_ty,
                            callee,
                            args: vec![rv.val, smp.val, uv.val, c_false, c_zero_off, c_is_lod, lod_or_bias, c_zero_f32, c_zero_i32],
                            is_void: false,
                        });
                        let res = fb.emit(AirInst::ExtractValue { agg: pair, indices: vec![0] });
                        Ok(TypedVal { val: res, ty: ret_msl })
                    }
                    TextureKind::Tex2DArray => {
                        let uv = self.emit_expr_as(fb, &args[1], &MslType::Vec(ScalarTy::Float, 2))?;
                        let layer = if args.len() >= 3 {
                            self.emit_expr_as(fb, &args[2], &MslType::Scalar(ScalarTy::Int))?.val
                        } else {
                            c_zero_i32
                        };
                        let intr_name = format!("air.sample_texture_2d_array.{sfx}");
                        let (callee, fn_ty) = self.declare_intrinsic(
                            &intr_name,
                            sparse_ret,
                            vec![p1, p2, v2f32, i32_ty, i1_ty, v2i32, i1_ty, f32_ty, f32_ty, i32_ty],
                        );
                        let c_zero_off = fb.const_val(AirConst::Null(v2i32));
                        let pair = fb.emit(AirInst::Call {
                            fn_ty,
                            callee,
                            args: vec![rv.val, smp.val, uv.val, layer, c_false, c_zero_off, c_is_lod, lod_or_bias, c_zero_f32, c_zero_i32],
                            is_void: false,
                        });
                        let res = fb.emit(AirInst::ExtractValue { agg: pair, indices: vec![0] });
                        Ok(TypedVal { val: res, ty: ret_msl })
                    }
                    TextureKind::Tex3D => {
                        let uvw = self.emit_expr_as(fb, &args[1], &MslType::Vec(ScalarTy::Float, 3))?;
                        let intr_name = format!("air.sample_texture_3d.{sfx}");
                        let (callee, fn_ty) = self.declare_intrinsic(
                            &intr_name,
                            sparse_ret,
                            vec![p1, p2, v3f32, i1_ty, v3i32, i1_ty, f32_ty, f32_ty, i32_ty],
                        );
                        let c_zero_off = fb.const_val(AirConst::Null(v3i32));
                        let pair = fb.emit(AirInst::Call {
                            fn_ty,
                            callee,
                            args: vec![rv.val, smp.val, uvw.val, c_false, c_zero_off, c_is_lod, lod_or_bias, c_zero_f32, c_zero_i32],
                            is_void: false,
                        });
                        let res = fb.emit(AirInst::ExtractValue { agg: pair, indices: vec![0] });
                        Ok(TypedVal { val: res, ty: ret_msl })
                    }
                    TextureKind::TexCube => {
                        let uvw = self.emit_expr_as(fb, &args[1], &MslType::Vec(ScalarTy::Float, 3))?;
                        let intr_name = format!("air.sample_texture_cube.{sfx}");
                        let (callee, fn_ty) = self.declare_intrinsic(
                            &intr_name,
                            sparse_ret,
                            vec![p1, p2, v3f32, i1_ty, f32_ty, f32_ty, i32_ty],
                        );
                        let pair = fb.emit(AirInst::Call {
                            fn_ty,
                            callee,
                            args: vec![rv.val, smp.val, uvw.val, c_is_lod, lod_or_bias, c_zero_f32, c_zero_i32],
                            is_void: false,
                        });
                        let res = fb.emit(AirInst::ExtractValue { agg: pair, indices: vec![0] });
                        Ok(TypedVal { val: res, ty: ret_msl })
                    }
                    TextureKind::TexCubeArray => {
                        let uvw = self.emit_expr_as(fb, &args[1], &MslType::Vec(ScalarTy::Float, 3))?;
                        let layer = if args.len() >= 3 {
                            self.emit_expr_as(fb, &args[2], &MslType::Scalar(ScalarTy::Int))?.val
                        } else {
                            c_zero_i32
                        };
                        let intr_name = format!("air.sample_texture_cube_array.{sfx}");
                        let (callee, fn_ty) = self.declare_intrinsic(
                            &intr_name,
                            sparse_ret,
                            vec![p1, p2, v3f32, i32_ty, i1_ty, f32_ty, f32_ty, i32_ty],
                        );
                        let pair = fb.emit(AirInst::Call {
                            fn_ty,
                            callee,
                            args: vec![rv.val, smp.val, uvw.val, layer, c_is_lod, lod_or_bias, c_zero_f32, c_zero_i32],
                            is_void: false,
                        });
                        let res = fb.emit(AirInst::ExtractValue { agg: pair, indices: vec![0] });
                        Ok(TypedVal { val: res, ty: ret_msl })
                    }
                    TextureKind::Tex1D => {
                        let u = self.emit_expr_as(fb, &args[1], &MslType::Scalar(ScalarTy::Float))?;
                        let intr_name = format!("air.sample_texture_1d.{sfx}");
                        let (callee, fn_ty) = self.declare_intrinsic(
                            &intr_name,
                            sparse_ret,
                            vec![p1, p2, f32_ty, i1_ty, i32_ty, i1_ty, f32_ty, f32_ty, i32_ty],
                        );
                        let pair = fb.emit(AirInst::Call {
                            fn_ty,
                            callee,
                            args: vec![rv.val, smp.val, u.val, c_false, c_zero_i32, c_is_lod, lod_or_bias, c_zero_f32, c_zero_i32],
                            is_void: false,
                        });
                        let res = fb.emit(AirInst::ExtractValue { agg: pair, indices: vec![0] });
                        Ok(TypedVal { val: res, ty: ret_msl })
                    }
                    TextureKind::Depth2D => {
                        let uv = self.emit_expr_as(fb, &args[1], &MslType::Vec(ScalarTy::Float, 2))?;
                        let (callee, fn_ty) = self.declare_intrinsic(
                            "air.sample_depth_2d.f32",
                            sparse_ret,
                            vec![p1, p2, i32_ty, v2f32, i1_ty, v2i32, i1_ty, f32_ty, f32_ty, i32_ty],
                        );
                        let c_zero_off = fb.const_val(AirConst::Null(v2i32));
                        let pair = fb.emit(AirInst::Call {
                            fn_ty,
                            callee,
                            args: vec![rv.val, smp.val, c_one_i32, uv.val, c_false, c_zero_off, c_is_lod, lod_or_bias, c_zero_f32, c_zero_i32],
                            is_void: false,
                        });
                        let res = fb.emit(AirInst::ExtractValue { agg: pair, indices: vec![0] });
                        Ok(TypedVal { val: res, ty: ret_msl })
                    }
                    TextureKind::Depth2DArray => {
                        let uv = self.emit_expr_as(fb, &args[1], &MslType::Vec(ScalarTy::Float, 2))?;
                        let layer = if args.len() >= 3 {
                            self.emit_expr_as(fb, &args[2], &MslType::Scalar(ScalarTy::Int))?.val
                        } else {
                            c_zero_i32
                        };
                        let (callee, fn_ty) = self.declare_intrinsic(
                            "air.sample_depth_2d_array.f32",
                            sparse_ret,
                            vec![p1, p2, i32_ty, v2f32, i32_ty, i1_ty, v2i32, i1_ty, f32_ty, f32_ty, i32_ty],
                        );
                        let c_zero_off = fb.const_val(AirConst::Null(v2i32));
                        let pair = fb.emit(AirInst::Call {
                            fn_ty,
                            callee,
                            args: vec![rv.val, smp.val, c_one_i32, uv.val, layer, c_false, c_zero_off, c_is_lod, lod_or_bias, c_zero_f32, c_zero_i32],
                            is_void: false,
                        });
                        let res = fb.emit(AirInst::ExtractValue { agg: pair, indices: vec![0] });
                        Ok(TypedVal { val: res, ty: ret_msl })
                    }
                    TextureKind::DepthCube => {
                        let uvw = self.emit_expr_as(fb, &args[1], &MslType::Vec(ScalarTy::Float, 3))?;
                        let (callee, fn_ty) = self.declare_intrinsic(
                            "air.sample_depth_cube.f32",
                            sparse_ret,
                            vec![p1, p2, i32_ty, v3f32, i1_ty, f32_ty, f32_ty, i32_ty],
                        );
                        let pair = fb.emit(AirInst::Call {
                            fn_ty,
                            callee,
                            args: vec![rv.val, smp.val, c_one_i32, uvw.val, c_is_lod, lod_or_bias, c_zero_f32, c_zero_i32],
                            is_void: false,
                        });
                        let res = fb.emit(AirInst::ExtractValue { agg: pair, indices: vec![0] });
                        Ok(TypedVal { val: res, ty: ret_msl })
                    }
                }
            }
            (MslType::Texture(kind, _), "sample_compare") if kind.is_depth() => {
                if args.len() < 3 {
                    return Err("depth.sample_compare requires (sampler, coord, compare_value)".to_owned());
                }
                let smp = self.emit_expr(fb, &args[0])?;
                let p1 = self.air.ty_ptr(AddrSpace::Device);
                let p2 = self.air.ty_ptr(AddrSpace::Constant);
                let f32_ty = self.air.ty_float();
                let v2f32 = self.air.ty_vec(2, f32_ty);
                let i1_ty = self.air.ty_i1();
                let i8_ty = self.air.ty_i8();
                let i32_ty = self.air.ty_i32();
                let v2i32 = self.air.ty_vec(2, i32_ty);
                let sparse_ret = self.air.ty_struct(false, vec![f32_ty, i8_ty]);
                let uv = self.emit_expr_as(fb, &args[1], &MslType::Vec(ScalarTy::Float, 2))?;
                let cmp_val = self.emit_expr_as(fb, &args[2], &MslType::Scalar(ScalarTy::Float))?;
                let c_false = self.const_i1(fb, false);
                let c_one = self.const_i32(fb, 1);
                let c_zero = self.const_i32(fb, 0);
                let c_zoff = fb.const_val(AirConst::Null(v2i32));
                let c_zf = self.const_f32(fb, 0.0);
                let (callee, fn_ty) = self.declare_intrinsic(
                    "air.sample_compare_depth_2d.f32",
                    sparse_ret,
                    vec![p1, p2, i32_ty, v2f32, f32_ty, i1_ty, v2i32, i1_ty, f32_ty, f32_ty, i32_ty],
                );
                let pair = fb.emit(AirInst::Call {
                    fn_ty,
                    callee,
                    args: vec![rv.val, smp.val, c_one, uv.val, cmp_val.val, c_false, c_zoff, c_false, c_zf, c_zf, c_zero],
                    is_void: false,
                });
                let res = fb.emit(AirInst::ExtractValue { agg: pair, indices: vec![0] });
                Ok(TypedVal { val: res, ty: MslType::Scalar(ScalarTy::Float) })
            }
            (MslType::Texture(TextureKind::Tex2D, elem_sc), "gather") => {
                if args.len() < 2 {
                    return Err("texture2d.gather requires sampler and uv".to_owned());
                }
                let smp = self.emit_expr(fb, &args[0])?;
                let uv = self.emit_expr_as(fb, &args[1], &MslType::Vec(ScalarTy::Float, 2))?;
                let mut offset_val = None;
                let mut comp_idx: i64 = 0;
                for arg in &args[2..] {
                    if let Expr::Ident(s) = arg {
                        match s.as_str() {
                            "x" => { comp_idx = 0; continue; }
                            "y" => { comp_idx = 1; continue; }
                            "z" => { comp_idx = 2; continue; }
                            "w" => { comp_idx = 3; continue; }
                            _ => {}
                        }
                    }
                    if offset_val.is_none() {
                        offset_val = Some(self.emit_expr_as(fb, arg, &MslType::Vec(ScalarTy::Int, 2))?.val);
                    }
                }
                let p1 = self.air.ty_ptr(AddrSpace::Device);
                let p2 = self.air.ty_ptr(AddrSpace::Constant);
                let f32_ty = self.air.ty_float();
                let v2f32 = self.air.ty_vec(2, f32_ty);
                let i1_ty = self.air.ty_i1();
                let i8_ty = self.air.ty_i8();
                let i32_ty = self.air.ty_i32();
                let v2i32 = self.air.ty_vec(2, i32_ty);
                let (ret_msl, intr_name) = match *elem_sc {
                    ScalarTy::Half => (MslType::Vec(ScalarTy::Half, 4), "air.gather_texture_2d.v4f16"),
                    ScalarTy::UInt => (MslType::Vec(ScalarTy::UInt, 4), "air.gather_texture_2d.v4u32"),
                    ScalarTy::Int => (MslType::Vec(ScalarTy::Int, 4), "air.gather_texture_2d.v4i32"),
                    _ => (MslType::Vec(ScalarTy::Float, 4), "air.gather_texture_2d.v4f32"),
                };
                let ret_vec = self.lower_type(&ret_msl)?;
                let pair_ty = self.air.ty_struct(false, vec![ret_vec, i8_ty]);
                let (callee, fn_ty) = self.declare_intrinsic(
                    intr_name,
                    pair_ty,
                    vec![p1, p2, v2f32, i1_ty, v2i32, i32_ty, i32_ty],
                );
                let c_true = self.const_i1(fb, true);
                let c_off = match offset_val {
                    Some(v) => v,
                    None => fb.const_val(AirConst::Null(v2i32)),
                };
                let c_comp = self.const_i32(fb, comp_idx);
                let c_zero = self.const_i32(fb, 0);
                let pair = fb.emit(AirInst::Call {
                    fn_ty,
                    callee,
                    args: vec![rv.val, smp.val, uv.val, c_true, c_off, c_comp, c_zero],
                    is_void: false,
                });
                let res = fb.emit(AirInst::ExtractValue { agg: pair, indices: vec![0] });
                Ok(TypedVal { val: res, ty: ret_msl })
            }
            (MslType::Texture(kind, _), "get_width" | "get_height" | "get_depth") => {
                let lod = if !args.is_empty() {
                    self.emit_expr_as(fb, &args[0], &MslType::Scalar(ScalarTy::Int))?.val
                } else {
                    self.const_i32(fb, 0)
                };
                let p1 = self.air.ty_ptr(AddrSpace::Device);
                let i32_ty = self.air.ty_i32();
                let intr_name = format!("air.{}_{}", method, kind.air_query_suffix());
                let (callee, fn_ty) = self.declare_intrinsic(&intr_name, i32_ty, vec![p1, i32_ty]);
                let res = fb.emit(AirInst::Call {
                    fn_ty,
                    callee,
                    args: vec![rv.val, lod],
                    is_void: false,
                });
                Ok(TypedVal { val: res, ty: MslType::Scalar(ScalarTy::UInt) })
            }
            (MslType::Texture(kind, _), "get_num_mip_levels" | "get_array_size") => {
                let p1 = self.air.ty_ptr(AddrSpace::Device);
                let i32_ty = self.air.ty_i32();
                let intr_name = format!("air.{}_{}", method, kind.air_query_suffix());
                let (callee, fn_ty) = self.declare_intrinsic(&intr_name, i32_ty, vec![p1]);
                let res = fb.emit(AirInst::Call {
                    fn_ty,
                    callee,
                    args: vec![rv.val],
                    is_void: false,
                });
                Ok(TypedVal { val: res, ty: MslType::Scalar(ScalarTy::UInt) })
            }
            (MslType::Texture(TextureKind::Tex2D, elem_sc), "read") => {
                if args.is_empty() {
                    return Err("texture2d.read requires coord".to_owned());
                }
                let coord = self.emit_expr_as(fb, &args[0], &MslType::Vec(ScalarTy::Int, 2))?;
                let lod = if args.len() >= 2 {
                    self.emit_expr_as(fb, &args[1], &MslType::Scalar(ScalarTy::Int))?.val
                } else {
                    self.const_i32(fb, 0)
                };
                let p1 = self.air.ty_ptr(AddrSpace::Device);
                let i32_ty = self.air.ty_i32();
                let v2i32 = self.air.ty_vec(2, i32_ty);
                let (ret_msl, intr_name) = match *elem_sc {
                    ScalarTy::Half => (MslType::Vec(ScalarTy::Half, 4), "air.read_texture_2d.v4f16"),
                    ScalarTy::UInt => (MslType::Vec(ScalarTy::UInt, 4), "air.read_texture_2d.v4u32"),
                    ScalarTy::Int => (MslType::Vec(ScalarTy::Int, 4), "air.read_texture_2d.v4i32"),
                    _ => (MslType::Vec(ScalarTy::Float, 4), "air.read_texture_2d.v4f32"),
                };
                let ret_aty = self.lower_type(&ret_msl)?;
                let (callee, fn_ty) = self.declare_intrinsic(intr_name, ret_aty, vec![p1, v2i32, i32_ty]);
                let res = fb.emit(AirInst::Call {
                    fn_ty,
                    callee,
                    args: vec![rv.val, coord.val, lod],
                    is_void: false,
                });
                Ok(TypedVal { val: res, ty: ret_msl })
            }
            _ => Err(format!("unsupported method call '{method}' on {:?}", rv.ty)),
        }
    }

    fn emit_call(&mut self, fb: &mut FnBuilder, name: &str, args: &[Expr]) -> Result<TypedVal, String> {
        // 1. Built-in type constructors: float4(...), half3(...), float3x3(...), int2(...)
        if let Some(ty) = parse_builtin_type(name) {
            return match ty {
                MslType::Scalar(_) => {
                    if args.is_empty() {
                        let z = self.emit_zero_const(fb, &ty)?;
                        Ok(TypedVal { val: z, ty })
                    } else {
                        self.emit_expr_as(fb, &args[0], &ty)
                    }
                }
                MslType::Vec(sc, n) => self.emit_vec_ctor(fb, &sc, n, args),
                MslType::Mat(sc, cols, rows) => self.emit_mat_ctor(fb, &sc, cols, rows, args),
                _ => Err(format!("unsupported constructor '{name}'")),
            };
        }

        // 2. User-defined helper function
        if let Some(&(callee, fn_ty, decl)) = self.user_funcs.get(name) {
            let mut arg_vals = Vec::with_capacity(args.len());
            for (i, a) in args.iter().enumerate() {
                let pty = decl.params.get(i).map(|p| p.ty.clone()).ok_or("arg count mismatch")?;
                match &pty {
                    MslType::Ptr(_, _) | MslType::Ref(_, _) => {
                        let (ptr, _) = self.emit_lvalue_ptr(fb, a)?;
                        arg_vals.push(ptr);
                    }
                    _ => {
                        let v = self.emit_expr_as(fb, a, &pty)?;
                        arg_vals.push(v.val);
                    }
                }
            }
            let is_void = decl.ret_ty == MslType::Scalar(ScalarTy::Void);
            let res = fb.emit(AirInst::Call { fn_ty, callee, args: arg_vals, is_void });
            return Ok(TypedVal { val: res, ty: decl.ret_ty.clone() });
        }

        // 3. Built-in MSL math functions
        self.emit_builtin_math(fb, name, args)
    }

    fn emit_vec_ctor(&mut self, fb: &mut FnBuilder, sc: &ScalarTy, n: u8, args: &[Expr]) -> Result<TypedVal, String> {
        let out_ty = MslType::Vec(*sc, n);
        if args.is_empty() {
            let z = self.emit_zero_const(fb, &out_ty)?;
            return Ok(TypedVal { val: z, ty: out_ty });
        }
        if args.len() == 1 {
            let v = self.emit_expr(fb, &args[0])?;
            if let MslType::Scalar(_) = &v.ty {
                let s = self.convert_val(fb, v, &MslType::Scalar(*sc))?;
                return self.splat_scalar(fb, s.val, sc, n);
            }
            if let MslType::Vec(_, vn) = &v.ty {
                if *vn == n {
                    return self.convert_val(fb, v, &out_ty);
                }
            }
        }
        let out_aty = self.lower_type(&out_ty)?;
        let mut acc = fb.const_val(AirConst::Undef(out_aty));
        let mut lane = 0u8;
        let scalar_target = MslType::Scalar(*sc);
        for arg in args {
            let v = self.emit_expr(fb, arg)?;
            match &v.ty {
                MslType::Scalar(_) => {
                    let s = self.convert_val(fb, v, &scalar_target)?;
                    if lane < n {
                        let cl = self.const_i32(fb, lane as i64);
                        acc = fb.emit(AirInst::InsertElement { vec: acc, elt: s.val, idx: cl });
                        lane += 1;
                    }
                }
                MslType::Vec(vsc, vn) => {
                    let vn = *vn;
                    let vsc = *vsc;
                    for i in 0..vn {
                        if lane >= n {
                            break;
                        }
                        let ci = self.const_i32(fb, i as i64);
                        let elt = fb.emit(AirInst::ExtractElement { vec: v.val, idx: ci });
                        let conv = self.convert_val(fb, TypedVal { val: elt, ty: MslType::Scalar(vsc) }, &scalar_target)?;
                        let cl = self.const_i32(fb, lane as i64);
                        acc = fb.emit(AirInst::InsertElement { vec: acc, elt: conv.val, idx: cl });
                        lane += 1;
                    }
                }
                _ => return Err(format!("cannot construct vector from {:?}", v.ty)),
            }
        }
        Ok(TypedVal { val: acc, ty: out_ty })
    }

    fn emit_mat_ctor(&mut self, fb: &mut FnBuilder, sc: &ScalarTy, cols: u8, rows: u8, args: &[Expr]) -> Result<TypedVal, String> {
        let out_ty = MslType::Mat(*sc, cols, rows);
        let out_aty = self.lower_type(&out_ty)?;
        let col_ty = MslType::Vec(*sc, rows);
        let mut acc = fb.const_val(AirConst::Null(out_aty));
        if args.len() == cols as usize {
            for (c, arg) in args.iter().enumerate() {
                let cv = self.emit_expr_as(fb, arg, &col_ty)?;
                acc = fb.emit(AirInst::InsertValue { agg: acc, val: cv.val, indices: vec![c as u32] });
            }
            return Ok(TypedVal { val: acc, ty: out_ty });
        }
        if args.len() == (cols as usize) * (rows as usize) {
            for c in 0..cols {
                let slice = &args[(c as usize * rows as usize)..((c as usize + 1) * rows as usize)];
                let cv = self.emit_vec_ctor(fb, sc, rows, slice)?;
                acc = fb.emit(AirInst::InsertValue { agg: acc, val: cv.val, indices: vec![c as u32] });
            }
            return Ok(TypedVal { val: acc, ty: out_ty });
        }
        if args.len() == 1 {
            // Diagonal scalar matrix `float3x3(1.0)`
            let diag = self.emit_expr_as(fb, &args[0], &MslType::Scalar(*sc))?;
            let col_aty = self.lower_type(&col_ty)?;
            for c in 0..cols {
                let mut col_v = fb.const_val(AirConst::Null(col_aty));
                if c < rows {
                    let cr = self.const_i32(fb, c as i64);
                    col_v = fb.emit(AirInst::InsertElement { vec: col_v, elt: diag.val, idx: cr });
                }
                acc = fb.emit(AirInst::InsertValue { agg: acc, val: col_v, indices: vec![c as u32] });
            }
            return Ok(TypedVal { val: acc, ty: out_ty });
        }
        Err(format!("unsupported matrix constructor arity {} for {}x{}", args.len(), cols, rows))
    }

    fn emit_builtin_math(&mut self, fb: &mut FnBuilder, name: &str, args: &[Expr]) -> Result<TypedVal, String> {
        let mut vals = Vec::with_capacity(args.len());
        for a in args {
            vals.push(self.emit_expr(fb, a)?);
        }
        match name {
            "abs" | "fabs" => {
                let x = vals.into_iter().next().ok_or("abs needs 1 arg")?;
                if is_float_ty(&x.ty) {
                    let sfx = air_float_suffix(&x.ty)?;
                    let aty = self.lower_type(&x.ty)?;
                    let (callee, fn_ty) = self.declare_intrinsic(&format!("air.fabs.{sfx}"), aty, vec![aty]);
                    let res = fb.emit(AirInst::Call { fn_ty, callee, args: vec![x.val], is_void: false });
                    Ok(TypedVal { val: res, ty: x.ty })
                } else {
                    let z = self.emit_zero_const(fb, &x.ty)?;
                    let neg = fb.emit(AirInst::BinOp { op: BinOpCode::Sub, lhs: z, rhs: x.val });
                    let lt = fb.emit(AirInst::Cmp { pred: CmpPred::ICmpSlt, lhs: x.val, rhs: z });
                    let res = fb.emit(AirInst::Select { cond: lt, true_val: neg, false_val: x.val });
                    Ok(TypedVal { val: res, ty: x.ty })
                }
            }
            "min" | "fmin" | "max" | "fmax" => {
                if vals.len() < 2 {
                    return Err(format!("{name} needs 2 args"));
                }
                let ty = common_type(&vals[0].ty, &vals[1].ty);
                let a = self.convert_val(fb, vals[0].clone(), &ty)?;
                let b = self.convert_val(fb, vals[1].clone(), &ty)?;
                if is_float_ty(&ty) {
                    let sfx = air_float_suffix(&ty)?;
                    let op_name = if name.contains("min") { "fmin" } else { "fmax" };
                    let aty = self.lower_type(&ty)?;
                    let (callee, fn_ty) =
                        self.declare_intrinsic(&format!("air.{op_name}.{sfx}"), aty, vec![aty, aty]);
                    let res = fb.emit(AirInst::Call { fn_ty, callee, args: vec![a.val, b.val], is_void: false });
                    Ok(TypedVal { val: res, ty })
                } else {
                    let pred = match (name.contains("min"), is_unsigned_ty(&ty)) {
                        (true, true) => CmpPred::ICmpUlt,
                        (true, false) => CmpPred::ICmpSlt,
                        (false, true) => CmpPred::ICmpUgt,
                        (false, false) => CmpPred::ICmpSgt,
                    };
                    let c = fb.emit(AirInst::Cmp { pred, lhs: a.val, rhs: b.val });
                    let res = fb.emit(AirInst::Select { cond: c, true_val: a.val, false_val: b.val });
                    Ok(TypedVal { val: res, ty })
                }
            }
            "clamp" => {
                if vals.len() < 3 {
                    return Err("clamp needs 3 args".to_owned());
                }
                let ty = common_type(&common_type(&vals[0].ty, &vals[1].ty), &vals[2].ty);
                let x = self.convert_val(fb, vals[0].clone(), &ty)?;
                let lo = self.convert_val(fb, vals[1].clone(), &ty)?;
                let hi = self.convert_val(fb, vals[2].clone(), &ty)?;
                if is_float_ty(&ty) {
                    let sfx = air_float_suffix(&ty)?;
                    let aty = self.lower_type(&ty)?;
                    let (callee, fn_ty) =
                        self.declare_intrinsic(&format!("air.clamp.{sfx}"), aty, vec![aty, aty, aty]);
                    let res = fb.emit(AirInst::Call {
                        fn_ty,
                        callee,
                        args: vec![x.val, lo.val, hi.val],
                        is_void: false,
                    });
                    Ok(TypedVal { val: res, ty })
                } else {
                    let (gt_pred, lt_pred) = if is_unsigned_ty(&ty) {
                        (CmpPred::ICmpUgt, CmpPred::ICmpUlt)
                    } else {
                        (CmpPred::ICmpSgt, CmpPred::ICmpSlt)
                    };
                    let c1 = fb.emit(AirInst::Cmp { pred: gt_pred, lhs: x.val, rhs: lo.val });
                    let m1 = fb.emit(AirInst::Select { cond: c1, true_val: x.val, false_val: lo.val });
                    let c2 = fb.emit(AirInst::Cmp { pred: lt_pred, lhs: m1, rhs: hi.val });
                    let m2 = fb.emit(AirInst::Select { cond: c2, true_val: m1, false_val: hi.val });
                    Ok(TypedVal { val: m2, ty })
                }
            }
            "saturate" => {
                let x = vals.into_iter().next().ok_or("saturate needs 1 arg")?;
                let lo = self.emit_float_splat(fb, &x.ty, 0.0)?;
                let hi = self.emit_float_splat(fb, &x.ty, 1.0)?;
                let sfx = air_float_suffix(&x.ty)?;
                let aty = self.lower_type(&x.ty)?;
                let (callee, fn_ty) =
                    self.declare_intrinsic(&format!("air.clamp.{sfx}"), aty, vec![aty, aty, aty]);
                let res = fb.emit(AirInst::Call { fn_ty, callee, args: vec![x.val, lo, hi], is_void: false });
                Ok(TypedVal { val: res, ty: x.ty })
            }
            "mix" => {
                if vals.len() < 3 {
                    return Err("mix needs 3 args".to_owned());
                }
                let ty = common_type(&common_type(&vals[0].ty, &vals[1].ty), &vals[2].ty);
                let a = self.convert_val(fb, vals[0].clone(), &ty)?;
                let b = self.convert_val(fb, vals[1].clone(), &ty)?;
                let t = self.convert_val(fb, vals[2].clone(), &ty)?;
                let diff = fb.emit(AirInst::BinOp { op: BinOpCode::Sub, lhs: b.val, rhs: a.val });
                let prod = fb.emit(AirInst::BinOp { op: BinOpCode::Mul, lhs: diff, rhs: t.val });
                let res = fb.emit(AirInst::BinOp { op: BinOpCode::Add, lhs: a.val, rhs: prod });
                Ok(TypedVal { val: res, ty })
            }
            "dot" => {
                if vals.len() < 2 {
                    return Err("dot needs 2 args".to_owned());
                }
                let ty = common_type(&vals[0].ty, &vals[1].ty);
                let a = self.convert_val(fb, vals[0].clone(), &ty)?;
                let b = self.convert_val(fb, vals[1].clone(), &ty)?;
                match &ty {
                    MslType::Vec(sc, n) => self.emit_dot(fb, a.val, b.val, sc, *n),
                    MslType::Scalar(_) => {
                        let p = fb.emit(AirInst::BinOp { op: BinOpCode::Mul, lhs: a.val, rhs: b.val });
                        Ok(TypedVal { val: p, ty })
                    }
                    _ => Err("dot requires vector or scalar".to_owned()),
                }
            }
            "length" => {
                let x = vals.into_iter().next().ok_or("length needs 1 arg")?;
                let d = match &x.ty {
                    MslType::Vec(sc, n) => self.emit_dot(fb, x.val, x.val, sc, *n)?,
                    _ => TypedVal {
                        val: fb.emit(AirInst::BinOp { op: BinOpCode::Mul, lhs: x.val, rhs: x.val }),
                        ty: x.ty,
                    },
                };
                self.emit_unary_air_float(fb, "sqrt", d)
            }
            "distance" => {
                if vals.len() < 2 {
                    return Err("distance needs 2 args".to_owned());
                }
                let diff = self.emit_arith(fb, BinaryOp::Sub, vals[0].clone(), vals[1].clone())?;
                let d = match &diff.ty {
                    MslType::Vec(sc, n) => self.emit_dot(fb, diff.val, diff.val, sc, *n)?,
                    _ => TypedVal {
                        val: fb.emit(AirInst::BinOp { op: BinOpCode::Mul, lhs: diff.val, rhs: diff.val }),
                        ty: diff.ty,
                    },
                };
                self.emit_unary_air_float(fb, "sqrt", d)
            }
            "normalize" => {
                let x = vals.into_iter().next().ok_or("normalize needs 1 arg")?;
                let len = match &x.ty {
                    MslType::Vec(sc, n) => {
                        let d = self.emit_dot(fb, x.val, x.val, sc, *n)?;
                        self.emit_unary_air_float(fb, "rsqrt", d)?
                    }
                    _ => return Ok(x),
                };
                self.emit_arith(fb, BinaryOp::Mul, x, len)
            }
            "sqrt" | "rsqrt" | "floor" | "ceil" | "round" | "trunc" | "fract" | "sin" | "cos"
            | "tan" | "asin" | "acos" | "atan" | "exp" | "exp2" | "log" | "log2" | "dfdx"
            | "dfdy" | "fwidth" => {
                let x = vals.into_iter().next().ok_or_else(|| format!("{name} needs 1 arg"))?;
                if name == "fwidth" {
                    let dx = self.emit_unary_air_float(fb, "dfdx", x.clone())?;
                    let dy = self.emit_unary_air_float(fb, "dfdy", x)?;
                    let adx = self.emit_unary_air_float(fb, "fabs", dx)?;
                    let ady = self.emit_unary_air_float(fb, "fabs", dy)?;
                    return self.emit_arith(fb, BinaryOp::Add, adx, ady);
                }
                self.emit_unary_air_float(fb, name, x)
            }
            "pow" | "powr" | "atan2" | "fmod" => {
                if vals.len() < 2 {
                    return Err(format!("{name} needs 2 args"));
                }
                let ty = common_type(&vals[0].ty, &vals[1].ty);
                let a = self.convert_val(fb, vals[0].clone(), &ty)?;
                let b = self.convert_val(fb, vals[1].clone(), &ty)?;
                let sfx = air_float_suffix(&ty)?;
                let aty = self.lower_type(&ty)?;
                let op = if name == "pow" { "pow" } else { name };
                let (callee, fn_ty) = self.declare_intrinsic(&format!("air.{op}.{sfx}"), aty, vec![aty, aty]);
                let res = fb.emit(AirInst::Call { fn_ty, callee, args: vec![a.val, b.val], is_void: false });
                Ok(TypedVal { val: res, ty })
            }
            "step" => {
                if vals.len() < 2 {
                    return Err("step needs 2 args".to_owned());
                }
                let ty = common_type(&vals[0].ty, &vals[1].ty);
                let edge = self.convert_val(fb, vals[0].clone(), &ty)?;
                let x = self.convert_val(fb, vals[1].clone(), &ty)?;
                let c = fb.emit(AirInst::Cmp { pred: CmpPred::FCmpOlt, lhs: x.val, rhs: edge.val });
                let z = self.emit_float_splat(fb, &ty, 0.0)?;
                let o = self.emit_float_splat(fb, &ty, 1.0)?;
                let res = fb.emit(AirInst::Select { cond: c, true_val: z, false_val: o });
                Ok(TypedVal { val: res, ty })
            }
            "smoothstep" => {
                if vals.len() < 3 {
                    return Err("smoothstep needs 3 args".to_owned());
                }
                let ty = common_type(&common_type(&vals[0].ty, &vals[1].ty), &vals[2].ty);
                let e0 = self.convert_val(fb, vals[0].clone(), &ty)?;
                let e1 = self.convert_val(fb, vals[1].clone(), &ty)?;
                let x = self.convert_val(fb, vals[2].clone(), &ty)?;
                let num = fb.emit(AirInst::BinOp { op: BinOpCode::Sub, lhs: x.val, rhs: e0.val });
                let den = fb.emit(AirInst::BinOp { op: BinOpCode::Sub, lhs: e1.val, rhs: e0.val });
                let raw = fb.emit(AirInst::BinOp { op: BinOpCode::SDiv, lhs: num, rhs: den });
                let lo = self.emit_float_splat(fb, &ty, 0.0)?;
                let hi = self.emit_float_splat(fb, &ty, 1.0)?;
                let sfx = air_float_suffix(&ty)?;
                let aty = self.lower_type(&ty)?;
                let (callee, fn_ty) = self.declare_intrinsic(&format!("air.clamp.{sfx}"), aty, vec![aty, aty, aty]);
                let t = fb.emit(AirInst::Call { fn_ty, callee, args: vec![raw, lo, hi], is_void: false });
                let c3 = self.emit_float_splat(fb, &ty, 3.0)?;
                let c2 = self.emit_float_splat(fb, &ty, 2.0)?;
                let t2 = fb.emit(AirInst::BinOp { op: BinOpCode::Mul, lhs: t, rhs: t });
                let two_t = fb.emit(AirInst::BinOp { op: BinOpCode::Mul, lhs: c2, rhs: t });
                let three_minus = fb.emit(AirInst::BinOp { op: BinOpCode::Sub, lhs: c3, rhs: two_t });
                let res = fb.emit(AirInst::BinOp { op: BinOpCode::Mul, lhs: t2, rhs: three_minus });
                Ok(TypedVal { val: res, ty })
            }
            "fma" => {
                if vals.len() < 3 {
                    return Err("fma needs 3 args".to_owned());
                }
                let ty = common_type(&common_type(&vals[0].ty, &vals[1].ty), &vals[2].ty);
                let a = self.convert_val(fb, vals[0].clone(), &ty)?;
                let b = self.convert_val(fb, vals[1].clone(), &ty)?;
                let c = self.convert_val(fb, vals[2].clone(), &ty)?;
                let prod = fb.emit(AirInst::BinOp { op: BinOpCode::Mul, lhs: a.val, rhs: b.val });
                let res = fb.emit(AirInst::BinOp { op: BinOpCode::Add, lhs: prod, rhs: c.val });
                Ok(TypedVal { val: res, ty })
            }
            "select" => {
                // Metal select(false_val, true_val, cond)!
                if vals.len() < 3 {
                    return Err("select needs 3 args".to_owned());
                }
                let ty = common_type(&vals[0].ty, &vals[1].ty);
                let f = self.convert_val(fb, vals[0].clone(), &ty)?;
                let t = self.convert_val(fb, vals[1].clone(), &ty)?;
                let c = vals[2].val;
                let res = fb.emit(AirInst::Select { cond: c, true_val: t.val, false_val: f.val });
                Ok(TypedVal { val: res, ty })
            }
            "any" | "all" => {
                let x = vals.into_iter().next().ok_or("any/all needs 1 arg")?;
                match &x.ty {
                    MslType::Vec(ScalarTy::Bool, n) => {
                        let bop = if name == "any" { BinOpCode::Or } else { BinOpCode::And };
                        let c0 = self.const_i32(fb, 0);
                        let mut acc = fb.emit(AirInst::ExtractElement { vec: x.val, idx: c0 });
                        for i in 1..*n {
                            let ci = self.const_i32(fb, i as i64);
                            let e = fb.emit(AirInst::ExtractElement { vec: x.val, idx: ci });
                            acc = fb.emit(AirInst::BinOp { op: bop, lhs: acc, rhs: e });
                        }
                        Ok(TypedVal { val: acc, ty: MslType::Scalar(ScalarTy::Bool) })
                    }
                    _ => Ok(TypedVal { val: self.coerce_to_bool(fb, x)?, ty: MslType::Scalar(ScalarTy::Bool) }),
                }
            }
            "rint" => {
                let x = vals.into_iter().next().ok_or("rint needs 1 arg")?;
                self.emit_unary_air_float(fb, "round", x)
            }
            "sign" => {
                let x = vals.into_iter().next().ok_or("sign needs 1 arg")?;
                let z = self.emit_zero_const(fb, &x.ty)?;
                if is_float_ty(&x.ty) {
                    let pos = self.emit_float_splat(fb, &x.ty, 1.0)?;
                    let neg = self.emit_float_splat(fb, &x.ty, -1.0)?;
                    let gt = fb.emit(AirInst::Cmp { pred: CmpPred::FCmpOgt, lhs: x.val, rhs: z });
                    let lt = fb.emit(AirInst::Cmp { pred: CmpPred::FCmpOlt, lhs: x.val, rhs: z });
                    let neg_or_zero = fb.emit(AirInst::Select { cond: lt, true_val: neg, false_val: z });
                    let res = fb.emit(AirInst::Select { cond: gt, true_val: pos, false_val: neg_or_zero });
                    Ok(TypedVal { val: res, ty: x.ty })
                } else {
                    let pos = self.emit_int_splat(fb, &x.ty, 1)?;
                    let neg = self.emit_int_splat(fb, &x.ty, -1)?;
                    let gt = fb.emit(AirInst::Cmp { pred: CmpPred::ICmpSgt, lhs: x.val, rhs: z });
                    let lt = fb.emit(AirInst::Cmp { pred: CmpPred::ICmpSlt, lhs: x.val, rhs: z });
                    let neg_or_zero = fb.emit(AirInst::Select { cond: lt, true_val: neg, false_val: z });
                    let res = fb.emit(AirInst::Select { cond: gt, true_val: pos, false_val: neg_or_zero });
                    Ok(TypedVal { val: res, ty: x.ty })
                }
            }
            "cross" => {
                if vals.len() < 2 {
                    return Err("cross needs 2 args".to_owned());
                }
                let ty = common_type(&vals[0].ty, &vals[1].ty);
                let a = self.convert_val(fb, vals[0].clone(), &ty)?;
                let b = self.convert_val(fb, vals[1].clone(), &ty)?;
                match &ty {
                    MslType::Vec(sc, 3) => {
                        let a_yzx = self.emit_swizzle_read(fb, a.val, sc, 3, "yzx")?;
                        let b_zxy = self.emit_swizzle_read(fb, b.val, sc, 3, "zxy")?;
                        let a_zxy = self.emit_swizzle_read(fb, a.val, sc, 3, "zxy")?;
                        let b_yzx = self.emit_swizzle_read(fb, b.val, sc, 3, "yzx")?;
                        let p1 = fb.emit(AirInst::BinOp { op: BinOpCode::Mul, lhs: a_yzx.val, rhs: b_zxy.val });
                        let p2 = fb.emit(AirInst::BinOp { op: BinOpCode::Mul, lhs: a_zxy.val, rhs: b_yzx.val });
                        let res = fb.emit(AirInst::BinOp { op: BinOpCode::Sub, lhs: p1, rhs: p2 });
                        Ok(TypedVal { val: res, ty })
                    }
                    _ => Err("cross requires 3-component vector".to_owned()),
                }
            }
            "reflect" => {
                if vals.len() < 2 {
                    return Err("reflect needs 2 args".to_owned());
                }
                let ty = common_type(&vals[0].ty, &vals[1].ty);
                let i_vec = self.convert_val(fb, vals[0].clone(), &ty)?;
                let n_vec = self.convert_val(fb, vals[1].clone(), &ty)?;
                let d = match &ty {
                    MslType::Vec(sc, n) => self.emit_dot(fb, n_vec.val, i_vec.val, sc, *n)?,
                    _ => TypedVal {
                        val: fb.emit(AirInst::BinOp { op: BinOpCode::Mul, lhs: n_vec.val, rhs: i_vec.val }),
                        ty: ty.clone(),
                    },
                };
                let two = self.emit_float_splat(fb, &d.ty, 2.0)?;
                let two_d = TypedVal {
                    val: fb.emit(AirInst::BinOp { op: BinOpCode::Mul, lhs: two, rhs: d.val }),
                    ty: d.ty,
                };
                let scaled = self.emit_arith(fb, BinaryOp::Mul, two_d, n_vec)?;
                self.emit_arith(fb, BinaryOp::Sub, i_vec, scaled)
            }
            "transpose" => {
                let x = vals.into_iter().next().ok_or("transpose needs 1 arg")?;
                match &x.ty {
                    MslType::Mat(sc, cols, rows) => {
                        let out_ty = MslType::Mat(*sc, *rows, *cols);
                        let out_aty = self.lower_type(&out_ty)?;
                        let out_col_aty = self.lower_type(&MslType::Vec(*sc, *cols))?;
                        let in_cols: Vec<u32> = (0..*cols)
                            .map(|c| fb.emit(AirInst::ExtractValue { agg: x.val, indices: vec![c as u32] }))
                            .collect();
                        let mut acc = fb.const_val(AirConst::Undef(out_aty));
                        for r in 0..*rows {
                            let r_idx = self.const_i32(fb, r as i64);
                            let mut out_col = fb.const_val(AirConst::Undef(out_col_aty));
                            for c in 0..*cols {
                                let elem = fb.emit(AirInst::ExtractElement {
                                    vec: in_cols[c as usize],
                                    idx: r_idx,
                                });
                                let c_idx = self.const_i32(fb, c as i64);
                                out_col = fb.emit(AirInst::InsertElement {
                                    vec: out_col,
                                    elt: elem,
                                    idx: c_idx,
                                });
                            }
                            acc = fb.emit(AirInst::InsertValue {
                                agg: acc,
                                val: out_col,
                                indices: vec![r as u32],
                            });
                        }
                        Ok(TypedVal { val: acc, ty: out_ty })
                    }
                    _ => Err("transpose requires a matrix".to_owned()),
                }
            }
            _ => Err(format!("unsupported MSL builtin function '{name}'")),
        }
    }

    fn emit_unary_air_float(&mut self, fb: &mut FnBuilder, op: &str, x: TypedVal) -> Result<TypedVal, String> {
        let sfx = air_float_suffix(&x.ty)?;
        let aty = self.lower_type(&x.ty)?;
        let (callee, fn_ty) = self.declare_intrinsic(&format!("air.{op}.{sfx}"), aty, vec![aty]);
        let res = fb.emit(AirInst::Call { fn_ty, callee, args: vec![x.val], is_void: false });
        Ok(TypedVal { val: res, ty: x.ty })
    }

    fn emit_swizzle_read(
        &mut self,
        fb: &mut FnBuilder,
        vec: u32,
        sc: &ScalarTy,
        vec_len: u8,
        field: &str,
    ) -> Result<TypedVal, String> {
        let lanes = parse_swizzle(field, vec_len)?;
        if lanes.len() == 1 {
            let ci = self.const_i32(fb, lanes[0] as i64);
            let e = fb.emit(AirInst::ExtractElement { vec, idx: ci });
            return Ok(TypedVal { val: e, ty: MslType::Scalar(*sc) });
        }
        let out_ty = MslType::Vec(*sc, lanes.len() as u8);
        let out_aty = self.lower_type(&out_ty)?;
        let mut acc = fb.const_val(AirConst::Undef(out_aty));
        for (dst, &src) in lanes.iter().enumerate() {
            let cs = self.const_i32(fb, src as i64);
            let e = fb.emit(AirInst::ExtractElement { vec, idx: cs });
            let cd = self.const_i32(fb, dst as i64);
            acc = fb.emit(AirInst::InsertElement { vec: acc, elt: e, idx: cd });
        }
        Ok(TypedVal { val: acc, ty: out_ty })
    }

    fn splat_scalar(&mut self, fb: &mut FnBuilder, val: u32, sc: &ScalarTy, n: u8) -> Result<TypedVal, String> {
        let out_ty = MslType::Vec(*sc, n);
        let out_aty = self.lower_type(&out_ty)?;
        let mut acc = fb.const_val(AirConst::Undef(out_aty));
        for i in 0..n {
            let ci = self.const_i32(fb, i as i64);
            acc = fb.emit(AirInst::InsertElement { vec: acc, elt: val, idx: ci });
        }
        Ok(TypedVal { val: acc, ty: out_ty })
    }

    fn emit_float_splat(&mut self, fb: &mut FnBuilder, ty: &MslType, v: f32) -> Result<u32, String> {
        match ty {
            MslType::Scalar(ScalarTy::Float) => Ok(self.const_f32(fb, v)),
            MslType::Scalar(ScalarTy::Half) => Ok(self.const_half(fb, v)),
            MslType::Vec(ScalarTy::Float, n) => {
                let s = self.const_f32(fb, v);
                Ok(self.splat_scalar(fb, s, &ScalarTy::Float, *n)?.val)
            }
            MslType::Vec(ScalarTy::Half, n) => {
                let s = self.const_half(fb, v);
                Ok(self.splat_scalar(fb, s, &ScalarTy::Half, *n)?.val)
            }
            _ => Err(format!("not a float type: {ty:?}")),
        }
    }

    fn emit_int_splat(&mut self, fb: &mut FnBuilder, ty: &MslType, v: i64) -> Result<u32, String> {
        match ty {
            MslType::Scalar(sc) => {
                let aty = self.lower_type(ty)?;
                let _ = sc;
                Ok(fb.const_val(AirConst::Int(aty, v)))
            }
            MslType::Vec(sc, n) => {
                let saty = self.lower_type(&MslType::Scalar(*sc))?;
                let s = fb.const_val(AirConst::Int(saty, v));
                Ok(self.splat_scalar(fb, s, sc, *n)?.val)
            }
            _ => Err(format!("not an int type: {ty:?}")),
        }
    }

    fn convert_val(&mut self, fb: &mut FnBuilder, v: TypedVal, target: &MslType) -> Result<TypedVal, String> {
        if v.ty == *target {
            return Ok(v);
        }
        // Scalar -> Vector splat
        if let (MslType::Scalar(_), MslType::Vec(dst_sc, n)) = (&v.ty, target) {
            let s = self.convert_val(fb, v, &MslType::Scalar(*dst_sc))?;
            return self.splat_scalar(fb, s.val, dst_sc, *n);
        }
        // Matrix half <-> float conversion
        if let (MslType::Mat(sc_src, c1, r1), MslType::Mat(sc_dst, c2, r2)) = (&v.ty, target) {
            if c1 == c2 && r1 == r2 {
                let out_aty = self.lower_type(target)?;
                let mut acc = fb.const_val(AirConst::Undef(out_aty));
                let dst_col_ty = MslType::Vec(*sc_dst, *r2);
                for c in 0..*c1 {
                    let col = fb.emit(AirInst::ExtractValue { agg: v.val, indices: vec![c as u32] });
                    let cv = self.convert_val(fb, TypedVal { val: col, ty: MslType::Vec(*sc_src, *r1) }, &dst_col_ty)?;
                    acc = fb.emit(AirInst::InsertValue { agg: acc, val: cv.val, indices: vec![c as u32] });
                }
                return Ok(TypedVal { val: acc, ty: target.clone() });
            }
        }
        // Scalar <-> Scalar or Vec <-> Vec (same lanes)
        let (src_sc, dst_sc) = match (&v.ty, target) {
            (MslType::Scalar(a), MslType::Scalar(b)) => (a, b),
            (MslType::Vec(a, n1), MslType::Vec(b, n2)) if n1 == n2 => (a, b),
            _ => return Err(format!("cannot convert {:?} to {:?}", v.ty, target)),
        };
        if src_sc == dst_sc {
            return Ok(TypedVal { val: v.val, ty: target.clone() });
        }
        let to_aty = self.lower_type(target)?;
        let op = match (src_sc, dst_sc) {
            (ScalarTy::Half, ScalarTy::Float) => CastOpCode::FPExt,
            (ScalarTy::Float, ScalarTy::Half) => CastOpCode::FPTrunc,
            (ScalarTy::Int | ScalarTy::Short | ScalarTy::Char, ScalarTy::Float | ScalarTy::Half) => CastOpCode::SIToFP,
            (ScalarTy::UInt | ScalarTy::UShort | ScalarTy::UChar | ScalarTy::Bool, ScalarTy::Float | ScalarTy::Half) => CastOpCode::UIToFP,
            (ScalarTy::Float | ScalarTy::Half, ScalarTy::Int | ScalarTy::Short | ScalarTy::Char) => CastOpCode::FPToSI,
            (ScalarTy::Float | ScalarTy::Half, ScalarTy::UInt | ScalarTy::UShort | ScalarTy::UChar | ScalarTy::Bool) => CastOpCode::FPToUI,
            (a, b) => {
                let ab = scalar_int_bits(a);
                let bb = scalar_int_bits(b);
                if ab == bb {
                    return Ok(TypedVal { val: v.val, ty: target.clone() });
                } else if ab < bb {
                    if is_unsigned_scalar(a) { CastOpCode::ZExt } else { CastOpCode::SExt }
                } else {
                    CastOpCode::Trunc
                }
            }
        };
        let cast = fb.emit(AirInst::Cast { op, val: v.val, to_ty: to_aty });
        Ok(TypedVal { val: cast, ty: target.clone() })
    }
}

fn scalar_int_bits(sc: &ScalarTy) -> u32 {
    match sc {
        ScalarTy::Bool => 1,
        ScalarTy::Char | ScalarTy::UChar => 8,
        ScalarTy::Short | ScalarTy::UShort => 16,
        ScalarTy::Int | ScalarTy::UInt => 32,
        _ => 32,
    }
}

fn is_unsigned_scalar(sc: &ScalarTy) -> bool {
    matches!(sc, ScalarTy::Bool | ScalarTy::UChar | ScalarTy::UShort | ScalarTy::UInt)
}

fn is_float_ty(ty: &MslType) -> bool {
    matches!(
        ty,
        MslType::Scalar(ScalarTy::Float | ScalarTy::Half)
            | MslType::Vec(ScalarTy::Float | ScalarTy::Half, _)
    )
}

fn is_unsigned_ty(ty: &MslType) -> bool {
    match ty {
        MslType::Scalar(sc) | MslType::Vec(sc, _) => is_unsigned_scalar(sc),
        _ => false,
    }
}

fn promote_scalar(a: &ScalarTy, b: &ScalarTy) -> ScalarTy {
    if *a == ScalarTy::Float || *b == ScalarTy::Float {
        ScalarTy::Float
    } else if *a == ScalarTy::Half || *b == ScalarTy::Half {
        ScalarTy::Half
    } else if *a == ScalarTy::UInt || *b == ScalarTy::UInt {
        ScalarTy::UInt
    } else {
        ScalarTy::Int
    }
}

fn common_type(a: &MslType, b: &MslType) -> MslType {
    match (a, b) {
        (MslType::Vec(sa, na), MslType::Vec(sb, _)) => MslType::Vec(promote_scalar(sa, sb), *na),
        (MslType::Vec(sa, na), MslType::Scalar(sb)) => MslType::Vec(promote_scalar(sa, sb), *na),
        (MslType::Scalar(sa), MslType::Vec(sb, nb)) => MslType::Vec(promote_scalar(sa, sb), *nb),
        (MslType::Scalar(sa), MslType::Scalar(sb)) => MslType::Scalar(promote_scalar(sa, sb)),
        _ => a.clone(),
    }
}

fn compound_to_binop(op: BinaryOp) -> BinaryOp {
    match op {
        BinaryOp::AddAssign => BinaryOp::Add,
        BinaryOp::SubAssign => BinaryOp::Sub,
        BinaryOp::MulAssign => BinaryOp::Mul,
        BinaryOp::DivAssign => BinaryOp::Div,
        BinaryOp::RemAssign => BinaryOp::Rem,
        other => other,
    }
}

fn air_float_suffix(ty: &MslType) -> Result<String, String> {
    match ty {
        MslType::Scalar(ScalarTy::Float) => Ok("f32".to_owned()),
        MslType::Scalar(ScalarTy::Half) => Ok("f16".to_owned()),
        MslType::Vec(ScalarTy::Float, n) => Ok(format!("v{n}f32")),
        MslType::Vec(ScalarTy::Half, n) => Ok(format!("v{n}f16")),
        _ => Err(format!("expected float/half type for AIR math intrinsic, got {ty:?}")),
    }
}

fn parse_swizzle(field: &str, max_lanes: u8) -> Result<Vec<u8>, String> {
    if field.is_empty() || field.len() > 4 {
        return Err(format!("invalid swizzle '.{field}'"));
    }
    let mut out = Vec::with_capacity(field.len());
    for ch in field.chars() {
        let idx = match ch {
            'x' | 'r' => 0,
            'y' | 'g' => 1,
            'z' | 'b' => 2,
            'w' | 'a' => 3,
            _ => return Err(format!("invalid swizzle char '{ch}' in '.{field}'")),
        };
        if idx >= max_lanes {
            return Err(format!("swizzle '.{field}' out of bounds for {max_lanes}-lane vector"));
        }
        out.push(idx);
    }
    Ok(out)
}

/// IEEE 754 float32 -> float16 bit conversion (round-to-nearest-even).
pub(crate) fn f32_to_f16_bits(val: f32) -> u16 {
    let bits = val.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let exp = ((bits >> 23) & 0xFF) as i32;
    let mant = bits & 0x007F_FFFF;
    if exp == 255 {
        return sign | 0x7C00 | if mant != 0 { (0x0200 | (mant >> 13)) as u16 } else { 0 };
    }
    if exp == 0 {
        return sign;
    }
    let new_exp = exp - 127 + 15;
    if new_exp >= 31 {
        return sign | 0x7C00;
    }
    if new_exp <= 0 {
        let shift = (14 - new_exp) as u32;
        if shift > 24 {
            return sign;
        }
        let sig = 0x0080_0000u32 | mant;
        let halfway = 1u32 << (shift - 1);
        let rem = sig & ((1u32 << shift) - 1);
        let mut m = sig >> shift;
        if rem > halfway || (rem == halfway && (m & 1) != 0) {
            m += 1;
        }
        return sign | (m as u16);
    }
    let round_bits = mant & 0x1FFF;
    let mut m10 = (mant >> 13) as u16;
    if round_bits > 0x1000 || (round_bits == 0x1000 && (m10 & 1) != 0) {
        m10 += 1;
    }
    if m10 >= 0x0400 {
        let next_exp = new_exp + 1;
        if next_exp >= 31 {
            return sign | 0x7C00;
        }
        return sign | ((next_exp as u16) << 10);
    }
    sign | ((new_exp as u16) << 10) | m10
}
