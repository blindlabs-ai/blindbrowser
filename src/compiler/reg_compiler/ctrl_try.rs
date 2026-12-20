//! Class declaration, switch dispatch, break/continue/return unwinding, and try/catch/finally.

use crate::constants::vm_sentinels::{
    KEY_CLASS_FIELDS, PREFIX_GET, PREFIX_PRIV, PREFIX_PRIV_FMT, PREFIX_SET,
};
use crate::reg_ast::{ClassField, ClassMethod, ClassMethodKind, RExpr, RStmt, RTarget, SwitchCase};
use crate::reg_bytecode::{ClassSpec, Inst, RegOp};
use crate::reg_compile_ctx::{Compiler, FinallyCtx, FinallyExit, LocalKind, LocalSlot, TryScopeCtx};
use crate::reg_compile_expr::compile_expr;
use crate::zero_js_ast::JsTrap;

use super::scope_hoist::{
    alloc_or_reuse_lexical_slot, compile_block_stmt, hoist_switch_func_decls,
    predeclare_lexical_slots,
};
use super::{compile_block_scoped, emit_global_store};

pub(crate) fn compile_class_decl(
    c: &mut Compiler<'_>,
    top_level: bool,
    name: &str,
    parent: Option<&RExpr>,
    fields: &[ClassField],
    methods: &[ClassMethod],
) -> Result<u8, JsTrap> {
    let slot = if top_level {
        None
    } else {
        Some(alloc_or_reuse_lexical_slot(c, name, false)?.0)
    };
    let sym = c.syms.intern(name);
    let local_idx = c.classes.len();
    let cid = c.class_base.saturating_add(local_idx as u32);
    c.classes.push(ClassSpec {
        name: sym,
        parent_name: None,
        ctor_proto: None,
        methods: Vec::new(),
        static_methods: Vec::new(),
        static_fields_init: None,
    });
    let mut ctor_proto = None;
    let mut meth_list = Vec::new();
    let mut static_meth_list = Vec::new();
    let mut dyn_methods: Vec<(&RExpr, u32, bool, ClassMethodKind)> = Vec::new();
    let mut field_stmts = Vec::new();
    let mut static_field_stmts = Vec::new();
    for f in fields {
        let stmt = if let Some(ref block) = f.block {
            RStmt::Block(block.clone())
        } else {
            let val = f.init.clone().unwrap_or(RExpr::Undefined);
            RStmt::Expr(RExpr::Assign {
                target: RTarget::Prop { obj: Box::new(RExpr::This), prop: f.name.clone() },
                value: Box::new(val),
            })
        };
        if f.is_static {
            static_field_stmts.push(stmt);
        } else {
            field_stmts.push(stmt);
        }
    }
    if !field_stmts.is_empty() {
        let init_pid = c.compile_method_body(&[], &field_stmts, false, false, Some(cid))?;
        meth_list.push((c.syms.intern(KEY_CLASS_FIELDS), init_pid));
    }
    let static_fields_init = if static_field_stmts.is_empty() {
        None
    } else {
        Some(c.compile_method_body(&[], &static_field_stmts, false, false, Some(cid))?)
    };
    for m in methods {
        let pid = c.compile_method_body(
            &m.params, &m.body, m.is_async, m.is_generator, Some(cid),
        )?;
        if let Some(ref key_expr) = m.computed_key {
            dyn_methods.push((key_expr, pid, m.is_static, m.kind));
        } else if m.name == "constructor" && !m.is_static && m.kind == ClassMethodKind::Normal {
            ctor_proto = Some(pid);
        } else {
            let base = if let Some(priv_name) = m.name.strip_prefix(PREFIX_PRIV) {
                format!("{PREFIX_PRIV_FMT}{cid}:{priv_name}")
            } else {
                m.name.clone()
            };
            let key = match m.kind {
                ClassMethodKind::Normal => base,
                ClassMethodKind::Getter => format!("{PREFIX_GET}{base}"),
                ClassMethodKind::Setter => format!("{PREFIX_SET}{base}"),
            };
            let msym = c.syms.intern(&key);
            if m.is_static {
                static_meth_list.push((msym, pid));
            } else {
                meth_list.push((msym, pid));
            }
        }
    }
    if let Some(cslot) = c.classes.get_mut(local_idx) {
        cslot.ctor_proto = ctor_proto;
        cslot.methods = meth_list;
        cslot.static_methods = static_meth_list;
        cslot.static_fields_init = static_fields_init;
    }
    let emit_make = |c: &mut Compiler<'_>, dst_r: u8| -> Result<(), JsTrap> {
        let parent_r = if let Some(pexpr) = parent {
            Some(compile_expr(c, pexpr, None)?)
        } else {
            None
        };
        c.emit(Inst::abx(RegOp::MakeClass, dst_r, cid as u16));
        if let Some(pr) = parent_r {
            c.emit(Inst::abc(RegOp::SetClassParent, dst_r, pr, 0));
        }
        Ok(())
    };
    if top_level {
        let r = c.alloc_reg()?;
        emit_make(c, r)?;
        emit_computed_class_methods(c, r, &dyn_methods)?;
        emit_global_store(c, name, r, false)?;
        if static_fields_init.is_some() {
            c.emit(Inst::abc(RegOp::InitClassStatic, r, 0, 0));
        }
        c.rewind_scratch();
        return Ok(0);
    }
    if let Some(slot) = slot {
        match &slot {
            LocalSlot::Reg(r) => {
                emit_make(c, *r)?;
                emit_computed_class_methods(c, *r, &dyn_methods)?;
                if static_fields_init.is_some() {
                    c.emit(Inst::abc(RegOp::InitClassStatic, *r, 0, 0));
                }
                return Ok(*r);
            }
            LocalSlot::Env(_) => {
                let tmp = c.alloc_reg()?;
                emit_make(c, tmp)?;
                emit_computed_class_methods(c, tmp, &dyn_methods)?;
                c.store_local_slot(&slot, tmp)?;
                if static_fields_init.is_some() {
                    c.emit(Inst::abc(RegOp::InitClassStatic, tmp, 0, 0));
                }
                c.rewind_scratch();
            }
        }
    }
    Ok(0)
}

