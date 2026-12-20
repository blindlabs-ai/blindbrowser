//! Interned SymbolTable and V8-style Hidden-Class ShapeTable with Inline Cache slots.

use crate::nanbox::JsWord;
use crate::zero_js_ast::JsTrap;
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SymId(pub u32);

#[derive(Clone, Debug, Default)]
pub struct SymbolTable {
    map: HashMap<String, SymId>,
    names: Vec<String>,
}

impl SymbolTable {
    pub fn intern(&mut self, name: &str) -> SymId {
        if let Some(&id) = self.map.get(name) {
            return id;
        }
        let id = SymId(self.names.len() as u32);
        self.names.push(name.to_string());
        self.map.insert(name.to_string(), id);
        id
    }

    pub fn get(&self, name: &str) -> Option<SymId> {
        self.map.get(name).copied()
    }

    pub fn resolve(&self, id: SymId) -> &str {
        self.names.get(id.0 as usize).map_or("", String::as_str)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ShapeId(pub u32);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C, align(64))]
pub struct PropIc {
    pub shape: u32,
    pub slot: u16,
    pub hits: u32,
    pub misses: u32,
    pub shapes: [u32; 4],
    pub slots: [u16; 4],
    pub len: u8,
    pub next_evict: u8,
}

impl PropIc {
    #[inline]
    pub fn lookup(&self, shape_id: u32) -> Option<u16> {
        let raw = self.lookup_raw(shape_id);
        if raw >= 0 {
            Some(raw as u16)
        } else {
            None
        }
    }

    #[inline]
    fn lookup_raw(&self, shape_id: u32) -> i32 {
        let mut found: i32 = -1;
        if shape_id != 0 {
            if self.shape == shape_id {
                found = i32::from(self.slot);
            } else {
                let n = usize::from(self.len).min(4);
                for i in 0..4 {
                    if i < n && found < 0 && self.shapes[i] == shape_id {
                        found = i32::from(self.slots[i]);
                    }
                }
            }
        }
        found
    }

    #[inline]
    pub fn record_hit(&mut self) {
        self.hits = self.hits.saturating_add(1);
    }

    #[inline]
    fn update_existing_lane(&mut self, shape_id: u32, slot: u16, n: usize) -> bool {
        let mut updated = false;
        for i in 0..4 {
            if i < n && self.shapes[i] == shape_id {
                self.slots[i] = slot;
                updated = true;
            }
        }
        updated
    }

    #[inline]
    fn write_lane(&mut self, target_idx: usize, shape_id: u32, slot: u16) {
        for i in 0..4 {
            if i == target_idx {
                self.shapes[i] = shape_id;
                self.slots[i] = slot;
            }
        }
    }

