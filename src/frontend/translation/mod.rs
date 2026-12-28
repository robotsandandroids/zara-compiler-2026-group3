//! Syntax-directed translation from the Zara AST to three-address code.
//!
//! Each AST node follows a translation rule: expressions produce an
//! [`Operand`], statements append [`Instruction`]s to the current function,
//! and declarations produce [`TranslatedFunction`]s. Temporaries are named
//! `t0`, `t1`, ... and labels are named after their purpose (`while_0`,
//! `else_1`, ...), which keeps the generated code easy to read.

use std::fmt;

use crate::frontend::parser::ast::{
    BinaryOp, CompoundAssignOp, DeclKind, DeclNode, ExprKind, ExprNode, FunctionDecl, Program,
    StmtKind, StmtNode, UnaryOp, UpdateOp,
};
use crate::frontend::sem_analysis::types::format_type;

/// A value used by a three-address code instruction.
#[derive(Debug, Clone, PartialEq)]
pub enum Operand {
    Temp(String),
    Variable(String),
    Int(i64),
    Float(f64),
    Bool(bool),
    String(String),
}

impl fmt::Display for Operand {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Operand::Temp(name) | Operand::Variable(name) => write!(f, "{name}"),
            Operand::Int(value) => write!(f, "{value}"),
            Operand::Float(value) => write!(f, "{value}"),
            Operand::Bool(value) => write!(f, "{value}"),
            Operand::String(value) => write!(f, "{value:?}"),
        }
    }
}

/// One three-address code instruction.
#[derive(Debug, Clone, PartialEq)]
pub enum Instruction {
    Label(String),
    Declare {
        name: String,
        ty: String,
    },
    Copy {
        dest: String,
        value: Operand,
    },
    Binary {
        dest: String,
        op: BinaryOp,
        left: Operand,
        right: Operand,
    },
    Unary {
        dest: String,
        op: UnaryOp,
        operand: Operand,
    },
    LoadField {
        dest: String,
        object: Operand,
        field: String,
    },
    StoreField {
        object: Operand,
        field: String,
        value: Operand,
    },
    LoadIndex {
        dest: String,
        array: Operand,
        index: Operand,
    },
    StoreIndex {
        array: Operand,
        index: Operand,
        value: Operand,
    },
    AddressOf {
        dest: String,
        target: Operand,
    },
    Deref {
        dest: String,
        pointer: Operand,
    },
    StoreDeref {
        pointer: Operand,
        value: Operand,
    },
    DynamicCast {
        dest: String,
        value: Operand,
    },
    NewObject {
        dest: String,
        class: String,
        args: Vec<Operand>,
    },
    Array {
        dest: String,
        items: Vec<Operand>,
    },
    Call {
        dest: String,
        callee: String,
        args: Vec<Operand>,
    },
    Goto(String),
    IfFalse {
        condition: Operand,
        label: String,
    },
    Return(Option<Operand>),
}

impl fmt::Display for Instruction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Instruction::Label(label) => write!(f, "{label}:"),
            Instruction::Declare { name, ty } => write!(f, "var {name}: {ty}"),
            Instruction::Copy { dest, value } => write!(f, "{dest} = {value}"),
            Instruction::Binary {
                dest,
                op,
                left,
                right,
            } => write!(f, "{dest} = {left} {} {right}", binary_symbol(*op)),
            Instruction::Unary { dest, op, operand } => {
                write!(f, "{dest} = {}{operand}", unary_symbol(*op))
            }
            Instruction::LoadField {
                dest,
                object,
                field,
            } => {
                write!(f, "{dest} = {object}.{field}")
            }
            Instruction::StoreField {
                object,
                field,
                value,
            } => {
                write!(f, "{object}.{field} = {value}")
            }
            Instruction::LoadIndex { dest, array, index } => {
                write!(f, "{dest} = {array}[{index}]")
            }
            Instruction::StoreIndex {
                array,
                index,
                value,
            } => {
                write!(f, "{array}[{index}] = {value}")
            }
            Instruction::AddressOf { dest, target } => write!(f, "{dest} = &{target}"),
            Instruction::Deref { dest, pointer } => write!(f, "{dest} = *{pointer}"),
            Instruction::StoreDeref { pointer, value } => write!(f, "*{pointer} = {value}"),
            Instruction::DynamicCast { dest, value } => {
                write!(f, "{dest} = dynamic_cast({value})")
            }
            Instruction::NewObject { dest, class, args } => {
                write!(f, "{dest} = new {class}({})", format_operands(args))
            }
            Instruction::Array { dest, items } => {
                write!(f, "{dest} = [{}]", format_operands(items))
            }
            Instruction::Call { dest, callee, args } => {
                write!(f, "{dest} = {callee}({})", format_operands(args))
            }
            Instruction::Goto(label) => write!(f, "goto {label}"),
            Instruction::IfFalse { condition, label } => {
                write!(f, "ifFalse {condition} goto {label}")
            }
            Instruction::Return(Some(value)) => write!(f, "return {value}"),
            Instruction::Return(None) => write!(f, "return"),
        }
    }
}

