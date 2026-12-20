//! Expression compiler for ZeroJS/ZeroTS V2 register bytecode.

use crate::nanbox::JsWord;
use crate::reg_ast::{RExpr, RUnOp, TplAst};
use crate::reg_bytecode::{Inst, RegOp};
use crate::reg_compile_ctx::{Compiler, LocalKind, LocalSlot, LocalVar};
use crate::reg_compile_ops::{
    compile_assign, compile_binary, compile_call, compile_call_slots, compile_opt_chain,
    compile_opt_delete, compile_update, has_opt_step, CALL_SPILL_THRESHOLD,
};
use crate::zero_js_ast::JsTrap;

pub(crate) fn compile_expr(
    c: &mut Compiler<'_>,
    expr: &RExpr,
    hint: Option<u8>,
) -> Result<u8, JsTrap> {
    match expr {
        RExpr::Undefined | RExpr::Hole => emit_spec(c, hint, 0),
        RExpr::Null => emit_spec(c, hint, 1),
        RExpr::Bool(false) => emit_spec(c, hint, 2),
        RExpr::Bool(true) => emit_spec(c, hint, 3),
        RExpr::Num(n) => {
            let dst = dst_or_alloc(c, hint)?;
            let word = JsWord::from_num(*n);
            if let Some(iv) = word.as_int() {
                if let Ok(s16) = i16::try_from(iv) {
                    c.emit(Inst::asbx(RegOp::LoadInt, dst, s16));
                    return Ok(dst);
                }
            }
            let k = c.add_const(word)?;
            c.emit(Inst::abx(RegOp::LoadConst, dst, k));
            Ok(dst)
        }
        RExpr::BigInt(s) => {
            let dst = dst_or_alloc(c, hint)?;
            let v = crate::reg_vm::parse_bigint(s)?;
            let k = c.add_bigint_const(v)?;
            c.emit(Inst::abx(RegOp::LoadConst, dst, k));
            Ok(dst)
        }
        RExpr::Str(s) => {
            let dst = dst_or_alloc(c, hint)?;
            let k = c.add_str_const(s)?;
            c.emit(Inst::abx(RegOp::LoadConst, dst, k));
            Ok(dst)
        }
        RExpr::Regex { pattern, flags } => {
            let dst = dst_or_alloc(c, hint)?;
            let saved = c.cur()?.next_reg;
            let pr = c.alloc_reg()?;
            let pk = c.add_str_const(pattern)?;
            c.emit(Inst::abx(RegOp::LoadConst, pr, pk));
            let fr = c.alloc_reg()?;
            let fk = c.add_str_const(flags)?;
            c.emit(Inst::abx(RegOp::LoadConst, fr, fk));
            c.emit(Inst::abc(RegOp::NewRegex, dst, pr, fr));
            c.cur()?.next_reg = saved;
            Ok(dst)
        }
        RExpr::Template(parts) => compile_template(c, parts, hint),
        RExpr::TaggedStrings { cooked, raw } => {
            let dst = dst_or_alloc(c, hint)?;
            let cooked_exprs: Vec<RExpr> = cooked.iter().cloned().map(RExpr::Str).collect();
            let raw_exprs: Vec<RExpr> = raw.iter().cloned().map(RExpr::Str).collect();
            compile_array_items(c, &cooked_exprs, dst)?;
            let saved = c.cur()?.next_reg;
            let raw_r = c.alloc_reg()?;
            compile_array_items(c, &raw_exprs, raw_r)?;
            let site = c.add_prop_site("raw")?;
            c.emit_set_prop(dst, raw_r, site);
            c.cur()?.next_reg = saved;
            Ok(dst)
        }
        RExpr::This => {
            let dst = dst_or_alloc(c, hint)?;
            if c.cur()?.is_arrow {
                let fi = c.stack.len().saturating_sub(1);
                if let Some(acc) = c.resolve_upval_access(fi, crate::constants::vm_sentinels::SENTINEL_THIS) {
                    c.load_upval_access(&acc, dst)?;
                } else {
                    let sym = c.add_sym("globalThis")?;
                    c.emit(Inst::abx(RegOp::LoadGlobal, dst, sym));
                }
            } else if c.stack.len() == 1 {
                let sym = c.add_sym("globalThis")?;
                c.emit(Inst::abx(RegOp::LoadGlobal, dst, sym));
            } else {
                c.emit(Inst::abc(RegOp::Move, dst, 0, 0));
            }
            Ok(dst)
        }
        RExpr::NewTarget => emit_spec(c, hint, 4),
        RExpr::ImportMeta => emit_spec(c, hint, 5),
        RExpr::Spread(inner) => compile_expr(c, inner, hint),
        RExpr::Ident(name) => compile_ident_lookup(c, name, hint, false),
        RExpr::Array(items) => {
            let dst = dst_or_alloc(c, hint)?;
            compile_array_items(c, items, dst)?;
            Ok(dst)
        }
        RExpr::Object(entries) => {
            let dst = dst_or_alloc(c, hint)?;
            c.emit(Inst::abc(RegOp::NewObj, dst, 0, 0));
            for (k, v) in entries {
                let saved = c.cur()?.next_reg;
                let vr = compile_expr(c, v, None)?;
                if k == "__spread__" {
                    c.emit(Inst::abc(RegOp::ObjectSpread, dst, vr, 0));
                } else if k == "\x01__proto_lit__" {
                    c.emit(Inst::abc(RegOp::SetObjLitProto, dst, vr, 0));
                } else {
                    let site = c.add_prop_site(k)?;
                    c.emit_set_prop(dst, vr, site);
                }
                c.cur()?.next_reg = saved;
            }
            Ok(dst)
        }
        RExpr::Func { name, params, body, is_async, is_generator, is_arrow } => {
            let dst = dst_or_alloc(c, hint)?;
            let self_name = if *is_arrow {
                None
            } else {
                name.as_ref().filter(|fname| !params.iter().any(|p| p == *fname))
            };
            if let Some(fname) = self_name {
                let had_env = c.cur()?.env_reg.is_some();
                let env_r = c.ensure_env_reg()?;
                let seq = {
                    let fb = c.cur()?;
                    let s = fb.spill_seq;
                    fb.spill_seq = s.saturating_add(1);
                    s
                };
                let nfe_key = format!("{}{seq}_{fname}", crate::constants::vm_sentinels::PREFIX_NFE);
                let scope_depth = c.cur()?.scope_depth;
                c.push_local(LocalVar {
                    name: fname.clone(),
                    slot: LocalSlot::Env(nfe_key.clone()),
                    is_const: true,
                    captured: false,
                    scope_depth,
                    kind: LocalKind::Lexical,
                })?;
                let res = c.compile_func_body(params, body, *is_async, *is_generator);
                let was_captured = c.pop_local()?.is_some_and(|lv| lv.captured);
                let pid = res?;
                c.set_proto_name(pid, fname);
                if !was_captured && !had_env {
                    c.cur()?.env_reg = None;
                }
                c.emit(Inst::abx(RegOp::MakeClosure, dst, pid as u16));
                if was_captured {
                    let site = c.add_prop_site(&nfe_key)?;
                    c.emit_set_prop(env_r, dst, site);
                }
                return Ok(dst);
            }
            let pid = if *is_arrow {
                c.compile_arrow_body(params, body, *is_async)?
            } else {
                let p = c.compile_func_body(params, body, *is_async, *is_generator)?;
                if let Some(n) = name.as_deref() {
                    c.set_proto_name(p, n);
                }
                p
            };
            c.emit(Inst::abx(RegOp::MakeClosure, dst, pid as u16));
            Ok(dst)
        }
        RExpr::Unary { op, expr } => {
            let dst = dst_or_alloc(c, hint)?;
            match op {
                RUnOp::Void => {
                    let saved = c.cur()?.next_reg;
                    let _ = compile_expr(c, expr, None)?;
                    c.cur()?.next_reg = saved;
                    c.emit(Inst::abc(RegOp::LoadSpec, dst, 0, 0));
                    Ok(dst)
                }
                RUnOp::Delete => compile_delete(c, expr, dst),
                RUnOp::Plus => {
                    let saved = c.cur()?.next_reg;
                    let src = compile_expr(c, expr, None)?;
                    c.emit(Inst::abc(RegOp::Neg, dst, src, 1));
                    c.cur()?.next_reg = saved;
                    Ok(dst)
                }
                RUnOp::Typeof => {
                    let saved = c.cur()?.next_reg;
                    let src = if let RExpr::Ident(name) = expr.as_ref() {
                        compile_ident_lookup(c, name, None, true)?
                    } else {
                        compile_expr(c, expr, None)?
                    };
                    c.emit(Inst::abc(RegOp::Typeof, dst, src, 0));
                    c.cur()?.next_reg = saved;
                    Ok(dst)
                }
                _ => {
                    let saved = c.cur()?.next_reg;
                    let src = compile_expr(c, expr, None)?;
                    let rop = match op {
                        RUnOp::Neg => RegOp::Neg,
                        RUnOp::Not => RegOp::Not,
                        RUnOp::BitNot => RegOp::BitNot,
                        RUnOp::Typeof | RUnOp::Plus | RUnOp::Void | RUnOp::Delete => RegOp::Not,
                    };
                    c.emit(Inst::abc(rop, dst, src, 0));
                    c.cur()?.next_reg = saved;
                    Ok(dst)
                }
            }
        }
        RExpr::Await(inner) => {
            let dst = dst_or_alloc(c, hint)?;
            let saved = c.cur()?.next_reg;
            let src = compile_expr(c, inner, None)?;
            c.emit(Inst::abc(RegOp::Await, dst, src, 0));
            c.cur()?.next_reg = saved;
            Ok(dst)
        }
        RExpr::Yield { expr, delegate } => compile_yield(c, expr.as_deref(), *delegate, hint),
        RExpr::Binary { op, left, right } => compile_binary(c, *op, left, right, hint),
        RExpr::Seq(items) => {
            if items.len() == 1 && has_opt_step(&items[0]) {
                return compile_opt_chain(c, &items[0], hint);
            }
            if items.is_empty() {
                return emit_spec(c, hint, 0);
            }
            let last_idx = items.len().saturating_sub(1);
            for item in items.get(..last_idx).unwrap_or(&[]) {
                let saved = c.cur()?.next_reg;
                let _ = compile_expr(c, item, None)?;
                c.cur()?.next_reg = saved;
            }
            if let Some(last) = items.last() {
                compile_expr(c, last, hint)
            } else {
                emit_spec(c, hint, 0)
            }
        }
        RExpr::Block { stmts, value } => {
            let orig_floor = c.cur()?.reg_floor;
            let saved = c.cur()?.next_reg;
            let block_floor = orig_floor.max(saved);
            let prev_locals = c.cur()?.locals.len();
            c.cur()?.reg_floor = block_floor;
            c.cur()?.scope_depth = c.cur()?.scope_depth.saturating_add(1);
            crate::reg_compiler::compile_block_body(c, stmts, prev_locals)?;
            let dst = dst_or_alloc(c, hint)?;
            compile_expr_into(c, value, dst)?;
            c.cur()?.scope_depth = c.cur()?.scope_depth.saturating_sub(1);
            c.release_scope(prev_locals, block_floor)?;
            let fb = c.cur()?;
            let post_floor = fb.reg_floor;
            fb.reg_floor = if post_floor > block_floor {
                post_floor.max(fb.captured_reg_floor)
            } else {
                orig_floor.max(fb.captured_reg_floor)
            };
            if hint.is_none() {
                let after = dst.saturating_add(1);
                c.cur()?.next_reg = after.max(c.cur()?.reg_floor);
            } else {
                c.cur()?.next_reg = saved.max(c.cur()?.reg_floor);
            }
            Ok(dst)
        }
        RExpr::Ternary { cond, then_e, else_e } => {
            let dst = dst_or_alloc(c, hint)?;
            let saved = c.cur()?.next_reg;
            let cr = compile_expr(c, cond, None)?;
            let j_else = c.emit_jump(RegOp::JumpIfFalse, cr)?;
            c.cur()?.next_reg = saved;
            compile_expr_into(c, then_e, dst)?;
            let j_end = c.emit_jump(RegOp::Jump, 0)?;
            c.patch_jump(j_else)?;
            c.cur()?.next_reg = saved;
            compile_expr_into(c, else_e, dst)?;
            c.patch_jump(j_end)?;
            c.cur()?.next_reg = saved;
            Ok(dst)
        }
        RExpr::Assign { target, value } => compile_assign(c, target, value, None, hint),
        RExpr::Compound { target, op, value } => compile_assign(c, target, value, Some(*op), hint),
        RExpr::Update { target, is_inc, is_prefix } => {
            compile_update(c, target, *is_inc, *is_prefix, hint)
        }
        RExpr::Prop { obj, prop, optional } => {
            let saved = c.cur()?.next_reg;
            let or = compile_expr(c, obj, None)?;
            let dst = hint.unwrap_or(saved);
            let site = c.add_prop_site(prop)?;
            c.emit_get_prop(dst, or, site, *optional);
            c.cur()?.next_reg = if hint.is_some() { saved } else { saved.saturating_add(1) };
            Ok(dst)
        }
        RExpr::Index { obj, idx, optional } => {
            let saved = c.cur()?.next_reg;
            let (or, ir) = if usize::from(saved) >= CALL_SPILL_THRESHOLD {
                let temp_mark = c.cur()?.temp_top;
                let oslot = c.alloc_expr_temp_slot()?;
                let or0 = compile_expr(c, obj, None)?;
                c.store_local_slot(&oslot, or0)?;
                c.cur()?.next_reg = saved;
                let islot = c.alloc_expr_temp_slot()?;
                let ir0 = compile_expr(c, idx, None)?;
                c.store_local_slot(&islot, ir0)?;
                c.cur()?.next_reg = saved;
                let or = c.load_local_slot(&oslot, None)?;
                let ir = c.load_local_slot(&islot, None)?;
                c.cur()?.temp_top = temp_mark;
                (or, ir)
            } else {
                let or = compile_expr(c, obj, None)?;
                let ir = compile_expr(c, idx, None)?;
                (or, ir)
            };
            let dst = hint.unwrap_or(saved);
            let rop = if *optional { RegOp::GetIndexOpt } else { RegOp::GetIndex };
            c.emit(Inst::abc(rop, dst, or, ir));
            c.cur()?.next_reg = if hint.is_some() { saved } else { saved.saturating_add(1) };
            Ok(dst)
        }
        RExpr::Call { callee, args, optional } => compile_call(c, callee, args, *optional, hint),
        RExpr::New { callee, args } => {
            let base = c.cur()?.next_reg;
            if args.len() >= 200 || args.iter().any(|a| matches!(a, RExpr::Spread(_))) {
                let ctor_r = compile_expr(c, callee, None)?;
                let args_r = c.alloc_reg()?;
                compile_array_items(c, args, args_r)?;
                let dst = hint.unwrap_or(base);
                c.emit(Inst::abc(RegOp::NewCallSpread, dst, ctor_r, args_r));
                c.cur()?.next_reg = if hint.is_some() { base } else { base.saturating_add(1) };
                return Ok(dst);
            }
            let Ok(argc) = u8::try_from(args.len()) else {
                return Err(JsTrap::RuntimeError("too many call args".to_string()));
            };
            let ctor_r = compile_call_slots(c, Some(callee), args)?;
            let dst = hint.unwrap_or(ctor_r);
            c.emit(Inst::abc(RegOp::NewCall, dst, ctor_r, argc));
            c.cur()?.next_reg = if hint.is_some() { base } else { base.saturating_add(1) };
            Ok(dst)
        }
        RExpr::SuperCall(args) => {
            let base = c.cur()?.next_reg;
            if args.len() >= 200 || args.iter().any(|a| matches!(a, RExpr::Spread(_))) {
                let args_r = c.alloc_reg()?;
                compile_array_items(c, args, args_r)?;
                let dst = hint.unwrap_or(base);
                c.emit(Inst::abc(RegOp::SuperCallSpread, dst, args_r, 0));
                c.cur()?.next_reg = if hint.is_some() { base } else { base.saturating_add(1) };
                return Ok(dst);
            }
            let Ok(argc) = u8::try_from(args.len()) else {
                return Err(JsTrap::RuntimeError("too many call args".to_string()));
            };
            let base_r = compile_call_slots(c, None, args)?;
            let dst = hint.unwrap_or(base_r);
            c.emit(Inst::abc(RegOp::SuperCall, dst, base_r, argc));
            c.cur()?.next_reg = if hint.is_some() { base } else { base.saturating_add(1) };
            Ok(dst)
        }
        RExpr::SuperMethod { method, args } => {
            let base = c.cur()?.next_reg;
            if args.len() >= 200 || args.iter().any(|a| matches!(a, RExpr::Spread(_))) {
                let args_r = c.alloc_reg()?;
                compile_array_items(c, args, args_r)?;
                let dst = hint.unwrap_or(base);
                let site = c.add_call_site(method, 0, false)?;
                c.emit(Inst::abc(RegOp::SuperMethodSpread, dst, args_r, 0));
                c.emit(Inst(u32::from(site)));
                c.cur()?.next_reg = if hint.is_some() { base } else { base.saturating_add(1) };
                return Ok(dst);
            }
            let Ok(argc) = u8::try_from(args.len()) else {
                return Err(JsTrap::RuntimeError("too many call args".to_string()));
            };
            let base_r = compile_call_slots(c, None, args)?;
            let dst = hint.unwrap_or(base_r);
            let site = c.add_call_site(method, argc, false)?;
            c.emit_super_method(dst, base_r, site);
            c.cur()?.next_reg = if hint.is_some() { base } else { base.saturating_add(1) };
            Ok(dst)
        }
        RExpr::PrivateIn { name, obj } => {
            super::reg_syntax_laws::compile_private_in(c, name, obj, hint)
        }
        RExpr::DynamicImport(spec) => {
            let saved = c.cur()?.next_reg;
            let spec_r = compile_expr(c, spec, None)?;
            let dst = hint.unwrap_or(saved);
            c.emit(Inst::abc(RegOp::DynamicImport, dst, spec_r, 0));
            c.cur()?.next_reg = if hint.is_some() { saved } else { saved.saturating_add(1) };
            Ok(dst)
        }
    }
}

