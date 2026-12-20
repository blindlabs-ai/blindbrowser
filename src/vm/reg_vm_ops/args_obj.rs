use crate::html_dom::Document;
use crate::nanbox::{HostBuiltin, JsWord, ShapeId, SymId};
use crate::reg_vm::{BuiltInProtoKind, NativeFn, RegVm};
use crate::zero_js_ast::JsTrap;

const STRICT_CALLEE_ERR: &str =
    "'caller', 'callee', and 'arguments' properties may not be accessed on strict mode functions";
const SMALL_ARG_KEYS: [&str; 16] = [
    "0", "1", "2", "3", "4", "5", "6", "7", "8", "9", "10", "11", "12", "13", "14", "15",
];

impl RegVm {
    #[inline]
    pub(crate) fn set_callee_at_depth(&mut self, depth: usize, callee: JsWord) {
        if self.gc.callee_by_depth.len() > depth {
            self.gc.callee_by_depth.truncate(depth);
        } else if self.gc.callee_by_depth.len() < depth {
            self.gc.callee_by_depth.resize(depth, JsWord::UNDEFINED);
        }
        self.gc.callee_by_depth.push(callee);
    }

    pub(super) fn read_spread_args(
        &mut self,
        w: JsWord,
        doc: Option<&mut Document>,
    ) -> Result<Vec<JsWord>, JsTrap> {
        if w.as_arr_id().is_some() || w.as_obj_id().is_some() || w.as_u8a_id().is_some() {
            return self.read_apply_args_list(w, true, doc);
        }
        Ok(Vec::new())
    }

    fn ensure_args_tag_str(&mut self) -> JsWord {
        if let Some(w) = self.cached_args_tag_str {
            return w;
        }
        let w = self.alloc_str("Arguments".to_string());
        self.cached_args_tag_str = Some(w);
        w
    }

    fn ensure_throw_type_error(&mut self) -> Result<JsWord, JsTrap> {
        if let Some(w) = self.cached_throw_type_error {
            return Ok(w);
        }
        let w = self.alloc_native(NativeFn::ThrowTypeError(STRICT_CALLEE_ERR))?;
        self.cached_throw_type_error = Some(w);
        Ok(w)
    }

    fn ensure_args_iter_entry(&mut self) -> Result<(Option<SymId>, JsWord), JsTrap> {
        let iter_sym = match self.sym_iterator_key {
            Some(s) => Some(s),
            None => {
                if let Some(sym_w) = self.get_symbol_static_prop("iterator")? {
                    let key = self.format_word(sym_w);
                    let sym = self.syms.intern(&key);
                    self.sym_iterator_key = Some(sym);
                    Some(sym)
                } else {
                    None
                }
            }
        };
        let arr_proto_oid = match self.cached_arr_proto_oid {
            Some(oid) => Some(oid),
            None => {
                let oid = self
                    .resolve_proto_prop_mut(JsWord::from_host(HostBuiltin::Array))?
                    .and_then(|w| w.as_obj_id());
                self.cached_arr_proto_oid = oid;
                oid
            }
        };
        if let (Some(oid), Some(sym)) = (arr_proto_oid, iter_sym) {
            if let Some(live) = self.objects.get(oid as usize).and_then(|o| {
                self.shapes
                    .lookup(o.shape, sym)
                    .and_then(|slot| o.slots.get(usize::from(slot)).copied())
            }) {
                return Ok((iter_sym, live));
            }
        }
        if let Some(w) = self.cached_arr_values_fn {
            return Ok((iter_sym, w));
        }
        let fetched = if let Some(oid) = arr_proto_oid {
            self.get_builtin_proto_method_mut(oid, "Symbol(Symbol.iterator)")?
        } else {
            None
        };
        let w = match fetched {
            Some(w) => w,
            None => self.alloc_native(NativeFn::ProtoTearOff {
                kind: BuiltInProtoKind::Array,
                method: "values",
            })?,
        };
        self.cached_arr_values_fn = Some(w);
        Ok((iter_sym, w))
    }

    #[inline]
    fn push_fresh_slot(
        &mut self,
        shape: &mut ShapeId,
        slots: &mut Vec<JsWord>,
        sym: SymId,
        val: JsWord,
    ) -> Result<(), JsTrap> {
        let (next, slot) = self.shapes.transition(*shape, sym, &self.syms)?;
        *shape = next;
        let idx = usize::from(slot);
        if idx == slots.len() {
            slots.push(val);
        } else if let Some(s) = slots.get_mut(idx) {
            *s = val;
        }
        Ok(())
    }

    pub(super) fn alloc_arguments_obj(
        &mut self,
        proto_id: u32,
        is_strict: bool,
        args_base: usize,
        args_len: usize,
    ) -> Result<JsWord, JsTrap> {
        // Resolve/create GC-rooted Realm singletons before allocating `args_obj`
        // so `args_obj` is never live across a possible GC inside `check_heap()`.
        let kind_w = self.ensure_args_tag_str();
        let (iter_sym, iter_fn) = self.ensure_args_iter_entry()?;
        let thrower = if is_strict {
            Some(self.ensure_throw_type_error()?)
        } else {
            None
        };

        let count = if self
            .value_stack
            .get(args_base..args_base.saturating_add(args_len))
            .is_some()
        {
            args_len
        } else {
            0
        };
        let sloppy_callee = if !is_strict {
            self.gc
                .callee_by_depth
                .get(self.call_frames.len().saturating_sub(1))
                .copied()
                .filter(|cw| {
                    cw.as_func_id()
                        .and_then(|fid| self.closures.get(fid as usize))
                        .is_some_and(|cl| cl.proto_id == proto_id)
                })
        } else {
            None
        };

        let args_obj = self.alloc_obj(None)?;
        let oid = args_obj
            .as_obj_id()
            .ok_or_else(|| JsTrap::RuntimeError("bad arguments object".to_string()))?;

        let mut shape = self.shapes.empty_shape();
        let mut slots = Vec::with_capacity(count.saturating_add(4));

        let kind_sym = self.sym_args_kind;
        self.push_fresh_slot(&mut shape, &mut slots, kind_sym, kind_w)?;

        for i in 0..count {
            let val = self.value_stack[args_base + i];
            let sym = if let Some(&k) = SMALL_ARG_KEYS.get(i) {
                self.syms.intern(k)
            } else {
                let k = i.to_string();
                self.syms.intern(&k)
            };
            self.push_fresh_slot(&mut shape, &mut slots, sym, val)?;
        }

        let len_sym = self.sym_length;
        self.push_fresh_slot(&mut shape, &mut slots, len_sym, JsWord::from_num(count as f64))?;

        if let Some(isym) = iter_sym {
            self.push_fresh_slot(&mut shape, &mut slots, isym, iter_fn)?;
        }

        let callee_sym = self.sym_callee;
        let callee_val = if is_strict {
            Some(JsWord::UNDEFINED)
        } else {
            sloppy_callee
        };
        if let Some(cv) = callee_val {
            self.push_fresh_slot(&mut shape, &mut slots, callee_sym, cv)?;
        }

        if let Some(o) = self.objects.get_mut(oid as usize) {
            o.shape = shape;
            o.slots = slots;
        }

        self.set_prop_flags(oid, len_sym, 2);
        if let Some(isym) = iter_sym {
            self.set_prop_flags(oid, isym, 2);
        }
        if let Some(t) = thrower {
            self.set_accessor(oid, callee_sym, t, t);
            self.set_prop_flags(oid, callee_sym, 6);
        } else if sloppy_callee.is_some() {
            self.set_prop_flags(oid, callee_sym, 2);
        }

        Ok(args_obj)
    }
}