/// A function parameter in the translated output.
#[derive(Debug, Clone, PartialEq)]
pub struct TranslatedParameter {
    pub ty: String,
    pub name: String,
}

/// A function or method translated into three-address code.
#[derive(Debug, Clone, PartialEq)]
pub struct TranslatedFunction {
    pub name: String,
    pub return_type: String,
    pub params: Vec<TranslatedParameter>,
    pub instructions: Vec<Instruction>,
}

/// The translated form of a whole Zara program.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TranslationUnit {
    pub functions: Vec<TranslatedFunction>,
}

impl fmt::Display for TranslationUnit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (index, function) in self.functions.iter().enumerate() {
            if index > 0 {
                writeln!(f)?;
            }
            write!(f, "fn {} {}(", function.return_type, function.name)?;
            for (index, param) in function.params.iter().enumerate() {
                if index > 0 {
                    write!(f, ", ")?;
                }
                write!(f, "{} {}", param.ty, param.name)?;
            }
            writeln!(f, ") {{")?;
            for instruction in &function.instructions {
                writeln!(f, "    {instruction}")?;
            }
            writeln!(f, "}}")?;
        }
        Ok(())
    }
}

/// Translate a parsed Zara program into three-address code.
pub fn translate(program: &Program) -> TranslationUnit {
    let mut translator = Translator::new();
    for declaration in program {
        translator.translate_declaration(declaration);
    }
    translator.unit
}

struct LoopTargets {
    break_label: String,
    continue_label: String,
}

/// The address of an assignable expression.
///
/// Translating the address once lets compound assignments and updates read and
/// write the same location without evaluating its base expression twice.
enum LValue {
    Variable(String),
    Field { object: Operand, field: String },
    Index { array: Operand, index: Operand },
    Deref(Operand),
}

struct Translator {
    unit: TranslationUnit,
    instructions: Vec<Instruction>,
    temp_counter: u32,
    label_counter: u32,
    loop_stack: Vec<LoopTargets>,
}

impl Translator {
    fn new() -> Self {
        Self {
            unit: TranslationUnit::default(),
            instructions: Vec::new(),
            temp_counter: 0,
            label_counter: 0,
            loop_stack: Vec::new(),
        }
    }

    fn emit(&mut self, instruction: Instruction) {
        self.instructions.push(instruction);
    }

    fn new_temp(&mut self) -> String {
        let name = format!("t{}", self.temp_counter);
        self.temp_counter += 1;
        name
    }

    fn new_label(&mut self, purpose: &str) -> String {
        let label = format!("{purpose}_{}", self.label_counter);
        self.label_counter += 1;
        label
    }

