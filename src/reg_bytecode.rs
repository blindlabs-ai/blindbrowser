//! Compact 32-bit W^X register bytecode ISA with numeric loop superinstructions
//! and V8-style Hidden-Class Inline Cache sites.

use crate::nanbox::{JsWord, PropIc, SymId};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum RegOp {
    LoadConst = 0,
    LoadInt = 1,
    LoadSpec = 2,
    Move = 3,
    LoadGlobal = 4,
    StoreGlobal = 5,
    LoadUpval = 6,
    StoreUpval = 7,
    Add = 8,
    AddInt = 9,
    AddNum = 10,
    Sub = 11,
    Mul = 12,
    Div = 13,
    Mod = 14,
    Pow = 15,
    BitAnd = 16,
    BitOr = 17,
    BitXor = 18,
    Shl = 19,
    Shr = 20,
    Ushr = 21,
    Eq = 22,
    Neq = 23,
    StrictEq = 24,
    StrictNeq = 25,
    Lt = 26,
    Le = 27,
    Gt = 28,
    Ge = 29,
    Neg = 30,
    Not = 31,
    BitNot = 32,
    Typeof = 33,
    Jump = 34,
    JumpIfFalse = 35,
    JumpIfTrue = 36,
    JumpIfNullish = 37,
    ForLoopRange = 38,
    NewObj = 39,
    NewArr = 40,
    GetPropIC = 41,
    SetPropIC = 42,
    GetPropOpt = 43,
    GetIndex = 44,
    SetIndex = 45,
    GetIndexOpt = 46,
    MakeClosure = 47,
    MakeClass = 48,
    Call = 49,
    CallMethod = 50,
    NewCall = 51,
    Return = 52,
    TryPush = 53,
    TryPop = 54,
    Throw = 55,
    LoadExc = 56,
    Await = 57,
    ToStr = 58,
    Concat = 59,
    IterLen = 60,
    InOp = 61,
    SuperCall = 62,
    SuperMethod = 63,
    StoreGlobalConst = 64,
    AddGlobal = 65,
    GetPropICWide = 66,
    SetPropICWide = 67,
    GetPropOptWide = 68,
    CallMethodWide = 69,
    SuperMethodWide = 70,
    LoadArgs = 71,
    NewRegex = 72,
    ObjKeys = 73,
    DeleteProp = 74,
    DeleteIndex = 75,
    Instanceof = 76,
    ArrayPush = 77,
}

