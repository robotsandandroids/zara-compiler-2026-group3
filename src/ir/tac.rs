use std::fmt;

use crate::frontend::parser::ast::{BinaryOp, Type};
use crate::frontend::sem_analysis::types::format_type;

/// Identifier for a compiler-generated temporary register/variable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TempId(pub u32);

impl fmt::Display for TempId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "t{}", self.0)
    }
}

/// Identifier for a basic-block / jump target label.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct LabelId(pub u32);

impl fmt::Display for LabelId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "L{}", self.0)
    }
}

/// An assignable destination in Three-Address Code.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Place {
    Temp(TempId),
    Var(String),
}

impl fmt::Display for Place {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Temp(id) => write!(f, "{id}"),
            Self::Var(name) => write!(f, "{name}"),
        }
    }
}

impl From<Place> for Operand {
    fn from(place: Place) -> Self {
        match place {
            Place::Temp(id) => Self::Temp(id),
            Place::Var(name) => Self::Var(name),
        }
    }
}

/// A value operand in Three-Address Code.
#[derive(Debug, Clone, PartialEq)]
pub enum Operand {
    Temp(TempId),
    Var(String),
    Int(i64),
    Float(f64),
    Bool(bool),
    Str(String),
}

impl fmt::Display for Operand {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Temp(id) => write!(f, "{id}"),
            Self::Var(name) => write!(f, "{name}"),
            Self::Int(n) => write!(f, "{n}"),
            Self::Float(x) => write!(f, "{x}"),
            Self::Bool(b) => write!(f, "{b}"),
            Self::Str(s) => write!(f, "{s:?}"),
        }
    }
}

/// Binary operators in Three-Address Code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TacBinOp {
    Add,
    Sub,
    Mul,
    Div,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

impl From<BinaryOp> for TacBinOp {
    fn from(op: BinaryOp) -> Self {
        match op {
            BinaryOp::Add => Self::Add,
            BinaryOp::Sub => Self::Sub,
            BinaryOp::Mul => Self::Mul,
            BinaryOp::Div => Self::Div,
            BinaryOp::Eq => Self::Eq,
            BinaryOp::Ne => Self::Ne,
            BinaryOp::Lt => Self::Lt,
            BinaryOp::Le => Self::Le,
            BinaryOp::Gt => Self::Gt,
            BinaryOp::Ge => Self::Ge,
        }
    }
}

impl fmt::Display for TacBinOp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let s = match self {
            Self::Add => "+",
            Self::Sub => "-",
            Self::Mul => "*",
            Self::Div => "/",
            Self::Eq => "==",
            Self::Ne => "!=",
            Self::Lt => "<",
            Self::Le => "<=",
            Self::Gt => ">",
            Self::Ge => ">=",
        };
        write!(f, "{s}")
    }
}

/// Unary operators in Three-Address Code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TacUnaryOp {
    Neg,
    Not,
}

impl fmt::Display for TacUnaryOp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let s = match self {
            Self::Neg => "-",
            Self::Not => "!",
        };
        write!(f, "{s}")
    }
}

/// A single Three-Address Code instruction.
#[derive(Debug, Clone, PartialEq)]
pub enum Instruction {
    /// Jump target label: `L0:`
    Label(LabelId),
    /// Copy / assignment: `dst = src`
    Copy { dst: Place, src: Operand },
    /// Unary operation: `dst = op src`
    Unary {
        dst: Place,
        op: TacUnaryOp,
        src: Operand,
    },
    /// Binary operation: `dst = left op right`
    Binary {
        dst: Place,
        op: TacBinOp,
        left: Operand,
        right: Operand,
    },
    /// Address-of a named variable: `dst = &src`
    AddrOf { dst: Place, src: String },
    /// Pointer dereference read: `dst = *ptr`
    LoadDeref { dst: Place, ptr: Operand },
    /// Pointer dereference write: `*ptr = src`
    StoreDeref { ptr: Operand, src: Operand },
    /// Array element read: `dst = array[index]`
    LoadIndex {
        dst: Place,
        array: Operand,
        index: Operand,
    },
    /// Array element write: `array[index] = src`
    StoreIndex {
        array: Operand,
        index: Operand,
        src: Operand,
    },
    /// Array literal initialization: `dst = [e0, e1, ...]`
    ArrayInit { dst: Place, elements: Vec<Operand> },
    /// Field read: `dst = object.field`
    LoadField {
        dst: Place,
        object: Operand,
        field: String,
    },
    /// Field write: `object.field = src`
    StoreField {
        object: Operand,
        field: String,
        src: Operand,
    },
    /// Object instantiation: `dst = new Class(args...)`
    NewObject {
        dst: Place,
        class: String,
        args: Vec<Operand>,
    },
    /// Dynamic cast: `dst = dynamic_cast(src)`
    DynamicCast { dst: Place, src: Operand },
    /// Unconditional jump: `goto L0`
    Jump { target: LabelId },
    /// Conditional jump when true: `if cond goto L0`
    IfTrue { cond: Operand, target: LabelId },
    /// Conditional jump when false: `ifFalse cond goto L0`
    IfFalse { cond: Operand, target: LabelId },
    /// Direct function call: `[dst =] call func(args...)`
    Call {
        dst: Option<Place>,
        func: String,
        args: Vec<Operand>,
    },
    /// Method call on a receiver: `[dst =] call receiver.method(args...)`
    MethodCall {
        dst: Option<Place>,
        receiver: Operand,
        method: String,
        args: Vec<Operand>,
    },
    /// Return from function: `return [val]`
    Return(Option<Operand>),
}

