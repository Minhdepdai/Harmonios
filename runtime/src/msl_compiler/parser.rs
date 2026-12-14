//! Recursive-descent parser for Metal Shading Language (MSL).

use std::collections::{HashMap, HashSet};

use super::ast::*;
use super::lexer::Token;

const MAX_PARSE_DEPTH: usize = 128;

pub fn parse(tokens: &[Token]) -> Result<TranslationUnit, String> {
    let mut p = Parser {
        toks: tokens,
        pos: 0,
        depth: 0,
        struct_names: HashSet::new(),
        const_int_arrays: HashMap::new(),
    };
    p.parse_tu()
}

struct Parser<'a> {
    toks: &'a [Token],
    pos: usize,
    depth: usize,
    struct_names: HashSet<String>,
    const_int_arrays: HashMap<String, Vec<u32>>,
}

impl<'a> Parser<'a> {
    #[inline]
    fn with_depth<T>(
        &mut self,
        f: impl FnOnce(&mut Self) -> Result<T, String>,
    ) -> Result<T, String> {
        if self.depth >= MAX_PARSE_DEPTH {
            return Err(format!("parser recursion limit ({MAX_PARSE_DEPTH}) exceeded at tok {}", self.pos));
        }
        self.depth += 1;
        let res = f(self);
        self.depth -= 1;
        res
    }

