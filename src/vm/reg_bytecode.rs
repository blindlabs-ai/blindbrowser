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
    Yield = 96,
    InitClassStatic = 97,
    ArrayHole = 98,
    SetClassParent = 99,
    IterClose = 100,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OpMeta {
    pub op: u8,
    pub read_mask: u8,
    pub write_mask: u8,
    pub flags: u16,
}

pub const EFF_GLOBALS: u8 = 1 << 0;
pub const EFF_UPVAL: u8 = 1 << 1;
pub const EFF_HEAP: u8 = 1 << 2;
pub const EFF_EXC: u8 = 1 << 3;
pub const EFF_DOM_ASYNC: u8 = 1 << 4;
pub const EFF_COERCE: u8 = 1 << 5;
pub const EFF_CONTROL: u8 = 1 << 6;
pub const EFF_CALL: u8 = 1 << 7;
pub const EFF_CALL_ALL: u8 = EFF_GLOBALS | EFF_UPVAL | EFF_HEAP | EFF_DOM_ASYNC | EFF_COERCE | EFF_CALL;

pub const OP_IS_GVN: u16 = 1 << 0;
pub const OP_HAS_DST: u16 = 1 << 1;
pub const OP_MAY_REENTER: u16 = 1 << 2;
pub const OP_IS_WIDE: u16 = 1 << 3;
pub const OP_R0: u16 = 1 << 4;
pub const OP_CAN_ALLOC: u16 = 1 << 5;
pub const OP_MAY_REENTER_HOOKS: u16 = 1 << 6;

const fn om(op: u8, read_mask: u8, write_mask: u8, flags: u16) -> OpMeta {
    OpMeta { op, read_mask, write_mask, flags }
}

const DG: u16 = OP_HAS_DST | OP_IS_GVN;
const DA: u16 = OP_HAS_DST | OP_CAN_ALLOC;
const DAR: u16 = OP_HAS_DST | OP_CAN_ALLOC | OP_MAY_REENTER;
const DAH: u16 = OP_HAS_DST | OP_CAN_ALLOC | OP_MAY_REENTER_HOOKS;
const DR: u16 = OP_HAS_DST | OP_MAY_REENTER;
const NA: u16 = OP_CAN_ALLOC;
const NAR: u16 = OP_CAN_ALLOC | OP_MAY_REENTER;
const NAH: u16 = OP_CAN_ALLOC | OP_MAY_REENTER_HOOKS;

