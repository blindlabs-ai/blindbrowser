//! Safe 64-bit IEEE-754 Quiet-NaN tagged JsWord(u64) using f64::to_bits/from_bits.

pub use crate::nanbox_shape::{AllocSiteFeedback, PropIc, ProtoTier, Shape, ShapeId, ShapeObj, ShapeTable, SymId, SymbolTable};

const CANON_NAN: u64 = 0x7FF8_0000_0000_0000;
const BOX_PREFIX: u64 = 0xFFF8_0000_0000_0000;
const TAG_MASK: u64 = 0xFFFF_F000_0000_0000;

const TAG_INT: u64 = 0xFFF8_1000_0000_0000;
const TAG_SPEC: u64 = 0xFFF8_2000_0000_0000;
const TAG_STR: u64 = 0xFFF8_3000_0000_0000;
const TAG_OBJ: u64 = 0xFFF8_4000_0000_0000;
const TAG_ARR: u64 = 0xFFF8_5000_0000_0000;
const TAG_FUNC: u64 = 0xFFF8_6000_0000_0000;
const TAG_MAP: u64 = 0xFFF8_7000_0000_0000;
const TAG_SET: u64 = 0xFFF8_8000_0000_0000;
const TAG_U8A: u64 = 0xFFF8_9000_0000_0000;
const TAG_PROM: u64 = 0xFFF8_A000_0000_0000;
const TAG_ELEM: u64 = 0xFFF8_B000_0000_0000;
const TAG_HOST: u64 = 0xFFF8_C000_0000_0000;
const TAG_CLS: u64 = 0xFFF8_D000_0000_0000;
const TAG_NAT: u64 = 0xFFF8_E000_0000_0000;
const TAG_BIGINT: u64 = 0xFFF8_F000_0000_0000;

const SPEC_UNDEF: u64 = 0;
const SPEC_NULL: u64 = 1;
const SPEC_FALSE: u64 = 2;
const SPEC_TRUE: u64 = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct JsWord(pub u64);

impl JsWord {
    pub const UNDEFINED: Self = Self(TAG_SPEC | SPEC_UNDEF);
    pub const NULL: Self = Self(TAG_SPEC | SPEC_NULL);
    pub const FALSE: Self = Self(TAG_SPEC | SPEC_FALSE);
    pub const TRUE: Self = Self(TAG_SPEC | SPEC_TRUE);

    #[inline]
    pub fn from_bool(b: bool) -> Self {
        if b { Self::TRUE } else { Self::FALSE }
    }

    #[inline]
    pub fn from_int(v: i32) -> Self {
        Self(TAG_INT | u64::from(v as u32))
    }

    #[inline]
    pub fn from_f64(n: f64) -> Self {
        if n.is_nan() { Self(CANON_NAN) } else { Self(n.to_bits()) }
    }

    #[inline]
    pub fn from_num(n: f64) -> Self {
        if n.is_finite() && n.fract() == 0.0 && n >= f64::from(i32::MIN) && n <= f64::from(i32::MAX) {
            if n == 0.0 && n.is_sign_negative() {
                return Self::from_f64(n);
            }
            return Self::from_int(n as i32);
        }
        Self::from_f64(n)
    }

    #[inline] pub fn from_str_id(id: u32) -> Self { Self(TAG_STR | u64::from(id)) }
    #[inline] pub fn from_obj_id(id: u32) -> Self { Self(TAG_OBJ | u64::from(id)) }
    #[inline] pub fn from_arr_id(id: u32) -> Self { Self(TAG_ARR | u64::from(id)) }
    #[inline] pub fn from_func_id(id: u32) -> Self { Self(TAG_FUNC | u64::from(id)) }
    #[inline] pub fn from_map_id(id: u32) -> Self { Self(TAG_MAP | u64::from(id)) }
    #[inline] pub fn from_set_id(id: u32) -> Self { Self(TAG_SET | u64::from(id)) }
    #[inline] pub fn from_u8a_id(id: u32) -> Self { Self(TAG_U8A | u64::from(id)) }
    #[inline] pub fn from_prom_id(id: u32) -> Self { Self(TAG_PROM | u64::from(id)) }
    #[inline] pub fn from_elem_id(id: u32) -> Self { Self(TAG_ELEM | u64::from(id)) }
    #[inline] pub fn from_host(h: HostBuiltin) -> Self { Self(TAG_HOST | u64::from(h as u32)) }
    #[inline] pub fn from_class_id(id: u32) -> Self { Self(TAG_CLS | u64::from(id)) }
    #[inline] pub fn from_nat_id(id: u32) -> Self { Self(TAG_NAT | u64::from(id)) }
    #[inline] pub fn from_bigint_id(id: u32) -> Self { Self(TAG_BIGINT | u64::from(id)) }