fn emit_computed_class_methods(
    c: &mut Compiler<'_>,
    cls_r: u8,
    dyn_methods: &[(&RExpr, u32, bool, ClassMethodKind)],
) -> Result<(), JsTrap> {
    for &(key_expr, pid, is_static, kind) in dyn_methods {
        let saved = c.cur()?.next_reg;
        let kr = compile_expr(c, key_expr, None)?;
        let kbyte = match kind {
            ClassMethodKind::Normal => 0u8,
            ClassMethodKind::Getter => 1u8,
            ClassMethodKind::Setter => 2u8,
        };
        let flags = u8::from(is_static) | (kbyte << 1);
        c.emit(Inst::abc(RegOp::DefineClassMethod, cls_r, kr, flags));
        c.emit(Inst(pid));
        c.cur()?.next_reg = saved;
    }
    Ok(())
}

pub(crate) fn compile_switch(
    c: &mut Compiler<'_>,
    disc: &RExpr,
    cases: &[SwitchCase],
) -> Result<u8, JsTrap> {
    let prev_locals = c.cur()?.locals.len();
    let prev_floor = c.cur()?.reg_floor;
    let disc_raw = compile_expr(c, disc, None)?;
    let disc_slot = c.pin_temp(disc_raw)?;
    c.rewind_scratch();
    c.cur()?.scope_depth = c.cur()?.scope_depth.saturating_add(1);
    for cs in cases {
        predeclare_lexical_slots(c, &cs.body, prev_locals)?;
    }
    hoist_switch_func_decls(c, cases)?;
    c.push_switch_ctx()?;
    let mut j_bodies = Vec::new();
    let mut def_idx = None;
    for (idx, cs) in cases.iter().enumerate() {
        if let Some(ref test) = cs.test {
            let dr = c.load_local_slot(&disc_slot, None)?;
            let tr = compile_expr(c, test, None)?;
            let eq = c.alloc_reg()?;
            c.emit(Inst::abc(RegOp::StrictEq, eq, dr, tr));
            j_bodies.push((idx, c.emit_jump(RegOp::JumpIfTrue, eq)?));
            c.rewind_scratch();
        } else {
            def_idx = Some(idx);
        }
    }
    c.rewind_scratch();
    let j_def = c.emit_jump(RegOp::Jump, 0)?;
    let mut body_pos = Vec::new();
    for cs in cases {
        body_pos.push(c.cur()?.ops.len());
        for s in &cs.body {
            compile_block_stmt(c, s, prev_locals)?;
        }
    }
    for (idx, j) in j_bodies {
        if let Some(&pos) = body_pos.get(idx) {
            c.patch_jump_to(j, pos)?;
        }
    }
    if let Some(di) = def_idx {
        if let Some(&pos) = body_pos.get(di) {
            c.patch_jump_to(j_def, pos)?;
        }
    } else {
        c.patch_jump(j_def)?;
    }
    let lp = c.cur()?.loops.pop().unwrap_or_default();
    for brk in lp.breaks {
        c.patch_jump(brk)?;
    }
    c.cur()?.scope_depth = c.cur()?.scope_depth.saturating_sub(1);
    c.release_scope(prev_locals, prev_floor)?;
    Ok(0)
}