fn format_args(args: &[Operand]) -> String {
    args.iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(", ")
}

impl fmt::Display for Instruction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Label(id) => write!(f, "{id}:"),
            Self::Copy { dst, src } => write!(f, "    {dst} = {src}"),
            Self::Unary { dst, op, src } => write!(f, "    {dst} = {op}{src}"),
            Self::Binary {
                dst,
                op,
                left,
                right,
            } => write!(f, "    {dst} = {left} {op} {right}"),
            Self::AddrOf { dst, src } => write!(f, "    {dst} = &{src}"),
            Self::LoadDeref { dst, ptr } => write!(f, "    {dst} = *{ptr}"),
            Self::StoreDeref { ptr, src } => write!(f, "    *{ptr} = {src}"),
            Self::LoadIndex { dst, array, index } => write!(f, "    {dst} = {array}[{index}]"),
            Self::StoreIndex { array, index, src } => write!(f, "    {array}[{index}] = {src}"),
            Self::ArrayInit { dst, elements } => {
                write!(f, "    {dst} = [{}]", format_args(elements))
            }
            Self::LoadField { dst, object, field } => write!(f, "    {dst} = {object}.{field}"),
            Self::StoreField { object, field, src } => write!(f, "    {object}.{field} = {src}"),
            Self::NewObject { dst, class, args } => {
                write!(f, "    {dst} = new {class}({})", format_args(args))
            }
            Self::DynamicCast { dst, src } => write!(f, "    {dst} = dynamic_cast({src})"),
            Self::Jump { target } => write!(f, "    goto {target}"),
            Self::IfTrue { cond, target } => write!(f, "    if {cond} goto {target}"),
            Self::IfFalse { cond, target } => write!(f, "    ifFalse {cond} goto {target}"),
            Self::Call { dst, func, args } => {
                if let Some(dst) = dst {
                    write!(f, "    {dst} = call {func}({})", format_args(args))
                } else {
                    write!(f, "    call {func}({})", format_args(args))
                }
            }
            Self::MethodCall {
                dst,
                receiver,
                method,
                args,
            } => {
                if let Some(dst) = dst {
                    write!(
                        f,
                        "    {dst} = call {receiver}.{method}({})",
                        format_args(args)
                    )
                } else {
                    write!(f, "    call {receiver}.{method}({})", format_args(args))
                }
            }
            Self::Return(Some(val)) => write!(f, "    return {val}"),
            Self::Return(None) => write!(f, "    return"),
        }
    }
}

/// A function parameter in TAC IR.
#[derive(Debug, Clone, PartialEq)]
pub struct TacParam {
    pub ty: Type,
    pub name: String,
}

/// A local variable declaration in TAC IR.
#[derive(Debug, Clone, PartialEq)]
pub struct TacLocal {
    pub ty: Type,
    pub name: String,
}

/// A lowered function (or method) in Three-Address Code.
#[derive(Debug, Clone, PartialEq)]
pub struct TacFunction {
    pub name: String,
    pub params: Vec<TacParam>,
    pub return_type: Type,
    pub locals: Vec<TacLocal>,
    pub instructions: Vec<Instruction>,
}

impl fmt::Display for TacFunction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let params: Vec<String> = self
            .params
            .iter()
            .map(|p| format!("{} {}", format_type(&p.ty), p.name))
            .collect();
        writeln!(
            f,
            "fn {} {}({}) {{",
            format_type(&self.return_type),
            self.name,
            params.join(", ")
        )?;
        for local in &self.locals {
            writeln!(f, "    // local {} {}", format_type(&local.ty), local.name)?;
        }
        for instr in &self.instructions {
            writeln!(f, "{instr}")?;
        }
        writeln!(f, "}}")
    }
}

/// Metadata for a class declaration lowered to IR.
#[derive(Debug, Clone, PartialEq)]
pub struct TacClass {
    pub name: String,
    pub extends: Option<String>,
    pub fields: Vec<(Type, String)>,
}

/// Complete Three-Address Code IR module for a Zara program.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TacProgram {
    pub classes: Vec<TacClass>,
    pub functions: Vec<TacFunction>,
}

impl fmt::Display for TacProgram {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for class in &self.classes {
            if let Some(base) = &class.extends {
                writeln!(f, "class {} extends {} {{", class.name, base)?;
            } else {
                writeln!(f, "class {} {{", class.name)?;
            }
            for (ty, name) in &class.fields {
                writeln!(f, "    {} {};", format_type(ty), name)?;
            }
            writeln!(f, "}}")?;
            writeln!(f)?;
        }
        for (i, func) in self.functions.iter().enumerate() {
            if i > 0 {
                writeln!(f)?;
            }
            write!(f, "{func}")?;
        }
        Ok(())
    }
}