    fn translate_declaration(&mut self, declaration: &DeclNode) {
        match &declaration.kind {
            DeclKind::Function(function) => {
                self.translate_function(function, function.name.clone());
            }
            DeclKind::Impl(impl_decl) => {
                for method in &impl_decl.methods {
                    let name = format!("{}::{}", impl_decl.target, method.kind.name);
                    self.translate_function(&method.kind, name);
                }
            }
            DeclKind::Archetype(archetype) => {
                for method in &archetype.methods {
                    if method.kind.body.is_some() {
                        let name = format!("{}::{}", archetype.name, method.kind.name);
                        self.translate_function(&method.kind, name);
                    }
                }
            }
            DeclKind::Class(_) | DeclKind::TypeAlias { .. } => {}
        }
    }

    fn translate_function(&mut self, function: &FunctionDecl, name: String) {
        let Some(body) = &function.body else {
            return;
        };

        self.instructions.clear();
        self.temp_counter = 0;
        self.label_counter = 0;
        self.loop_stack.clear();

        self.translate_statement(body);

        let instructions = std::mem::take(&mut self.instructions);
        self.unit.functions.push(TranslatedFunction {
            name,
            return_type: format_type(&function.return_type),
            params: function
                .params
                .iter()
                .map(|param| TranslatedParameter {
                    ty: format_type(&param.ty),
                    name: param.name.clone(),
                })
                .collect(),
            instructions,
        });
    }

    fn translate_statement(&mut self, statement: &StmtNode) {
        match &statement.kind {
            StmtKind::Empty | StmtKind::TypeAlias { .. } => {}
            StmtKind::Break => {
                if let Some(loop_targets) = self.loop_stack.last() {
                    self.emit(Instruction::Goto(loop_targets.break_label.clone()));
                }
            }
            StmtKind::Continue => {
                if let Some(loop_targets) = self.loop_stack.last() {
                    self.emit(Instruction::Goto(loop_targets.continue_label.clone()));
                }
            }
            StmtKind::Return(expression) => {
                let value = expression
                    .as_ref()
                    .map(|expression| self.translate_expression(expression));
                self.emit(Instruction::Return(value));
            }
            StmtKind::VarDecl { ty, name, init } => {
                if let Some(init) = init {
                    let value = self.translate_expression(init);
                    self.emit(Instruction::Copy {
                        dest: name.clone(),
                        value,
                    });
                } else {
                    self.emit(Instruction::Declare {
                        name: name.clone(),
                        ty: format_type(ty),
                    });
                }
            }
            StmtKind::VarDecls { ty, decls } => {
                for declarator in decls {
                    if let Some(init) = &declarator.init {
                        let value = self.translate_expression(init);
                        self.emit(Instruction::Copy {
                            dest: declarator.name.clone(),
                            value,
                        });
                    } else {
                        self.emit(Instruction::Declare {
                            name: declarator.name.clone(),
                            ty: format_type(ty),
                        });
                    }
                }
            }
            StmtKind::Expr(expression) => {
                self.translate_expression(expression);
            }
            StmtKind::Block(statements) => {
                for statement in statements {
                    self.translate_statement(statement);
                }
            }
            StmtKind::If {
                condition,
                then_branch,
                else_branch,
            } => {
                let condition = self.translate_expression(condition);
                let else_label = self.new_label("else");
                self.emit(Instruction::IfFalse {
                    condition,
                    label: else_label.clone(),
                });
                self.translate_statement(then_branch);

                if let Some(else_branch) = else_branch {
                    let end_label = self.new_label("endif");
                    self.emit(Instruction::Goto(end_label.clone()));
                    self.emit(Instruction::Label(else_label));
                    self.translate_statement(else_branch);
                    self.emit(Instruction::Label(end_label));
                } else {
                    self.emit(Instruction::Label(else_label));
                }
            }
            StmtKind::While { condition, body } => {
                let start_label = self.new_label("while");
                let end_label = self.new_label("endwhile");

                self.emit(Instruction::Label(start_label.clone()));
                let condition = self.translate_expression(condition);
                self.emit(Instruction::IfFalse {
                    condition,
                    label: end_label.clone(),
                });

                self.loop_stack.push(LoopTargets {
                    break_label: end_label.clone(),
                    continue_label: start_label.clone(),
                });
                self.translate_statement(body);
                self.loop_stack.pop();

                self.emit(Instruction::Goto(start_label));
                self.emit(Instruction::Label(end_label));
            }
            StmtKind::DoWhile { body, condition } => {
                let start_label = self.new_label("do");
                let condition_label = self.new_label("dowhile_cond");
                let end_label = self.new_label("enddo");

                self.emit(Instruction::Label(start_label.clone()));
                self.loop_stack.push(LoopTargets {
                    break_label: end_label.clone(),
                    continue_label: condition_label.clone(),
                });
                self.translate_statement(body);
                self.loop_stack.pop();

                self.emit(Instruction::Label(condition_label));
                let condition = self.translate_expression(condition);
                self.emit(Instruction::IfFalse {
                    condition,
                    label: end_label.clone(),
                });
                self.emit(Instruction::Goto(start_label));
                self.emit(Instruction::Label(end_label));
            }
            StmtKind::For {
                init,
                condition,
                update,
                body,
            } => {
                if let Some(init) = init {
                    self.translate_statement(init);
                }

                let start_label = self.new_label("for");
                let update_label = self.new_label("for_update");
                let end_label = self.new_label("endfor");

                self.emit(Instruction::Label(start_label.clone()));
                if let Some(condition) = condition {
                    let condition = self.translate_expression(condition);
                    self.emit(Instruction::IfFalse {
                        condition,
                        label: end_label.clone(),
                    });
                }

                let continue_label = if update.is_some() {
                    update_label.clone()
                } else {
                    start_label.clone()
                };
                self.loop_stack.push(LoopTargets {
                    break_label: end_label.clone(),
                    continue_label,
                });
                self.translate_statement(body);
                self.loop_stack.pop();

                if let Some(update) = update {
                    self.emit(Instruction::Label(update_label));
                    self.translate_expression(update);
                }
                self.emit(Instruction::Goto(start_label));
                self.emit(Instruction::Label(end_label));
            }
        }
    }

