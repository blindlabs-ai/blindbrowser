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
pub struct PropIc {
    pub shape: u32,
    pub slot: u16,
    pub hits: u32,
    pub misses: u32,
}

#[derive(Clone, Debug, Default)]
pub struct Shape {
    pub props: Vec<SymId>,
    prop_map: HashMap<SymId, u16>,
    transitions: HashMap<SymId, ShapeId>,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum ProtoTier {
    PrimordialCore,
    WebIdlIface,
    #[default]
    UserCtor,
}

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
}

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

    pub fn lookup(&self, shape: ShapeId, sym: SymId) -> Option<u16> {
        self.shapes.get(shape.0 as usize).and_then(|s| s.prop_map.get(&sym).copied())
    }

    pub fn prop_syms(&self, shape: ShapeId) -> &[SymId] {
        self.shapes.get(shape.0 as usize).map_or(&[], |s| s.props.as_slice())
    }

    pub fn transition(
        &mut self,
        shape: ShapeId,
        sym: SymId,
        syms: &SymbolTable,
    ) -> Result<(ShapeId, u16), JsTrap> {
        if syms.resolve(sym) == "__proto__" {
            return Err(JsTrap::PrototypePollutionBlocked);
        }
        if let Some(existing) = self.lookup(shape, sym) {
            return Ok((shape, existing));
        }
        if let Some(&next_id) = self.shapes.get(shape.0 as usize).and_then(|s| s.transitions.get(&sym)) {
            let slot = self.lookup(next_id, sym).unwrap_or(0);
            return Ok((next_id, slot));
        }
        let mut next = self.shapes.get(shape.0 as usize).cloned().unwrap_or_default();
        next.transitions.clear();
        let slot = next.props.len() as u16;
        next.props.push(sym);
        next.prop_map.insert(sym, slot);
        let next_id = ShapeId(self.shapes.len() as u32);
        self.shapes.push(next);
        if let Some(cur) = self.shapes.get_mut(shape.0 as usize) {
            cur.transitions.insert(sym, next_id);
        }
        Ok((next_id, slot))
    }
}
