//! AST structures for the zero-dependency WHATWG/W3C WebIDL build-time compiler.

use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReflectKind {
    String,
    Boolean,
    Long(i32),
    ULong(u32),
    Url,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum WebIdlArgKind {
    Undefined,
    Any,
    Boolean,
    Long,
    ULong,
    Double,
    DomString,
    UsvString,
    ByteString,
    Object,
    Interface,
    Dictionary,
    Enum,
    Sequence,
    Record,
    Promise,
    Union,
    Callback,
    BufferSource,
}

impl WebIdlArgKind {
    pub fn rs_ident(self) -> &'static str {
        match self {
            Self::Undefined => "WebIdlArgKind::Undefined",
            Self::Any => "WebIdlArgKind::Any",
            Self::Boolean => "WebIdlArgKind::Boolean",
            Self::Long => "WebIdlArgKind::Long",
            Self::ULong => "WebIdlArgKind::ULong",
            Self::Double => "WebIdlArgKind::Double",
            Self::DomString => "WebIdlArgKind::DomString",
            Self::UsvString => "WebIdlArgKind::UsvString",
            Self::ByteString => "WebIdlArgKind::ByteString",
            Self::Object => "WebIdlArgKind::Object",
            Self::Interface => "WebIdlArgKind::Interface",
            Self::Dictionary => "WebIdlArgKind::Dictionary",
            Self::Enum => "WebIdlArgKind::Enum",
            Self::Sequence => "WebIdlArgKind::Sequence",
            Self::Record => "WebIdlArgKind::Record",
            Self::Promise => "WebIdlArgKind::Promise",
            Self::Union => "WebIdlArgKind::Union",
            Self::Callback => "WebIdlArgKind::Callback",
            Self::BufferSource => "WebIdlArgKind::BufferSource",
        }
    }
}

#[derive(Clone, Debug)]
pub struct SourceLoc {
    pub file: String,
    pub line: usize,
    pub col: usize,
}

#[derive(Clone, Debug)]
pub struct TypeSpec {
    pub raw_name: String,
    pub is_union: bool,
    pub is_sequence: bool,
    pub is_record: bool,
    pub is_promise: bool,
    pub is_frozen_array: bool,
    pub is_observable_array: bool,
    pub is_nullable: bool,
    pub legacy_null_to_empty: bool,
}

impl TypeSpec {
    pub fn simple(name: &str) -> Self {
        Self {
            raw_name: name.to_string(),
            is_union: false,
            is_sequence: false,
            is_record: false,
            is_promise: false,
            is_frozen_array: false,
            is_observable_array: false,
            is_nullable: false,
            legacy_null_to_empty: false,
        }
    }
}

#[derive(Clone, Debug)]
pub struct ReflectSpec {
    pub attr_name: String,
    pub kind: ReflectKind,
}

#[derive(Clone, Debug)]
pub struct ConstDef {
    pub name: String,
    pub value: i64,
}

#[derive(Clone, Debug)]
pub struct AttrDef {
    pub name: String,
    pub writable: bool,
    pub type_spec: TypeSpec,
    pub arg_kind: WebIdlArgKind,
    pub reflect: Option<ReflectSpec>,
    pub is_unscopable: bool,
    pub is_same_object: bool,
    pub put_forwards: Option<String>,
}

#[derive(Clone, Debug)]
pub struct ArgDef {
    pub type_spec: TypeSpec,
    pub kind: WebIdlArgKind,
    pub optional: bool,
    pub variadic: bool,
}

#[derive(Clone, Debug)]
pub struct OpDef {
    pub name: String,
    pub is_static: bool,
    pub is_ctor: bool,
    pub is_unscopable: bool,
    pub min_arity: u8,
    pub args: Vec<ArgDef>,
    pub ret_type: TypeSpec,
    pub ret_kind: WebIdlArgKind,
}

#[derive(Clone, Debug)]
pub struct BodyMembers {
    pub consts: Vec<ConstDef>,
    pub attrs: Vec<AttrDef>,
    pub ops: Vec<OpDef>,
    pub is_value_iterable: bool,
}

impl BodyMembers {
    pub fn empty() -> Self {
        Self { consts: Vec::new(), attrs: Vec::new(), ops: Vec::new(), is_value_iterable: false }
    }

    pub fn extend_from(&mut self, other: BodyMembers) {
        self.consts.extend(other.consts);
        self.attrs.extend(other.attrs);
        self.ops.extend(other.ops);
        self.is_value_iterable |= other.is_value_iterable;
    }
}

#[derive(Clone, Debug)]
pub struct IfaceDef {
    pub name: String,
    pub parent: Option<String>,
    pub is_global: bool,
    pub has_ctor: bool,
    pub ctor_min_arity: u8,
    pub is_value_iterable: bool,
    pub legacy_aliases: Vec<String>,
    pub unscopables: Vec<String>,
    pub members: BodyMembers,
    pub loc: SourceLoc,
}

#[derive(Clone, Debug)]
pub struct PartialIfaceDef {
    pub name: String,
    pub is_global: bool,
    pub legacy_aliases: Vec<String>,
    pub members: BodyMembers,
    pub loc: SourceLoc,
}

#[derive(Clone, Debug)]
pub struct MixinDef {
    pub name: String,
    pub members: BodyMembers,
    pub loc: SourceLoc,
}

#[derive(Clone, Debug)]
pub struct IncludesDef {
    pub target: String,
    pub mixin: String,
    pub loc: SourceLoc,
}

#[derive(Clone, Debug)]
pub struct NamespaceDef {
    pub name: String,
    pub members: BodyMembers,
    pub loc: SourceLoc,
}

#[derive(Clone, Debug)]
pub struct ParsedIdl {
    pub interfaces: Vec<IfaceDef>,
    pub partial_interfaces: Vec<PartialIfaceDef>,
    pub mixins: Vec<MixinDef>,
    pub partial_mixins: Vec<(String, BodyMembers, SourceLoc)>,
    pub includes: Vec<IncludesDef>,
    pub namespaces: Vec<NamespaceDef>,
    pub partial_namespaces: Vec<(String, BodyMembers, SourceLoc)>,
    pub dictionaries: BTreeSet<String>,
    pub enums: BTreeSet<String>,
    pub callbacks: BTreeSet<String>,
    pub typedefs: BTreeMap<String, TypeSpec>,
}

impl ParsedIdl {
    pub fn empty() -> Self {
        Self {
            interfaces: Vec::new(),
            partial_interfaces: Vec::new(),
            mixins: Vec::new(),
            partial_mixins: Vec::new(),
            includes: Vec::new(),
            namespaces: Vec::new(),
            partial_namespaces: Vec::new(),
            dictionaries: BTreeSet::new(),
            enums: BTreeSet::new(),
            callbacks: BTreeSet::new(),
            typedefs: BTreeMap::new(),
        }
    }
}