fn compile_yield(
    c: &mut Compiler<'_>,
    expr: Option<&RExpr>,
    delegate: bool,
    hint: Option<u8>,
) -> Result<u8, JsTrap> {
    let dst = dst_or_alloc(c, hint)?;
    let saved = c.cur()?.next_reg;
    if !delegate {
        let src = if let Some(inner) = expr {
            compile_expr(c, inner, None)?
        } else {
            let r = c.alloc_reg()?;
            c.emit(Inst::abc(RegOp::LoadSpec, r, 0, 0));
            r
        };
        c.emit(Inst::abc(RegOp::Yield, dst, src, 0));
        c.cur()?.next_reg = saved;
        return Ok(dst);
    }
    let Some(inner) = expr else {
        c.emit(Inst::abc(RegOp::LoadSpec, dst, 0, 0));
        return Ok(dst);
    };
    let iter_r = c.alloc_reg()?;
    let idx_r = c.alloc_reg()?;
    let loop_saved = c.cur()?.next_reg;
    let src_r = compile_expr(c, inner, None)?;
    c.emit(Inst::abc(RegOp::IterInit, iter_r, src_r, 0));
    c.emit(Inst::asbx(RegOp::LoadInt, idx_r, 0));
    c.cur()?.next_reg = loop_saved;
    let loop_start = c.cur()?.ops.len();
    let cmp_r = c.alloc_reg()?;
    c.emit(Inst::abc(RegOp::IterStep, cmp_r, iter_r, idx_r));
    let j_exit = c.emit_jump(RegOp::JumpIfFalse, cmp_r)?;
    let val_r = c.alloc_reg()?;
    c.emit(Inst::abc(RegOp::IterVal, val_r, 0, 0));
    let y_dst = c.alloc_reg()?;
    c.emit(Inst::abc(RegOp::Yield, y_dst, val_r, 0));
    let one_r = c.alloc_reg()?;
    c.emit(Inst::asbx(RegOp::LoadInt, one_r, 1));
    c.emit(Inst::abc(RegOp::AddInt, idx_r, idx_r, one_r));
    c.cur()?.next_reg = loop_saved;
    let j_back = c.emit_jump(RegOp::Jump, 0)?;
    c.patch_jump_to(j_back, loop_start)?;
    c.patch_jump(j_exit)?;
    c.emit(Inst::abc(RegOp::IterVal, dst, 0, 0));
    c.cur()?.next_reg = saved;
    Ok(dst)
}

