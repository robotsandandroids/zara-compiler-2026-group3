//! Conversion from the LALR syntax tree to the shared Zara AST.
//!
//! The LALR grammar produces [`Ast`] values. To make the LALR parser
//! interchangeable with the recursive-descent parser, those values are
//! converted into the same [`Program`] AST that the recursive-descent parser
//! produces.
//!
//! The LALR parser does not currently track source positions, so converted
//! nodes use [`UNKNOWN_LOCATION`].

use crate::frontend::lr_parser::ast::Ast;
use crate::frontend::parser::ast::{
    BinaryOp, CompoundAssignOp, DeclKind, DeclNode, ExprKind, ExprNode, FunctionDecl, Node, Param,
    Program, StmtKind, StmtNode, Type, UnaryOp, UpdateOp, VarDeclarator,
};
use thiserror::Error;
use utils::Location;

const UNKNOWN_LOCATION: Location = Location { row: 0, col: 0 };

/// An LALR syntax tree could not be represented as a Zara program.
#[derive(Debug, Error)]
#[error("cannot convert LALR syntax tree: {message}")]
pub struct ConvertError {
    message: String,
}

impl ConvertError {
    fn unexpected(expected: &str, found: Ast) -> Self {
        Self {
            message: format!("expected {expected}, found {found:?}"),
        }
    }

    fn operator(kind: &str, op: &str) -> Self {
        Self {
            message: format!("unknown {kind} operator `{op}`"),
        }
    }
}

fn node<K>(kind: K) -> Node<K> {
    Node::new(kind, UNKNOWN_LOCATION)
}

/// Convert a whole LALR program into the shared AST.
pub fn to_program(ast: Ast) -> Result<Program, ConvertError> {
    match ast {
        Ast::Program(declarations) => declarations.into_iter().map(to_decl).collect(),
        other => Err(ConvertError::unexpected("a program", other)),
    }
}

fn to_decl(ast: Ast) -> Result<DeclNode, ConvertError> {
    match ast {
        Ast::Function {
            ret,
            name,
            params,
            body,
        } => {
            let params = params
                .into_iter()
                .map(to_param)
                .collect::<Result<Vec<_>, _>>()?;
            Ok(node(DeclKind::Function(FunctionDecl {
                name,
                return_type: to_type(&ret),
                params,
                body: Some(to_stmt(*body)?),
            })))
        }
        Ast::TypeAlias { name, ty } => Ok(node(DeclKind::TypeAlias {
            name,
            ty: to_type(&ty),
        })),
        other => Err(ConvertError::unexpected("a declaration", other)),
    }
}

fn to_param(ast: Ast) -> Result<Param, ConvertError> {
    match ast {
        Ast::Param { ty, name } => Ok(Param {
            ty: to_type(&ty),
            name,
        }),
        other => Err(ConvertError::unexpected("a parameter", other)),
    }
}

fn to_stmt(ast: Ast) -> Result<StmtNode, ConvertError> {
    match ast {
        Ast::Block(statements) => {
            let statements = statements
                .into_iter()
                .map(to_stmt)
                .collect::<Result<Vec<_>, _>>()?;
            Ok(node(StmtKind::Block(statements)))
        }
        Ast::VarDecl { ty, name, init } => Ok(node(StmtKind::VarDecl {
            ty: to_type(&ty),
            name,
            init: init.map(|expr| to_expr(*expr)).transpose()?,
        })),
        Ast::VarDecls { ty, decls } => Ok(node(StmtKind::VarDecls {
            ty: to_type(&ty),
            decls: decls
                .into_iter()
                .map(|decl| match decl {
                    Ast::Declarator { name, init } => Ok(VarDeclarator {
                        name,
                        init: init.map(|expr| to_expr(*expr)).transpose()?,
                    }),
                    other => Err(ConvertError::unexpected("a variable declarator", other)),
                })
                .collect::<Result<Vec<_>, _>>()?,
        })),
        Ast::Assign { name, value } => Ok(node(StmtKind::Expr(node(ExprKind::Assign {
            target: Box::new(node(ExprKind::Variable(name))),
            value: Box::new(to_expr(*value)?),
        })))),
        Ast::AssignExpr { target, value } => Ok(node(StmtKind::Expr(node(ExprKind::Assign {
            target: Box::new(to_expr(*target)?),
            value: Box::new(to_expr(*value)?),
        })))),
        ast @ (Ast::CompoundAssign { .. }
        | Ast::PrefixUpdate { .. }
        | Ast::PostfixUpdate { .. }) => Ok(node(StmtKind::Expr(to_expr(ast)?))),
        Ast::ExprStmt(expr) => Ok(node(StmtKind::Expr(to_expr(*expr)?))),
        Ast::Return(expr) => Ok(node(StmtKind::Return(
            expr.map(|expr| to_expr(*expr)).transpose()?,
        ))),
        Ast::Break => Ok(node(StmtKind::Break)),
        Ast::Continue => Ok(node(StmtKind::Continue)),
        Ast::If {
            cond,
            then_branch,
            else_branch,
        } => Ok(node(StmtKind::If {
            condition: to_expr(*cond)?,
            then_branch: Box::new(to_stmt(*then_branch)?),
            else_branch: match else_branch {
                Some(branch) => Some(Box::new(to_stmt(*branch)?)),
                None => None,
            },
        })),
        Ast::While { cond, body } => Ok(node(StmtKind::While {
            condition: to_expr(*cond)?,
            body: Box::new(to_stmt(*body)?),
        })),
        Ast::DoWhile { body, cond } => Ok(node(StmtKind::DoWhile {
            body: Box::new(to_stmt(*body)?),
            condition: to_expr(*cond)?,
        })),
        Ast::For {
            init,
            cond,
            update,
            body,
        } => Ok(node(StmtKind::For {
            init: to_for_init(*init)?,
            condition: Some(to_expr(*cond)?),
            update: to_for_update(*update)?,
            body: Box::new(to_stmt(*body)?),
        })),
        other => Err(ConvertError::unexpected("a statement", other)),
    }
}

