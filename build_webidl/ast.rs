//! AST structures for the zero-dependency WHATWG WebIDL build-time compiler.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReflectKind {
    String,
    Boolean,
    Long(i32),
    ULong(u32),
    Url,
}

#[derive(Clone, Debug)]
pub struct SourceLoc {
    pub file: String,
    pub line: usize,
    pub col: usize,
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
    pub reflect: Option<ReflectSpec>,
}

#[derive(Clone, Debug)]
pub struct OpDef {
    pub name: String,
}

#[derive(Clone, Debug)]
pub struct BodyMembers {
    pub consts: Vec<ConstDef>,
    pub attrs: Vec<AttrDef>,
    pub ops: Vec<OpDef>,
}

impl BodyMembers {
    pub fn empty() -> Self {
        Self { consts: Vec::new(), attrs: Vec::new(), ops: Vec::new() }
    }

    pub fn extend_from(&mut self, other: BodyMembers) {
        self.consts.extend(other.consts);
        self.attrs.extend(other.attrs);
        self.ops.extend(other.ops);
    }
}

#[derive(Clone, Debug)]
pub struct IfaceDef {
    pub name: String,
    pub parent: Option<String>,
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
pub struct ParsedIdl {
    pub interfaces: Vec<IfaceDef>,
    pub partial_interfaces: Vec<(String, BodyMembers, SourceLoc)>,
    pub mixins: Vec<MixinDef>,
    pub partial_mixins: Vec<(String, BodyMembers, SourceLoc)>,
    pub includes: Vec<IncludesDef>,
}

impl ParsedIdl {
    pub fn empty() -> Self {
        Self {
            interfaces: Vec::new(),
            partial_interfaces: Vec::new(),
            mixins: Vec::new(),
            partial_mixins: Vec::new(),
            includes: Vec::new(),
        }
    }
}