fn compile_delete(c: &mut Compiler<'_>, expr: &RExpr, dst: u8) -> Result<u8, JsTrap> {
    let saved = c.cur()?.next_reg;
    match expr {
        RExpr::Seq(items) if items.len() == 1 && has_opt_step(&items[0]) => {
            return compile_opt_delete(c, &items[0], dst);
        }
        RExpr::Prop { obj, prop, .. } => {
            let resolved = c.resolve_prop_name(prop)?;
            let or = compile_expr(c, obj, None)?;
            let kr = c.alloc_reg()?;
            let kk = c.add_str_const(&resolved)?;
            c.emit(Inst::abx(RegOp::LoadConst, kr, kk));
            c.emit(Inst::abc(RegOp::DeleteProp, dst, or, kr));
        }
        RExpr::Index { obj, idx, .. } => {
            let or = compile_expr(c, obj, None)?;
            let ir = compile_expr(c, idx, None)?;
            c.emit(Inst::abc(RegOp::DeleteIndex, dst, or, ir));
        }
        RExpr::Ident(name) => {
            let fi = c.stack.len().saturating_sub(1);
            let is_local = c.resolve_local_slot(fi, name).is_some()
                || c.resolve_upval_access(fi, name).is_some()
                || (name == "arguments" && c.stack.len() > 1);
            c.emit(Inst::abc(RegOp::LoadSpec, dst, if is_local { 2 } else { 3 }, 0));
        }
        _ => {
            let _ = compile_expr(c, expr, None)?;
            c.emit(Inst::abc(RegOp::LoadSpec, dst, 3, 0));
        }
    }
    c.cur()?.next_reg = saved;
    Ok(dst)
}