fn to_for_init(ast: Ast) -> Result<Option<Box<StmtNode>>, ConvertError> {
    match ast {
        Ast::Empty => Ok(None),
        ast @ (Ast::VarDecl { .. }
        | Ast::VarDecls { .. }
        | Ast::Assign { .. }
        | Ast::AssignExpr { .. }
        | Ast::CompoundAssign { .. }
        | Ast::PrefixUpdate { .. }
        | Ast::PostfixUpdate { .. }) => Ok(Some(Box::new(to_stmt(ast)?))),
        other => Err(ConvertError::unexpected("a for-loop initializer", other)),
    }
}

fn to_for_update(ast: Ast) -> Result<Option<ExprNode>, ConvertError> {
    match ast {
        Ast::Empty => Ok(None),
        ast @ (Ast::Assign { .. }
        | Ast::AssignExpr { .. }
        | Ast::CompoundAssign { .. }
        | Ast::PrefixUpdate { .. }
        | Ast::PostfixUpdate { .. }) => Ok(Some(to_expr(ast)?)),
        other => Err(ConvertError::unexpected("a for-loop update", other)),
    }
}

fn to_expr(ast: Ast) -> Result<ExprNode, ConvertError> {
    match ast {
        Ast::Int(value) => Ok(node(ExprKind::IntLit(value))),
        Ast::Float(value) => Ok(node(ExprKind::FloatLit(value))),
        Ast::Bool(value) => Ok(node(ExprKind::BoolLit(value))),
        Ast::Str(value) => Ok(node(ExprKind::StringLit(value))),
        Ast::Var(name) | Ast::Ident(name) => Ok(node(if name == "self" {
            ExprKind::SelfRef
        } else {
            ExprKind::Variable(name)
        })),
        Ast::Call { callee, args } => Ok(node(ExprKind::Call {
            callee: Box::new(to_expr(*callee)?),
            args: args
                .into_iter()
                .map(to_expr)
                .collect::<Result<Vec<_>, _>>()?,
        })),
        Ast::Field { object, name } => Ok(node(ExprKind::Field {
            object: Box::new(to_expr(*object)?),
            name,
        })),
        Ast::Binary { op, left, right } => Ok(node(ExprKind::Binary {
            op: to_binary_op(&op)?,
            left: Box::new(to_expr(*left)?),
            right: Box::new(to_expr(*right)?),
        })),
        Ast::Unary { op, expr } => Ok(node(ExprKind::Unary {
            op: to_unary_op(&op)?,
            expr: Box::new(to_expr(*expr)?),
        })),
        Ast::Deref(expr) => Ok(node(ExprKind::Deref(Box::new(to_expr(*expr)?)))),
        Ast::AddressOf(expr) => {
            let expr = to_expr(*expr)?;
            if !is_lvalue(&expr) {
                return Err(ConvertError::unexpected(
                    "an addressable lvalue",
                    Ast::Empty,
                ));
            }
            Ok(node(ExprKind::AddressOf(Box::new(expr))))
        }
        Ast::Assign { name, value } => Ok(node(ExprKind::Assign {
            target: Box::new(node(ExprKind::Variable(name))),
            value: Box::new(to_expr(*value)?),
        })),
        Ast::AssignExpr { target, value } => {
            let target = to_expr(*target)?;
            if !is_lvalue(&target) {
                return Err(ConvertError::unexpected("an assignable lvalue", Ast::Empty));
            }
            Ok(node(ExprKind::Assign {
                target: Box::new(target),
                value: Box::new(to_expr(*value)?),
            }))
        }
        Ast::CompoundAssign { op, target, value } => {
            let target = to_expr(*target)?;
            if !is_lvalue(&target) {
                return Err(ConvertError::unexpected("an assignable lvalue", Ast::Empty));
            }
            Ok(node(ExprKind::CompoundAssign {
                op: to_compound_assign_op(&op)?,
                target: Box::new(target),
                value: Box::new(to_expr(*value)?),
            }))
        }
        Ast::PrefixUpdate { op, expr } => {
            let expr = to_expr(*expr)?;
            if !is_lvalue(&expr) {
                return Err(ConvertError::unexpected("an updatable lvalue", Ast::Empty));
            }
            Ok(node(ExprKind::PrefixUpdate {
                op: to_update_op(&op)?,
                expr: Box::new(expr),
            }))
        }
        Ast::PostfixUpdate { op, expr } => {
            let expr = to_expr(*expr)?;
            if !is_lvalue(&expr) {
                return Err(ConvertError::unexpected("an updatable lvalue", Ast::Empty));
            }
            Ok(node(ExprKind::PostfixUpdate {
                op: to_update_op(&op)?,
                expr: Box::new(expr),
            }))
        }
        other => Err(ConvertError::unexpected("an expression", other)),
    }
}