    fn translate_expression(&mut self, expression: &ExprNode) -> Operand {
        match &expression.kind {
            ExprKind::IntLit(value) => Operand::Int(*value),
            ExprKind::FloatLit(value) => Operand::Float(*value),
            ExprKind::StringLit(value) => Operand::String(value.clone()),
            ExprKind::BoolLit(value) => Operand::Bool(*value),
            ExprKind::Variable(name) => Operand::Variable(name.clone()),
            ExprKind::SelfRef => Operand::Variable("self".to_string()),
            ExprKind::Binary { op, left, right } => {
                let left = self.translate_expression(left);
                let right = self.translate_expression(right);
                let dest = self.new_temp();
                self.emit(Instruction::Binary {
                    dest: dest.clone(),
                    op: *op,
                    left,
                    right,
                });
                Operand::Temp(dest)
            }
            ExprKind::Unary { op, expr } => {
                let operand = self.translate_expression(expr);
                let dest = self.new_temp();
                self.emit(Instruction::Unary {
                    dest: dest.clone(),
                    op: *op,
                    operand,
                });
                Operand::Temp(dest)
            }
            ExprKind::Assign { target, value } => {
                if let Some(target) = self.translate_lvalue(target) {
                    let value = self.translate_expression(value);
                    self.write_lvalue(&target, value.clone());
                    value
                } else {
                    self.translate_expression(target);
                    self.translate_expression(value)
                }
            }
            ExprKind::CompoundAssign { op, target, value } => {
                let Some(target) = self.translate_lvalue(target) else {
                    self.translate_expression(target);
                    return self.translate_expression(value);
                };

                let current = self.read_lvalue(&target);
                let right = self.translate_expression(value);
                let dest = self.new_temp();
                self.emit(Instruction::Binary {
                    dest: dest.clone(),
                    op: compound_binary_op(*op),
                    left: current,
                    right,
                });
                let result = Operand::Temp(dest);
                self.write_lvalue(&target, result.clone());
                result
            }
            ExprKind::PrefixUpdate { op, expr } => self.translate_update(expr, *op, true),
            ExprKind::PostfixUpdate { op, expr } => self.translate_update(expr, *op, false),
            ExprKind::Call { callee, args } => {
                let callee = match &callee.kind {
                    ExprKind::Variable(name) => name.clone(),
                    ExprKind::Field { object, name } => {
                        let object = self.translate_expression(object);
                        format!("{object}.{name}")
                    }
                    _ => self.translate_expression(callee).to_string(),
                };
                let args = args
                    .iter()
                    .map(|arg| self.translate_expression(arg))
                    .collect();
                let dest = self.new_temp();
                self.emit(Instruction::Call {
                    dest: dest.clone(),
                    callee,
                    args,
                });
                Operand::Temp(dest)
            }
            ExprKind::Field { object, name } => {
                let object = self.translate_expression(object);
                let dest = self.new_temp();
                self.emit(Instruction::LoadField {
                    dest: dest.clone(),
                    object,
                    field: name.clone(),
                });
                Operand::Temp(dest)
            }
            ExprKind::New { class, args } => {
                let args = args
                    .iter()
                    .map(|arg| self.translate_expression(arg))
                    .collect();
                let dest = self.new_temp();
                self.emit(Instruction::NewObject {
                    dest: dest.clone(),
                    class: class.clone(),
                    args,
                });
                Operand::Temp(dest)
            }
            ExprKind::DynamicCast(inner) => {
                let value = self.translate_expression(inner);
                let dest = self.new_temp();
                self.emit(Instruction::DynamicCast {
                    dest: dest.clone(),
                    value,
                });
                Operand::Temp(dest)
            }
            ExprKind::Deref(pointer) => {
                let pointer = self.translate_expression(pointer);
                let dest = self.new_temp();
                self.emit(Instruction::Deref {
                    dest: dest.clone(),
                    pointer,
                });
                Operand::Temp(dest)
            }
            ExprKind::AddressOf(target) => {
                let target = self.translate_expression(target);
                let dest = self.new_temp();
                self.emit(Instruction::AddressOf {
                    dest: dest.clone(),
                    target,
                });
                Operand::Temp(dest)
            }
            ExprKind::Index { array, index } => {
                let array = self.translate_expression(array);
                let index = self.translate_expression(index);
                let dest = self.new_temp();
                self.emit(Instruction::LoadIndex {
                    dest: dest.clone(),
                    array,
                    index,
                });
                Operand::Temp(dest)
            }
            ExprKind::ArrayLit(items) => {
                let items = items
                    .iter()
                    .map(|item| self.translate_expression(item))
                    .collect();
                let dest = self.new_temp();
                self.emit(Instruction::Array {
                    dest: dest.clone(),
                    items,
                });
                Operand::Temp(dest)
            }
        }
    }

