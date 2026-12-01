//! W^X non-JIT bytecode IR and statement compiler for ZeroJS.

use crate::zero_js_ast::{is_forbidden_global, BinOp, JsTrap, Program, Stmt, UnOp};
use crate::zero_js_emit::compile_expr;

#[derive(Clone, Debug)]
pub enum Op {
    PushNull,
    PushBool(bool),
    PushNum(f64),
    PushStr(String),
    LoadVar(String),
    DeclVar { name: String, is_const: bool },
    StoreVar(String),
    MakeArray(usize),
    MakeObj(Vec<String>),
    MakeClosure(usize),
    GetProp(String),
    SetProp(String),
    GetIndex,
    SetIndex,
    BinOp(BinOp),
    UnOp(UnOp),
    Dup,
    Pop,
    Jump(usize),
    JumpIfFalse(usize),
    JumpIfTrue(usize),
    Call(usize),
    CallMethod { name: String, argc: usize },
    Return,
    PushScope,
    PopScope,
}

#[derive(Clone, Debug)]
pub struct FuncProto {
    pub params: Vec<String>,
    pub ops: Vec<Op>,
}

#[derive(Clone, Debug)]
pub struct CompiledProgram {
    pub main_ops: Vec<Op>,
    pub funcs: Vec<FuncProto>,
}

pub struct Compiler {
    pub ops: Vec<Op>,
    pub funcs: Vec<FuncProto>,
    pub proto_base: usize,
}

pub fn compile_program(prog: &Program, proto_base: usize) -> Result<CompiledProgram, JsTrap> {
    let mut c = Compiler {
        ops: Vec::new(),
        funcs: Vec::new(),
        proto_base,
    };
    c.compile_stmts(&prog.stmts, true)?;
    Ok(CompiledProgram {
        main_ops: c.ops,
        funcs: c.funcs,
    })
}

impl Compiler {
    pub fn compile_stmts(&mut self, stmts: &[Stmt], keep_last: bool) -> Result<(), JsTrap> {
        let len = stmts.len();
        for (idx, stmt) in stmts.iter().enumerate() {
            let is_last = keep_last && idx.saturating_add(1) == len;
            self.compile_stmt(stmt, is_last)?;
        }
        Ok(())
    }

    pub fn compile_stmt(&mut self, stmt: &Stmt, keep_val: bool) -> Result<(), JsTrap> {
        match stmt {
            Stmt::VarDecl { name, is_const, init } => {
                if is_forbidden_global(name) {
                    return Err(JsTrap::DynamicCodeForbidden);
                }
                compile_expr(self, init)?;
                self.ops.push(Op::DeclVar { name: name.clone(), is_const: *is_const });
                if keep_val {
                    self.ops.push(Op::PushNull);
                }
            }
            Stmt::FuncDecl { name, params, body } => {
                if is_forbidden_global(name) {
                    return Err(JsTrap::DynamicCodeForbidden);
                }
                let fid = self.compile_func(params, body)?;
                self.ops.push(Op::MakeClosure(fid));
                self.ops.push(Op::DeclVar { name: name.clone(), is_const: false });
                if keep_val {
                    self.ops.push(Op::PushNull);
                }
            }
            Stmt::Return(expr) => {
                match expr {
                    Some(e) => compile_expr(self, e)?,
                    None => self.ops.push(Op::PushNull),
                }
                self.ops.push(Op::Return);
            }
            Stmt::If { cond, then_branch, else_branch } => {
                compile_expr(self, cond)?;
                let jmp_else = self.emit_placeholder(Op::JumpIfFalse(0));
                self.ops.push(Op::PushScope);
                self.compile_stmts(then_branch, false)?;
                self.ops.push(Op::PopScope);
                let jmp_end = self.emit_placeholder(Op::Jump(0));
                self.patch_jump(jmp_else, self.ops.len());
                if !else_branch.is_empty() {
                    self.ops.push(Op::PushScope);
                    self.compile_stmts(else_branch, false)?;
                    self.ops.push(Op::PopScope);
                }
                self.patch_jump(jmp_end, self.ops.len());
                if keep_val {
                    self.ops.push(Op::PushNull);
                }
            }
            Stmt::While { cond, body } => {
                let loop_start = self.ops.len();
                compile_expr(self, cond)?;
                let jmp_end = self.emit_placeholder(Op::JumpIfFalse(0));
                self.ops.push(Op::PushScope);
                self.compile_stmts(body, false)?;
                self.ops.push(Op::PopScope);
                self.ops.push(Op::Jump(loop_start));
                self.patch_jump(jmp_end, self.ops.len());
                if keep_val {
                    self.ops.push(Op::PushNull);
                }
            }
            Stmt::For { init, cond, step, body } => {
                self.ops.push(Op::PushScope);
                if let Some(init_stmt) = init {
                    self.compile_stmt(init_stmt, false)?;
                }
                let loop_start = self.ops.len();
                let jmp_end = if let Some(c) = cond {
                    compile_expr(self, c)?;
                    Some(self.emit_placeholder(Op::JumpIfFalse(0)))
                } else {
                    None
                };
                self.ops.push(Op::PushScope);
                self.compile_stmts(body, false)?;
                self.ops.push(Op::PopScope);
                if let Some(s) = step {
                    compile_expr(self, s)?;
                    self.ops.push(Op::Pop);
                }
                self.ops.push(Op::Jump(loop_start));
                if let Some(je) = jmp_end {
                    self.patch_jump(je, self.ops.len());
                }
                self.ops.push(Op::PopScope);
                if keep_val {
                    self.ops.push(Op::PushNull);
                }
            }
            Stmt::Block(inner) => {
                self.ops.push(Op::PushScope);
                self.compile_stmts(inner, false)?;
                self.ops.push(Op::PopScope);
                if keep_val {
                    self.ops.push(Op::PushNull);
                }
            }
            Stmt::Expr(expr) => {
                compile_expr(self, expr)?;
                if !keep_val {
                    self.ops.push(Op::Pop);
                }
            }
        }
        Ok(())
    }

    pub fn compile_func(&mut self, params: &[String], body: &[Stmt]) -> Result<usize, JsTrap> {
        let saved_ops = core::mem::take(&mut self.ops);
        self.compile_stmts(body, false)?;
        self.ops.push(Op::PushNull);
        self.ops.push(Op::Return);
        let fn_ops = core::mem::replace(&mut self.ops, saved_ops);
        let global_id = self.proto_base.saturating_add(self.funcs.len());
        self.funcs.push(FuncProto { params: params.to_vec(), ops: fn_ops });
        Ok(global_id)
    }

    pub fn emit_placeholder(&mut self, op: Op) -> usize {
        let idx = self.ops.len();
        self.ops.push(op);
        idx
    }

    pub fn patch_jump(&mut self, idx: usize, target: usize) {
        if let Some(Op::Jump(dst) | Op::JumpIfFalse(dst) | Op::JumpIfTrue(dst)) = self.ops.get_mut(idx) {
            *dst = target;
        }
    }
}
