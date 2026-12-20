//! Variable hoisting, lexical predeclaration, and function-body compilation helpers.

use crate::constants::vm_sentinels::{PREFIX_VAR0, PREFIX_VAR1};
use crate::reg_ast::{ExportSpec, Pattern, RStmt, SwitchCase};
use crate::reg_bytecode::{Inst, RegOp};
use crate::reg_compile_ctx::{Compiler, LocalKind, LocalSlot};
use crate::zero_js_ast::JsTrap;
use std::collections::HashMap;

use super::{compile_stmt, emit_export_prop, emit_global_store};

pub(crate) struct HoistedFn<'a> {
    pub(crate) name: &'a str,
    pub(crate) params: &'a [String],
    pub(crate) body: &'a [RStmt],
    pub(crate) is_async: bool,
    pub(crate) is_generator: bool,
    pub(crate) pc: usize,
    pub(crate) dst_reg: u8,
}

pub(crate) fn strip_var_pat(raw: &str) -> (&str, bool, bool) {
    if let Some(name) = raw.strip_prefix(PREFIX_VAR1) {
        (name, true, true)
    } else if let Some(name) = raw.strip_prefix(PREFIX_VAR0) {
        (name, true, false)
    } else {
        (raw, false, true)
    }
}

fn write_slot_inst(
    c: &mut Compiler<'_>,
    slot: &LocalSlot,
    make_inst: impl FnOnce(u8) -> Inst,
) -> Result<(), JsTrap> {
    match slot {
        LocalSlot::Reg(r) => c.emit(make_inst(*r)),
        LocalSlot::Env(_) => {
            let tmp = c.alloc_reg()?;
            c.emit(make_inst(tmp));
            c.store_local_slot(slot, tmp)?;
            c.rewind_scratch();
        }
    }
    Ok(())
}

pub(crate) fn init_local_undef(c: &mut Compiler<'_>, slot: &LocalSlot) -> Result<(), JsTrap> {
    write_slot_inst(c, slot, |r| Inst::abc(RegOp::LoadSpec, r, 0, 0))
}

pub(crate) fn hoist_var_decls(c: &mut Compiler<'_>, root: &[RStmt]) -> Result<(), JsTrap> {
    let mut work: Vec<&[RStmt]> = vec![root];
    while let Some(stmts) = work.pop() {
        for s in stmts {
            match s {
                RStmt::VarDecl { pat: Pattern::Ident(raw), .. } => {
                    let (name, is_var, _) = strip_var_pat(raw);
                    if is_var {
                        let fi = c.stack.len().saturating_sub(1);
                        if c.resolve_local_slot(fi, name).is_none() {
                            c.ensure_env_if_at_limit()?;
                            let slot = c.alloc_local_slot_kind(name, false, LocalKind::Var)?;
                            init_local_undef(c, &slot)?;
                        }
                    }
                }
                RStmt::Block(inner) | RStmt::Seq(inner) => work.push(inner),
                RStmt::If { then_b, else_b, .. } => {
                    work.push(else_b);
                    work.push(then_b);
                }
                RStmt::While { body, .. }
                | RStmt::DoWhile { body, .. }
                | RStmt::ForOf { body, .. }
                | RStmt::ForIn { body, .. } => work.push(body),
                RStmt::For { init, body, .. } => {
                    work.push(body);
                    if let Some(i_stmt) = init {
                        work.push(std::slice::from_ref(i_stmt.as_ref()));
                    }
                }
                RStmt::Switch { cases, .. } => {
                    for cs in cases.iter().rev() {
                        work.push(&cs.body);
                    }
                }
                RStmt::Try { try_b, catch_b, finally_b, .. } => {
                    work.push(finally_b);
                    work.push(catch_b);
                    work.push(try_b);
                }
                RStmt::Labeled { stmt, .. } => work.push(std::slice::from_ref(stmt.as_ref())),
                RStmt::ExportDecl { stmt: Some(inner), .. } => {
                    work.push(std::slice::from_ref(inner.as_ref()));
                }
                RStmt::ImportDecl { .. }
                | RStmt::ExportDecl { .. }
                | RStmt::FuncDecl { .. }
                | RStmt::ClassDecl { .. }
                | RStmt::VarDecl { .. }
                | RStmt::Return(_)
                | RStmt::Throw(_)
                | RStmt::Break(_)
                | RStmt::Continue(_)
                | RStmt::Expr(_) => {}
            }
        }
    }
    Ok(())
}