    fn translate_update(
        &mut self,
        expression: &ExprNode,
        op: UpdateOp,
        is_prefix: bool,
    ) -> Operand {
        let Some(target) = self.translate_lvalue(expression) else {
            return self.translate_expression(expression);
        };

        let current = self.read_lvalue(&target);
        let previous = if is_prefix {
            None
        } else {
            let previous = self.new_temp();
            self.emit(Instruction::Copy {
                dest: previous.clone(),
                value: current.clone(),
            });
            Some(previous)
        };

        let updated = self.new_temp();
        let binary_op = match op {
            UpdateOp::Inc => BinaryOp::Add,
            UpdateOp::Dec => BinaryOp::Sub,
        };
        self.emit(Instruction::Binary {
            dest: updated.clone(),
            op: binary_op,
            left: current,
            right: Operand::Int(1),
        });
        let updated = Operand::Temp(updated);
        self.write_lvalue(&target, updated.clone());

        if is_prefix {
            updated
        } else {
            Operand::Temp(previous.expect("postfix update always saves the old value"))
        }
    }

    fn translate_lvalue(&mut self, expression: &ExprNode) -> Option<LValue> {
        match &expression.kind {
            ExprKind::Variable(name) => Some(LValue::Variable(name.clone())),
            ExprKind::Field { object, name } => {
                let object = self.translate_expression(object);
                Some(LValue::Field {
                    object,
                    field: name.clone(),
                })
            }
            ExprKind::Index { array, index } => {
                let array = self.translate_expression(array);
                let index = self.translate_expression(index);
                Some(LValue::Index { array, index })
            }
            ExprKind::Deref(pointer) => {
                let pointer = self.translate_expression(pointer);
                Some(LValue::Deref(pointer))
            }
            _ => None,
        }
    }