fn emit_try_pops(c: &mut Compiler<'_>, from_idx: usize) -> Result<(), JsTrap> {
    let pops = c.cur()?.try_scopes.get(from_idx..).map_or(0, |sl| {
        sl.iter().filter(|s| s.has_try_handler).count()
    });
    for _ in 0..pops {
        c.emit(Inst::abc(RegOp::TryPop, 0, 0, 0));
    }
    Ok(())
}

pub(crate) fn emit_return_with_finally(c: &mut Compiler<'_>, val_r: u8) -> Result<(), JsTrap> {
    let fin_info = c.cur()?.try_scopes.iter().enumerate().rev().find_map(|(i, s)| {
        s.finally_ctx.as_ref().map(|f| (i, f.kind_slot.clone(), f.val_slot.clone()))
    });
    let Some((fin_idx, kind_slot, val_slot)) = fin_info else {
        c.emit(Inst::abc(RegOp::Return, val_r, 0, 0));
        return Ok(());
    };
    c.store_local_slot(&val_slot, val_r)?;
    emit_try_pops(c, fin_idx)?;
    let k_r = c.alloc_reg()?;
    c.emit(Inst::asbx(RegOp::LoadInt, k_r, 2));
    c.store_local_slot(&kind_slot, k_r)?;
    c.rewind_scratch();
    let j = c.emit_jump(RegOp::Jump, 0)?;
    if let Some(fin) = c.cur()?.try_scopes.get_mut(fin_idx).and_then(|s| s.finally_ctx.as_mut()) {
        fin.has_return = true;
        fin.to_finally_jumps.push(j);
    }
    Ok(())
}

pub(crate) fn emit_loop_jump_by_id(
    c: &mut Compiler<'_>,
    target_loop_id: usize,
    is_continue: bool,
) -> Result<(), JsTrap> {
    let Some((target_idx, target_try_len)) = c
        .cur()?
        .loops
        .iter()
        .enumerate()
        .rev()
        .find(|(_, lp)| lp.loop_id == target_loop_id)
        .map(|(i, lp)| (i, lp.try_scope_len))
    else {
        return Ok(());
    };
    let fin_idx = c
        .cur()?
        .try_scopes
        .get(target_try_len..)
        .and_then(|sl| sl.iter().rposition(|s| s.finally_ctx.is_some()))
        .map(|rel| target_try_len + rel);
    let Some(fidx) = fin_idx else {
        emit_try_pops(c, target_try_len)?;
        let j = c.emit_jump(RegOp::Jump, 0)?;
        if let Some(lp) = c.cur()?.loops.get_mut(target_idx) {
            if is_continue {
                lp.continues.push(j);
            } else {
                lp.breaks.push(j);
            }
        }
        return Ok(());
    };
    emit_try_pops(c, fidx)?;
    let (kind_slot, kind_code) = {
        let fin = c.cur()?.try_scopes[fidx]
            .finally_ctx
            .as_mut()
            .ok_or_else(|| JsTrap::RuntimeError("missing finally ctx".to_string()))?;
        let code = if let Some(existing) = fin
            .exits
            .iter()
            .find(|e| e.loop_id == target_loop_id && e.is_continue == is_continue)
        {
            existing.kind_code
        } else {
            let code = i16::try_from(fin.exits.len().saturating_add(3))
                .map_err(|_| JsTrap::RuntimeError("too many finally exits".to_string()))?;
            fin.exits.push(FinallyExit { loop_id: target_loop_id, is_continue, kind_code: code });
            code
        };
        (fin.kind_slot.clone(), code)
    };
    let k_r = c.alloc_reg()?;
    c.emit(Inst::asbx(RegOp::LoadInt, k_r, kind_code));
    c.store_local_slot(&kind_slot, k_r)?;
    c.rewind_scratch();
    let j = c.emit_jump(RegOp::Jump, 0)?;
    if let Some(fin) = c.cur()?.try_scopes.get_mut(fidx).and_then(|s| s.finally_ctx.as_mut()) {
        fin.to_finally_jumps.push(j);
    }
    Ok(())
}

