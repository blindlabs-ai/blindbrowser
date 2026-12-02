use crate::nanbox::JsWord;

use super::types::RegVm;

impl RegVm {
    #[cfg_attr(debug_assertions, inline(never))]
    pub(super) fn try_exec_get_prop_ic(
        &mut self,
        proto_id: u32,
        code: &crate::reg_bytecode::RegProtoCode,
        reg_base: usize,
        reg_len: usize,
        pc: &mut usize,
        inst: crate::reg_bytecode::Inst,
        op_u8: u8,
    ) -> bool {
        let a = inst.a();
        let is_wide = op_u8 >= 66;
        let optional = op_u8 == 43 || op_u8 == 68;
        let obj = self.get_r(reg_base, reg_len, inst.b());
        if optional && obj.is_nullish() {
            self.set_r(reg_base, reg_len, a, JsWord::UNDEFINED);
            if is_wide {
                *pc = pc.saturating_add(1);
            }
            return true;
        }
        let site_idx = if is_wide {
            code.ops.get(*pc).map_or(0, |i| i.0 as usize)
        } else {
            inst.c()
        };
        if let Some(oid) = obj.as_obj_id() {
            if !self.accessor_oids.contains(&oid) && !self.proxy_targets.contains_key(&oid) {
                let hit = self
                    .protos
                    .get(proto_id as usize)
                    .and_then(|p| p.prop_sites.get(site_idx))
                    .and_then(|site| {
                        let sym = site.sym;
                        self.objects.get(oid as usize).and_then(|o| {
                            if let Some(slot_idx) = site.ic.lookup(o.shape.0) {
                                o.slots
                                    .get(usize::from(slot_idx))
                                    .copied()
                                    .map(|v| (true, v, 0u32, slot_idx))
                            } else if sym != self.sym_dunder_proto
                                && sym != self.sym_constructor
                                && sym != self.sym_prototype
                                && sym != self.sym_css_text
                            {
                                self.shapes.lookup(o.shape, sym).map(|slot_idx| {
                                    let v = o
                                        .slots
                                        .get(usize::from(slot_idx))
                                        .copied()
                                        .unwrap_or(JsWord::UNDEFINED);
                                    (false, v, o.shape.0, slot_idx)
                                })
                            } else {
                                None
                            }
                        })
                    });
                if let Some((is_hit, v, shape_id, slot_idx)) = hit {
                    if is_hit {
                        self.record_prop_ic_hit(proto_id, site_idx);
                    } else {
                        self.record_prop_ic_insert(proto_id, site_idx, shape_id, slot_idx);
                    }
                    self.set_r(reg_base, reg_len, a, v);
                    if is_wide {
                        *pc = pc.saturating_add(1);
                    }
                    return true;
                }
            }
        } else if let Some(site) = self
            .protos
            .get(proto_id as usize)
            .and_then(|p| p.prop_sites.get(site_idx))
        {
            if site.sym == self.sym_length {
                if let Some(aid) = obj.as_arr_id() {
                    let len = self.arrays.get(aid as usize).map_or(0, Vec::len);
                    self.set_r(reg_base, reg_len, a, JsWord::from_int(len as i32));
                    if is_wide {
                        *pc = pc.saturating_add(1);
                    }
                    return true;
                }
                if let Some(sid) = obj.as_str_id() {
                    if !self.sym_descs.contains_key(&sid) {
                        let len = self
                            .strings
                            .get(sid as usize)
                            .map_or(0, |s| s.chars().count());
                        self.set_r(reg_base, reg_len, a, JsWord::from_int(len as i32));
                        if is_wide {
                            *pc = pc.saturating_add(1);
                        }
                        return true;
                    }
                }
            }
        }
        false
    }

    #[cfg_attr(debug_assertions, inline(never))]
    pub(super) fn try_exec_set_prop_ic(
        &mut self,
        proto_id: u32,
        code: &crate::reg_bytecode::RegProtoCode,
        reg_base: usize,
        reg_len: usize,
        pc: &mut usize,
        inst: crate::reg_bytecode::Inst,
        op_u8: u8,
    ) -> bool {
        let a = inst.a();
        let is_wide = op_u8 == 67;
        let obj = self.get_r(reg_base, reg_len, a);
        let Some(oid) = obj.as_obj_id() else {
            return false;
        };
        if self.accessor_oids.contains(&oid)
            || self.proxy_targets.contains_key(&oid)
            || self.non_writable_oids.contains(&oid)
        {
            return false;
        }
        let site_idx = if is_wide {
            code.ops.get(*pc).map_or(0, |i| i.0 as usize)
        } else {
            inst.c()
        };
        let mut wrote = false;
        if let Some(site) = self
            .protos
            .get(proto_id as usize)
            .and_then(|p| p.prop_sites.get(site_idx))
        {
            let rhs_val = self.get_r(reg_base, reg_len, inst.b());
            let no_class_setter_base = !self.accessor_syms.contains(&site.sym.0);
            let css_id = self.css_style_class_id;
            if let Some(o) = self.objects.get_mut(oid as usize) {
                let no_class_setter =
                    (o.class_id.is_none() && o.proto.is_none()) || no_class_setter_base;
                let not_css_style = o.class_id.is_none() || o.class_id != css_id;
                if o.proto_tier == crate::nanbox::ProtoTier::UserCtor
                    && !o.frozen
                    && no_class_setter
                    && not_css_style
                {
                    if let Some(ic_slot) = site.ic.lookup(o.shape.0) {
                        if let Some(slot) = o.slots.get_mut(usize::from(ic_slot)) {
                            *slot = rhs_val;
                            wrote = true;
                        }
                    }
                }
            }
        }
        if wrote {
            self.record_prop_ic_hit(proto_id, site_idx);
            if is_wide {
                *pc = pc.saturating_add(1);
            }
            return true;
        }
        false
    }
}
