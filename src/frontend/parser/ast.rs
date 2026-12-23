use utils::Location;

#[derive(Debug, PartialEq, Clone)]
pub struct Node<K> {
    pub kind: K,
    pub pos: Location,
}

impl<K> Node<K> {
    pub fn new(kind: K, pos: Location) -> Self {
        Self { kind, pos }
    }
}

pub type Program = Vec<DeclNode>;
pub type DeclNode = Node<DeclKind>;
pub type FunctionNode = Node<FunctionDecl>;
pub type StmtNode = Node<StmtKind>;
pub type ExprNode = Node<ExprKind>;

#[derive(Debug, PartialEq, Clone)]
pub enum DeclKind {
    Function(FunctionDecl),
    Archetype(ArchetypeDecl),
    Class(ClassDecl),
    Impl(ImplDecl),
    TypeAlias { name: String, ty: Type },
}

#[derive(Debug, PartialEq, Clone)]
pub struct FunctionDecl {
    pub name: String,
    pub return_type: Type,
    pub params: Vec<Param>,
    /// `None` means this is a prototype ending in `;`.
    pub body: Option<StmtNode>,
}

#[derive(Debug, PartialEq, Clone)]
pub struct Param {
    pub ty: Type,
    pub name: String,
}

#[derive(Debug, PartialEq, Clone)]
pub struct ArchetypeDecl {
    pub name: String,
    pub methods: Vec<FunctionNode>,
}

#[derive(Debug, PartialEq, Clone)]
pub struct ClassDecl {
    pub name: String,
    pub extends: Option<String>,
    pub fields: Vec<FieldDecl>,
}

#[derive(Debug, PartialEq, Clone)]
pub struct FieldDecl {
    pub ty: Type,
    pub name: String,
}

#[derive(Debug, PartialEq, Clone)]
pub struct ImplDecl {
    pub target: String,
    pub archetype: Option<String>,
    pub methods: Vec<FunctionNode>,
}

#[derive(Debug, PartialEq, Clone)]
pub struct VarDeclarator {
    pub name: String,
    pub init: Option<ExprNode>,
}

#[derive(Debug, PartialEq, Clone)]
pub enum StmtKind {
    Empty,
    Break,
    Continue,
    Return(Option<ExprNode>),
    VarDecl {
        ty: Type,
        name: String,
        init: Option<ExprNode>,
    },
    VarDecls {
        ty: Type,
        decls: Vec<VarDeclarator>,
    },
    TypeAlias {
        name: String,
        ty: Type,
    },
    Expr(ExprNode),
    Block(Vec<StmtNode>),
    If {
        condition: ExprNode,
        then_branch: Box<StmtNode>,
        else_branch: Option<Box<StmtNode>>,
    },
    While {
        condition: ExprNode,
        body: Box<StmtNode>,
    },
    DoWhile {
        body: Box<StmtNode>,
        condition: ExprNode,
    },
    For {
        init: Option<Box<StmtNode>>,
        condition: Option<ExprNode>,
        update: Option<ExprNode>,
        body: Box<StmtNode>,
    },
}

#[derive(Debug, PartialEq, Clone)]
pub enum ExprKind {
    IntLit(i64),
    FloatLit(f64),
    StringLit(String),
    BoolLit(bool),
    Variable(String),
    Call {
        callee: Box<ExprNode>,
        args: Vec<ExprNode>,
    },
    Field {
        object: Box<ExprNode>,
        name: String,
    },
    SelfRef,
    New {
        class: String,
        args: Vec<ExprNode>,
    },
    DynamicCast(Box<ExprNode>),
    Deref(Box<ExprNode>),
    AddressOf(Box<ExprNode>),
    /// An array index expression such as `numbers[0]`.
    Index {
        array: Box<ExprNode>,
        index: Box<ExprNode>,
    },
    /// An array literal such as `[1, 2, 3]`.
    ArrayLit(Vec<ExprNode>),
    Assign {
        target: Box<ExprNode>,
        value: Box<ExprNode>,
    },
    CompoundAssign {
        op: CompoundAssignOp,
        target: Box<ExprNode>,
        value: Box<ExprNode>,
    },
    PrefixUpdate {
        op: UpdateOp,
        expr: Box<ExprNode>,
    },
    PostfixUpdate {
        op: UpdateOp,
        expr: Box<ExprNode>,
    },
    Binary {
        op: BinaryOp,
        left: Box<ExprNode>,
        right: Box<ExprNode>,
    },
    Unary {
        op: UnaryOp,
        expr: Box<ExprNode>,
    },
}

/// A type as it appears in a variable declaration.
#[derive(Debug, PartialEq, Clone)]
pub enum Type {
    Void,
    Int,
    Float,
    String,
    Bool,
    /// A user-defined type, such as a class or archetype name.
    Named(String),
    Pointer(Box<Type>),
    /// An array type. The size is `None` for unsized arrays such as `int[]`.
    Array(Box<Type>, Option<usize>),
}

#[derive(Debug, PartialEq, Clone, Copy)]
pub enum BinaryOp {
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

#[derive(Debug, PartialEq, Clone, Copy)]
pub enum UnaryOp {
    Pos,
    Neg,
    Not,
}

#[derive(Debug, PartialEq, Clone, Copy)]
pub enum CompoundAssignOp {
    Add,
    Sub,
    Mul,
    Div,
}

#[derive(Debug, PartialEq, Clone, Copy)]
pub enum UpdateOp {
    Inc,
    Dec,
}