    fn peek(&self) -> &'a Token {
        self.toks.get(self.pos).unwrap_or(&Token::Eof)
    }

    fn peek_at(&self, off: usize) -> &'a Token {
        self.toks.get(self.pos + off).unwrap_or(&Token::Eof)
    }

    #[inline]
    fn skip(&mut self) {
        if self.pos < self.toks.len() {
            self.pos += 1;
        }
    }

    #[inline]
    fn advance(&mut self) -> &'a Token {
        let tok = self.toks.get(self.pos).unwrap_or(&Token::Eof);
        if self.pos < self.toks.len() {
            self.pos += 1;
        }
        tok
    }

    fn eat(&mut self, expected: &Token) -> bool {
        if self.peek() == expected {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn expect(&mut self, expected: &Token) -> Result<(), String> {
        if self.eat(expected) {
            Ok(())
        } else {
            Err(format!("expected {expected:?}, got {:?} at tok {}", self.peek(), self.pos))
        }
    }

    fn is_ident(&self, s: &str) -> bool {
        matches!(self.peek(), Token::Ident(id) if id == s)
    }

    fn eat_ident(&mut self, s: &str) -> bool {
        if self.is_ident(s) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn expect_ident(&mut self) -> Result<String, String> {
        let pos = self.pos;
        match self.advance() {
            Token::Ident(s) => Ok(s.clone()),
            other => Err(format!("expected identifier, got {other:?} at tok {pos}")),
        }
    }

    fn parse_tu(&mut self) -> Result<TranslationUnit, String> {
        let mut structs = Vec::new();
        let mut globals = Vec::new();
        let mut functions = Vec::new();

        while !matches!(self.peek(), Token::Eof) {
            if self.eat(&Token::Semi) {
                continue;
            }
            // `using namespace metal;`
            if self.eat_ident("using") {
                while !matches!(self.peek(), Token::Semi | Token::Eof) {
                    self.skip();
                }
                self.eat(&Token::Semi);
                continue;
            }
            // `struct Name { ... };`
            if self.is_ident("struct") && matches!(self.peek_at(2), Token::LBrace) {
                let st = self.parse_struct()?;
                self.struct_names.insert(st.name.clone());
                structs.push(st);
                continue;
            }
            // Forward struct declaration `struct Name;`
            if self.is_ident("struct") && matches!(self.peek_at(2), Token::Semi) {
                self.skip();
                let name = self.expect_ident()?;
                self.struct_names.insert(name);
                self.expect(&Token::Semi)?;
                continue;
            }
            // Function or global constant
            let mut stage = FnStage::Helper;
            let mut is_global_const = false;
            loop {
                if self.eat_ident("vertex") {
                    stage = FnStage::Vertex;
                } else if self.eat_ident("fragment") {
                    stage = FnStage::Fragment;
                } else if self.eat_ident("inline")
                    || self.eat_ident("static")
                    || self.eat_ident("constexpr")
                {
                    if matches!(self.toks.get(self.pos.saturating_sub(1)), Some(Token::Ident(s)) if s == "constexpr") {
                        is_global_const = true;
                    }
                } else if self.is_ident("constant") && stage == FnStage::Helper {
                    self.skip();
                    is_global_const = true;
                } else {
                    break;
                }
            }
            let ret_ty = self.parse_type()?;
            let name = self.expect_ident()?;

            // Array suffix for global const `constant float kA[4] = ...;` or `constexpr constant uint xlt_remap_o[] = {...};`
            if (*self.peek() == Token::LBracket && *self.peek_at(1) != Token::LBracket)
                || matches!(self.peek(), Token::Eq | Token::Semi)
            {
                let mut ty = ret_ty;
                let mut unsized_array = false;
                if *self.peek() == Token::LBracket && *self.peek_at(1) != Token::LBracket {
                    self.skip();
                    if self.eat(&Token::RBracket) {
                        unsized_array = true;
                    } else {
                        let n = self.parse_array_len()?;
                        self.expect(&Token::RBracket)?;
                        ty = MslType::Array(Box::new(ty), n);
                    }
                }
                if self.eat(&Token::Eq) {
                    let init = self.parse_expr()?;
                    self.expect(&Token::Semi)?;
                    if unsized_array {
                        let n = match &init {
                            Expr::InitList(elems) => elems.len(),
                            _ => return Err("unsized array requires initializer list".into()),
                        };
                        ty = MslType::Array(Box::new(ty), n);
                    }
                    if let Expr::InitList(elems) = &init {
                        let vals: Option<Vec<u32>> = elems
                            .iter()
                            .map(|e| match e {
                                Expr::IntLit(v, _) if *v >= 0 => Some(*v as u32),
                                _ => None,
                            })
                            .collect();
                        if let Some(vals) = vals {
                            self.const_int_arrays.insert(name.clone(), vals);
                        }
                    }
                    let _ = is_global_const;
                    globals.push(GlobalConst { name, ty, init });
                } else {
                    self.expect(&Token::Semi)?;
                }
                continue;
            }

            // Function parameters
            self.expect(&Token::LParen)?;
            let mut params = Vec::new();
            if !self.eat(&Token::RParen) {
                loop {
                    let mut p_ty = self.parse_type()?;
                    let mut p_name = String::new();
                    if let Token::Ident(_) = self.peek() {
                        p_name = self.expect_ident()?;
                    }
                    if *self.peek() == Token::LBracket && *self.peek_at(1) != Token::LBracket {
                        self.skip();
                        let n = self.parse_array_len()?;
                        self.expect(&Token::RBracket)?;
                        p_ty = MslType::Array(Box::new(p_ty), n);
                    }
                    let p_attrs = self.parse_attrs()?;
                    params.push(FnParam {
                        name: p_name,
                        ty: p_ty,
                        attrs: p_attrs,
                    });
                    if !self.eat(&Token::Comma) {
                        break;
                    }
                }
                self.expect(&Token::RParen)?;
            }
            let ret_attrs = self.parse_attrs()?;
            if self.eat(&Token::Semi) {
                // Prototype declaration — skip body
                continue;
            }
            let body = self.parse_block()?;
            functions.push(FnDecl {
                stage,
                name,
                ret_ty,
                ret_attrs,
                params,
                body,
            });
        }

        Ok(TranslationUnit {
            structs,
            globals,
            functions,
        })
    }

    fn parse_struct(&mut self) -> Result<StructDecl, String> {
        self.expect_ident()?; // "struct"
        let name = self.expect_ident()?;
        self.expect(&Token::LBrace)?;
        let mut fields = Vec::new();
        while !self.eat(&Token::RBrace) {
            if self.eat(&Token::Semi) {
                continue;
            }
            let mut ty = self.parse_type()?;
            let fname = self.expect_ident()?;
            if *self.peek() == Token::LBracket && *self.peek_at(1) != Token::LBracket {
                self.skip();
                let n = self.parse_array_len()?;
                self.expect(&Token::RBracket)?;
                ty = MslType::Array(Box::new(ty), n);
            }
            let attrs = self.parse_attrs()?;
            self.expect(&Token::Semi)?;
            fields.push(StructField {
                name: fname,
                ty,
                attrs,
            });
        }
        self.eat(&Token::Semi);
        Ok(StructDecl { name, fields })
    }

    fn parse_array_len(&mut self) -> Result<usize, String> {
        match *self.advance() {
            Token::IntLit(v, _) if v >= 0 => Ok(v as usize),
            ref other => Err(format!("expected array size integer, got {other:?}")),
        }
    }

    fn parse_attrs(&mut self) -> Result<Vec<MslAttr>, String> {
        let mut attrs = Vec::new();
        while *self.peek() == Token::LBracket && *self.peek_at(1) == Token::LBracket {
            self.pos += 2;
            loop {
                let key = self.expect_ident()?;
                let attr = if self.eat(&Token::LParen) {
                    let arg = match self.advance() {
                        Token::IntLit(v, _) => Some(*v as u32),
                        Token::Ident(s) => {
                            let s = s.clone();
                            if self.eat(&Token::LBracket) {
                                let idx = self.parse_array_len()?;
                                self.expect(&Token::RBracket)?;
                                let resolved = self
                                    .const_int_arrays
                                    .get(&s)
                                    .and_then(|arr| arr.get(idx))
                                    .copied()
                                    .ok_or_else(|| format!("unresolved constexpr array '{s}[{idx}]' in attr"))?;
                                Some(resolved)
                            } else {
                                let res = match key.as_str() {
                                    "user" => MslAttr::User(s),
                                    _ => MslAttr::Other(format!("{key}({s})")),
                                };
                                self.expect(&Token::RParen)?;
                                attrs.push(res);
                                if !self.eat(&Token::Comma) {
                                    break;
                                }
                                continue;
                            }
                        }
                        other => return Err(format!("unexpected attr arg {other:?}")),
                    };
                    self.expect(&Token::RParen)?;
                    let n = arg.unwrap_or(0);
                    match key.as_str() {
                        "attribute" => MslAttr::Attribute(n),
                        "color" => MslAttr::Color(n),
                        "buffer" => MslAttr::Buffer(n),
                        "texture" => MslAttr::Texture(n),
                        "sampler" => MslAttr::Sampler(n),
                        _ => MslAttr::Other(format!("{key}({n})")),
                    }
                } else {
                    match key.as_str() {
                        "stage_in" => MslAttr::StageIn,
                        "position" => MslAttr::Position,
                        "vertex_id" => MslAttr::VertexId,
                        "instance_id" => MslAttr::InstanceId,
                        "base_vertex" => MslAttr::BaseVertex,
                        "base_instance" => MslAttr::BaseInstance,
                        "front_facing" => MslAttr::FrontFacing,
                        "point_size" => MslAttr::PointSize,
                        "point_coord" => MslAttr::PointCoord,
                        "flat" => MslAttr::Flat,
                        "center_no_perspective" => MslAttr::NoPerspective,
                        "centroid_perspective" | "centroid_no_perspective" => MslAttr::Centroid,
                        "sample_perspective" | "sample_no_perspective" => MslAttr::Sample,
                        _ => MslAttr::Other(key),
                    }
                };
                attrs.push(attr);
                if !self.eat(&Token::Comma) {
                    break;
                }
            }
            self.expect(&Token::RBracket)?;
            self.expect(&Token::RBracket)?;
        }
        Ok(attrs)
    }

    fn parse_type(&mut self) -> Result<MslType, String> {
        let mut addr = AddrSpace::Thread;
        loop {
            if self.eat_ident("const") || self.eat_ident("struct") {
                continue;
            } else if self.eat_ident("constant") {
                addr = AddrSpace::Constant;
            } else if self.eat_ident("device") {
                addr = AddrSpace::Device;
            } else if self.eat_ident("thread") {
                addr = AddrSpace::Thread;
            } else {
                break;
            }
        }
        // Optional `metal::` or `simd::` namespace prefix
        if matches!(self.peek(), Token::Ident(_)) && *self.peek_at(1) == Token::ColonColon {
            self.pos += 2;
        }
        let name = self.expect_ident()?;
        let tex_kind = match name.as_str() {
            "texture1d" => Some(TextureKind::Tex1D),
            "texture2d" | "texture2d_ms" => Some(TextureKind::Tex2D),
            "texture2d_array" => Some(TextureKind::Tex2DArray),
            "texture3d" => Some(TextureKind::Tex3D),
            "texturecube" => Some(TextureKind::TexCube),
            "texturecube_array" => Some(TextureKind::TexCubeArray),
            "depth2d" | "depth2d_ms" => Some(TextureKind::Depth2D),
            "depth2d_array" => Some(TextureKind::Depth2DArray),
            "depthcube" | "depthcube_array" => Some(TextureKind::DepthCube),
            _ => None,
        };
        let mut base = if let Some(kind) = tex_kind {
            let mut elem = ScalarTy::Float;
            if self.eat(&Token::Lt) {
                let tname = self.expect_ident()?;
                elem = parse_scalar_name(&tname).unwrap_or(ScalarTy::Float);
                while !matches!(self.peek(), Token::Gt | Token::Eof) {
                    self.skip();
                }
                self.expect(&Token::Gt)?;
            }
            MslType::Texture(kind, elem)
        } else if name == "sampler" {
            MslType::Sampler
        } else if let Some(ty) = parse_builtin_type(&name) {
            ty
        } else {
            MslType::Struct(name)
        };
        // Trailing `const`, `*`, `&`
        loop {
            if self.eat_ident("const") {
                continue;
            } else if self.eat(&Token::Star) {
                base = MslType::Ptr(addr, Box::new(base));
            } else if self.eat(&Token::Amp) {
                base = MslType::Ref(addr, Box::new(base));
            } else {
                break;
            }
        }
        Ok(base)
    }

    fn is_type_start(&self) -> bool {
        let tok = self.peek();
        let Token::Ident(s) = tok else {
            return false;
        };
        if matches!(
            s.as_str(),
            "const"
                | "constant"
                | "device"
                | "thread"
                | "struct"
                | "texture1d"
                | "texture2d"
                | "texture2d_ms"
                | "texture2d_array"
                | "texture3d"
                | "texturecube"
                | "texturecube_array"
                | "depth2d"
                | "depth2d_ms"
                | "depth2d_array"
                | "depthcube"
                | "depthcube_array"
                | "sampler"
        ) {
            return true;
        }
        if *self.peek_at(1) == Token::ColonColon {
            if let Token::Ident(s2) = self.peek_at(2) {
                return parse_builtin_type(s2).is_some()
                    || matches!(
                        s2.as_str(),
                        "texture1d"
                            | "texture2d"
                            | "texture2d_ms"
                            | "texture2d_array"
                            | "texture3d"
                            | "texturecube"
                            | "texturecube_array"
                            | "depth2d"
                            | "depth2d_ms"
                            | "depth2d_array"
                            | "depthcube"
                            | "depthcube_array"
                            | "sampler"
                    );
            }
        }
        if parse_builtin_type(s).is_some() || self.struct_names.contains(s) {
            // Distinguish `float4(x, y, z, w)` constructor expr vs `float4 v = ...` decl!
            return !matches!(self.peek_at(1), Token::LParen);
        }
        false
    }

    fn parse_block(&mut self) -> Result<Vec<Stmt>, String> {
        self.expect(&Token::LBrace)?;
        let mut stmts = Vec::new();
        while !self.eat(&Token::RBrace) {
            if matches!(self.peek(), Token::Eof) {
                return Err("unexpected EOF inside block".to_owned());
            }
            if self.eat(&Token::Semi) {
                continue;
            }
            self.parse_stmt_into(&mut stmts)?;
        }
        Ok(stmts)
    }

    fn parse_stmt(&mut self) -> Result<Stmt, String> {
        let mut v = Vec::new();
        self.parse_stmt_into(&mut v)?;
        if v.len() == 1 {
            Ok(v.pop().unwrap())
        } else {
            Ok(Stmt::Block(v))
        }
    }

    fn parse_stmt_into(&mut self, out: &mut Vec<Stmt>) -> Result<(), String> {
        self.with_depth(|p| p.parse_stmt_into_inner(out))
    }

    fn parse_stmt_into_inner(&mut self, out: &mut Vec<Stmt>) -> Result<(), String> {
        if *self.peek() == Token::LBrace {
            out.push(Stmt::Block(self.parse_block()?));
            return Ok(());
        }
        if self.eat_ident("return") {
            let val = if *self.peek() == Token::Semi {
                None
            } else {
                Some(self.parse_expr()?)
            };
            self.expect(&Token::Semi)?;
            out.push(Stmt::Return(val));
            return Ok(());
        }
        if self.eat_ident("discard_fragment") {
            self.expect(&Token::LParen)?;
            self.expect(&Token::RParen)?;
            self.expect(&Token::Semi)?;
            out.push(Stmt::Discard);
            return Ok(());
        }
        if self.eat_ident("break") {
            self.expect(&Token::Semi)?;
            out.push(Stmt::Break);
            return Ok(());
        }
        if self.eat_ident("continue") {
            self.expect(&Token::Semi)?;
            out.push(Stmt::Continue);
            return Ok(());
        }
        if self.eat_ident("if") {
            self.expect(&Token::LParen)?;
            let cond = self.parse_expr()?;
            self.expect(&Token::RParen)?;
            let then_br = Box::new(self.parse_stmt()?);
            let else_br = if self.eat_ident("else") {
                Some(Box::new(self.parse_stmt()?))
            } else {
                None
            };
            out.push(Stmt::If { cond, then_br, else_br });
            return Ok(());
        }
        if self.eat_ident("while") {
            self.expect(&Token::LParen)?;
            let cond = self.parse_expr()?;
            self.expect(&Token::RParen)?;
            let body = Box::new(self.parse_stmt()?);
            out.push(Stmt::While { cond, body });
            return Ok(());
        }
        if self.eat_ident("do") {
            let body = Box::new(self.parse_stmt()?);
            if !self.eat_ident("while") {
                return Err("expected 'while' after do body".to_owned());
            }
            self.expect(&Token::LParen)?;
            let cond = self.parse_expr()?;
            self.expect(&Token::RParen)?;
            self.expect(&Token::Semi)?;
            out.push(Stmt::DoWhile { body, cond });
            return Ok(());
        }
        if self.eat_ident("switch") {
            self.expect(&Token::LParen)?;
            let cond = self.parse_expr()?;
            self.expect(&Token::RParen)?;
            self.expect(&Token::LBrace)?;
            let mut cases = Vec::new();
            while !self.eat(&Token::RBrace) {
                let mut labels = Vec::new();
                loop {
                    if self.eat_ident("case") {
                        let neg = self.eat(&Token::Minus);
                        let val = match self.advance() {
                            Token::IntLit(v, _) => if neg { -(*v) } else { *v },
                            other => return Err(format!("expected integer case label, got {other:?}")),
                        };
                        self.expect(&Token::Colon)?;
                        labels.push(Some(val));
                    } else if self.eat_ident("default") {
                        self.expect(&Token::Colon)?;
                        labels.push(None);
                    } else {
                        break;
                    }
                }
                if labels.is_empty() {
                    return Err(format!("expected case/default in switch, got {:?} at tok {}", self.peek(), self.pos));
                }
                let mut body = Vec::new();
                while *self.peek() != Token::RBrace
                    && !matches!(self.peek(), Token::Ident(s) if s == "case" || s == "default")
                {
                    if self.eat(&Token::Semi) {
                        continue;
                    }
                    self.parse_stmt_into(&mut body)?;
                }
                cases.push(SwitchCase { labels, body });
            }
            out.push(Stmt::Switch { cond, cases });
            return Ok(());
        }
        if self.eat_ident("for") {
            self.expect(&Token::LParen)?;
            let init = if self.eat(&Token::Semi) {
                None
            } else {
                let mut init_stmts = Vec::new();
                self.parse_stmt_into(&mut init_stmts)?;
                Some(Box::new(if init_stmts.len() == 1 {
                    init_stmts.pop().unwrap()
                } else {
                    Stmt::Block(init_stmts)
                }))
            };
            let cond = if *self.peek() == Token::Semi {
                None
            } else {
                Some(self.parse_expr()?)
            };
            self.expect(&Token::Semi)?;
            let step = if *self.peek() == Token::RParen {
                None
            } else {
                Some(self.parse_comma_expr()?)
            };
            self.expect(&Token::RParen)?;
            let body = Box::new(self.parse_stmt()?);
            out.push(Stmt::For { init, cond, step, body });
            return Ok(());
        }
        if self.is_type_start() {
            let base_ty = self.parse_type()?;
            loop {
                let mut ty = base_ty.clone();
                let name = self.expect_ident()?;
                if self.eat(&Token::LBracket) {
                    let n = self.parse_array_len()?;
                    self.expect(&Token::RBracket)?;
                    ty = MslType::Array(Box::new(ty), n);
                }
                let init = if self.eat(&Token::Eq) {
                    Some(self.parse_expr()?)
                } else {
                    None
                };
                out.push(Stmt::VarDecl { ty, name, init });
                if !self.eat(&Token::Comma) {
                    break;
                }
            }
            self.expect(&Token::Semi)?;
            return Ok(());
        }
        let expr = self.parse_comma_expr()?;
        self.expect(&Token::Semi)?;
        out.push(Stmt::Expr(expr));
        Ok(())
    }

    fn parse_comma_expr(&mut self) -> Result<Expr, String> {
        let first = self.parse_expr()?;
        if *self.peek() != Token::Comma {
            return Ok(first);
        }
        let mut exprs = vec![first];
        while self.eat(&Token::Comma) {
            exprs.push(self.parse_expr()?);
        }
        Ok(Expr::Comma(exprs))
    }

    fn parse_expr(&mut self) -> Result<Expr, String> {
        self.with_depth(|p| p.parse_assign())
    }

    fn parse_assign(&mut self) -> Result<Expr, String> {
        let lhs = self.parse_ternary()?;
        let op = match self.peek() {
            Token::Eq => Some(BinaryOp::Assign),
            Token::PlusEq => Some(BinaryOp::AddAssign),
            Token::MinusEq => Some(BinaryOp::SubAssign),
            Token::StarEq => Some(BinaryOp::MulAssign),
            Token::SlashEq => Some(BinaryOp::DivAssign),
            Token::PercentEq => Some(BinaryOp::RemAssign),
            _ => None,
        };
        if let Some(op) = op {
            self.skip();
            let rhs = self.parse_assign()?;
            return Ok(Expr::Binary(op, Box::new(lhs), Box::new(rhs)));
        }
        Ok(lhs)
    }

    fn parse_ternary(&mut self) -> Result<Expr, String> {
        let cond = self.parse_binary(1)?;
        if self.eat(&Token::Question) {
            let t = self.parse_expr()?;
            self.expect(&Token::Colon)?;
            let f = self.parse_ternary()?;
            return Ok(Expr::Ternary(Box::new(cond), Box::new(t), Box::new(f)));
        }
        Ok(cond)
    }

    fn parse_binary(&mut self, min_prec: u8) -> Result<Expr, String> {
        let mut lhs = self.parse_unary()?;
        while let Some((op, prec)) = self.peek_binop() {
            if prec < min_prec {
                break;
            }
            self.skip();
            let rhs = self.parse_binary(prec + 1)?;
            lhs = Expr::Binary(op, Box::new(lhs), Box::new(rhs));
        }
        Ok(lhs)
    }

    fn peek_binop(&self) -> Option<(BinaryOp, u8)> {
        match self.peek() {
            Token::PipePipe => Some((BinaryOp::LogOr, 1)),
            Token::AmpAmp => Some((BinaryOp::LogAnd, 2)),
            Token::Pipe => Some((BinaryOp::BitOr, 3)),
            Token::Caret => Some((BinaryOp::BitXor, 4)),
            Token::Amp => Some((BinaryOp::BitAnd, 5)),
            Token::EqEq => Some((BinaryOp::Eq, 6)),
            Token::BangEq => Some((BinaryOp::Ne, 6)),
            Token::Lt => Some((BinaryOp::Lt, 7)),
            Token::LtEq => Some((BinaryOp::Le, 7)),
            Token::Gt => Some((BinaryOp::Gt, 7)),
            Token::GtEq => Some((BinaryOp::Ge, 7)),
            Token::Shl => Some((BinaryOp::Shl, 8)),
            Token::Shr => Some((BinaryOp::Shr, 8)),
            Token::Plus => Some((BinaryOp::Add, 9)),
            Token::Minus => Some((BinaryOp::Sub, 9)),
            Token::Star => Some((BinaryOp::Mul, 10)),
            Token::Slash => Some((BinaryOp::Div, 10)),
            Token::Percent => Some((BinaryOp::Rem, 10)),
            _ => None,
        }
    }

    fn parse_unary(&mut self) -> Result<Expr, String> {
        self.with_depth(|p| p.parse_unary_inner())
    }

    fn parse_unary_inner(&mut self) -> Result<Expr, String> {
        if self.eat(&Token::Minus) {
            return Ok(Expr::Unary(UnaryOp::Neg, Box::new(self.parse_unary()?)));
        }
        if self.eat(&Token::Plus) {
            return self.parse_unary();
        }
        if self.eat(&Token::Bang) {
            return Ok(Expr::Unary(UnaryOp::Not, Box::new(self.parse_unary()?)));
        }
        if self.eat(&Token::Tilde) {
            return Ok(Expr::Unary(UnaryOp::BitNot, Box::new(self.parse_unary()?)));
        }
        if self.eat(&Token::PlusPlus) {
            return Ok(Expr::Unary(UnaryOp::PreInc, Box::new(self.parse_unary()?)));
        }
        if self.eat(&Token::MinusMinus) {
            return Ok(Expr::Unary(UnaryOp::PreDec, Box::new(self.parse_unary()?)));
        }
        // C-style cast `(type)expr` or compound literal `(StructType) { .field = val, ... }`
        if *self.peek() == Token::LParen {
            if let Token::Ident(s) = self.peek_at(1) {
                let s = s.clone();
                if *self.peek_at(2) == Token::RParen {
                    if *self.peek_at(3) == Token::LBrace && self.struct_names.contains(&s) {
                        self.pos += 4;
                        let mut fields = Vec::new();
                        while *self.peek() != Token::RBrace && *self.peek() != Token::Eof {
                            let fname = if self.eat(&Token::Dot) {
                                let name = self.expect_ident()?;
                                self.expect(&Token::Eq)?;
                                Some(name)
                            } else {
                                None
                            };
                            let val = self.parse_expr()?;
                            fields.push((fname, val));
                            if !self.eat(&Token::Comma) {
                                break;
                            }
                        }
                        self.expect(&Token::RBrace)?;
                        return Ok(Expr::StructLit(s, fields));
                    }
                    if parse_builtin_type(&s).is_some() {
                        self.pos += 1;
                        let ty = self.parse_type()?;
                        self.expect(&Token::RParen)?;
                        let e = self.parse_unary()?;
                        return Ok(Expr::Cast(ty, Box::new(e)));
                    }
                }
            }
        }
        // `static_cast<T>(expr)` and `as_type<T>(expr)`
        if (self.is_ident("static_cast") || self.is_ident("as_type"))
            && *self.peek_at(1) == Token::Lt
        {
            let is_bitcast = self.is_ident("as_type");
            self.pos += 2;
            let ty = self.parse_type()?;
            self.expect(&Token::Gt)?;
            self.expect(&Token::LParen)?;
            let e = self.parse_expr()?;
            self.expect(&Token::RParen)?;
            return Ok(if is_bitcast {
                Expr::Bitcast(ty, Box::new(e))
            } else {
                Expr::Cast(ty, Box::new(e))
            });
        }
        self.parse_postfix()
    }

    fn parse_postfix(&mut self) -> Result<Expr, String> {
        let mut expr = self.parse_primary()?;
        loop {
            if self.eat(&Token::Dot) || self.eat(&Token::Arrow) {
                let member = self.expect_ident()?;
                if self.eat(&Token::LParen) {
                    let args = self.parse_arg_list()?;
                    expr = Expr::MethodCall(Box::new(expr), member, args);
                } else {
                    expr = Expr::Member(Box::new(expr), member);
                }
            } else if self.eat(&Token::LBracket) {
                let idx = self.parse_expr()?;
                self.expect(&Token::RBracket)?;
                expr = Expr::Index(Box::new(expr), Box::new(idx));
            } else if self.eat(&Token::PlusPlus) {
                expr = Expr::Unary(UnaryOp::PostInc, Box::new(expr));
            } else if self.eat(&Token::MinusMinus) {
                expr = Expr::Unary(UnaryOp::PostDec, Box::new(expr));
            } else {
                break;
            }
        }
        Ok(expr)
    }

    fn parse_arg_list(&mut self) -> Result<Vec<Expr>, String> {
        let mut args = Vec::new();
        if self.eat(&Token::RParen) {
            return Ok(args);
        }
        loop {
            args.push(self.parse_expr()?);
            if !self.eat(&Token::Comma) {
                break;
            }
        }
        self.expect(&Token::RParen)?;
        Ok(args)
    }

    fn parse_primary(&mut self) -> Result<Expr, String> {
        self.with_depth(|p| p.parse_primary_inner())
    }

    fn parse_primary_inner(&mut self) -> Result<Expr, String> {
        match *self.peek() {
            Token::IntLit(v, u) => {
                self.skip();
                Ok(Expr::IntLit(v, u))
            }
            Token::FloatLit(v, h) => {
                self.skip();
                Ok(Expr::FloatLit(v, h))
            }
            Token::LParen => {
                self.skip();
                let e = self.parse_expr()?;
                self.expect(&Token::RParen)?;
                Ok(e)
            }
            Token::LBrace => {
                self.skip();
                let mut items = Vec::new();
                if !self.eat(&Token::RBrace) {
                    loop {
                        if *self.peek() == Token::RBrace {
                            self.skip();
                            break;
                        }
                        items.push(self.parse_expr()?);
                        if !self.eat(&Token::Comma) {
                            self.expect(&Token::RBrace)?;
                            break;
                        }
                    }
                }
                Ok(Expr::InitList(items))
            }
            Token::Ident(ref name) => {
                let name = name.clone();
                self.skip();
                // Handle `metal::abs(...)`, `simd::...`, `access::sample`
                let full_name = if self.eat(&Token::ColonColon) {
                    self.expect_ident()?
                } else {
                    name
                };
                if full_name == "true" {
                    return Ok(Expr::BoolLit(true));
                }
                if full_name == "false" {
                    return Ok(Expr::BoolLit(false));
                }
                if self.eat(&Token::LParen) {
                    let args = self.parse_arg_list()?;
                    return Ok(Expr::Call(full_name, args));
                }
                Ok(Expr::Ident(full_name))
            }
            ref other => Err(format!("unexpected token in expression: {other:?} at tok {}", self.pos)),
        }
    }
}

pub fn parse_scalar_name(s: &str) -> Option<ScalarTy> {
    match s {
        "void" => Some(ScalarTy::Void),
        "bool" => Some(ScalarTy::Bool),
        "char" | "int8_t" => Some(ScalarTy::Char),
        "uchar" | "uint8_t" => Some(ScalarTy::UChar),
        "short" | "int16_t" => Some(ScalarTy::Short),
        "ushort" | "uint16_t" => Some(ScalarTy::UShort),
        "int" | "int32_t" => Some(ScalarTy::Int),
        "uint" | "uint32_t" => Some(ScalarTy::UInt),
        "half" => Some(ScalarTy::Half),
        "float" => Some(ScalarTy::Float),
        _ => None,
    }
}

pub fn parse_builtin_type(raw: &str) -> Option<MslType> {
    let s = raw.strip_prefix("packed_").unwrap_or(raw);
    if let Some(sc) = parse_scalar_name(s) {
        return Some(MslType::Scalar(sc));
    }
    // Vectors: float2, half4, int3, uint2, bool4, etc.
    for (prefix, sc) in [
        ("bool", ScalarTy::Bool),
        ("char", ScalarTy::Char),
        ("uchar", ScalarTy::UChar),
        ("short", ScalarTy::Short),
        ("ushort", ScalarTy::UShort),
        ("int", ScalarTy::Int),
        ("uint", ScalarTy::UInt),
        ("half", ScalarTy::Half),
        ("float", ScalarTy::Float),
    ] {
        if let Some(rest) = s.strip_prefix(prefix) {
            match rest {
                "2" => return Some(MslType::Vec(sc, 2)),
                "3" => return Some(MslType::Vec(sc, 3)),
                "4" => return Some(MslType::Vec(sc, 4)),
                "2x2" => return Some(MslType::Mat(sc, 2, 2)),
                "2x3" => return Some(MslType::Mat(sc, 2, 3)),
                "2x4" => return Some(MslType::Mat(sc, 2, 4)),
                "3x2" => return Some(MslType::Mat(sc, 3, 2)),
                "3x3" => return Some(MslType::Mat(sc, 3, 3)),
                "3x4" => return Some(MslType::Mat(sc, 3, 4)),
                "4x2" => return Some(MslType::Mat(sc, 4, 2)),
                "4x3" => return Some(MslType::Mat(sc, 4, 3)),
                "4x4" => return Some(MslType::Mat(sc, 4, 4)),
                _ => {}
            }
        }
    }
    None
}