    #[inline]
    pub fn insert(&mut self, shape_id: u32, slot: u16) {
        self.shape = shape_id;
        self.slot = slot;
        self.misses = self.misses.saturating_add(1);
        if shape_id != 0 {
            let n = usize::from(self.len).min(4);
            if !self.update_existing_lane(shape_id, slot, n) {
                let target_idx = if n < 4 {
                    self.len = (n + 1) as u8;
                    n
                } else {
                    let idx = usize::from(self.next_evict & 3);
                    self.next_evict = self.next_evict.wrapping_add(1) & 3;
                    idx
                };
                self.write_lane(target_idx, shape_id, slot);
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AllocSiteFeedback {
    pub terminal_shape: u32,
    pub pre_cap: u16,
    pub count: u16,
}

pub const SHAPE_ROOT_PARENT: u32 = u32::MAX;

#[derive(Clone, Debug, Default)]
enum ShapeTransitions {
    #[default]
    Empty,
    One(SymId, ShapeId),
    Small(Vec<(SymId, ShapeId)>),
    Map(Box<HashMap<SymId, ShapeId>>),
}

impl ShapeTransitions {
    fn get(&self, sym: SymId) -> Option<ShapeId> {
        match self {
            Self::Empty => None,
            Self::One(s, id) => (*s == sym).then_some(*id),
            Self::Small(v) => v.iter().find(|&&(s, _)| s == sym).map(|&(_, id)| id),
            Self::Map(m) => m.get(&sym).copied(),
        }
    }

    fn insert(&mut self, sym: SymId, next_id: ShapeId) {
        match self {
            Self::Empty => *self = Self::One(sym, next_id),
            Self::One(s0, id0) => {
                if *s0 == sym {
                    *id0 = next_id;
                } else {
                    *self = Self::Small(vec![(*s0, *id0), (sym, next_id)]);
                }
            }
            Self::Small(v) => {
                if let Some(pair) = v.iter_mut().find(|(s, _)| *s == sym) {
                    pair.1 = next_id;
                    return;
                }
                if v.len() < 8 {
                    v.push((sym, next_id));
                } else {
                    let mut map = HashMap::with_capacity(16);
                    for &(s, id) in v.iter() {
                        map.insert(s, id);
                    }
                    map.insert(sym, next_id);
                    *self = Self::Map(Box::new(map));
                }
            }
            Self::Map(m) => {
                m.insert(sym, next_id);
            }
        }
    }
}

#[derive(Clone, Debug)]
pub struct Shape {
    pub parent: u32,
    pub sym: SymId,
    pub slot: u16,
    pub len: u16,
    prop_map: Option<Box<HashMap<SymId, u16>>>,
    transitions: ShapeTransitions,
}

impl Default for Shape {
    fn default() -> Self {
        Self {
            parent: SHAPE_ROOT_PARENT,
            sym: SymId(0),
            slot: 0,
            len: 0,
            prop_map: None,
            transitions: ShapeTransitions::Empty,
        }
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum ProtoTier {
    PrimordialCore,
    WebIdlIface,
    #[default]
    UserCtor,
}

pub const OBJ_IC_HAS_ACCESSOR: u8 = 1 << 0;
pub const OBJ_IC_IS_PROXY: u8 = 1 << 1;
pub const OBJ_IC_HAS_NON_WRITABLE: u8 = 1 << 2;

#[derive(Clone, Debug)]
pub struct ShapeObj {
    pub shape: ShapeId,
    pub slots: Vec<JsWord>,
    pub frozen: bool,
    pub sealed: bool,
    pub non_extensible: bool,
    pub class_id: Option<u32>,
    pub proto: Option<u32>,
    pub sealed_proto: bool,
    pub proto_tier: ProtoTier,
    pub is_user_proto: bool,
    pub ic_flags: u8,
    pub alloc_site: u32,
}

const _: () = assert!(core::mem::size_of::<ShapeObj>() == 56);

#[derive(Clone, Debug)]
pub struct ShapeTable {
    shapes: Vec<Shape>,
}

impl Default for ShapeTable {
    fn default() -> Self {
        Self { shapes: vec![Shape::default()] }
    }
}

impl ShapeTable {
    pub fn empty_shape(&self) -> ShapeId { ShapeId(0) }
    pub fn len(&self) -> usize { self.shapes.len() }
    pub fn is_empty(&self) -> bool { self.shapes.is_empty() }

    #[inline]
    pub fn shape_len(&self, shape: ShapeId) -> u16 {
        self.shapes.get(shape.0 as usize).map_or(0, |s| s.len)
    }

    pub fn lookup(&self, shape: ShapeId, sym: SymId) -> Option<u16> {
        let mut cur = shape.0;
        while cur != SHAPE_ROOT_PARENT {
            let s = self.shapes.get(cur as usize)?;
            if let Some(map) = &s.prop_map {
                return map.get(&sym).copied();
            }
            if s.len == 0 {
                return None;
            }
            if s.sym == sym {
                return Some(s.slot);
            }
            cur = s.parent;
        }
        None
    }

    pub fn collect_prop_syms_into(&self, shape: ShapeId, out: &mut Vec<SymId>) {
        out.clear();
        let Some(s) = self.shapes.get(shape.0 as usize) else { return; };
        let len = usize::from(s.len);
        if len == 0 {
            return;
        }
        out.reserve(len);
        let mut cur = shape.0;
        for _ in 0..len {
            let Some(node) = self.shapes.get(cur as usize) else { break; };
            if node.len == 0 {
                break;
            }
            out.push(node.sym);
            cur = node.parent;
        }
        out.reverse();
    }

    pub fn prop_syms(&self, shape: ShapeId) -> Vec<SymId> {
        let mut out = Vec::new();
        self.collect_prop_syms_into(shape, &mut out);
        out
    }

    fn build_checkpoint_map(&self, parent_shape: u32, new_sym: SymId, new_slot: u16, next_len: u16) -> Box<HashMap<SymId, u16>> {
        let mut tail: Vec<(SymId, u16)> = Vec::with_capacity(16);
        let mut cur = parent_shape;
        let mut base_map: Option<&HashMap<SymId, u16>> = None;
        while cur != SHAPE_ROOT_PARENT {
            let Some(s) = self.shapes.get(cur as usize) else { break; };
            if let Some(map) = &s.prop_map {
                base_map = Some(map.as_ref());
                break;
            }
            if s.len == 0 {
                break;
            }
            tail.push((s.sym, s.slot));
            cur = s.parent;
        }
        let mut map = match base_map {
            Some(m) => {
                let mut cloned = HashMap::with_capacity(usize::from(next_len));
                for (&k, &v) in m {
                    cloned.insert(k, v);
                }
                cloned
            }
            None => HashMap::with_capacity(usize::from(next_len)),
        };
        for (sym, slot) in tail {
            map.insert(sym, slot);
        }
        map.insert(new_sym, new_slot);
        Box::new(map)
    }

    pub fn transition(
        &mut self,
        shape: ShapeId,
        sym: SymId,
        _syms: &SymbolTable,
    ) -> Result<(ShapeId, u16), JsTrap> {
        if let Some(existing) = self.lookup(shape, sym) {
            return Ok((shape, existing));
        }
        if let Some(next_id) = self.shapes.get(shape.0 as usize).and_then(|s| s.transitions.get(sym)) {
            let slot = self.shapes.get(next_id.0 as usize).map_or(0, |s| s.slot);
            return Ok((next_id, slot));
        }
        let parent_len = self.shapes.get(shape.0 as usize).map_or(0, |s| s.len);
        let slot = parent_len;
        let next_len = parent_len.saturating_add(1);
        let prop_map = if next_len > 8 && (next_len & 15) == 0 {
            Some(self.build_checkpoint_map(shape.0, sym, slot, next_len))
        } else {
            None
        };
        let parent_idx = if (shape.0 as usize) < self.shapes.len() { shape.0 } else { 0 };
        let next = Shape {
            parent: parent_idx,
            sym,
            slot,
            len: next_len,
            prop_map,
            transitions: ShapeTransitions::Empty,
        };
        let next_id = ShapeId(self.shapes.len() as u32);
        self.shapes.push(next);
        if let Some(cur) = self.shapes.get_mut(parent_idx as usize) {
            cur.transitions.insert(sym, next_id);
        }
        Ok((next_id, slot))
    }
}