    #[inline] pub fn is_f64(self) -> bool { (self.0 & BOX_PREFIX) != BOX_PREFIX }
    #[inline] pub fn is_int(self) -> bool { (self.0 & TAG_MASK) == TAG_INT }
    #[inline] pub fn is_number(self) -> bool { self.is_f64() || self.is_int() }
    #[inline] pub fn is_bigint(self) -> bool { (self.0 & TAG_MASK) == TAG_BIGINT }
    #[inline] pub fn is_nullish(self) -> bool { self == Self::NULL || self == Self::UNDEFINED }
    #[inline] pub fn is_bool(self) -> bool { self == Self::TRUE || self == Self::FALSE }

    #[inline]
    pub fn as_int(self) -> Option<i32> {
        self.is_int().then_some((self.0 as u32) as i32)
    }

    #[inline]
    pub fn as_f64(self) -> Option<f64> {
        if self.is_int() {
            Some(f64::from((self.0 as u32) as i32))
        } else if self.is_f64() {
            Some(f64::from_bits(self.0))
        } else {
            None
        }
    }

    #[inline] pub fn as_str_id(self) -> Option<u32> { ((self.0 & TAG_MASK) == TAG_STR).then_some(self.0 as u32) }
    #[inline] pub fn as_obj_id(self) -> Option<u32> { ((self.0 & TAG_MASK) == TAG_OBJ).then_some(self.0 as u32) }
    #[inline] pub fn as_arr_id(self) -> Option<u32> { ((self.0 & TAG_MASK) == TAG_ARR).then_some(self.0 as u32) }
    #[inline] pub fn as_func_id(self) -> Option<u32> { ((self.0 & TAG_MASK) == TAG_FUNC).then_some(self.0 as u32) }
    #[inline] pub fn as_map_id(self) -> Option<u32> { ((self.0 & TAG_MASK) == TAG_MAP).then_some(self.0 as u32) }
    #[inline] pub fn as_set_id(self) -> Option<u32> { ((self.0 & TAG_MASK) == TAG_SET).then_some(self.0 as u32) }
    #[inline] pub fn as_u8a_id(self) -> Option<u32> { ((self.0 & TAG_MASK) == TAG_U8A).then_some(self.0 as u32) }
    #[inline] pub fn as_prom_id(self) -> Option<u32> { ((self.0 & TAG_MASK) == TAG_PROM).then_some(self.0 as u32) }
    #[inline] pub fn as_elem_id(self) -> Option<u32> { ((self.0 & TAG_MASK) == TAG_ELEM).then_some(self.0 as u32) }
    #[inline] pub fn as_class_id(self) -> Option<u32> { ((self.0 & TAG_MASK) == TAG_CLS).then_some(self.0 as u32) }
    #[inline] pub fn as_nat_id(self) -> Option<u32> { ((self.0 & TAG_MASK) == TAG_NAT).then_some(self.0 as u32) }
    #[inline] pub fn as_bigint_id(self) -> Option<u32> { ((self.0 & TAG_MASK) == TAG_BIGINT).then_some(self.0 as u32) }

    #[inline]
    pub fn as_host(self) -> Option<HostBuiltin> {
        ((self.0 & TAG_MASK) == TAG_HOST).then(|| HostBuiltin::from_u32(self.0 as u32)).flatten()
    }

    #[inline]
    pub fn to_num_lossy(self) -> f64 {
        if let Some(n) = self.as_f64() { n }
        else if self == Self::TRUE { 1.0 }
        else if self == Self::FALSE || self == Self::NULL { 0.0 }
        else { f64::NAN }
    }

    #[inline]
    pub fn is_truthy_non_str(self) -> bool {
        if let Some(i) = self.as_int() { return i != 0; }
        if self.is_f64() {
            let n = f64::from_bits(self.0);
            return n != 0.0 && !n.is_nan();
        }
        !matches!(self, Self::UNDEFINED | Self::NULL | Self::FALSE)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum HostBuiltin {
    Console = 0,
    Math = 1,
    Object = 2,
    Json = 3,
    Crypto = 4,
    Zero = 5,
    Promise = 6,
    Document = 7,
    BlindFetch = 8,
    Array = 9,
    MapCtor = 10,
    SetCtor = 11,
    Uint8ArrayCtor = 12,
    Window = 13,
    Location = 14,
    Navigator = 15,
    Fetch = 16,
    SetTimeout = 17,
    QueueMicrotask = 18,
}

impl HostBuiltin {
    const LUT: [Self; 19] = [
        Self::Console, Self::Math, Self::Object, Self::Json, Self::Crypto,
        Self::Zero, Self::Promise, Self::Document, Self::BlindFetch, Self::Array,
        Self::MapCtor, Self::SetCtor, Self::Uint8ArrayCtor, Self::Window,
        Self::Location, Self::Navigator, Self::Fetch, Self::SetTimeout,
        Self::QueueMicrotask,
    ];

    #[inline]
    pub fn from_u32(v: u32) -> Option<Self> {
        Self::LUT.get(v as usize).copied()
    }
}
