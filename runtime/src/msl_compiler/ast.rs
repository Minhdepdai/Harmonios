//! AST types for Metal Shading Language (MSL).

/// Metal / AIR pointer address spaces (`ptr addrspace(n)`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum AddrSpace {
    Thread = 0,
    Device = 1,
    Constant = 2,
}

impl AddrSpace {
    pub const fn raw(self) -> u32 {
        self as u32
    }

    pub const fn as_i64(self) -> i64 {
        self as u32 as i64
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScalarTy {
    Void,
    Bool,
    Char,
    UChar,
    Short,
    UShort,
    Int,
    UInt,
    Half,
    Float,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextureKind {
    Tex1D,
    Tex2D,
    Tex2DArray,
    Tex3D,
    TexCube,
    TexCubeArray,
    Depth2D,
    Depth2DArray,
    DepthCube,
}

impl TextureKind {
    pub fn air_prefix(self) -> &'static str {
        match self {
            Self::Tex1D => "texture1d",
            Self::Tex2D => "texture2d",
            Self::Tex2DArray => "texture2d_array",
            Self::Tex3D => "texture3d",
            Self::TexCube => "texturecube",
            Self::TexCubeArray => "texturecube_array",
            Self::Depth2D => "depth2d",
            Self::Depth2DArray => "depth2d_array",
            Self::DepthCube => "depthcube",
        }
    }

    pub fn is_depth(self) -> bool {
        matches!(self, Self::Depth2D | Self::Depth2DArray | Self::DepthCube)
    }

    pub fn air_query_suffix(self) -> &'static str {
        match self {
            Self::Tex1D => "texture_1d",
            Self::Tex2D => "texture_2d",
            Self::Tex2DArray => "texture_2d_array",
            Self::Tex3D => "texture_3d",
            Self::TexCube => "texture_cube",
            Self::TexCubeArray => "texture_cube_array",
            Self::Depth2D => "depth_2d",
            Self::Depth2DArray => "depth_2d_array",
            Self::DepthCube => "depth_cube",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MslType {
    Scalar(ScalarTy),
    Vec(ScalarTy, u8),       // 2, 3, 4
    Mat(ScalarTy, u8, u8),   // (elem, cols, rows), e.g. float3x3
    Texture(TextureKind, ScalarTy),
    Sampler,
    Struct(String),
    Array(Box<MslType>, usize),
    Ptr(AddrSpace, Box<MslType>),
    Ref(AddrSpace, Box<MslType>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MslAttr {
    Attribute(u32),
    StageIn,
    Position,
    User(String),
    Color(u32),
    Buffer(u32),
    Texture(u32),
    Sampler(u32),
    VertexId,
    InstanceId,
    BaseVertex,
    BaseInstance,
    FrontFacing,
    PointSize,
    PointCoord,
    Flat,
    NoPerspective,
    Centroid,
    Sample,
    Other(String),
}

#[derive(Clone, Debug)]
pub struct StructField {
    pub name: String,
    pub ty: MslType,
    pub attrs: Vec<MslAttr>,
}

#[derive(Clone, Debug)]
pub struct StructDecl {
    pub name: String,
    pub fields: Vec<StructField>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FnStage {
    Helper,
    Vertex,
    Fragment,
}

#[derive(Clone, Debug)]
pub struct FnParam {
    pub name: String,
    pub ty: MslType,
    pub attrs: Vec<MslAttr>,
}

#[derive(Clone, Debug)]
pub struct FnDecl {
    pub stage: FnStage,
    pub name: String,
    pub ret_ty: MslType,
    pub ret_attrs: Vec<MslAttr>,
    pub params: Vec<FnParam>,
    pub body: Vec<Stmt>,
}

#[derive(Clone, Debug)]
pub struct GlobalConst {
    pub name: String,
    pub ty: MslType,
    pub init: Expr,
}

#[derive(Clone, Debug)]
pub struct TranslationUnit {
    pub structs: Vec<StructDecl>,
    pub globals: Vec<GlobalConst>,
    pub functions: Vec<FnDecl>,
}

#[derive(Clone, Debug)]
pub struct SwitchCase {
    pub labels: Vec<Option<i64>>, // Some(n) for `case n:`, None for `default:`
    pub body: Vec<Stmt>,
}

#[derive(Clone, Debug)]
pub enum Stmt {
    Block(Vec<Stmt>),
    VarDecl {
        ty: MslType,
        name: String,
        init: Option<Expr>,
    },
    Expr(Expr),
    If {
        cond: Expr,
        then_br: Box<Stmt>,
        else_br: Option<Box<Stmt>>,
    },
    Switch {
        cond: Expr,
        cases: Vec<SwitchCase>,
    },
    For {
        init: Option<Box<Stmt>>,
        cond: Option<Expr>,
        step: Option<Expr>,
        body: Box<Stmt>,
    },
    While {
        cond: Expr,
        body: Box<Stmt>,
    },
    DoWhile {
        body: Box<Stmt>,
        cond: Expr,
    },
    Break,
    Continue,
    Return(Option<Expr>),
    Discard,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnaryOp {
    Neg,
    Not,
    BitNot,
    PreInc,
    PreDec,
    PostInc,
    PostDec,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BinaryOp {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    Shl,
    Shr,
    Lt,
    Le,
    Gt,
    Ge,
    Eq,
    Ne,
    BitAnd,
    BitXor,
    BitOr,
    LogAnd,
    LogOr,
    Assign,
    AddAssign,
    SubAssign,
    MulAssign,
    DivAssign,
    RemAssign,
}

#[derive(Clone, Debug)]
pub enum Expr {
    IntLit(i64, bool),
    FloatLit(f64, bool),
    BoolLit(bool),
    Ident(String),
    Unary(UnaryOp, Box<Expr>),
    Binary(BinaryOp, Box<Expr>, Box<Expr>),
    Ternary(Box<Expr>, Box<Expr>, Box<Expr>),
    Call(String, Vec<Expr>),
    MethodCall(Box<Expr>, String, Vec<Expr>),
    Member(Box<Expr>, String),
    Index(Box<Expr>, Box<Expr>),
    Cast(MslType, Box<Expr>),
    Bitcast(MslType, Box<Expr>),
    StructLit(String, Vec<(Option<String>, Expr)>),
    InitList(Vec<Expr>),
    Comma(Vec<Expr>),
}