    fn read_lvalue(&mut self, target: &LValue) -> Operand {
        match target {
            LValue::Variable(name) => Operand::Variable(name.clone()),
            LValue::Field { object, field } => {
                let dest = self.new_temp();
                self.emit(Instruction::LoadField {
                    dest: dest.clone(),
                    object: object.clone(),
                    field: field.clone(),
                });
                Operand::Temp(dest)
            }
            LValue::Index { array, index } => {
                let dest = self.new_temp();
                self.emit(Instruction::LoadIndex {
                    dest: dest.clone(),
                    array: array.clone(),
                    index: index.clone(),
                });
                Operand::Temp(dest)
            }
            LValue::Deref(pointer) => {
                let dest = self.new_temp();
                self.emit(Instruction::Deref {
                    dest: dest.clone(),
                    pointer: pointer.clone(),
                });
                Operand::Temp(dest)
            }
        }
    }

    fn write_lvalue(&mut self, target: &LValue, value: Operand) {
        match target {
            LValue::Variable(name) => self.emit(Instruction::Copy {
                dest: name.clone(),
                value,
            }),
            LValue::Field { object, field } => self.emit(Instruction::StoreField {
                object: object.clone(),
                field: field.clone(),
                value,
            }),
            LValue::Index { array, index } => self.emit(Instruction::StoreIndex {
                array: array.clone(),
                index: index.clone(),
                value,
            }),
            LValue::Deref(pointer) => self.emit(Instruction::StoreDeref {
                pointer: pointer.clone(),
                value,
            }),
        }
    }
}

fn format_operands(operands: &[Operand]) -> String {
    operands
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(", ")
}

fn binary_symbol(op: BinaryOp) -> &'static str {
    match op {
        BinaryOp::Add => "+",
        BinaryOp::Sub => "-",
        BinaryOp::Mul => "*",
        BinaryOp::Div => "/",
        BinaryOp::Eq => "==",
        BinaryOp::Ne => "!=",
        BinaryOp::Lt => "<",
        BinaryOp::Le => "<=",
        BinaryOp::Gt => ">",
        BinaryOp::Ge => ">=",
    }
}

fn unary_symbol(op: UnaryOp) -> &'static str {
    match op {
        UnaryOp::Pos => "+",
        UnaryOp::Neg => "-",
        UnaryOp::Not => "!",
    }
}