fn predeclare_one_lexical(
    c: &mut Compiler<'_>,
    name: &str,
    is_const: bool,
    scope_start: usize,
) -> Result<(), JsTrap> {
    let exists = c
        .cur()?
        .locals
        .get(scope_start..)
        .is_some_and(|sl| sl.iter().any(|l| l.name == name));
    if !exists {
        c.ensure_env_if_at_limit()?;
        let slot = c.alloc_local_slot(name, is_const)?;
        init_local_undef(c, &slot)?;
    }
    Ok(())
}

pub(crate) fn for_each_lexical_binding<'a>(
    root: &'a [RStmt],
    mut visit: impl FnMut(&'a str, bool) -> Result<(), JsTrap>,
) -> Result<(), JsTrap> {
    let mut work: Vec<&'a [RStmt]> = vec![root];
    while let Some(stmts) = work.pop() {
        for s in stmts {
            match s {
                RStmt::ClassDecl { name, .. } => visit(name.as_str(), false)?,
                RStmt::VarDecl { pat, is_const, .. } => match pat {
                    Pattern::Ident(raw) => {
                        let (name, is_var, _) = strip_var_pat(raw);
                        if !is_var {
                            visit(name, *is_const)?;
                        }
                    }
                    Pattern::Array(names) => {
                        for name in names {
                            visit(name.as_str(), *is_const)?;
                        }
                    }
                    Pattern::Object(pairs) => {
                        for (_, alias) in pairs {
                            visit(alias.as_str(), *is_const)?;
                        }
                    }
                },
                RStmt::Seq(inner) => work.push(inner),
                RStmt::Labeled { stmt, .. } => work.push(std::slice::from_ref(stmt.as_ref())),
                RStmt::ExportDecl { stmt: Some(inner), .. } => {
                    work.push(std::slice::from_ref(inner.as_ref()));
                }
                _ => {}
            }
        }
    }
    Ok(())
}

pub(crate) fn predeclare_lexical_slots(
    c: &mut Compiler<'_>,
    root: &[RStmt],
    scope_start: usize,
) -> Result<(), JsTrap> {
    for_each_lexical_binding(root, |name, is_const| {
        predeclare_one_lexical(c, name, is_const, scope_start)
    })
}

pub(crate) fn alloc_or_reuse_lexical_slot_kind(
    c: &mut Compiler<'_>,
    name: &str,
    is_const: bool,
    kind: LocalKind,
) -> Result<(LocalSlot, bool), JsTrap> {
    if let Some((existing, _)) = c.resolve_current_scope_slot(name) {
        return Ok((existing, true));
    }
    c.ensure_env_if_at_limit()?;
    Ok((c.alloc_local_slot_kind(name, is_const, kind)?, false))
}

pub(crate) fn alloc_or_reuse_lexical_slot(
    c: &mut Compiler<'_>,
    name: &str,
    is_const: bool,
) -> Result<(LocalSlot, bool), JsTrap> {
    alloc_or_reuse_lexical_slot_kind(c, name, is_const, LocalKind::Lexical)
}

pub(crate) fn finish_destr_scope(
    c: &mut Compiler<'_>,
    top_level: bool,
    locals_before: usize,
    base_floor: u8,
) -> Result<(), JsTrap> {
    let reg_pinned_after = c.cur()?.locals.get(locals_before..).is_some_and(|sl| {
        sl.iter().any(|l| matches!(l.slot, LocalSlot::Reg(_)))
    });
    if top_level || !reg_pinned_after {
        let floor = base_floor.max(c.cur()?.captured_reg_floor);
        c.cur()?.reg_floor = floor;
        c.rewind_scratch();
    }
    Ok(())
}

fn is_hoisted_func_stmt(s: &RStmt) -> bool {
    match s {
        RStmt::FuncDecl { .. } => true,
        RStmt::ExportDecl { stmt: Some(inner), .. } => {
            matches!(inner.as_ref(), RStmt::FuncDecl { .. })
        }
        _ => false,
    }
}

pub(crate) fn compile_body_hoisted(c: &mut Compiler<'_>, body: &[RStmt]) -> Result<(), JsTrap> {
    let _ = compile_body_hoisted_inner(c, body, false)?;
    Ok(())
}

