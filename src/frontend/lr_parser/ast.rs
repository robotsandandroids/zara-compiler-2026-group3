//! LR-specific abstract syntax tree.

use utils::Location;

#[derive(Debug, Clone, PartialEq, Default)]
pub enum Ast {
    #[default]
    Empty,
    EmptyStmt,

    At(Location, Box<Ast>),

    Program(Vec<Ast>),
    List(Vec<Ast>),
    Block(Vec<Ast>),

    Class {
        name: String,
        extends: Option<String>,
        fields: Vec<Ast>,
    },
    FieldDecl {
        ty: String,
        name: String,
    },
    Archetype {
        name: String,
        methods: Vec<Ast>,
    },
    Impl {
        target: String,
        archetype: Option<String>,
        methods: Vec<Ast>,
    },
    TypeAlias {
        name: String,
        ty: String,
    },
    TypeAliasStmt {
        name: String,
        ty: String,
    },
    VarDecl {
        ty: String,
        name: String,
        init: Option<Box<Ast>>,
    },
    VarDecls {
        ty: String,
        decls: Vec<Ast>,
    },
    Declarator {
        name: String,
        init: Option<Box<Ast>>,
    },
    Assign {
        name: String,
        value: Box<Ast>,
    },
    AssignExpr {
        target: Box<Ast>,
        value: Box<Ast>,
    },
    CompoundAssign {
        op: String,
        target: Box<Ast>,
        value: Box<Ast>,
    },
    PrefixUpdate {
        op: String,
        expr: Box<Ast>,
    },
    PostfixUpdate {
        op: String,
        expr: Box<Ast>,
    },
    ExprStmt(Box<Ast>),
    If {
        cond: Box<Ast>,
        then_branch: Box<Ast>,
        else_branch: Option<Box<Ast>>,
    },
    While {
        cond: Box<Ast>,
        body: Box<Ast>,
    },
    DoWhile {
        body: Box<Ast>,
        cond: Box<Ast>,
    },
    For {
        init: Box<Ast>,
        cond: Box<Ast>,
        update: Box<Ast>,
        body: Box<Ast>,
    },
    Return(Option<Box<Ast>>),
    Break,
    Continue,
    Function {
        ret: String,
        name: String,
        params: Vec<Ast>,
        body: Option<Box<Ast>>,
    },
    Param {
        ty: String,
        name: String,
    },

    Binary {
        op: String,
        left: Box<Ast>,
        right: Box<Ast>,
    },
    Unary {
        op: String,
        expr: Box<Ast>,
    },
    Deref(Box<Ast>),
    AddressOf(Box<Ast>),
    Call {
        callee: Box<Ast>,
        args: Vec<Ast>,
    },
    Field {
        object: Box<Ast>,
        name: String,
    },
    Index {
        array: Box<Ast>,
        index: Box<Ast>,
    },
    ArrayLit(Vec<Ast>),
    New {
        class: String,
        args: Vec<Ast>,
    },
    DynamicCast(Box<Ast>),
    SelfRef,

    Int(i64),
    Float(f64),
    Bool(bool),
    Str(String),
    Var(String),
    Type(String),
    Ident(String),
    OptExpr(Option<Box<Ast>>),
}

impl Ast {
    pub fn into_list(self) -> Vec<Ast> {
        match self {
            Ast::List(v) => v,
            _ => Vec::new(),
        }
    }

    pub fn into_ident(self) -> String {
        match self {
            Ast::Ident(s) => s,
            Ast::Type(s) => s,
            Ast::Var(s) => s,
            _ => String::new(),
        }
    }

    pub fn into_type(self) -> String {
        match self {
            Ast::Type(s) => s,
            Ast::Ident(s) => s,
            _ => String::new(),
        }
    }

    pub fn into_opt_expr(self) -> Option<Box<Ast>> {
        match self {
            Ast::OptExpr(o) => o,
            _ => None,
        }
    }

    pub fn at(line: usize, col: usize, inner: Ast) -> Ast {
        Ast::At(
            Location {
                row: line as u32,
                col: col as u32,
            },
            Box::new(inner),
        )
    }

    pub fn into_opt_ident(self) -> Option<String> {
        match self {
            Ast::Empty => None,
            other => Some(other.into_ident()),
        }
    }
}