fn compile_ident_lookup(
    c: &mut Compiler<'_>,
    name: &str,
    hint: Option<u8>,
    allow_missing_global: bool,
) -> Result<u8, JsTrap> {
    let fi = c.stack.len().saturating_sub(1);
    if let Some((slot, _)) = c.resolve_local_slot(fi, name) {
        return c.load_local_slot(&slot, hint);
    }
    let dst = dst_or_alloc(c, hint)?;
    if let Some(acc) = c.resolve_upval_access(fi, name) {
        c.load_upval_access(&acc, dst)?;
        return Ok(dst);
    }
    if name == "undefined" {
        return emit_spec(c, Some(dst), 0);
    }
    if name == "arguments" && c.stack.len() > 1 {
        c.emit(Inst::abc(RegOp::LoadArgs, dst, 0, 0));
        return Ok(dst);
    }
    let sym_i = if allow_missing_global {
        let mut buf = String::with_capacity(
            crate::reg_vm::RegVm::PREFIX_TYPEOF_GLOBAL.len() + name.len(),
        );
        buf.push_str(crate::reg_vm::RegVm::PREFIX_TYPEOF_GLOBAL);
        buf.push_str(name);
        c.add_sym(&buf)?
    } else {
        c.add_sym(name)?
    };
    c.emit(Inst::abx(RegOp::LoadGlobal, dst, sym_i));
    Ok(dst)
}