pub(crate) fn compile_body_hoisted_inner(
    c: &mut Compiler<'_>,
    body: &[RStmt],
    return_last: bool,
) -> Result<Option<u8>, JsTrap> {
    let mut hoisted: Vec<HoistedFn<'_>> = Vec::new();
    let mut hoisted_exports: Vec<(LocalSlot, &[ExportSpec])> = Vec::new();
    for s in body {
        let (fn_parts, exp_specs) = match s {
            RStmt::FuncDecl { name, params, body: fbody, is_async, is_generator } => {
                (Some((name, params, fbody, *is_async, *is_generator)), None)
            }
            RStmt::ExportDecl { stmt: Some(inner), specs, .. } => match inner.as_ref() {
                RStmt::FuncDecl { name, params, body: fbody, is_async, is_generator } => {
                    (Some((name, params, fbody, *is_async, *is_generator)), Some(specs.as_slice()))
                }
                _ => (None, None),
            },
            _ => (None, None),
        };
        if let Some((name, params, fbody, is_async, is_generator)) = fn_parts {
            c.ensure_env_if_at_limit()?;
            let slot = c.alloc_local_slot_kind(name, false, LocalKind::Var)?;
            let (pc, dst_reg) = match &slot {
                LocalSlot::Reg(r) => {
                    let pc = c.cur()?.ops.len();
                    c.emit(Inst::abc(RegOp::LoadSpec, *r, 0, 0));
                    (pc, *r)
                }
                LocalSlot::Env(key) => {
                    let tmp = c.alloc_reg()?;
                    let site = c.add_prop_site(key)?;
                    let env_r = c.ensure_env_reg()?;
                    let pc = c.cur()?.ops.len();
                    c.emit(Inst::abc(RegOp::LoadSpec, tmp, 0, 0));
                    c.emit_set_prop(env_r, tmp, site);
                    c.rewind_scratch();
                    (pc, tmp)
                }
            };
            hoisted.push(HoistedFn { name, params, body: fbody, is_async, is_generator, pc, dst_reg });
            if let Some(specs) = exp_specs {
                hoisted_exports.push((slot, specs));
            }
        }
    }
    for (slot, specs) in hoisted_exports {
        let r = c.load_local_slot(&slot, None)?;
        for sp in specs {
            emit_export_prop(c, &sp.exported, r)?;
        }
        c.rewind_scratch();
    }
    hoist_var_decls(c, body)?;
    predeclare_lexical_slots(c, body, 0)?;
    if !c.cur()?.is_strict {
        hoist_annex_b_func_vars(c, body)?;
    }
    let total = body.len();
    let mut last_reg: Option<u8> = None;
    for (idx, s) in body.iter().enumerate() {
        if !is_hoisted_func_stmt(s) {
            let is_last = return_last && idx.saturating_add(1) == total;
            let r = compile_stmt(c, s)?;
            if is_last && matches!(s, RStmt::Expr(_)) {
                last_reg = Some(r);
            } else {
                c.rewind_scratch();
            }
        }
    }
    for h in hoisted {
        let pid = c.compile_func_body(h.params, h.body, h.is_async, h.is_generator)?;
        c.set_proto_name(pid, h.name);
        if let Some(op) = c.cur()?.ops.get_mut(h.pc) {
            *op = Inst::abx(RegOp::MakeClosure, h.dst_reg, pid as u16);
        }
    }
    Ok(last_reg)
}

pub(crate) fn unwrap_block_func(
    stmt: &RStmt,
    is_strict: bool,
) -> Option<(&str, &[String], &[RStmt], bool, bool)> {
    match stmt {
        RStmt::FuncDecl { name, params, body, is_async, is_generator } => {
            Some((name.as_str(), params.as_slice(), body.as_slice(), *is_async, *is_generator))
        }
        RStmt::Labeled { stmt: inner, .. } if !is_strict => {
            unwrap_block_func(inner.as_ref(), is_strict)
        }
        _ => None,
    }
}

pub(crate) fn for_each_block_func_decl<'a>(
    root: &'a [RStmt],
    is_strict: bool,
    visit: &mut impl FnMut(&'a str, &'a [String], &'a [RStmt], bool, bool) -> Result<(), JsTrap>,
) -> Result<(), JsTrap> {
    for s in root {
        if let Some((name, params, body, is_async, is_generator)) =
            unwrap_block_func(s, is_strict)
        {
            visit(name, params, body, is_async, is_generator)?;
        } else if let RStmt::Seq(inner) = s {
            for_each_block_func_decl(inner, is_strict, visit)?;
        }
    }
    Ok(())
}

struct BlockHoistedFn<'a> {
    name: &'a str,
    params: &'a [String],
    body: &'a [RStmt],
    is_async: bool,
    is_generator: bool,
    slot: LocalSlot,
}