pub const REG_OP_META: [OpMeta; 101] = [
    om(0, 0, 0, DG),
    om(1, 0, 0, DG),
    om(2, 0, 0, DG),
    om(3, 0, 0, DG),
    om(4, EFF_GLOBALS, 0, DG | OP_CAN_ALLOC | OP_MAY_REENTER_HOOKS),
    om(5, 0, EFF_GLOBALS, OP_MAY_REENTER_HOOKS),
    om(6, EFF_UPVAL, 0, DG),
    om(7, 0, EFF_UPVAL, 0),
    om(8, EFF_COERCE, EFF_CALL_ALL, DAR),
    om(9, EFF_COERCE, EFF_CALL_ALL, DAR),
    om(10, EFF_COERCE, EFF_CALL_ALL, DAR),
    om(11, EFF_COERCE, EFF_CALL_ALL, DAR),
    om(12, EFF_COERCE, EFF_CALL_ALL, DAR),
    om(13, EFF_COERCE, EFF_CALL_ALL, DAR),
    om(14, EFF_COERCE, EFF_CALL_ALL, DAR),
    om(15, EFF_COERCE, EFF_CALL_ALL, DAR),
    om(16, EFF_COERCE, EFF_CALL_ALL, DAR),
    om(17, EFF_COERCE, EFF_CALL_ALL, DAR),
    om(18, EFF_COERCE, EFF_CALL_ALL, DAR),
    om(19, EFF_COERCE, EFF_CALL_ALL, DAR),
    om(20, EFF_COERCE, EFF_CALL_ALL, DAR),
    om(21, EFF_COERCE, EFF_CALL_ALL, DAR),
    om(22, EFF_COERCE, EFF_CALL_ALL, DR),
    om(23, EFF_COERCE, EFF_CALL_ALL, DR),
    om(24, 0, 0, DG),
    om(25, 0, 0, DG),
    om(26, EFF_COERCE, EFF_CALL_ALL, DR),
    om(27, EFF_COERCE, EFF_CALL_ALL, DR),
    om(28, EFF_COERCE, EFF_CALL_ALL, DR),
    om(29, EFF_COERCE, EFF_CALL_ALL, DR),
    om(30, EFF_COERCE, EFF_CALL_ALL, DR),
    om(31, 0, 0, DG),
    om(32, EFF_COERCE, EFF_CALL_ALL, DR),
    om(33, 0, 0, DG),
    om(34, EFF_CONTROL, 0, 0),
    om(35, EFF_CONTROL, 0, 0),
    om(36, EFF_CONTROL, 0, 0),
    om(37, EFF_CONTROL, 0, 0),
    om(38, EFF_CONTROL, EFF_CONTROL, DA),
    om(39, 0, EFF_HEAP, DA),
    om(40, 0, EFF_HEAP, DA),
    om(41, EFF_HEAP, EFF_CALL_ALL, DAH),
    om(42, 0, EFF_CALL_ALL, NAH),
    om(43, EFF_HEAP, EFF_CALL_ALL, DAH),
    om(44, EFF_HEAP, EFF_CALL_ALL, DAH),
    om(45, 0, EFF_CALL_ALL, NAH),
    om(46, EFF_HEAP, EFF_CALL_ALL, DAH),
    om(47, EFF_UPVAL, EFF_HEAP, DA),
    om(48, EFF_UPVAL | EFF_GLOBALS, EFF_CALL_ALL, DAR),
    om(49, EFF_CALL_ALL, EFF_CALL_ALL, DAR),
    om(50, EFF_CALL_ALL, EFF_CALL_ALL, DAR),
    om(51, EFF_CALL_ALL, EFF_CALL_ALL, DAR),
    om(52, EFF_CONTROL, 0, 0),
    om(53, EFF_EXC, EFF_EXC, 0),
    om(54, EFF_EXC, EFF_EXC, 0),
    om(55, EFF_EXC, EFF_EXC, 0),
    om(56, EFF_EXC, EFF_EXC, OP_HAS_DST),
    om(57, EFF_CALL_ALL, EFF_CALL_ALL, DAR),
    om(58, EFF_COERCE, EFF_CALL_ALL, DAR),
    om(59, EFF_HEAP | EFF_COERCE, EFF_HEAP, DAR),
    om(60, EFF_HEAP, 0, OP_HAS_DST),
    om(61, EFF_HEAP, EFF_CALL_ALL, DAR),
    om(62, EFF_CALL_ALL, EFF_CALL_ALL, DAR | OP_R0),
    om(63, EFF_CALL_ALL, EFF_CALL_ALL, DAR),
    om(64, 0, EFF_GLOBALS, 0),
    om(65, EFF_GLOBALS | EFF_COERCE, EFF_CALL_ALL, DAR),
    om(66, EFF_HEAP, EFF_CALL_ALL, DAH | OP_IS_WIDE),
    om(67, 0, EFF_CALL_ALL, NAH | OP_IS_WIDE),
    om(68, EFF_HEAP, EFF_CALL_ALL, DAH | OP_IS_WIDE),
    om(69, EFF_CALL_ALL, EFF_CALL_ALL, DAR | OP_IS_WIDE),
    om(70, EFF_CALL_ALL, EFF_CALL_ALL, DAR | OP_IS_WIDE),
    om(71, 0, EFF_HEAP, DA),
    om(72, EFF_COERCE, EFF_HEAP, DA),
    om(73, EFF_HEAP, EFF_HEAP, DA),
    om(74, EFF_HEAP, EFF_GLOBALS | EFF_HEAP, OP_HAS_DST | OP_MAY_REENTER_HOOKS),
    om(75, EFF_HEAP, EFF_GLOBALS | EFF_HEAP, OP_HAS_DST | OP_MAY_REENTER_HOOKS),
    om(76, EFF_HEAP, EFF_CALL_ALL, OP_HAS_DST | OP_MAY_REENTER),
    om(77, EFF_HEAP, EFF_HEAP, 0),
    om(78, EFF_HEAP, EFF_CALL_ALL, DAR),
    om(79, EFF_HEAP, EFF_CALL_ALL, DAR),
    om(80, EFF_HEAP, 0, OP_HAS_DST),
    om(81, 0, 0, OP_HAS_DST),
    om(82, EFF_HEAP, EFF_CALL_ALL, NAR),
    om(83, EFF_HEAP, EFF_CALL_ALL, NAR),
    om(84, EFF_CALL_ALL, EFF_CALL_ALL, DAR),
    om(85, EFF_CALL_ALL, EFF_CALL_ALL, DAR | OP_IS_WIDE),
    om(86, EFF_CALL_ALL, EFF_CALL_ALL, DAR),
    om(87, EFF_UPVAL, EFF_HEAP, NA | OP_IS_WIDE),
    om(88, 0, EFF_UPVAL, 0),
    om(89, EFF_CALL_ALL, EFF_CALL_ALL, DAR | OP_R0),
    om(90, EFF_CALL_ALL, EFF_CALL_ALL, DAR | OP_IS_WIDE),
    om(91, EFF_DOM_ASYNC, EFF_CALL_ALL, DAR),
    om(92, 0, EFF_DOM_ASYNC | EFF_HEAP, NA),
    om(93, EFF_HEAP, EFF_DOM_ASYNC | EFF_HEAP, NA),
    om(94, EFF_DOM_ASYNC | EFF_COERCE, EFF_CALL_ALL, DAR),
    om(95, 0, EFF_HEAP | EFF_GLOBALS, 0),
    om(96, EFF_CALL_ALL, EFF_CALL_ALL, DAR),
    om(97, EFF_CALL_ALL, EFF_CALL_ALL, NAR),
    om(98, EFF_HEAP, EFF_HEAP, 0),
    om(99, EFF_HEAP, EFF_HEAP, 0),
    om(100, EFF_CALL_ALL, EFF_CALL_ALL, NAR),
];

impl RegOp {
    const LUT: [Self; 101] = [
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
        Self::SetObjLitProto, Self::Yield, Self::InitClassStatic,
        Self::ArrayHole, Self::SetClassParent, Self::IterClose,
    ];

    #[inline]
    pub fn from_u8(v: u8) -> Option<Self> {
        Self::LUT.get(usize::from(v)).copied()
    }

    #[inline]
    pub const fn meta(self) -> OpMeta {
        REG_OP_META[self as usize]
    }

    #[inline]
    pub fn meta_u8(op_u8: u8) -> Option<OpMeta> {
        REG_OP_META.get(usize::from(op_u8)).copied()
    }

    #[inline]
    pub fn is_wide_op(self) -> bool {
        (REG_OP_META[self as usize].flags & OP_IS_WIDE) != 0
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
    pub is_generator: bool,
    pub is_arrow: bool,
    pub is_strict: bool,
    pub owner_class: Option<u32>,
    pub fn_name: Option<SymId>,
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
            is_generator: false,
            is_arrow: false,
            is_strict,
            owner_class,
            fn_name: None,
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
