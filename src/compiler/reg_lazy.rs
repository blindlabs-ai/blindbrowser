//! Deterministic lazy function-body compilation with eager lexical upvalue
//! and static security-check pre-scanning.

use crate::nanbox::SymId;
use crate::reg_ast::{Pattern, RExpr, RStmt, RTarget, SwitchCase, TplAst};
use crate::reg_bytecode::{Inst, RegOp, RegProto, RegProtoCode, UpvalDesc};
use crate::reg_compile_ctx::{Compiler, LocalKind, UpvalAccess};
use crate::reg_compiler::{
    compile_body_hoisted, for_each_block_func_decl, for_each_lexical_binding, strip_var_pat,
};
use crate::reg_vm::RegVm;
use crate::zero_js_ast::JsTrap;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// Deferred AST body and captured lexical metadata for an uncompiled function.
#[derive(Clone, Debug)]
pub(crate) struct LazyFnBody {
    pub(crate) params: Vec<String>,
    pub(crate) body: Vec<RStmt>,
    pub(crate) is_async: bool,
    pub(crate) is_generator: bool,
    pub(crate) is_arrow: bool,
    pub(crate) is_strict: bool,
    pub(crate) owner_class: Option<u32>,
    pub(crate) enclosing_class: Option<u32>,
    pub(crate) upvals: Vec<UpvalDesc>,
    pub(crate) captured_upvals: HashMap<String, UpvalAccess>,
}