fn store_closure_to_slot(
    c: &mut Compiler<'_>,
    slot: &LocalSlot,
    pid: u32,
) -> Result<(), JsTrap> {
    write_slot_inst(c, slot, |r| Inst::abx(RegOp::MakeClosure, r, pid as u16))
}

pub(crate) fn hoist_block_func_slices<'a>(
    c: &mut Compiler<'_>,
    slices: &[&'a [RStmt]],
) -> Result<(), JsTrap> {
    let is_strict = c.cur()?.is_strict;
    let mut fns: Vec<BlockHoistedFn<'a>> = Vec::new();
    for &stmts in slices {
        for_each_block_func_decl(stmts, is_strict, &mut |name, params, body, is_a, is_g| {
            let (slot, _) =
                alloc_or_reuse_lexical_slot_kind(c, name, false, LocalKind::BlockFunc)?;
            fns.push(BlockHoistedFn {
                name,
                params,
                body,
                is_async: is_a,
                is_generator: is_g,
                slot,
            });
            Ok(())
        })?;
    }
    for f in fns {
        let pid = c.compile_func_body(f.params, f.body, f.is_async, f.is_generator)?;
        c.set_proto_name(pid, f.name);
        store_closure_to_slot(c, &f.slot, pid)?;
    }
    Ok(())
}

pub(crate) fn hoist_switch_func_decls(
    c: &mut Compiler<'_>,
    cases: &[SwitchCase],
) -> Result<(), JsTrap> {
    let slices: Vec<&[RStmt]> = cases.iter().map(|cs| cs.body.as_slice()).collect();
    hoist_block_func_slices(c, &slices)
}

enum AnnexBTarget {
    None,
    Local(LocalSlot),
    Global,
}

fn resolve_annex_b_target(c: &Compiler<'_>, name: &str, prev_locals: usize) -> AnnexBTarget {
    let Some(fb) = c.stack.last() else {
        return AnnexBTarget::None;
    };
    if fb.is_strict {
        return AnnexBTarget::None;
    }
    if let Some(outer) = fb.locals.get(..prev_locals) {
        for lv in outer.iter().rev() {
            if lv.name == name {
                match lv.kind {
                    LocalKind::Lexical | LocalKind::Param => return AnnexBTarget::None,
                    LocalKind::Var => return AnnexBTarget::Local(lv.slot.clone()),
                    LocalKind::BlockFunc | LocalKind::Catch => {}
                }
            }
        }
    }
    if c.stack.len() == 1 && !c.top_level_lexicals.contains(name) {
        AnnexBTarget::Global
    } else {
        AnnexBTarget::None
    }
}

pub(crate) fn compile_block_stmt(
    c: &mut Compiler<'_>,
    stmt: &RStmt,
    prev_locals: usize,
) -> Result<(), JsTrap> {
    let is_strict = c.cur()?.is_strict;
    if let Some((name, _, _, _, _)) = unwrap_block_func(stmt, is_strict) {
        match resolve_annex_b_target(c, name, prev_locals) {
            AnnexBTarget::None => {}
            AnnexBTarget::Local(outer_slot) => {
                if let Some((local_slot, _)) = c.resolve_current_scope_slot(name) {
                    let r = c.load_local_slot(&local_slot, None)?;
                    c.store_local_slot(&outer_slot, r)?;
                    c.rewind_scratch();
                }
            }
            AnnexBTarget::Global => {
                if let Some((local_slot, _)) = c.resolve_current_scope_slot(name) {
                    let r = c.load_local_slot(&local_slot, None)?;
                    emit_global_store(c, name, r, false)?;
                    c.rewind_scratch();
                }
            }
        }
        return Ok(());
    }
    if let RStmt::Seq(inner) = stmt {
        for s in inner {
            compile_block_stmt(c, s, prev_locals)?;
        }
        return Ok(());
    }
    let _ = compile_stmt(c, stmt)?;
    c.rewind_scratch();
    Ok(())
}