fn bind_catch_var(c: &mut Compiler<'_>, catch_var: Option<&str>) -> Result<(), JsTrap> {
    if let Some(cv) = catch_var {
        c.ensure_env_if_at_limit()?;
        let slot = c.alloc_local_slot_kind(cv, false, LocalKind::Catch)?;
        match &slot {
            LocalSlot::Reg(er) => {
                c.emit(Inst::abc(RegOp::LoadExc, *er, 0, 0));
            }
            LocalSlot::Env(_) => {
                let tmp = c.alloc_reg()?;
                c.emit(Inst::abc(RegOp::LoadExc, tmp, 0, 0));
                c.store_local_slot(&slot, tmp)?;
                c.rewind_scratch();
            }
        }
    } else {
        let tmp = c.alloc_reg()?;
        c.emit(Inst::abc(RegOp::LoadExc, tmp, 0, 0));
        c.rewind_scratch();
    }
    Ok(())
}

pub(crate) fn emit_finally_entry_load(
    c: &mut Compiler<'_>,
    val_slot: &LocalSlot,
    kind_slot: &LocalSlot,
) -> Result<(), JsTrap> {
    let e_r = c.alloc_reg()?;
    let k_r = c.alloc_reg()?;
    c.emit(Inst::abc(RegOp::LoadExc, e_r, 0, 1));
    c.emit(Inst::abc(RegOp::LoadExc, k_r, 1, 1));
    c.store_local_slot(val_slot, e_r)?;
    c.store_local_slot(kind_slot, k_r)?;
    c.rewind_scratch();
    Ok(())
}

pub(crate) fn emit_finally_postlude(
    c: &mut Compiler<'_>,
    fin_ctx: FinallyCtx,
) -> Result<(), JsTrap> {
    let kind_r = c.load_local_slot(&fin_ctx.kind_slot, None)?;
    let j_normal = c.emit_jump(RegOp::JumpIfFalse, kind_r)?;
    c.rewind_scratch();

    let emit_code_cmp = |c: &mut Compiler<'_>, code: i16| -> Result<usize, JsTrap> {
        let kr = c.load_local_slot(&fin_ctx.kind_slot, None)?;
        let cr = c.alloc_reg()?;
        c.emit(Inst::asbx(RegOp::LoadInt, cr, code));
        let cmp = c.alloc_reg()?;
        c.emit(Inst::abc(RegOp::StrictEq, cmp, kr, cr));
        c.emit_jump(RegOp::JumpIfFalse, cmp)
    };

    let j_not_throw = emit_code_cmp(c, 1)?;
    let exc_r = c.load_local_slot(&fin_ctx.val_slot, None)?;
    c.emit(Inst::abc(RegOp::Throw, exc_r, 0, 0));
    c.patch_jump(j_not_throw)?;
    c.rewind_scratch();

    if fin_ctx.has_return || c.cur()?.is_generator {
        let j_not_ret = emit_code_cmp(c, 2)?;
        let ret_r = c.load_local_slot(&fin_ctx.val_slot, None)?;
        emit_return_with_finally(c, ret_r)?;
        c.patch_jump(j_not_ret)?;
        c.rewind_scratch();
    }

    for exit in fin_ctx.exits {
        let j_not_exit = emit_code_cmp(c, exit.kind_code)?;
        emit_loop_jump_by_id(c, exit.loop_id, exit.is_continue)?;
        c.patch_jump(j_not_exit)?;
        c.rewind_scratch();
    }

    c.patch_jump(j_normal)?;
    Ok(())
}