pub(crate) fn compile_expr_into(
    c: &mut Compiler<'_>,
    expr: &RExpr,
    slot: u8,
) -> Result<(), JsTrap> {
    let temp_base = c.cur()?.next_reg;
    let hint = (slot >= c.cur()?.reg_floor).then_some(slot);
    let r = compile_expr(c, expr, hint)?;
    if r != slot {
        c.emit(Inst::abc(RegOp::Move, slot, r, 0));
    }
    c.cur()?.next_reg = temp_base;
    Ok(())
}

pub(crate) fn dst_or_alloc(c: &mut Compiler<'_>, hint: Option<u8>) -> Result<u8, JsTrap> {
    if let Some(h) = hint { Ok(h) } else { c.alloc_reg() }
}

fn emit_spec(c: &mut Compiler<'_>, hint: Option<u8>, code: u8) -> Result<u8, JsTrap> {
    let dst = dst_or_alloc(c, hint)?;
    c.emit(Inst::abc(RegOp::LoadSpec, dst, code, 0));
    Ok(dst)
}

pub(crate) fn compile_array_items(c: &mut Compiler<'_>, items: &[RExpr], dst: u8) -> Result<(), JsTrap> {
    let has_spread_or_hole = items.iter().any(|it| matches!(it, RExpr::Spread(_) | RExpr::Hole));
    let cur_next = usize::from(c.cur()?.next_reg);
    if !has_spread_or_hole && items.len() <= 8 && cur_next.saturating_add(items.len()) < 216 {
        let base = c.cur()?.next_reg;
        for _ in items {
            let _ = c.alloc_reg()?;
        }
        for (i, item) in items.iter().enumerate() {
            compile_expr_into(c, item, base.saturating_add(i as u8))?;
        }
        c.emit(Inst::abc(RegOp::NewArr, dst, base, items.len() as u8));
        c.cur()?.next_reg = base;
    } else {
        c.emit(Inst::abc(RegOp::NewArr, dst, 0, 0));
        for item in items {
            let saved = c.cur()?.next_reg;
            if matches!(item, RExpr::Hole) {
                c.emit(Inst::abc(RegOp::ArrayHole, dst, 0, 0));
            } else if let RExpr::Spread(inner) = item {
                let er = compile_expr(c, inner, None)?;
                c.emit(Inst::abc(RegOp::ArraySpread, dst, er, 0));
            } else {
                let er = compile_expr(c, item, None)?;
                c.emit(Inst::abc(RegOp::ArrayPush, dst, er, 0));
            }
            c.cur()?.next_reg = saved;
        }
    }
    Ok(())
}

fn compile_template(
    c: &mut Compiler<'_>,
    parts: &[TplAst],
    hint: Option<u8>,
) -> Result<u8, JsTrap> {
    let dst = dst_or_alloc(c, hint)?;
    let k0 = c.add_str_const("")?;
    c.emit(Inst::abx(RegOp::LoadConst, dst, k0));
    for part in parts {
        let saved = c.cur()?.next_reg;
        let pr = match part {
            TplAst::Lit(s) => {
                let r = c.alloc_reg()?;
                let k = c.add_str_const(s)?;
                c.emit(Inst::abx(RegOp::LoadConst, r, k));
                r
            }
            TplAst::Expr(e) => {
                let r = compile_expr(c, e, None)?;
                let sr = c.alloc_reg()?;
                c.emit(Inst::abc(RegOp::ToStr, sr, r, 0));
                sr
            }
        };
        c.emit(Inst::abc(RegOp::Concat, dst, dst, pr));
        c.cur()?.next_reg = saved;
    }
    Ok(dst)
}
