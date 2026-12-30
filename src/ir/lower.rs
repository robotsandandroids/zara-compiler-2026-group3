use crate::frontend::parser::ast::{
    CompoundAssignOp, DeclKind, ExprKind, ExprNode, FunctionDecl, Program, StmtKind, StmtNode,
    Type, UnaryOp, UpdateOp,
};

use super::tac::{
    Instruction, LabelId, Operand, Place, TacBinOp, TacClass, TacFunction, TacLocal, TacParam,
    TacProgram, TacUnaryOp, TempId,
};

/// Lowers a Zara AST [`Program`] into Three-Address Code IR.
///
/// For best results with shadowed variables, pass an alpha-renamed AST from
/// `Analyzer::try_alpha_rename`.
pub fn lower(program: &Program) -> TacProgram {
    let mut tac = TacProgram::default();

    for decl in program {
        match &decl.kind {
            DeclKind::Class(class_decl) => {
                tac.classes.push(TacClass {
                    name: class_decl.name.clone(),
                    extends: class_decl.extends.clone(),
                    fields: class_decl
                        .fields
                        .iter()
                        .map(|f| (f.ty.clone(), f.name.clone()))
                        .collect(),
                });
            }
            DeclKind::Function(func_decl) => {
                if let Some(func) = lower_function(&func_decl.name, None, func_decl) {
                    tac.functions.push(func);
                }
            }
            DeclKind::Impl(impl_decl) => {
                for method in &impl_decl.methods {
                    let mangled = format!("{}::{}", impl_decl.target, method.kind.name);
                    if let Some(func) =
                        lower_function(&mangled, Some(&impl_decl.target), &method.kind)
                    {
                        tac.functions.push(func);
                    }
                }
            }
            DeclKind::Archetype(_) | DeclKind::TypeAlias { .. } => {}
        }
    }

    tac
}

fn lower_function(
    name: &str,
    self_class: Option<&str>,
    decl: &FunctionDecl,
) -> Option<TacFunction> {
    let body = decl.body.as_ref()?;

    let mut params = Vec::new();
    if let Some(class_name) = self_class {
        params.push(TacParam {
            ty: Type::Pointer(Box::new(Type::Named(class_name.to_string()))),
            name: "self".to_string(),
        });
    }
    for p in &decl.params {
        params.push(TacParam {
            ty: p.ty.clone(),
            name: p.name.clone(),
        });
    }

    let mut lowerer = FunctionLowerer::new();
    lowerer.lower_stmt(body);

    if decl.return_type == Type::Void
        && !matches!(lowerer.instructions.last(), Some(Instruction::Return(_)))
    {
        lowerer.emit(Instruction::Return(None));
    }

    Some(TacFunction {
        name: name.to_string(),
        params,
        return_type: decl.return_type.clone(),
        locals: lowerer.locals,
        instructions: lowerer.instructions,
    })
}

#[derive(Debug, Clone, Copy)]
struct LoopLabels {
    break_label: LabelId,
    continue_label: LabelId,
}

enum LValue {
    Var(String),
    Deref(Operand),
    Index { array: Operand, index: Operand },
    Field { object: Operand, field: String },
}

struct FunctionLowerer {
    next_temp: u32,
    next_label: u32,
    locals: Vec<TacLocal>,
    instructions: Vec<Instruction>,
    loop_stack: Vec<LoopLabels>,
}

impl FunctionLowerer {
    fn new() -> Self {
        Self {
            next_temp: 0,
            next_label: 0,
            locals: Vec::new(),
            instructions: Vec::new(),
            loop_stack: Vec::new(),
        }
    }

    fn new_temp(&mut self) -> Place {
        let id = TempId(self.next_temp);
        self.next_temp += 1;
        Place::Temp(id)
    }

    fn new_label(&mut self) -> LabelId {
        let id = LabelId(self.next_label);
        self.next_label += 1;
        id
    }

    fn emit(&mut self, instr: Instruction) {
        self.instructions.push(instr);
    }

