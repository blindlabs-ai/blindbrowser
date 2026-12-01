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
    IterInit = 78,
    IterStep = 79,
    IterVal = 80,
    NewTarget = 81,
    ObjectSpread = 82,
    ArraySpread = 83,
    CallSpread = 84,
    CallMethodSpread = 85,
    NewCallSpread = 86,
    DefineClassMethod = 87,
    CloseUpval = 88,
    SuperCallSpread = 89,
    SuperMethodSpread = 90,
    LoadModuleNs = 91,
    ExportProp = 92,
    ExportStar = 93,
    DynamicImport = 94,
    SetObjLitProto = 95,
}

impl RegOp {
    const LUT: [Self; 96] = [
        Self::LoadConst, Self::LoadInt, Self::LoadSpec, Self::Move,
        Self::LoadGlobal, Self::StoreGlobal, Self::LoadUpval, Self::StoreUpval,
        Self::Add, Self::AddInt, Self::AddNum, Self::Sub,
        Self::Mul, Self::Div, Self::Mod, Self::Pow,
        Self::BitAnd, Self::BitOr, Self::BitXor, Self::Shl,
        Self::Shr, Self::Ushr, Self::Eq, Self::Neq,
        Self::StrictEq, Self::StrictNeq, Self::Lt, Self::Le,
        Self::Gt, Self::Ge, Self::Neg, Self::Not,
        Self::BitNot, Self::Typeof, Self::Jump, Self::JumpIfFalse,
        Self::JumpIfTrue, Self::JumpIfNullish, Self::ForLoopRange, Self::NewObj,
        Self::NewArr, Self::GetPropIC, Self::SetPropIC, Self::GetPropOpt,
        Self::GetIndex, Self::SetIndex, Self::GetIndexOpt, Self::MakeClosure,
        Self::MakeClass, Self::Call, Self::CallMethod, Self::NewCall,
        Self::Return, Self::TryPush, Self::TryPop, Self::Throw,
        Self::LoadExc, Self::Await, Self::ToStr, Self::Concat,
        Self::IterLen, Self::InOp, Self::SuperCall, Self::SuperMethod,
        Self::StoreGlobalConst, Self::AddGlobal, Self::GetPropICWide, Self::SetPropICWide,
        Self::GetPropOptWide, Self::CallMethodWide, Self::SuperMethodWide, Self::LoadArgs,
        Self::NewRegex, Self::ObjKeys, Self::DeleteProp, Self::DeleteIndex,
        Self::Instanceof, Self::ArrayPush, Self::IterInit, Self::IterStep,
        Self::IterVal, Self::NewTarget, Self::ObjectSpread, Self::ArraySpread,
        Self::CallSpread, Self::CallMethodSpread, Self::NewCallSpread, Self::DefineClassMethod,
        Self::CloseUpval, Self::SuperCallSpread, Self::SuperMethodSpread,
        Self::LoadModuleNs, Self::ExportProp, Self::ExportStar, Self::DynamicImport,
        Self::SetObjLitProto,
    ];

    #[inline]
    pub fn from_u8(v: u8) -> Option<Self> {
        Self::LUT.get(usize::from(v)).copied()
    }

    #[inline]
    pub fn is_wide_op(self) -> bool {
        matches!(
            self,
            Self::GetPropICWide
                | Self::SetPropICWide
                | Self::GetPropOptWide
                | Self::CallMethodWide
                | Self::SuperMethodWide
                | Self::CallMethodSpread
                | Self::SuperMethodSpread
                | Self::DefineClassMethod
        )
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
    pub static_methods: Vec<(SymId, u32)>,
    pub static_fields_init: Option<u32>,
}

#[derive(Clone, Debug)]
pub struct RegProtoCode {
    pub ops: Vec<Inst>,
    pub consts: Vec<JsWord>,
    pub syms: Vec<SymId>,
    pub call_sites: Vec<CallSite>,
    pub upvals: Vec<UpvalDesc>,
    pub param_count: u8,
    pub reg_count: u16,
    pub is_async: bool,
    pub is_strict: bool,
    pub owner_class: Option<u32>,
}

impl RegProtoCode {
    pub fn empty(param_count: u8, is_async: bool, is_strict: bool, owner_class: Option<u32>) -> Self {
        Self {
            ops: Vec::new(),
            consts: Vec::new(),
            syms: Vec::new(),
            call_sites: Vec::new(),
            upvals: Vec::new(),
            param_count,
            reg_count: u16::from(param_count).saturating_add(1),
            is_async,
            is_strict,
            owner_class,
        }
    }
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
    pub(crate) lazy_fns: Vec<(u32, Arc<crate::reg_compiler::LazyFnBody>)>,
}