impl RegOp {
    #[inline]
    pub fn from_u8(v: u8) -> Option<Self> {
        match v {
            0 => Some(Self::LoadConst), 1 => Some(Self::LoadInt), 2 => Some(Self::LoadSpec),
            3 => Some(Self::Move), 4 => Some(Self::LoadGlobal), 5 => Some(Self::StoreGlobal),
            6 => Some(Self::LoadUpval), 7 => Some(Self::StoreUpval), 8 => Some(Self::Add),
            9 => Some(Self::AddInt), 10 => Some(Self::AddNum), 11 => Some(Self::Sub),
            12 => Some(Self::Mul), 13 => Some(Self::Div), 14 => Some(Self::Mod),
            15 => Some(Self::Pow), 16 => Some(Self::BitAnd), 17 => Some(Self::BitOr),
            18 => Some(Self::BitXor), 19 => Some(Self::Shl), 20 => Some(Self::Shr),
            21 => Some(Self::Ushr), 22 => Some(Self::Eq), 23 => Some(Self::Neq),
            24 => Some(Self::StrictEq), 25 => Some(Self::StrictNeq), 26 => Some(Self::Lt),
            27 => Some(Self::Le), 28 => Some(Self::Gt), 29 => Some(Self::Ge),
            30 => Some(Self::Neg), 31 => Some(Self::Not), 32 => Some(Self::BitNot),
            33 => Some(Self::Typeof), 34 => Some(Self::Jump), 35 => Some(Self::JumpIfFalse),
            36 => Some(Self::JumpIfTrue), 37 => Some(Self::JumpIfNullish),
            38 => Some(Self::ForLoopRange), 39 => Some(Self::NewObj), 40 => Some(Self::NewArr),
            41 => Some(Self::GetPropIC), 42 => Some(Self::SetPropIC), 43 => Some(Self::GetPropOpt),
            44 => Some(Self::GetIndex), 45 => Some(Self::SetIndex), 46 => Some(Self::GetIndexOpt),
            47 => Some(Self::MakeClosure), 48 => Some(Self::MakeClass), 49 => Some(Self::Call),
            50 => Some(Self::CallMethod), 51 => Some(Self::NewCall), 52 => Some(Self::Return),
            53 => Some(Self::TryPush), 54 => Some(Self::TryPop), 55 => Some(Self::Throw),
            56 => Some(Self::LoadExc), 57 => Some(Self::Await), 58 => Some(Self::ToStr),
            59 => Some(Self::Concat), 60 => Some(Self::IterLen), 61 => Some(Self::InOp),
            62 => Some(Self::SuperCall), 63 => Some(Self::SuperMethod),
            64 => Some(Self::StoreGlobalConst), 65 => Some(Self::AddGlobal),
            66 => Some(Self::GetPropICWide), 67 => Some(Self::SetPropICWide),
            68 => Some(Self::GetPropOptWide), 69 => Some(Self::CallMethodWide),
            70 => Some(Self::SuperMethodWide), 71 => Some(Self::LoadArgs),
            72 => Some(Self::NewRegex), 73 => Some(Self::ObjKeys),
            74 => Some(Self::DeleteProp), 75 => Some(Self::DeleteIndex),
            76 => Some(Self::Instanceof), 77 => Some(Self::ArrayPush),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Inst(pub u32);

impl Inst {
    #[inline]
    pub const fn abc(op: RegOp, a: u8, b: u8, c: u8) -> Self {
        Self(((op as u32) << 24) | ((a as u32) << 16) | ((b as u32) << 8) | (c as u32))
    }

    #[inline]
    pub const fn abx(op: RegOp, a: u8, bx: u16) -> Self {
        Self(((op as u32) << 24) | ((a as u32) << 16) | (bx as u32))
    }

    #[inline]
    pub const fn asbx(op: RegOp, a: u8, sbx: i16) -> Self {
        Self(((op as u32) << 24) | ((a as u32) << 16) | ((sbx as u16) as u32))
    }

    #[inline]
    pub const fn op_u8(self) -> u8 { (self.0 >> 24) as u8 }
    #[inline]
    pub const fn a(self) -> usize { ((self.0 >> 16) & 0xFF) as usize }
    #[inline]
    pub const fn b(self) -> usize { ((self.0 >> 8) & 0xFF) as usize }
    #[inline]
    pub const fn c(self) -> usize { (self.0 & 0xFF) as usize }
    #[inline]
    pub const fn bx(self) -> usize { (self.0 & 0xFFFF) as usize }
    #[inline]
    pub const fn sbx(self) -> i32 { (self.0 as u16) as i16 as i32 }
}

#[derive(Clone, Copy, Debug)]
pub struct UpvalDesc {
    pub is_local: bool,
    pub index: u8,
}

#[derive(Clone, Copy, Debug)]
pub struct PropSite {
    pub sym: SymId,
    pub ic: PropIc,
}

#[derive(Clone, Copy, Debug)]
pub struct CallSite {
    pub sym: SymId,
    pub argc: u8,
    pub optional: bool,
}

#[derive(Clone, Debug)]
pub struct ClassSpec {
    pub name: SymId,
    pub parent_name: Option<SymId>,
    pub ctor_proto: Option<u32>,
    pub methods: Vec<(SymId, u32)>,
}

#[derive(Clone, Debug)]
pub struct RegProtoCode {
    pub ops: Vec<Inst>,
    pub consts: Vec<JsWord>,
    pub syms: Vec<SymId>,
    pub call_sites: Vec<CallSite>,
    pub upvals: Vec<UpvalDesc>,
    pub param_count: u8,
    pub is_async: bool,
    pub owner_class: Option<u32>,
}

#[derive(Clone, Debug)]
pub struct RegProto {
    pub code: Arc<RegProtoCode>,
    pub prop_sites: Vec<PropSite>,
}

#[derive(Clone, Debug)]
pub struct CompiledUnit {
    pub main_proto: u32,
    pub protos: Vec<RegProto>,
    pub classes: Vec<ClassSpec>,
}