    fn lower_stmt(&mut self, stmt: &StmtNode) {
        match &stmt.kind {
            StmtKind::Empty | StmtKind::TypeAlias { .. } => {}
            StmtKind::Break => {
                if let Some(loop_labels) = self.loop_stack.last().copied() {
                    self.emit(Instruction::Jump {
                        target: loop_labels.break_label,
                    });
                }
            }
            StmtKind::Continue => {
                if let Some(loop_labels) = self.loop_stack.last().copied() {
                    self.emit(Instruction::Jump {
                        target: loop_labels.continue_label,
                    });
                }
            }
            StmtKind::Return(expr) => {
                let val = expr.as_ref().map(|e| self.lower_expr(e));
                self.emit(Instruction::Return(val));
            }
            StmtKind::VarDecl { ty, name, init } => {
                self.lower_var_decl(ty, name, init.as_ref());
            }
            StmtKind::VarDecls { ty, decls } => {
                for decl in decls {
                    self.lower_var_decl(ty, &decl.name, decl.init.as_ref());
                }
            }
            StmtKind::Expr(expr) => {
                self.lower_expr_discard(expr);
            }
            StmtKind::Block(stmts) => {
                for s in stmts {
                    self.lower_stmt(s);
                }
            }
            StmtKind::If {
                condition,
                then_branch,
                else_branch,
            } => {
                let cond = self.lower_expr(condition);
                let false_label = self.new_label();
                self.emit(Instruction::IfFalse {
                    cond,
                    target: false_label,
                });
                self.lower_stmt(then_branch);

                if let Some(else_stmt) = else_branch {
                    let end_label = self.new_label();
                    self.emit(Instruction::Jump { target: end_label });
                    self.emit(Instruction::Label(false_label));
                    self.lower_stmt(else_stmt);
                    self.emit(Instruction::Label(end_label));
                } else {
                    self.emit(Instruction::Label(false_label));
                }
            }
            StmtKind::While { condition, body } => {
                let cond_label = self.new_label();
                let end_label = self.new_label();

                self.emit(Instruction::Label(cond_label));
                let cond = self.lower_expr(condition);
                self.emit(Instruction::IfFalse {
                    cond,
                    target: end_label,
                });

                self.loop_stack.push(LoopLabels {
                    break_label: end_label,
                    continue_label: cond_label,
                });
                self.lower_stmt(body);
                self.loop_stack.pop();

                self.emit(Instruction::Jump { target: cond_label });
                self.emit(Instruction::Label(end_label));
            }
            StmtKind::DoWhile { body, condition } => {
                let body_label = self.new_label();
                let cond_label = self.new_label();
                let end_label = self.new_label();

                self.emit(Instruction::Label(body_label));
                self.loop_stack.push(LoopLabels {
                    break_label: end_label,
                    continue_label: cond_label,
                });
                self.lower_stmt(body);
                self.loop_stack.pop();

                self.emit(Instruction::Label(cond_label));
                let cond = self.lower_expr(condition);
                self.emit(Instruction::IfTrue {
                    cond,
                    target: body_label,
                });
                self.emit(Instruction::Label(end_label));
            }
            StmtKind::For {
                init,
                condition,
                update,
                body,
            } => {
                if let Some(init_stmt) = init {
                    self.lower_stmt(init_stmt);
                }

                let cond_label = self.new_label();
                let update_label = self.new_label();
                let end_label = self.new_label();

                self.emit(Instruction::Label(cond_label));
                if let Some(cond_expr) = condition {
                    let cond = self.lower_expr(cond_expr);
                    self.emit(Instruction::IfFalse {
                        cond,
                        target: end_label,
                    });
                }

                self.loop_stack.push(LoopLabels {
                    break_label: end_label,
                    continue_label: update_label,
                });
                self.lower_stmt(body);
                self.loop_stack.pop();

                self.emit(Instruction::Label(update_label));
                if let Some(update_expr) = update {
                    self.lower_expr_discard(update_expr);
                }
                self.emit(Instruction::Jump { target: cond_label });
                self.emit(Instruction::Label(end_label));
            }
        }
    }

    fn lower_var_decl(&mut self, ty: &Type, name: &str, init: Option<&ExprNode>) {
        self.locals.push(TacLocal {
            ty: ty.clone(),
            name: name.to_string(),
        });
        if let Some(init_expr) = init {
            let src = self.lower_expr(init_expr);
            self.emit(Instruction::Copy {
                dst: Place::Var(name.to_string()),
                src,
            });
        }
    }

    fn lower_expr_discard(&mut self, expr: &ExprNode) {
        match &expr.kind {
            ExprKind::Call { callee, args } => {
                self.lower_call(callee, args, false);
            }
            _ => {
                let _ = self.lower_expr(expr);
            }
        }
    }