pub(crate) fn compile_try(
    c: &mut Compiler<'_>,
    try_b: &[RStmt],
    has_catch: bool,
    catch_var: Option<&str>,
    catch_b: &[RStmt],
    finally_b: &[RStmt],
) -> Result<u8, JsTrap> {
    if finally_b.is_empty() {
        let j_push = c.emit_jump(RegOp::TryPush, 1)?;
        c.cur()?.try_scopes.push(TryScopeCtx { has_try_handler: true, finally_ctx: None });
        compile_block_scoped(c, try_b)?;
        let _ = c.cur()?.try_scopes.pop();
        c.emit(Inst::abc(RegOp::TryPop, 0, 0, 0));
        let j_after_catch = c.emit_jump(RegOp::Jump, 0)?;
        c.patch_jump(j_push)?;
        let prev_locals = c.cur()?.locals.len();
        let prev_floor = c.cur()?.reg_floor;
        bind_catch_var(c, catch_var)?;
        compile_block_scoped(c, catch_b)?;
        c.release_scope(prev_locals, prev_floor)?;
        c.patch_jump(j_after_catch)?;
        return Ok(0);
    }

    let outer_floor = c.cur()?.reg_floor;
    c.ensure_env_if_at_limit()?;
    let kind_slot = c.alloc_pinned_temp()?;
    let val_slot = c.alloc_pinned_temp()?;
    let floor_after_alloc = c.cur()?.reg_floor;

    let z_r = c.alloc_reg()?;
    c.emit(Inst::asbx(RegOp::LoadInt, z_r, 0));
    c.store_local_slot(&kind_slot, z_r)?;
    let u_r = c.alloc_reg()?;
    c.emit(Inst::abc(RegOp::LoadSpec, u_r, 0, 0));
    c.store_local_slot(&val_slot, u_r)?;
    c.rewind_scratch();

    let j_push = c.emit_jump(RegOp::TryPush, 0)?;
    c.cur()?.try_scopes.push(TryScopeCtx {
        has_try_handler: true,
        finally_ctx: Some(FinallyCtx {
            kind_slot: kind_slot.clone(),
            val_slot: val_slot.clone(),
            to_finally_jumps: Vec::new(),
            has_return: false,
            exits: Vec::new(),
        }),
    });
    let (j_try_ok, j_catch_ok) = if has_catch {
        let j_push_catch = c.emit_jump(RegOp::TryPush, 1)?;
        c.cur()?.try_scopes.push(TryScopeCtx { has_try_handler: true, finally_ctx: None });
        compile_block_scoped(c, try_b)?;
        let _ = c.cur()?.try_scopes.pop();
        c.emit(Inst::abc(RegOp::TryPop, 0, 0, 0));
        c.emit(Inst::abc(RegOp::TryPop, 0, 0, 0));
        let j_ok_try = c.emit_jump(RegOp::Jump, 0)?;
        c.patch_jump(j_push_catch)?;
        let prev_locals = c.cur()?.locals.len();
        let prev_floor = c.cur()?.reg_floor;
        bind_catch_var(c, catch_var)?;
        compile_block_scoped(c, catch_b)?;
        c.release_scope(prev_locals, prev_floor)?;
        c.emit(Inst::abc(RegOp::TryPop, 0, 0, 0));
        let j_ok_catch = c.emit_jump(RegOp::Jump, 0)?;
        (j_ok_try, Some(j_ok_catch))
    } else {
        compile_block_scoped(c, try_b)?;
        c.emit(Inst::abc(RegOp::TryPop, 0, 0, 0));
        (c.emit_jump(RegOp::Jump, 0)?, None)
    };
    let fin_ctx = c
        .cur()?
        .try_scopes
        .pop()
        .and_then(|s| s.finally_ctx)
        .ok_or_else(|| JsTrap::RuntimeError("missing finally ctx".to_string()))?;
    c.patch_jump(j_push)?;
    emit_finally_entry_load(c, &val_slot, &kind_slot)?;
    c.patch_jump(j_try_ok)?;
    if let Some(j_ok) = j_catch_ok {
        c.patch_jump(j_ok)?;
    }
    for j in &fin_ctx.to_finally_jumps {
        c.patch_jump(*j)?;
    }
    compile_block_scoped(c, finally_b)?;
    emit_finally_postlude(c, fin_ctx)?;
    if c.cur()?.reg_floor == floor_after_alloc {
        let fb = c.cur()?;
        let next = outer_floor.max(fb.captured_reg_floor);
        fb.reg_floor = next;
        fb.next_reg = next;
    }
    Ok(0)
}