fn to_type(name: &str) -> Type {
    if let Some(inner) = name.strip_suffix('*') {
        return Type::Pointer(Box::new(to_type(inner)));
    }
    match name {
        "void" => Type::Void,
        "int" => Type::Int,
        "float" => Type::Float,
        "string" => Type::String,
        "bool" => Type::Bool,
        other => Type::Named(other.to_string()),
    }
}

fn to_binary_op(op: &str) -> Result<BinaryOp, ConvertError> {
    match op {
        "+" => Ok(BinaryOp::Add),
        "-" => Ok(BinaryOp::Sub),
        "*" => Ok(BinaryOp::Mul),
        "/" => Ok(BinaryOp::Div),
        "%" => Ok(BinaryOp::Mod),
        "==" => Ok(BinaryOp::Eq),
        "!=" => Ok(BinaryOp::Ne),
        "<" => Ok(BinaryOp::Lt),
        "<=" => Ok(BinaryOp::Le),
        ">" => Ok(BinaryOp::Gt),
        ">=" => Ok(BinaryOp::Ge),
        "&&" => Ok(BinaryOp::And),
        "||" => Ok(BinaryOp::Or),
        "&" => Ok(BinaryOp::BitAnd),
        "|" => Ok(BinaryOp::BitOr),
        "^" => Ok(BinaryOp::BitXor),
        other => Err(ConvertError::operator("binary", other)),
    }
}

fn to_unary_op(op: &str) -> Result<UnaryOp, ConvertError> {
    match op {
        "+" => Ok(UnaryOp::Pos),
        "-" => Ok(UnaryOp::Neg),
        "!" => Ok(UnaryOp::Not),
        "~" => Ok(UnaryOp::BitNot),
        other => Err(ConvertError::operator("unary", other)),
    }
}

fn to_compound_assign_op(op: &str) -> Result<CompoundAssignOp, ConvertError> {
    match op {
        "+=" => Ok(CompoundAssignOp::Add),
        "-=" => Ok(CompoundAssignOp::Sub),
        "*=" => Ok(CompoundAssignOp::Mul),
        "/=" => Ok(CompoundAssignOp::Div),
        other => Err(ConvertError::operator("compound assignment", other)),
    }
}

fn to_update_op(op: &str) -> Result<UpdateOp, ConvertError> {
    match op {
        "++" => Ok(UpdateOp::Inc),
        "--" => Ok(UpdateOp::Dec),
        other => Err(ConvertError::operator("update", other)),
    }
}

fn is_lvalue(expr: &ExprNode) -> bool {
    matches!(
        expr.kind,
        ExprKind::Variable(_)
            | ExprKind::Field { .. }
            | ExprKind::Index { .. }
            | ExprKind::Deref(_)
    )
}