    fn lower_expr(&mut self, expr: &ExprNode) -> Operand {
        match &expr.kind {
            ExprKind::IntLit(n) => Operand::Int(*n),
            ExprKind::FloatLit(x) => Operand::Float(*x),
            ExprKind::StringLit(s) => Operand::Str(s.clone()),
            ExprKind::BoolLit(b) => Operand::Bool(*b),
            ExprKind::Variable(name) => Operand::Var(name.clone()),
            ExprKind::SelfRef => Operand::Var("self".to_string()),
            ExprKind::Unary { op, expr } => {
                let src = self.lower_expr(expr);
                match op {
                    UnaryOp::Pos => src,
                    UnaryOp::Neg | UnaryOp::Not => {
                        let dst = self.new_temp();
                        let tac_op = match op {
                            UnaryOp::Neg => TacUnaryOp::Neg,
                            UnaryOp::Not => TacUnaryOp::Not,
                            UnaryOp::Pos => unreachable!(),
                        };
                        self.emit(Instruction::Unary {
                            dst: dst.clone(),
                            op: tac_op,
                            src,
                        });
                        dst.into()
                    }
                }
            }
            ExprKind::Binary { op, left, right } => {
                let lhs = self.lower_expr(left);
                let rhs = self.lower_expr(right);
                let dst = self.new_temp();
                self.emit(Instruction::Binary {
                    dst: dst.clone(),
                    op: (*op).into(),
                    left: lhs,
                    right: rhs,
                });
                dst.into()
            }
            ExprKind::Assign { target, value } => {
                let lval = self.lower_lvalue(target);
                let rhs = self.lower_expr(value);
                self.store_lvalue(&lval, rhs.clone());
                rhs
            }
            ExprKind::CompoundAssign { op, target, value } => {
                let lval = self.lower_lvalue(target);
                let cur = self.load_lvalue(&lval);
                let rhs = self.lower_expr(value);
                let dst = self.new_temp();
                let bin_op = match op {
                    CompoundAssignOp::Add => TacBinOp::Add,
                    CompoundAssignOp::Sub => TacBinOp::Sub,
                    CompoundAssignOp::Mul => TacBinOp::Mul,
                    CompoundAssignOp::Div => TacBinOp::Div,
                };
                self.emit(Instruction::Binary {
                    dst: dst.clone(),
                    op: bin_op,
                    left: cur,
                    right: rhs,
                });
                let result: Operand = dst.into();
                self.store_lvalue(&lval, result.clone());
                result
            }
            ExprKind::PrefixUpdate { op, expr } => {
                let lval = self.lower_lvalue(expr);
                let cur = self.load_lvalue(&lval);
                let dst = self.new_temp();
                self.emit(Instruction::Binary {
                    dst: dst.clone(),
                    op: update_bin_op(*op),
                    left: cur,
                    right: Operand::Int(1),
                });
                let result: Operand = dst.into();
                self.store_lvalue(&lval, result.clone());
                result
            }
            ExprKind::PostfixUpdate { op, expr } => {
                let lval = self.lower_lvalue(expr);
                let cur = self.load_lvalue(&lval);
                let old = self.new_temp();
                self.emit(Instruction::Copy {
                    dst: old.clone(),
                    src: cur.clone(),
                });
                let next = self.new_temp();
                self.emit(Instruction::Binary {
                    dst: next.clone(),
                    op: update_bin_op(*op),
                    left: cur,
                    right: Operand::Int(1),
                });
                self.store_lvalue(&lval, next.into());
                old.into()
            }
            ExprKind::Deref(inner) => {
                let ptr = self.lower_expr(inner);
                let dst = self.new_temp();
                self.emit(Instruction::LoadDeref {
                    dst: dst.clone(),
                    ptr,
                });
                dst.into()
            }
            ExprKind::AddressOf(inner) => {
                let dst = self.new_temp();
                if let ExprKind::Variable(name) = &inner.kind {
                    self.emit(Instruction::AddrOf {
                        dst: dst.clone(),
                        src: name.clone(),
                    });
                } else {
                    let val = self.lower_expr(inner);
                    self.emit(Instruction::Copy {
                        dst: dst.clone(),
                        src: val,
                    });
                }
                dst.into()
            }
            ExprKind::Index { array, index } => {
                let arr = self.lower_expr(array);
                let idx = self.lower_expr(index);
                let dst = self.new_temp();
                self.emit(Instruction::LoadIndex {
                    dst: dst.clone(),
                    array: arr,
                    index: idx,
                });
                dst.into()
            }
            ExprKind::ArrayLit(elements) => {
                let ops: Vec<Operand> = elements.iter().map(|e| self.lower_expr(e)).collect();
                let dst = self.new_temp();
                self.emit(Instruction::ArrayInit {
                    dst: dst.clone(),
                    elements: ops,
                });
                dst.into()
            }
            ExprKind::Field { object, name } => {
                let obj = self.lower_expr(object);
                let dst = self.new_temp();
                self.emit(Instruction::LoadField {
                    dst: dst.clone(),
                    object: obj,
                    field: name.clone(),
                });
                dst.into()
            }
            ExprKind::Call { callee, args } => self
                .lower_call(callee, args, true)
                .expect("lower_call with want_result=true always returns Some"),
            ExprKind::New { class, args } => {
                let arg_ops: Vec<Operand> = args.iter().map(|a| self.lower_expr(a)).collect();
                let dst = self.new_temp();
                self.emit(Instruction::NewObject {
                    dst: dst.clone(),
                    class: class.clone(),
                    args: arg_ops,
                });
                dst.into()
            }
            ExprKind::DynamicCast(inner) => {
                let src = self.lower_expr(inner);
                let dst = self.new_temp();
                self.emit(Instruction::DynamicCast {
                    dst: dst.clone(),
                    src,
                });
                dst.into()
            }
        }
    }