enum AnnexWork<'a> {
    Scoped { slices: Vec<&'a [RStmt]>, extra: Option<&'a str> },
    Stmt(&'a RStmt),
    PopLex(Vec<&'a str>),
}

fn push_annex_scope<'a>(
    work: &mut Vec<AnnexWork<'a>>,
    shadows: &mut HashMap<&'a str, usize>,
    slices: &[&'a [RStmt]],
    extra: Option<&'a str>,
) {
    let mut lex: Vec<&'a str> = Vec::new();
    if let Some(name) = extra {
        lex.push(name);
    }
    for &sl in slices {
        let _ = for_each_lexical_binding(sl, |n, _| {
            lex.push(n);
            Ok(())
        });
    }
    for &n in &lex {
        *shadows.entry(n).or_insert(0) += 1;
    }
    work.push(AnnexWork::PopLex(lex));
    for &sl in slices.iter().rev() {
        for s in sl.iter().rev() {
            work.push(AnnexWork::Stmt(s));
        }
    }
}

fn push_annex_children<'a>(work: &mut Vec<AnnexWork<'a>>, stmt: &'a RStmt) {
    match stmt {
        RStmt::Block(inner) => {
            work.push(AnnexWork::Scoped { slices: vec![inner.as_slice()], extra: None });
        }
        RStmt::Seq(inner) => {
            for s in inner.iter().rev() {
                work.push(AnnexWork::Stmt(s));
            }
        }
        RStmt::If { then_b, else_b, .. } => {
            if !else_b.is_empty() {
                work.push(AnnexWork::Scoped { slices: vec![else_b.as_slice()], extra: None });
            }
            work.push(AnnexWork::Scoped { slices: vec![then_b.as_slice()], extra: None });
        }
        RStmt::While { body, .. } | RStmt::DoWhile { body, .. } => {
            work.push(AnnexWork::Scoped { slices: vec![body.as_slice()], extra: None });
        }
        RStmt::For { init, body, .. } => {
            let mut slices = Vec::new();
            if let Some(i_stmt) = init {
                slices.push(std::slice::from_ref(i_stmt.as_ref()));
            }
            slices.push(body.as_slice());
            work.push(AnnexWork::Scoped { slices, extra: None });
        }
        RStmt::ForOf { var, body, .. } => {
            work.push(AnnexWork::Scoped {
                slices: vec![body.as_slice()],
                extra: Some(var.as_str()),
            });
        }
        RStmt::ForIn { var, is_decl, body, .. } => {
            work.push(AnnexWork::Scoped {
                slices: vec![body.as_slice()],
                extra: if *is_decl { Some(var.as_str()) } else { None },
            });
        }
        RStmt::Switch { cases, .. } => {
            let slices: Vec<&[RStmt]> = cases.iter().map(|cs| cs.body.as_slice()).collect();
            work.push(AnnexWork::Scoped { slices, extra: None });
        }
        RStmt::Try { try_b, catch_b, finally_b, .. } => {
            if !finally_b.is_empty() {
                work.push(AnnexWork::Scoped { slices: vec![finally_b.as_slice()], extra: None });
            }
            if !catch_b.is_empty() {
                work.push(AnnexWork::Scoped { slices: vec![catch_b.as_slice()], extra: None });
            }
            work.push(AnnexWork::Scoped { slices: vec![try_b.as_slice()], extra: None });
        }
        RStmt::Labeled { stmt: inner, .. } => work.push(AnnexWork::Stmt(inner.as_ref())),
        _ => {}
    }
}

fn hoist_annex_b_func_vars(c: &mut Compiler<'_>, body: &[RStmt]) -> Result<(), JsTrap> {
    let mut shadows: HashMap<&str, usize> = HashMap::new();
    let mut work: Vec<AnnexWork<'_>> = Vec::new();
    for s in body.iter().rev() {
        if !is_hoisted_func_stmt(s) {
            work.push(AnnexWork::Stmt(s));
        }
    }
    while let Some(item) = work.pop() {
        match item {
            AnnexWork::PopLex(lex) => {
                for n in lex {
                    if let Some(cnt) = shadows.get_mut(n) {
                        if *cnt <= 1 {
                            shadows.remove(n);
                        } else {
                            *cnt -= 1;
                        }
                    }
                }
            }
            AnnexWork::Scoped { slices, extra } => {
                push_annex_scope(&mut work, &mut shadows, &slices, extra);
            }
            AnnexWork::Stmt(s) => {
                if let Some((name, _, _, _, _)) = unwrap_block_func(s, false) {
                    if !shadows.contains_key(name) {
                        let fi = c.stack.len().saturating_sub(1);
                        if c.resolve_local_slot(fi, name).is_none() {
                            c.ensure_env_if_at_limit()?;
                            let slot = c.alloc_local_slot_kind(name, false, LocalKind::Var)?;
                            init_local_undef(c, &slot)?;
                        }
                    }
                } else {
                    push_annex_children(&mut work, s);
                }
            }
        }
    }
    Ok(())
}