fn compound_binary_op(op: CompoundAssignOp) -> BinaryOp {
    match op {
        CompoundAssignOp::Add => BinaryOp::Add,
        CompoundAssignOp::Sub => BinaryOp::Sub,
        CompoundAssignOp::Mul => BinaryOp::Mul,
        CompoundAssignOp::Div => BinaryOp::Div,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frontend::parser;

    fn translate_source(source: &str) -> TranslationUnit {
        let program = parser::parse("test", source).unwrap();
        translate(&program)
    }

    #[test]
    fn translates_arithmetic_function() {
        let unit = translate_source("fn int add(int a, int b) { return a + b; }");

        assert_eq!(unit.functions.len(), 1);
        let function = &unit.functions[0];
        assert_eq!(function.name, "add");
        assert_eq!(function.return_type, "int");
        assert_eq!(
            function.params,
            vec![
                TranslatedParameter {
                    ty: "int".to_string(),
                    name: "a".to_string(),
                },
                TranslatedParameter {
                    ty: "int".to_string(),
                    name: "b".to_string(),
                },
            ]
        );
        assert_eq!(
            function.instructions,
            vec![
                Instruction::Binary {
                    dest: "t0".to_string(),
                    op: BinaryOp::Add,
                    left: Operand::Variable("a".to_string()),
                    right: Operand::Variable("b".to_string()),
                },
                Instruction::Return(Some(Operand::Temp("t0".to_string()))),
            ]
        );
    }

    #[test]
    fn translates_control_flow_and_bare_return() {
        let source = r#"
fn void main() {
    int i = 0;
    while (i < 3) {
        if (i == 1) { break; }
        i++;
    }
    return;
}
"#;
        let unit = translate_source(source);
        let text = unit.to_string();

        assert!(text.contains("i = 0"));
        assert!(text.contains("while_0:"));
        assert!(text.contains("t0 = i < 3"));
        assert!(text.contains("ifFalse t0 goto endwhile_1"));
        assert!(text.contains("ifFalse t1 goto else_2"));
        assert!(text.contains("goto endwhile_1"));
        assert!(text.contains("t2 = i"));
        assert!(text.contains("t3 = i + 1"));
        assert!(text.contains("i = t3"));
        assert!(text.contains("goto while_0"));
        assert!(text.contains("endwhile_1:"));
        assert!(text.trim_end().ends_with("return\n}"));
    }

    #[test]
    fn translates_arrays_assignments_and_calls() {
        let source = r#"
fn int main() {
    int[] xs = [1, 2];
    xs[0] = xs[1] + 1;
    return writeln(xs[0]);
}
"#;
        let unit = translate_source(source);
        let text = unit.to_string();

        assert!(text.contains("t0 = [1, 2]"));
        assert!(text.contains("xs = t0"));
        assert!(text.contains("t1 = xs[1]"));
        assert!(text.contains("t2 = t1 + 1"));
        assert!(text.contains("xs[0] = t2"));
        assert!(text.contains("t3 = xs[0]"));
        assert!(text.contains("t4 = writeln(t3)"));
        assert!(text.contains("return t4"));
    }

    #[test]
    fn translates_fields_methods_and_objects() {
        let source = r#"
class Dog {
    string name;
}

impl Dog {
    fn string get_name() {
        return self.name;
    }
}

fn void main() {
    Dog dog = new Dog();
    writeln(dog.get_name());
}
"#;
        let unit = translate_source(source);
        let text = unit.to_string();

        assert!(text.contains("fn string Dog::get_name() {"));
        assert!(text.contains("t0 = self.name"));
        assert!(text.contains("return t0"));
        assert!(text.contains("t0 = new Dog()"));
        assert!(text.contains("dog = t0"));
        assert!(text.contains("t1 = dog.get_name()"));
        assert!(text.contains("t2 = writeln(t1)"));
    }

    #[test]
    fn translates_compound_assignment_and_update_targets_once() {
        let source = r#"
fn void main() {
    int x = 1;
    x += 2;
    int y = x++;
    int z = ++x;
}
"#;
        let unit = translate_source(source);
        let text = unit.to_string();

        assert!(text.contains("t0 = x + 2"));
        assert!(text.contains("x = t0"));
        assert!(text.contains("t1 = x"));
        assert!(text.contains("t2 = x + 1"));
        assert!(text.contains("x = t2"));
        assert!(text.contains("y = t1"));
        assert!(text.contains("t3 = x + 1"));
        assert!(text.contains("x = t3"));
        assert!(text.contains("z = t3"));
    }

    #[test]
    fn translates_for_loops_with_continue_to_update() {
        let source = r#"
fn void main() {
    for (int i = 0; i < 3; i++) {
        continue;
    }
}
"#;
        let unit = translate_source(source);
        let text = unit.to_string();

        assert!(text.contains("i = 0"));
        assert!(text.contains("for_0:"));
        assert!(text.contains("ifFalse t0 goto endfor_2"));
        assert!(text.contains("goto for_update_1"));
        assert!(text.contains("for_update_1:"));
        assert!(text.contains("t1 = i"));
        assert!(text.contains("t2 = i + 1"));
        assert!(text.contains("goto for_0"));
    }
}