    fn lower_call(
        &mut self,
        callee: &ExprNode,
        args: &[ExprNode],
        want_result: bool,
    ) -> Option<Operand> {
        let arg_ops: Vec<Operand> = args.iter().map(|a| self.lower_expr(a)).collect();
        let dst = want_result.then(|| self.new_temp());

        match &callee.kind {
            ExprKind::Field { object, name } => {
                let receiver = self.lower_expr(object);
                self.emit(Instruction::MethodCall {
                    dst: dst.clone(),
                    receiver,
                    method: name.clone(),
                    args: arg_ops,
                });
            }
            ExprKind::Variable(func) => {
                self.emit(Instruction::Call {
                    dst: dst.clone(),
                    func: func.clone(),
                    args: arg_ops,
                });
            }
            _ => {
                let callee_op = self.lower_expr(callee);
                self.emit(Instruction::Call {
                    dst: dst.clone(),
                    func: callee_op.to_string(),
                    args: arg_ops,
                });
            }
        }

        dst.map(Operand::from)
    }

    fn lower_lvalue(&mut self, expr: &ExprNode) -> LValue {
        match &expr.kind {
            ExprKind::Variable(name) => LValue::Var(name.clone()),
            ExprKind::Deref(ptr_expr) => LValue::Deref(self.lower_expr(ptr_expr)),
            ExprKind::Index { array, index } => LValue::Index {
                array: self.lower_expr(array),
                index: self.lower_expr(index),
            },
            ExprKind::Field { object, name } => LValue::Field {
                object: self.lower_expr(object),
                field: name.clone(),
            },
            _ => {
                let op = self.lower_expr(expr);
                LValue::Deref(op)
            }
        }
    }

    fn load_lvalue(&mut self, lval: &LValue) -> Operand {
        match lval {
            LValue::Var(name) => Operand::Var(name.clone()),
            LValue::Deref(ptr) => {
                let dst = self.new_temp();
                self.emit(Instruction::LoadDeref {
                    dst: dst.clone(),
                    ptr: ptr.clone(),
                });
                dst.into()
            }
            LValue::Index { array, index } => {
                let dst = self.new_temp();
                self.emit(Instruction::LoadIndex {
                    dst: dst.clone(),
                    array: array.clone(),
                    index: index.clone(),
                });
                dst.into()
            }
            LValue::Field { object, field } => {
                let dst = self.new_temp();
                self.emit(Instruction::LoadField {
                    dst: dst.clone(),
                    object: object.clone(),
                    field: field.clone(),
                });
                dst.into()
            }
        }
    }

    fn store_lvalue(&mut self, lval: &LValue, src: Operand) {
        match lval {
            LValue::Var(name) => {
                self.emit(Instruction::Copy {
                    dst: Place::Var(name.clone()),
                    src,
                });
            }
            LValue::Deref(ptr) => {
                self.emit(Instruction::StoreDeref {
                    ptr: ptr.clone(),
                    src,
                });
            }
            LValue::Index { array, index } => {
                self.emit(Instruction::StoreIndex {
                    array: array.clone(),
                    index: index.clone(),
                    src,
                });
            }
            LValue::Field { object, field } => {
                self.emit(Instruction::StoreField {
                    object: object.clone(),
                    field: field.clone(),
                    src,
                });
            }
        }
    }
}

fn update_bin_op(op: UpdateOp) -> TacBinOp {
    match op {
        UpdateOp::Inc => TacBinOp::Add,
        UpdateOp::Dec => TacBinOp::Sub,
    }
}