enum Work<'a> {
    FnBody { params: &'a [String], body: &'a [RStmt], is_arrow: bool, self_name: Option<&'a str> },
    Block(&'a [RStmt]),
    Seq(&'a [RStmt]),
    SwitchCases(&'a [SwitchCase]),
    Catch { var: Option<&'a str>, body: &'a [RStmt] },
    FieldInit(&'a RExpr),
    Stmt(&'a RStmt),
    Expr(&'a RExpr),
    Target(&'a RTarget),
    BindName(&'a str),
    TargetName(&'a str),
    PopScope(usize),
    PopFn(usize),
}

struct Prescan<'a> {
    track_upvals: bool,
    names: Vec<&'a str>,
    name_counts: HashMap<&'a str, u32>,
    fn_is_arrow: Vec<bool>,
    free_names: Vec<&'a str>,
    seen_free: HashSet<&'a str>,
    work: Vec<Work<'a>>,
}

impl<'a> Prescan<'a> {
    fn new(track_upvals: bool) -> Self {
        Self {
            track_upvals, names: Vec::new(), name_counts: HashMap::new(),
            fn_is_arrow: Vec::new(), free_names: Vec::new(),
            seen_free: HashSet::new(), work: Vec::new(),
        }
    }

    fn push_name(&mut self, name: &'a str) {
        if !self.track_upvals { return; }
        self.names.push(name);
        if !self.name_counts.is_empty() {
            *self.name_counts.entry(name).or_insert(0) += 1;
        } else if self.names.len() >= 16 {
            for &n in &self.names { *self.name_counts.entry(n).or_insert(0) += 1; }
        }
    }

    fn pop_to(&mut self, mark: usize) {
        if !self.track_upvals { return; }
        while self.names.len() > mark {
            if let Some(n) = self.names.pop() {
                if let Some(cnt) = self.name_counts.get_mut(n) {
                    if *cnt <= 1 { self.name_counts.remove(n); } else { *cnt -= 1; }
                }
            }
        }
    }

    fn is_bound(&self, name: &str) -> bool {
        if !self.track_upvals { return true; }
        if !self.name_counts.is_empty() {
            self.name_counts.contains_key(name)
        } else {
            self.names.iter().any(|&n| n == name)
        }
    }

    fn record_free(&mut self, name: &'a str) {
        if self.track_upvals && self.seen_free.insert(name) { self.free_names.push(name); }
    }

    fn collect_lexical_hoists(&mut self, root: &'a [RStmt]) {
        if !self.track_upvals { return; }
        let _ = for_each_lexical_binding(root, |name, _| {
            self.push_name(name);
            Ok(())
        });
    }

    fn collect_block_func_hoists(&mut self, root: &'a [RStmt]) {
        if !self.track_upvals { return; }
        let _ = for_each_block_func_decl(root, false, &mut |name, _, _, _, _| {
            self.push_name(name);
            Ok(())
        });
    }

    fn collect_var_hoists(&mut self, root: &'a [RStmt]) {
        if !self.track_upvals { return; }
        let mut stack: Vec<&'a [RStmt]> = vec![root];
        while let Some(stmts) = stack.pop() {
            for s in stmts {
                match s {
                    RStmt::VarDecl { pat: Pattern::Ident(raw), .. } => {
                        let (name, is_var, _) = strip_var_pat(raw);
                        if is_var { self.push_name(name); }
                    }
                    RStmt::Block(inner) | RStmt::Seq(inner) => stack.push(inner),
                    RStmt::Labeled { stmt, .. } => stack.push(std::slice::from_ref(stmt.as_ref())),
                    RStmt::ExportDecl { stmt: Some(inner), .. } => {
                        stack.push(std::slice::from_ref(inner.as_ref()));
                    }
                    RStmt::If { then_b, else_b, .. } => {
                        stack.push(else_b);
                        stack.push(then_b);
                    }
                    RStmt::While { body, .. } | RStmt::DoWhile { body, .. }
                    | RStmt::ForOf { body, .. } | RStmt::ForIn { body, .. } => {
                        stack.push(body);
                    }
                    RStmt::For { init, body, .. } => {
                        stack.push(body);
                        if let Some(is) = init { stack.push(std::slice::from_ref(is.as_ref())); }
                    }
                    RStmt::Switch { cases, .. } => {
                        for cs in cases.iter().rev() { stack.push(&cs.body); }
                    }
                    RStmt::Try { try_b, catch_b, finally_b, .. } => {
                        stack.push(finally_b); stack.push(catch_b); stack.push(try_b);
                    }
                    _ => {}
                }
            }
        }
    }

    fn push_block(&mut self, stmts: &'a [RStmt], scoped: bool) {
        if scoped { self.work.push(Work::PopScope(self.names.len())); }
        self.collect_lexical_hoists(stmts);
        self.collect_block_func_hoists(stmts);
        for s in stmts.iter().rev() { self.work.push(Work::Stmt(s)); }
    }

    fn push_exprs_rev(&mut self, xs: &'a [RExpr]) {
        for x in xs.iter().rev() { self.work.push(Work::Expr(x)); }
    }

    fn step_target(&mut self, t: &'a RTarget) -> Result<(), JsTrap> {
        match t {
            RTarget::Var(name) => {
                if !self.is_bound(name) { self.record_free(name.as_str()); }
            }
            RTarget::Prop { obj, .. } => self.work.push(Work::Expr(obj)),
            RTarget::Index { obj, idx } => {
                self.work.push(Work::Expr(idx));
                self.work.push(Work::Expr(obj));
            }
            RTarget::SuperProp { .. } => {}
        }
        Ok(())
    }

    fn step_expr(&mut self, expr: &'a RExpr) -> Result<(), JsTrap> {
        match expr {
            RExpr::Undefined | RExpr::Hole | RExpr::Null | RExpr::Bool(_) | RExpr::Num(_)
            | RExpr::BigInt(_) | RExpr::Str(_) | RExpr::Regex { .. }
            | RExpr::TaggedStrings { .. } | RExpr::NewTarget | RExpr::ImportMeta => {}
            RExpr::This => if self.fn_is_arrow.iter().all(|&a| a) { self.record_free(crate::constants::vm_sentinels::SENTINEL_THIS); },
            RExpr::Ident(name) => {
                if !self.is_bound(name) { self.record_free(name.as_str()); }
            }
            RExpr::Spread(e) | RExpr::Await(e) | RExpr::Unary { expr: e, .. }
            | RExpr::Prop { obj: e, .. } | RExpr::PrivateIn { obj: e, .. }
            | RExpr::DynamicImport(e) => self.work.push(Work::Expr(e)),
            RExpr::Yield { expr: Some(e), .. } => self.work.push(Work::Expr(e)),
            RExpr::Yield { expr: None, .. } => {}
            RExpr::Index { obj, idx, .. } | RExpr::Binary { left: obj, right: idx, .. } => {
                self.work.push(Work::Expr(idx)); self.work.push(Work::Expr(obj));
            }
            RExpr::Template(parts) => for p in parts.iter().rev() {
                if let TplAst::Expr(e) = p { self.work.push(Work::Expr(e)); }
            },
            RExpr::Array(xs) | RExpr::Seq(xs) | RExpr::SuperCall(xs)
            | RExpr::SuperMethod { args: xs, .. } => self.push_exprs_rev(xs),
            RExpr::Block { stmts, value } => {
                self.work.push(Work::PopScope(self.names.len()));
                self.work.push(Work::Expr(value));
                self.push_block(stmts, false);
            }
            RExpr::Object(entries) => for (_, v) in entries.iter().rev() { self.work.push(Work::Expr(v)); },
            RExpr::Ternary { cond, then_e, else_e } => {
                self.work.push(Work::Expr(else_e)); self.work.push(Work::Expr(then_e));
                self.work.push(Work::Expr(cond));
            }
            RExpr::Assign { target, value } | RExpr::Compound { target, value, .. } => {
                self.work.push(Work::Expr(value)); self.work.push(Work::Target(target));
            }
            RExpr::Update { target, .. } => self.work.push(Work::Target(target)),
            RExpr::Call { callee, args, .. } => {
                self.push_exprs_rev(args); self.work.push(Work::Expr(callee));
            }
            RExpr::New { callee, args } => { self.push_exprs_rev(args); self.work.push(Work::Expr(callee)); }
            RExpr::Func { name, params, body, is_arrow, .. } => self.work.push(Work::FnBody {
                params, body, is_arrow: *is_arrow, self_name: name.as_deref(),
            }),
        }
        Ok(())
    }

    fn step_stmt(&mut self, stmt: &'a RStmt) {
        match stmt {
            RStmt::VarDecl { pat, init, .. } => match pat {
                Pattern::Ident(raw) => {
                    let (name, is_var, _) = strip_var_pat(raw);
                    if !is_var { self.push_name(name); }
                    self.work.push(Work::Expr(init));
                }
                Pattern::Array(names) => {
                    for n in names.iter().rev() { self.work.push(Work::BindName(n.as_str())); }
                    self.work.push(Work::Expr(init));
                }
                Pattern::Object(pairs) => {
                    for (_, alias) in pairs.iter().rev() { self.work.push(Work::BindName(alias.as_str())); }
                    self.work.push(Work::Expr(init));
                }
            },
            RStmt::FuncDecl { name, params, body, .. } => {
                self.push_name(name.as_str());
                self.work.push(Work::FnBody { params, body, is_arrow: false, self_name: None });
            }
            RStmt::ClassDecl { name, parent, fields, methods } => {
                if let Some(p) = parent { self.work.push(Work::Expr(p)); }
                self.push_name(name.as_str());
                for m in methods.iter().rev() {
                    self.work.push(Work::FnBody { params: &m.params, body: &m.body, is_arrow: false, self_name: None });
                    if let Some(ref ke) = m.computed_key { self.work.push(Work::Expr(ke)); }
                }
                for f in fields.iter().rev() {
                    if let Some(ref block) = f.block {
                        self.work.push(Work::FnBody { params: &[], body: block, is_arrow: false, self_name: None });
                    }
                    if let Some(ref init) = f.init { self.work.push(Work::FieldInit(init)); }
                }
            }
            RStmt::Return(Some(e)) | RStmt::Throw(e) | RStmt::Expr(e) => self.work.push(Work::Expr(e)),
            RStmt::Return(None) | RStmt::Break(_) | RStmt::Continue(_) => {}
            RStmt::If { cond, then_b, else_b } => {
                self.work.push(Work::Block(else_b)); self.work.push(Work::Block(then_b));
                self.work.push(Work::Expr(cond));
            }
            RStmt::While { cond, body } => { self.work.push(Work::Block(body)); self.work.push(Work::Expr(cond)); }
            RStmt::DoWhile { body, cond } => { self.work.push(Work::Expr(cond)); self.work.push(Work::Block(body)); }
            RStmt::For { init, cond, step, body } => {
                self.work.push(Work::PopScope(self.names.len()));
                self.work.push(Work::Block(body));
                if let Some(se) = step { self.work.push(Work::Expr(se)); }
                if let Some(ce) = cond { self.work.push(Work::Expr(ce)); }
                if let Some(is) = init {
                    self.collect_lexical_hoists(std::slice::from_ref(is.as_ref()));
                    self.work.push(Work::Stmt(is.as_ref()));
                }
            }
            RStmt::ForOf { var, iter, body } => {
                self.work.push(Work::PopScope(self.names.len()));
                self.work.push(Work::Block(body));
                self.work.push(Work::BindName(var.as_str()));
                self.work.push(Work::Expr(iter));
            }
            RStmt::ForIn { var, is_decl, obj, body, .. } => {
                self.work.push(Work::PopScope(self.names.len()));
                self.work.push(Work::Block(body));
                self.work.push(if *is_decl { Work::BindName(var.as_str()) } else { Work::TargetName(var.as_str()) });
                self.work.push(Work::Expr(obj));
            }
            RStmt::Switch { disc, cases } => {
                self.work.push(Work::SwitchCases(cases));
                self.work.push(Work::Expr(disc));
            }
            RStmt::Try { try_b, has_catch: _, catch_var, catch_b, finally_b } => {
                self.work.push(Work::Block(finally_b));
                self.work.push(Work::Catch { var: catch_var.as_deref(), body: catch_b });
                self.work.push(Work::Block(try_b));
            }
            RStmt::Labeled { stmt, .. } => self.work.push(Work::Stmt(stmt.as_ref())),
            RStmt::Block(stmts) => self.work.push(Work::Block(stmts)),
            RStmt::Seq(stmts) => self.work.push(Work::Seq(stmts)),
            RStmt::ExportDecl { stmt, default_expr, .. } => {
                if let Some(inner) = stmt { self.work.push(Work::Stmt(inner.as_ref())); }
                if let Some(expr) = default_expr { self.work.push(Work::Expr(expr)); }
            }
            RStmt::ImportDecl { .. } => {}
        }
    }

    fn run(mut self, params: &'a [String], body: &'a [RStmt], is_arrow: bool) -> Result<Vec<&'a str>, JsTrap> {
        self.work.push(Work::FnBody { params, body, is_arrow, self_name: None });
        while let Some(item) = self.work.pop() {
            match item {
                Work::FnBody { params, body, is_arrow, self_name } => {
                    let mark = self.names.len();
                    self.fn_is_arrow.push(is_arrow);
                    if let Some(sn) = self_name { self.push_name(sn); }
                    for p in params { self.push_name(p.as_str()); }
                    for s in body {
                        if let RStmt::FuncDecl { name, .. } = s { self.push_name(name.as_str()); }
                    }
                    self.collect_var_hoists(body);
                    self.collect_lexical_hoists(body);
                    self.work.push(Work::PopFn(mark));
                    for s in body.iter().rev() {
                        if let RStmt::FuncDecl { params: fp, body: fb, .. } = s {
                            self.work.push(Work::FnBody { params: fp, body: fb, is_arrow: false, self_name: None });
                        }
                    }
                    for s in body.iter().rev() {
                        if !matches!(s, RStmt::FuncDecl { .. }) { self.work.push(Work::Stmt(s)); }
                    }
                }
                Work::Block(stmts) => self.push_block(stmts, true),
                Work::Seq(stmts) => {
                    for s in stmts.iter().rev() { self.work.push(Work::Stmt(s)); }
                }
                Work::SwitchCases(cases) => {
                    self.work.push(Work::PopScope(self.names.len()));
                    for cs in cases {
                        self.collect_lexical_hoists(&cs.body);
                        self.collect_block_func_hoists(&cs.body);
                    }
                    for cs in cases.iter().rev() {
                        for s in cs.body.iter().rev() { self.work.push(Work::Stmt(s)); }
                        if let Some(ref t) = cs.test { self.work.push(Work::Expr(t)); }
                    }
                }
                Work::Catch { var, body } => {
                    self.work.push(Work::PopScope(self.names.len()));
                    if let Some(v) = var { self.push_name(v); }
                    self.push_block(body, false);
                }
                Work::FieldInit(init) => {
                    self.fn_is_arrow.push(false);
                    self.work.push(Work::PopFn(self.names.len()));
                    self.work.push(Work::Expr(init));
                }
                Work::Stmt(s) => self.step_stmt(s),
                Work::Expr(e) => self.step_expr(e)?,
                Work::Target(t) => self.step_target(t)?,
                Work::BindName(n) => self.push_name(n),
                Work::TargetName(n) => if !self.is_bound(n) { self.record_free(n); },
                Work::PopScope(mark) => self.pop_to(mark),
                Work::PopFn(mark) => { let _ = self.fn_is_arrow.pop(); self.pop_to(mark); }
            }
        }
        Ok(self.free_names)
    }
}

pub(crate) fn defer_func_body(
    c: &mut Compiler<'_>, params: &[String], body: &[RStmt],
    is_async: bool, is_generator: bool, owner_class: Option<u32>, is_arrow: bool, is_strict: bool,
) -> Result<u32, JsTrap> {
    let enclosing_class = c.enclosing_class();
    let track_upvals = c.stack.iter().any(|fb| !fb.locals.is_empty() || !fb.pre_upvals.is_empty());
    let free_names = Prescan::new(track_upvals).run(params, body, is_arrow)?;
    c.push_func(params.len() as u8, is_async, !is_arrow);
    let fi = c.stack.len().saturating_sub(1);
    if let Some(fb) = c.stack.get_mut(fi) {
        fb.is_generator = is_generator;
        fb.is_arrow = is_arrow;
        fb.is_strict = is_strict;
        fb.owner_class = owner_class;
    }
    let mut captured_upvals = HashMap::new();
    for name in free_names {
        if let Some(acc) = c.resolve_upval_access(fi, name) {
            captured_upvals.insert(name.to_string(), acc);
        }
    }
    let fb = c.stack.pop().ok_or_else(|| JsTrap::RuntimeError("compiler stack".to_string()))?;
    let orig_pid = c.proto_base.saturating_add(c.protos.len() as u32);
    let mut proto_code = RegProtoCode::empty(fb.param_count, is_async, is_strict, owner_class);
    proto_code.is_generator = is_generator;
    proto_code.is_arrow = is_arrow;
    proto_code.syms = vec![SymId(orig_pid)];
    proto_code.upvals = fb.upvals.clone();
    let code = Arc::new(proto_code);
    c.protos.push(RegProto { code, prop_sites: Vec::new() });
    c.lazy_fns.push((orig_pid, Arc::new(LazyFnBody {
        params: params.to_vec(), body: body.to_vec(), is_async, is_generator, is_arrow, is_strict,
        owner_class, enclosing_class, upvals: fb.upvals, captured_upvals,
    })));
    Ok(orig_pid)
}

pub(crate) fn ensure_proto_compiled(vm: &mut RegVm, proto_id: u32) -> Result<(), JsTrap> {
    let (orig_pid, saved_fn_name) = {
        let p = vm.protos.get(proto_id as usize).ok_or_else(|| JsTrap::RuntimeError("bad proto".to_string()))?;
        if !p.code.ops.is_empty() { return Ok(()); }
        let id = p.code.syms.first().map(|s| s.0).ok_or_else(|| JsTrap::RuntimeError("missing lazy proto id".to_string()))?;
        (id, p.code.fn_name)
    };
    let lazy = vm.lazy_fns.get(&orig_pid).cloned()
        .ok_or_else(|| JsTrap::RuntimeError(format!("missing lazy body {orig_pid}")))?;
    let pbase = vm.protos.len() as u32;
    let cbase = vm.classes.len() as u32;
    let mut c = Compiler {
        syms: &mut vm.syms, strings: &mut vm.strings, bigints: &mut vm.bigints,
        proto_base: pbase, class_base: cbase, protos: Vec::new(), classes: Vec::new(),
        lazy_fns: Vec::new(), defer_inner: true, stack: Vec::new(),
        top_level_lexicals: HashSet::new(),
        str_const_map: HashMap::new(), bigint_const_map: HashMap::new(),
    };
    c.push_func(0, false, false);
    c.cur()?.owner_class = lazy.enclosing_class;
    c.cur()?.is_strict = lazy.is_strict;
    c.push_func(lazy.params.len() as u8, lazy.is_async, !lazy.is_arrow);
    {
        let fb = c.cur()?;
        fb.is_generator = lazy.is_generator;
        fb.is_arrow = lazy.is_arrow;
        fb.is_strict = lazy.is_strict;
        fb.owner_class = lazy.owner_class;
        fb.fn_name = saved_fn_name;
        fb.upvals = lazy.upvals.clone();
        fb.pre_upvals = lazy.captured_upvals.clone();
        if lazy.is_arrow { fb.reg_floor = 1; fb.next_reg = 1; }
    }
    for p in &lazy.params { let _ = c.alloc_local_slot_kind(p, false, LocalKind::Param)?; }
    compile_body_hoisted(&mut c, &lazy.body)?;
    let undef = c.alloc_reg()?;
    c.emit(Inst::abc(RegOp::LoadSpec, undef, 0, 0));
    c.emit(Inst::abc(RegOp::Return, undef, 0, 0));
    let _ = c.pop_func()?;
    let _ = c.stack.pop();
    let compiled_proto = c.protos.pop().ok_or_else(|| JsTrap::RuntimeError("missing compiled proto".to_string()))?;
    vm.protos.extend(c.protos);
    vm.classes.extend(c.classes);
    for (pid, body) in c.lazy_fns { vm.lazy_fns.insert(pid, body); }
    vm.register_class_accessor_syms_from(cbase as usize);
    let slot = vm.protos.get_mut(proto_id as usize).ok_or_else(|| JsTrap::RuntimeError("bad proto".to_string()))?;
    *slot = compiled_proto;
    Ok(())
}
