use crate::frontend::lexer::{LexError, Lexer, token::Token, token::TokenKind};
use crate::frontend::parser::ast::{
    ArchetypeDecl, BinaryOp, ClassDecl, CompoundAssignOp, DeclKind, DeclNode, ExprKind, ExprNode,
    FieldDecl, FunctionDecl, FunctionNode, ImplDecl, Node, Param, Program, StmtKind, StmtNode,
    Type, UnaryOp, UpdateOp, VarDeclarator,
};
use miette::{Diagnostic, NamedSource, SourceSpan};
use std::collections::VecDeque;
use thiserror::Error;
use utils::Location;

/// A bottom-up shift-reduce / LR-style parser(hihihi ^.^ ).
///
/// It uses the existing Zara lexer, then it parses with a shift-reduce engine:
/// 1. Expressions are parsed with an operator-precedence shift-reduce loop
///    (same mechanism used by LR parser generators to resolve expr conflicts).
/// 2. Statements/declarations are parsed by shift-reduce style productions
///    (recognize a right-hand side on the input/stack boundary, then reduce).
///
/// conditionals (`if`/`else`), loops (`while`), functions, classes, archetypes,
/// impl blocks, type aliases, calls/fields/new/dynamic_cast/self.

#[derive(Error, Debug, Diagnostic)]
pub enum ParseError {
    #[error("unexpected token")]
    #[diagnostic(code(bottom_up::unexpected_token))]
    UnexpectedToken {
        #[source_code]
        src: NamedSource<String>,
        #[label("unexpected token here")]
        span: SourceSpan,
    },
    #[error("unexpected end of file")]
    #[diagnostic(code(bottom_up::unexpected_eof))]
    UnexpectedEof {
        #[source_code]
        src: NamedSource<String>,
        #[label("input ends here")]
        span: SourceSpan,
    },
    #[error("invalid integer literal")]
    #[diagnostic(code(bottom_up::invalid_int))]
    InvalidInt {
        #[source_code]
        src: NamedSource<String>,
        #[label("this integer literal cannot be parsed as an `i64`")]
        span: SourceSpan,
    },
    #[error("invalid float literal")]
    #[diagnostic(code(bottom_up::invalid_float))]
    InvalidFloat {
        #[source_code]
        src: NamedSource<String>,
        #[label("this float literal cannot be parsed as an `f64`")]
        span: SourceSpan,
    },
    #[error("invalid array size")]
    #[diagnostic(
        code(bottom_up::invalid_array_size),
        help("use a non-negative array size that fits in a `usize`")
    )]
    InvalidArraySize {
        #[source_code]
        src: NamedSource<String>,
        #[label("this array size is not a valid `usize`")]
        span: SourceSpan,
    },

    #[error("{message}")]
    #[diagnostic(code(bottom_up::error))]
    Message {
        message: String,
        #[source_code]
        src: NamedSource<String>,
        #[label("here")]
        span: SourceSpan,
    },

    #[error(transparent)]
    #[diagnostic(transparent)]
    Lex(Box<LexError>),
}

impl From<LexError> for ParseError {
    fn from(err: LexError) -> Self {
        Self::Lex(Box::new(err))
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Step {
    pub action: String,
    pub stack: String,
    pub lookahead: String,
}

#[derive(Debug)]
pub struct ParseOutput {
    pub ast: Program,
    pub trace: Vec<Step>,
    pub conflicts: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Assoc {
    Left,
    Right,
    None,
}

fn precedence(op: &str) -> Option<(u8, Assoc)> {
    match op {
        "=" | "+=" | "-=" | "*=" | "/=" => Some((1, Assoc::Right)),
        "==" | "!=" | "<" | ">" | "<=" | ">=" => Some((2, Assoc::None)),
        "+" | "-" => Some((3, Assoc::Left)),
        "*" | "/" => Some((4, Assoc::Left)),
        _ => None,
    }
}

fn infix_op(kind: &TokenKind) -> Option<(&'static str, BinaryOp)> {
    match kind {
        TokenKind::Plus => Some(("+", BinaryOp::Add)),
        TokenKind::Minus => Some(("-", BinaryOp::Sub)),
        TokenKind::Star => Some(("*", BinaryOp::Mul)),
        TokenKind::Slash => Some(("/", BinaryOp::Div)),
        TokenKind::Equal => Some(("=", BinaryOp::Add)), // sentinel, handled specially
        TokenKind::PlusEqual => Some(("+=", BinaryOp::Add)),
        TokenKind::MinusEqual => Some(("-=", BinaryOp::Sub)),
        TokenKind::StarEqual => Some(("*=", BinaryOp::Mul)),
        TokenKind::SlashEqual => Some(("/=", BinaryOp::Div)),
        TokenKind::EqualEqual => Some(("==", BinaryOp::Eq)),
        TokenKind::BangEqual => Some(("!=", BinaryOp::Ne)),
        TokenKind::Less => Some(("<", BinaryOp::Lt)),
        TokenKind::Greater => Some((">", BinaryOp::Gt)),
        TokenKind::LessEqual => Some(("<=", BinaryOp::Le)),
        TokenKind::GreaterEqual => Some((">=", BinaryOp::Ge)),
        _ => None,
    }
}

/// Parse and also return the shift-reduce trace/conflicts (for demonstration).
pub fn parse_with_trace(source_name: &str, source: &str) -> Result<ParseOutput, ParseError> {
    let mut p = Parser::new(Lexer::new(source_name, source));
    let ast = p.parse_program_inner();
    if let Some(err) = p.lexer.take_error() {
        return Err(err.into());
    }
    let ast = ast?;
    Ok(ParseOutput {
        ast,
        trace: p.trace,
        conflicts: p.conflicts,
    })
}

struct Parser<'a> {
    lexer: Lexer<'a>,
    peeked: VecDeque<Token>,
    trace: Vec<Step>,
    conflicts: Vec<String>,
}

impl<'a> Parser<'a> {
    fn new(lexer: Lexer<'a>) -> Self {
        Self {
            lexer,
            peeked: VecDeque::new(),
            trace: Vec::new(),
            conflicts: Vec::new(),
        }
    }

    fn record(&mut self, action: impl Into<String>, stack: impl Into<String>) {
        let lookahead = self
            .peek_kind()
            .map(token_name)
            .unwrap_or_else(|| "EOF".to_string());
        self.trace.push(Step {
            action: action.into(),
            stack: stack.into(),
            lookahead,
        });
    }

    fn fill(&mut self, n: usize) {
        while self.peeked.len() < n {
            match self.lexer.next() {
                Some(t) => self.peeked.push_back(t),
                None => break,
            }
        }
    }

    fn peek_kind(&mut self) -> Option<TokenKind> {
        self.fill(1);
        self.peeked.front().map(|t| t.kind.clone())
    }

    fn peek_kind_at(&mut self, i: usize) -> Option<TokenKind> {
        self.fill(i + 1);
        self.peeked.get(i).map(|t| t.kind.clone())
    }

    fn next_token(&mut self) -> Option<Token> {
        self.fill(1);
        self.peeked.pop_front()
    }

    fn peek_pos(&mut self) -> Option<Location> {
        self.fill(1);
        self.peeked.front().map(|t| t.pos)
    }

    fn token_span(&self, token: &Token) -> SourceSpan {
        let src = &self.lexer.source()[token.offset..];
        let len = match &token.kind {
            TokenKind::String(s) => s.len() + 2,
            TokenKind::Int(s) | TokenKind::Float(s) | TokenKind::Ident(s) => s.len(),
            TokenKind::Illegal(c) => c.len_utf8(),
            TokenKind::Eof => 0,
            _ => src
                .char_indices()
                .take_while(|(_, c)| c.is_alphanumeric() || *c == '_')
                .last()
                .map(|(i, c)| i + c.len_utf8())
                .unwrap_or_else(|| src.chars().next().map_or(1, char::len_utf8)),
        };
        (token.offset, len).into()
    }

    fn unexpected_eof(&self) -> ParseError {
        ParseError::UnexpectedEof {
            src: self.lexer.named_source(),
            span: (self.lexer.source().len(), 0).into(),
        }
    }

    fn unexpected_token(&self, token: &Token) -> ParseError {
        ParseError::UnexpectedToken {
            src: self.lexer.named_source(),
            span: self.token_span(token),
        }
    }

    fn expect(&mut self, kind: TokenKind) -> Result<Token, ParseError> {
        let token = self.next_token().ok_or_else(|| self.unexpected_eof())?;
        if std::mem::discriminant(&token.kind) == std::mem::discriminant(&kind) {
            Ok(token)
        } else {
            Err(self.unexpected_token(&token))
        }
    }

    fn expect_ident(&mut self) -> Result<String, ParseError> {
        let token = self.next_token().ok_or_else(|| self.unexpected_eof())?;
        match token.kind {
            TokenKind::Ident(name) => Ok(name),
            _ => Err(self.unexpected_token(&token)),
        }
    }

    //  program or declarations

    fn parse_program_inner(&mut self) -> Result<Program, ParseError> {
        let mut decls = Vec::new();
        while let Some(kind) = self.peek_kind() {
            if kind == TokenKind::Eof {
                self.next_token();
                break;
            }
            // Full Zara programs start with declarations. If we see statement-style
            // input (e.g. a demo snippet), parse statements and wrap them in a
            // synthetic function so the same bottom-up engine can be demonstrated.
            if matches!(
                kind,
                TokenKind::Fn
                    | TokenKind::Archetype
                    | TokenKind::Class
                    | TokenKind::Impl
                    | TokenKind::Alias
            ) {
                decls.push(self.parse_declaration()?);
            } else if self.looks_like_var_decl()
                || matches!(
                    kind,
                    TokenKind::If
                        | TokenKind::While
                        | TokenKind::Do
                        | TokenKind::For
                        | TokenKind::Return
                        | TokenKind::Break
                        | TokenKind::Continue
                        | TokenKind::LBrace
                        | TokenKind::Ident(_)
                        | TokenKind::Int(_)
                        | TokenKind::Float(_)
                        | TokenKind::String(_)
                        | TokenKind::True
                        | TokenKind::False
                        | TokenKind::SelfKw
                        | TokenKind::New
                        | TokenKind::DynamicCast
                        | TokenKind::LParen
                        | TokenKind::LBrack
                        | TokenKind::Minus
                )
            {
                let pos = self.peek_pos().unwrap_or(Location { row: 0, col: 0 });
                let mut stmts = Vec::new();
                while let Some(k) = self.peek_kind() {
                    if k == TokenKind::Eof {
                        self.next_token();
                        break;
                    }
                    if matches!(
                        k,
                        TokenKind::Fn | TokenKind::Archetype | TokenKind::Class | TokenKind::Impl
                    ) {
                        break;
                    }
                    stmts.push(self.parse_statement()?);
                }
                self.record(
                    "reduce Stmt* -> synthetic main() (demo mode)",
                    format!("{} stmts", stmts.len()),
                );
                decls.push(Node::new(
                    DeclKind::Function(FunctionDecl {
                        name: "__demo__".to_string(),
                        return_type: Type::Void,
                        params: Vec::new(),
                        body: Some(Node::new(StmtKind::Block(stmts), pos)),
                    }),
                    pos,
                ));
            } else {
                decls.push(self.parse_declaration()?);
            }
        }
        self.record(
            "reduce Decl* EOF -> Program",
            format!("{} decls", decls.len()),
        );
        Ok(decls)
    }

    fn parse_declaration(&mut self) -> Result<DeclNode, ParseError> {
        match self.peek_kind() {
            Some(TokenKind::Fn) => {
                let f = self.parse_function()?;
                self.record("reduce FnDecl -> Decl", f.kind.name.clone());
                Ok(Node::new(DeclKind::Function(f.kind), f.pos))
            }
            Some(TokenKind::Archetype) => self.parse_archetype(),
            Some(TokenKind::Class) => self.parse_class(),
            Some(TokenKind::Impl) => self.parse_impl(),
            Some(TokenKind::Alias) => {
                let pos = self.peek_pos().unwrap_or(Location { row: 0, col: 0 });
                self.next_token(); // alias
                let name = self.expect_ident()?;
                self.expect(TokenKind::Equal)?;
                let ty = self.parse_type()?;
                self.expect(TokenKind::SemiColon)?;
                self.record("reduce alias name = Type ; -> Decl", &name);
                Ok(Node::new(DeclKind::TypeAlias { name, ty }, pos))
            }
            _ => {
                let tok = self.next_token().ok_or_else(|| self.unexpected_eof())?;
                Err(self.unexpected_token(&tok))
            }
        }
    }

    fn parse_function(&mut self) -> Result<FunctionNode, ParseError> {
        let fn_tok = self.expect(TokenKind::Fn)?;
        let return_type = self.parse_type()?;
        let name = self.expect_ident()?;
        self.expect(TokenKind::LParen)?;
        let params = self.parse_params()?;
        self.expect(TokenKind::RParen)?;
        let body = match self.peek_kind() {
            Some(TokenKind::SemiColon) => {
                self.next_token();
                self.record("reduce fn Type ident ( Params ) ; -> FnDecl", &name);
                None
            }
            Some(_) => {
                let stmt = self.parse_statement()?;
                self.record("reduce fn Type ident ( Params ) Stmt -> FnDecl", &name);
                Some(stmt)
            }
            None => return Err(self.unexpected_eof()),
        };
        Ok(Node::new(
            FunctionDecl {
                name,
                return_type,
                params,
                body,
            },
            fn_tok.pos,
        ))
    }

    fn parse_params(&mut self) -> Result<Vec<Param>, ParseError> {
        let mut params = Vec::new();
        if matches!(self.peek_kind(), Some(TokenKind::RParen)) {
            return Ok(params);
        }
        loop {
            let ty = self.parse_type()?;
            let name = self.expect_ident()?;
            params.push(Param { ty, name });
            if matches!(self.peek_kind(), Some(TokenKind::Comma)) {
                self.next_token();
            } else {
                break;
            }
        }
        Ok(params)
    }

    fn parse_archetype(&mut self) -> Result<DeclNode, ParseError> {
        let tok = self.expect(TokenKind::Archetype)?;
        let name = self.expect_ident()?;
        self.expect(TokenKind::LBrace)?;
        let mut methods = Vec::new();
        while !matches!(self.peek_kind(), Some(TokenKind::RBrace) | None) {
            if matches!(self.peek_kind(), Some(TokenKind::Eof)) {
                break;
            }
            methods.push(self.parse_function()?);
        }
        self.expect(TokenKind::RBrace)?;
        self.record("reduce archetype ident { Methods } -> Decl", &name);
        Ok(Node::new(
            DeclKind::Archetype(ArchetypeDecl { name, methods }),
            tok.pos,
        ))
    }

    fn parse_class(&mut self) -> Result<DeclNode, ParseError> {
        let tok = self.expect(TokenKind::Class)?;
        let name = self.expect_ident()?;
        let extends = if matches!(self.peek_kind(), Some(TokenKind::Extends)) {
            self.next_token();
            Some(self.expect_ident()?)
        } else {
            None
        };
        self.expect(TokenKind::LBrace)?;
        let mut fields = Vec::new();
        while !matches!(self.peek_kind(), Some(TokenKind::RBrace) | None) {
            if matches!(self.peek_kind(), Some(TokenKind::Eof)) {
                break;
            }
            let ty = self.parse_type()?;
            let fname = self.expect_ident()?;
            self.expect(TokenKind::SemiColon)?;
            fields.push(FieldDecl { ty, name: fname });
        }
        self.expect(TokenKind::RBrace)?;
        self.record("reduce class ident { Fields } -> Decl", &name);
        Ok(Node::new(
            DeclKind::Class(ClassDecl {
                name,
                extends,
                fields,
            }),
            tok.pos,
        ))
    }

    fn parse_impl(&mut self) -> Result<DeclNode, ParseError> {
        let tok = self.expect(TokenKind::Impl)?;
        let first = self.expect_ident()?;
        let (target, archetype) = if matches!(self.peek_kind(), Some(TokenKind::For)) {
            self.next_token();
            let target = self.expect_ident()?;
            (target, Some(first))
        } else {
            (first, None)
        };
        self.expect(TokenKind::LBrace)?;
        let mut methods = Vec::new();
        while !matches!(self.peek_kind(), Some(TokenKind::RBrace) | None) {
            if matches!(self.peek_kind(), Some(TokenKind::Eof)) {
                break;
            }
            methods.push(self.parse_function()?);
        }
        self.expect(TokenKind::RBrace)?;
        self.record("reduce impl ... { Methods } -> Decl", &target);
        Ok(Node::new(
            DeclKind::Impl(ImplDecl {
                target,
                archetype,
                methods,
            }),
            tok.pos,
        ))
    }

    // types

    fn parse_type(&mut self) -> Result<Type, ParseError> {
        let token = self.next_token().ok_or_else(|| self.unexpected_eof())?;
        let base = match &token.kind {
            TokenKind::VoidT => Type::Void,
            TokenKind::IntT => Type::Int,
            TokenKind::StringT => Type::String,
            TokenKind::FloatT => Type::Float,
            TokenKind::BoolT => Type::Bool,
            TokenKind::Ident(name) => Type::Named(name.clone()),
            _ => return Err(self.unexpected_token(&token)),
        };
        let mut ty = base;
        loop {
            if matches!(self.peek_kind(), Some(TokenKind::Star)) {
                self.next_token();
                ty = Type::Pointer(Box::new(ty));
            } else if matches!(self.peek_kind(), Some(TokenKind::LBrack))
                && matches!(self.peek_kind_at(1), Some(TokenKind::RBrack))
            {
                self.next_token();
                self.next_token();
                ty = Type::Array(Box::new(ty), None);
            } else if matches!(self.peek_kind(), Some(TokenKind::LBrack)) {
                // sized array type: int[10]
                self.next_token(); // [
                let size_tok = self.next_token().ok_or_else(|| self.unexpected_eof())?;
                let size = match &size_tok.kind {
                    TokenKind::Int(s) => {
                        s.parse::<usize>()
                            .map_err(|_| ParseError::InvalidArraySize {
                                src: self.lexer.named_source(),
                                span: self.token_span(&size_tok),
                            })?
                    }
                    _ => return Err(self.unexpected_token(&size_tok)),
                };
                self.expect(TokenKind::RBrack)?;
                ty = Type::Array(Box::new(ty), Some(size));
            } else {
                break;
            }
        }
        Ok(ty)
    }

    fn can_start_type(kind: &TokenKind) -> bool {
        matches!(
            kind,
            TokenKind::VoidT
                | TokenKind::IntT
                | TokenKind::StringT
                | TokenKind::FloatT
                | TokenKind::BoolT
                | TokenKind::Ident(_)
        )
    }

    fn looks_like_var_decl(&mut self) -> bool {
        let Some(kind0) = self.peek_kind_at(0) else {
            return false;
        };
        if !Self::can_start_type(&kind0) {
            return false;
        }
        let mut i = 1usize;
        loop {
            match self.peek_kind_at(i) {
                Some(TokenKind::Star) => i += 1,
                Some(TokenKind::LBrack) => {
                    i += 1;
                    if matches!(self.peek_kind_at(i), Some(TokenKind::Int(_))) {
                        i += 1;
                    }
                    if !matches!(self.peek_kind_at(i), Some(TokenKind::RBrack)) {
                        return false;
                    }
                    i += 1;
                }
                _ => break,
            }
        }
        matches!(self.peek_kind_at(i), Some(TokenKind::Ident(_)))
            && matches!(
                self.peek_kind_at(i + 1),
                Some(TokenKind::SemiColon | TokenKind::Equal | TokenKind::Comma)
            )
    }

    // statements

    fn parse_block(&mut self) -> Result<StmtNode, ParseError> {
        let lbrace = self.expect(TokenKind::LBrace)?;
        self.record("shift {", "{");
        let mut stmts = Vec::new();
        while !matches!(self.peek_kind(), Some(TokenKind::RBrace) | None) {
            if matches!(self.peek_kind(), Some(TokenKind::Eof)) {
                break;
            }
            if matches!(self.peek_kind(), Some(TokenKind::SemiColon)) {
                let tok = self.next_token().unwrap();
                stmts.push(Node::new(StmtKind::Empty, tok.pos));
                continue;
            }
            stmts.push(self.parse_statement()?);
        }
        self.expect(TokenKind::RBrace)?;
        self.record(
            "reduce { Stmt* } -> Block",
            format!("{} stmts", stmts.len()),
        );
        Ok(Node::new(StmtKind::Block(stmts), lbrace.pos))
    }

    fn parse_statement(&mut self) -> Result<StmtNode, ParseError> {
        match self.peek_kind() {
            Some(TokenKind::SemiColon) => {
                let tok = self.next_token().unwrap();
                Ok(Node::new(StmtKind::Empty, tok.pos))
            }
            Some(TokenKind::LBrace) => self.parse_block(),
            Some(TokenKind::If) => self.parse_if(),
            Some(TokenKind::While) => self.parse_while(),
            Some(TokenKind::Do) => self.parse_do_while(),
            Some(TokenKind::For) => self.parse_for(),
            Some(TokenKind::Return) => self.parse_return(),
            Some(TokenKind::Break) => {
                let tok = self.expect(TokenKind::Break)?;
                self.expect(TokenKind::SemiColon)?;
                Ok(Node::new(StmtKind::Break, tok.pos))
            }
            Some(TokenKind::Continue) => {
                let tok = self.expect(TokenKind::Continue)?;
                self.expect(TokenKind::SemiColon)?;
                Ok(Node::new(StmtKind::Continue, tok.pos))
            }
            Some(TokenKind::Alias) => {
                let pos = self.peek_pos().unwrap_or(Location { row: 0, col: 0 });
                self.next_token();
                let name = self.expect_ident()?;
                self.expect(TokenKind::Equal)?;
                let ty = self.parse_type()?;
                self.expect(TokenKind::SemiColon)?;
                self.record("reduce alias ... ; -> Stmt", &name);
                Ok(Node::new(StmtKind::TypeAlias { name, ty }, pos))
            }
            _ if self.looks_like_var_decl() => self.parse_var_decl(),
            _ => self.parse_expr_stmt(),
        }
    }

    fn parse_var_decl(&mut self) -> Result<StmtNode, ParseError> {
        let pos = self.peek_pos().unwrap_or(Location { row: 0, col: 0 });
        let ty = self.parse_type()?;
        let mut decls = Vec::new();

        loop {
            let name = self.expect_ident()?;
            let init = if matches!(self.peek_kind(), Some(TokenKind::Equal)) {
                self.next_token();
                Some(self.parse_expression()?)
            } else {
                None
            };
            decls.push(VarDeclarator { name, init });

            if matches!(self.peek_kind(), Some(TokenKind::Comma)) {
                self.next_token();
            } else {
                break;
            }
        }

        self.expect(TokenKind::SemiColon)?;
        let kind = if decls.len() == 1 {
            let decl = decls.pop().expect("single declarator");
            self.record("reduce Type ident (= Expr)? ; -> VarDecl", &decl.name);
            StmtKind::VarDecl {
                ty,
                name: decl.name,
                init: decl.init,
            }
        } else {
            let names: Vec<_> = decls.iter().map(|d| d.name.as_str()).collect();
            self.record("reduce Type Declarators ; -> VarDecls", names.join(", "));
            StmtKind::VarDecls { ty, decls }
        };
        Ok(Node::new(kind, pos))
    }

    fn parse_return(&mut self) -> Result<StmtNode, ParseError> {
        let tok = self.expect(TokenKind::Return)?;
        let expr = self.parse_expression()?;
        self.expect(TokenKind::SemiColon)?;
        self.record("reduce return Expr ; -> Stmt", "return");
        Ok(Node::new(StmtKind::Return(expr), tok.pos))
    }

    fn parse_expr_stmt(&mut self) -> Result<StmtNode, ParseError> {
        let pos = self.peek_pos().unwrap_or(Location { row: 0, col: 0 });
        let expr = self.parse_expression()?;
        self.expect(TokenKind::SemiColon)?;
        self.record("reduce Expr ; -> ExprStmt", "expr;");
        Ok(Node::new(StmtKind::Expr(expr), pos))
    }

    fn parse_if(&mut self) -> Result<StmtNode, ParseError> {
        let tok = self.expect(TokenKind::If)?;
        self.record("shift if", "if");
        self.expect(TokenKind::LParen)?;
        let condition = self.parse_expression()?;
        self.expect(TokenKind::RParen)?;
        self.record("shift if ( Expr )", "if (expr)");
        let then_branch = Box::new(self.parse_statement()?);

        // Dangling-else ambiguity: shift/reduce conflict resolved by SHIFT
        // (bind else to nearest if).
        let else_branch = if matches!(self.peek_kind(), Some(TokenKind::Else)) {
            self.conflicts.push(
                "shift/reduce conflict on 'else' (dangling else): resolved by SHIFT (bind else to nearest if)".to_string(),
            );
            self.record(
                "conflict on 'else': shift/reduce -> SHIFT (dangling-else resolution)",
                "if (expr) stmt",
            );
            self.next_token(); // else
            Some(Box::new(self.parse_statement()?))
        } else {
            None
        };
        self.record("reduce if (Expr) Stmt (else Stmt)? -> If", "if");
        Ok(Node::new(
            StmtKind::If {
                condition,
                then_branch,
                else_branch,
            },
            tok.pos,
        ))
    }

    fn parse_while(&mut self) -> Result<StmtNode, ParseError> {
        let tok = self.expect(TokenKind::While)?;
        self.record("shift while", "while");
        self.expect(TokenKind::LParen)?;
        let condition = self.parse_expression()?;
        self.expect(TokenKind::RParen)?;
        self.record("shift while ( Expr )", "while (expr)");
        let body = Box::new(self.parse_statement()?);
        self.record("reduce while (Expr) Stmt -> While", "while");
        Ok(Node::new(StmtKind::While { condition, body }, tok.pos))
    }

    fn parse_do_while(&mut self) -> Result<StmtNode, ParseError> {
        let tok = self.expect(TokenKind::Do)?;
        self.record("shift do", "do");
        let body = Box::new(self.parse_statement()?);
        self.expect(TokenKind::While)?;
        self.expect(TokenKind::LParen)?;
        let condition = self.parse_expression()?;
        self.expect(TokenKind::RParen)?;
        self.expect(TokenKind::SemiColon)?;
        self.record("reduce do Stmt while (Expr) ; -> DoWhile", "do-while");
        Ok(Node::new(StmtKind::DoWhile { body, condition }, tok.pos))
    }

    fn parse_for(&mut self) -> Result<StmtNode, ParseError> {
        let tok = self.expect(TokenKind::For)?;
        self.record("shift for", "for");
        self.expect(TokenKind::LParen)?;

        let init = if matches!(self.peek_kind(), Some(TokenKind::SemiColon)) {
            self.next_token();
            None
        } else if self.looks_like_var_decl() {
            Some(Box::new(self.parse_var_decl()?))
        } else {
            let expr = self.parse_expression()?;
            let pos = expr.pos;
            self.expect(TokenKind::SemiColon)?;
            Some(Box::new(Node::new(StmtKind::Expr(expr), pos)))
        };

        let condition = if matches!(self.peek_kind(), Some(TokenKind::SemiColon)) {
            None
        } else {
            Some(self.parse_expression()?)
        };
        self.expect(TokenKind::SemiColon)?;

        let increment = if matches!(self.peek_kind(), Some(TokenKind::RParen)) {
            None
        } else {
            Some(self.parse_expression()?)
        };
        self.expect(TokenKind::RParen)?;
        self.record("shift for (init; cond; incr)", "for (...)");

        let body = Box::new(self.parse_statement()?);
        self.record("reduce for (Init; Cond; Incr) Stmt -> For", "for");
        Ok(Node::new(
            StmtKind::For {
                init,
                condition,
                update: increment,
                body,
            },
            tok.pos,
        ))
    }

    // expressions (shift-reduce)

    fn parse_expression(&mut self) -> Result<ExprNode, ParseError> {
        let mut values: Vec<ExprNode> = Vec::new();
        let mut ops: Vec<(&'static str, BinaryOp)> = Vec::new();
        let mut expect_operand = true;

        loop {
            if expect_operand {
                // prefix / primary
                if matches!(
                    self.peek_kind(),
                    Some(
                        TokenKind::Plus
                            | TokenKind::Minus
                            | TokenKind::PlusPlus
                            | TokenKind::MinusMinus
                            | TokenKind::Star
                            | TokenKind::Amp
                    )
                ) {
                    let tok = self.next_token().unwrap();
                    let operand = self.parse_postfix_primary()?;
                    let expr = match tok.kind {
                        TokenKind::Plus => {
                            self.record("reduce + Primary -> Unary", "pos");
                            Node::new(
                                ExprKind::Unary {
                                    op: UnaryOp::Pos,
                                    expr: Box::new(operand),
                                },
                                tok.pos,
                            )
                        }
                        TokenKind::Minus => {
                            self.record("reduce - Primary -> Unary", "neg");
                            Node::new(
                                ExprKind::Unary {
                                    op: UnaryOp::Neg,
                                    expr: Box::new(operand),
                                },
                                tok.pos,
                            )
                        }
                        TokenKind::Star => {
                            self.record("reduce * Primary -> Deref", "deref");
                            Node::new(ExprKind::Deref(Box::new(operand)), tok.pos)
                        }
                        TokenKind::Amp => {
                            if !is_lvalue(&operand) {
                                return Err(ParseError::Message {
                                    message: "invalid address-of target".to_string(),
                                    src: self.lexer.named_source(),
                                    span: (tok.offset, tok.end_offset - tok.offset).into(),
                                });
                            }
                            self.record("reduce & Primary -> AddressOf", "addr");
                            Node::new(ExprKind::AddressOf(Box::new(operand)), tok.pos)
                        }
                        TokenKind::PlusPlus | TokenKind::MinusMinus => {
                            if !is_lvalue(&operand) {
                                return Err(ParseError::Message {
                                    message: "invalid update target".to_string(),
                                    src: self.lexer.named_source(),
                                    span: (tok.offset, tok.end_offset - tok.offset).into(),
                                });
                            }
                            let op = if tok.kind == TokenKind::PlusPlus {
                                UpdateOp::Inc
                            } else {
                                UpdateOp::Dec
                            };
                            self.record("reduce ++/-- Primary -> PrefixUpdate", "prefix_update");
                            Node::new(
                                ExprKind::PrefixUpdate {
                                    op,
                                    expr: Box::new(operand),
                                },
                                tok.pos,
                            )
                        }
                        _ => unreachable!(),
                    };
                    values.push(expr);
                    expect_operand = false;
                    continue;
                }
                let primary = self.parse_postfix_primary()?;
                values.push(primary);
                expect_operand = false;
            } else {
                // postfix? (already consumed in primary) so look for infix
                let Some(kind) = self.peek_kind() else {
                    break;
                };
                let Some((op_str, op_bin)) = infix_op(&kind) else {
                    break;
                };
                // assignment is special in AST (Assign node) but still uses precedence
                let (in_prec, in_assoc) = precedence(op_str).unwrap();

                while let Some(&(top_str, _)) = ops.last() {
                    let (top_prec, top_assoc) = precedence(top_str).unwrap();
                    if top_prec == in_prec && matches!(in_assoc, Assoc::None) {
                        let tok = self.next_token().unwrap();
                        return Err(ParseError::Message {
                            message: "comparison operators cannot be chained".to_string(),
                            src: self.lexer.named_source(),
                            span: (tok.offset, tok.end_offset - tok.offset).into(),
                        });
                    }
                    let should_reduce = top_prec > in_prec
                        || (top_prec == in_prec && matches!(top_assoc, Assoc::Left));
                    if should_reduce {
                        self.reduce_binary(&mut values, &mut ops)?;
                    } else {
                        if top_prec == in_prec && matches!(in_assoc, Assoc::Right) {
                            self.conflicts.push(format!(
                                "shift/reduce conflict on '{op_str}': resolved by SHIFT (right-associative)"
                            ));
                            self.record(
                                format!(
                                    "conflict on '{op_str}': shift/reduce -> SHIFT (right-assoc)"
                                ),
                                expr_stack(&values, &ops),
                            );
                        }
                        break;
                    }
                }

                // SHIFT operator
                let op_tok = self.next_token().unwrap();
                self.record(
                    format!("shift operator '{op_str}'"),
                    expr_stack(&values, &ops),
                );
                ops.push((op_str, if op_str == "=" { BinaryOp::Eq } else { op_bin }));
                // mark position for assignment node via a sentinel? we'll use pos of left at reduce time.
                let _ = op_tok;
                expect_operand = true;
            }
        }

        while !ops.is_empty() {
            self.reduce_binary(&mut values, &mut ops)?;
        }

        if values.len() != 1 {
            return Err(ParseError::Message {
                message: format!("invalid expression ({} values left)", values.len()),
                src: self.lexer.named_source(),
                span: (self.lexer.source().len(), 0).into(),
            });
        }
        Ok(values.pop().unwrap())
    }

    fn reduce_binary(
        &mut self,
        values: &mut Vec<ExprNode>,
        ops: &mut Vec<(&'static str, BinaryOp)>,
    ) -> Result<(), ParseError> {
        let (op_str, op_bin) = ops.pop().ok_or_else(|| ParseError::Message {
            message: "reduce with empty operator stack".to_string(),
            src: self.lexer.named_source(),
            span: (self.lexer.source().len(), 0).into(),
        })?;
        if values.len() < 2 {
            return Err(ParseError::Message {
                message: "reduce with insufficient values".to_string(),
                src: self.lexer.named_source(),
                span: (self.lexer.source().len(), 0).into(),
            });
        }
        let right = values.pop().unwrap();
        let left = values.pop().unwrap();
        let pos = left.pos;
        let node = if op_str == "=" {
            if !is_lvalue(&left) {
                return Err(ParseError::Message {
                    message: "invalid assignment target".to_string(),
                    src: self.lexer.named_source(),
                    span: (self.lexer.source().len(), 0).into(),
                });
            }
            self.record("reduce Expr = Expr -> Assign", "assign");
            Node::new(
                ExprKind::Assign {
                    target: Box::new(left),
                    value: Box::new(right),
                },
                pos,
            )
        } else if let Some(comp_op) = match op_str {
            "+=" => Some(CompoundAssignOp::Add),
            "-=" => Some(CompoundAssignOp::Sub),
            "*=" => Some(CompoundAssignOp::Mul),
            "/=" => Some(CompoundAssignOp::Div),
            _ => None,
        } {
            if !is_lvalue(&left) {
                return Err(ParseError::Message {
                    message: "invalid compound assignment target".to_string(),
                    src: self.lexer.named_source(),
                    span: (self.lexer.source().len(), 0).into(),
                });
            }
            self.record(
                format!("reduce Expr {op_str} Expr -> CompoundAssign"),
                op_str,
            );
            Node::new(
                ExprKind::CompoundAssign {
                    op: comp_op,
                    target: Box::new(left),
                    value: Box::new(right),
                },
                pos,
            )
        } else {
            self.record(format!("reduce Expr {op_str} Expr -> Expr"), op_str);
            Node::new(
                ExprKind::Binary {
                    op: op_bin,
                    left: Box::new(left),
                    right: Box::new(right),
                },
                pos,
            )
        };
        values.push(node);
        Ok(())
    }

    fn parse_postfix_primary(&mut self) -> Result<ExprNode, ParseError> {
        let mut expr = self.parse_primary()?;
        loop {
            match self.peek_kind() {
                Some(TokenKind::Dot) => {
                    self.next_token();
                    let name = self.expect_ident()?;
                    let pos = expr.pos;
                    expr = Node::new(
                        ExprKind::Field {
                            object: Box::new(expr),
                            name,
                        },
                        pos,
                    );
                    self.record("reduce Postfix . ident -> Field", "field");
                }
                Some(TokenKind::LParen) => {
                    self.next_token();
                    let args = self.parse_args()?;
                    self.expect(TokenKind::RParen)?;
                    let pos = expr.pos;
                    expr = Node::new(
                        ExprKind::Call {
                            callee: Box::new(expr),
                            args,
                        },
                        pos,
                    );
                    self.record("reduce Postfix ( Args ) -> Call", "call");
                }
                Some(TokenKind::LBrack) => {
                    self.next_token();
                    let index = self.parse_expression()?;
                    self.expect(TokenKind::RBrack)?;
                    let pos = expr.pos;
                    expr = Node::new(
                        ExprKind::Index {
                            array: Box::new(expr),
                            index: Box::new(index),
                        },
                        pos,
                    );
                    self.record("reduce Postfix [ Expr ] -> Index", "index");
                }
                Some(TokenKind::PlusPlus | TokenKind::MinusMinus) => {
                    let tok = self.next_token().unwrap();
                    if !is_lvalue(&expr) {
                        return Err(ParseError::Message {
                            message: "invalid update target".to_string(),
                            src: self.lexer.named_source(),
                            span: (tok.offset, tok.end_offset - tok.offset).into(),
                        });
                    }
                    let op = if tok.kind == TokenKind::PlusPlus {
                        UpdateOp::Inc
                    } else {
                        UpdateOp::Dec
                    };
                    let pos = expr.pos;
                    expr = Node::new(
                        ExprKind::PostfixUpdate {
                            op,
                            expr: Box::new(expr),
                        },
                        pos,
                    );
                    self.record("reduce Postfix ++/-- -> PostfixUpdate", "postfix_update");
                }
                _ => break,
            }
        }
        Ok(expr)
    }

    fn parse_args(&mut self) -> Result<Vec<ExprNode>, ParseError> {
        let mut args = Vec::new();
        if matches!(self.peek_kind(), Some(TokenKind::RParen)) {
            return Ok(args);
        }
        loop {
            args.push(self.parse_expression()?);
            if matches!(self.peek_kind(), Some(TokenKind::Comma)) {
                self.next_token();
            } else {
                break;
            }
        }
        Ok(args)
    }

    fn parse_primary(&mut self) -> Result<ExprNode, ParseError> {
        let token = self.next_token().ok_or_else(|| self.unexpected_eof())?;
        match token.kind {
            TokenKind::Int(ref s) => {
                let value = s.parse::<i64>().map_err(|_| ParseError::InvalidInt {
                    src: self.lexer.named_source(),
                    span: self.token_span(&token),
                })?;
                self.record(format!("shift int({value})"), "int");
                Ok(Node::new(ExprKind::IntLit(value), token.pos))
            }
            TokenKind::Float(ref s) => {
                let value = s.parse::<f64>().map_err(|_| ParseError::InvalidFloat {
                    src: self.lexer.named_source(),
                    span: self.token_span(&token),
                })?;
                self.record(format!("shift float({value})"), "float");
                Ok(Node::new(ExprKind::FloatLit(value), token.pos))
            }
            TokenKind::String(s) => {
                self.record("shift string", "string");
                Ok(Node::new(ExprKind::StringLit(s), token.pos))
            }
            TokenKind::True => Ok(Node::new(ExprKind::BoolLit(true), token.pos)),
            TokenKind::False => Ok(Node::new(ExprKind::BoolLit(false), token.pos)),
            TokenKind::Ident(name) => {
                self.record(format!("shift ident({name})"), &name);
                Ok(Node::new(ExprKind::Variable(name), token.pos))
            }
            TokenKind::SelfKw => {
                self.record("shift self", "self");
                Ok(Node::new(ExprKind::SelfRef, token.pos))
            }
            TokenKind::New => {
                let class = self.expect_ident()?;
                self.expect(TokenKind::LParen)?;
                let args = self.parse_args()?;
                self.expect(TokenKind::RParen)?;
                self.record("reduce new ident ( Args ) -> Expr", &class);
                Ok(Node::new(ExprKind::New { class, args }, token.pos))
            }
            TokenKind::DynamicCast => {
                self.expect(TokenKind::LParen)?;
                let expr = self.parse_expression()?;
                self.expect(TokenKind::RParen)?;
                self.record("reduce dynamic_cast ( Expr ) -> Expr", "dynamic_cast");
                Ok(Node::new(ExprKind::DynamicCast(Box::new(expr)), token.pos))
            }
            TokenKind::LParen => {
                let expr = self.parse_expression()?;
                self.expect(TokenKind::RParen)?;
                self.record("reduce ( Expr ) -> Expr", "(expr)");
                Ok(expr)
            }
            TokenKind::LBrack => {
                let mut elements = Vec::new();
                if !matches!(self.peek_kind(), Some(TokenKind::RBrack)) {
                    loop {
                        elements.push(self.parse_expression()?);
                        if matches!(self.peek_kind(), Some(TokenKind::Comma)) {
                            self.next_token();
                        } else {
                            break;
                        }
                    }
                }
                self.expect(TokenKind::RBrack)?;
                self.record("reduce [ Elements ] -> ArrayLit", "array");
                Ok(Node::new(ExprKind::ArrayLit(elements), token.pos))
            }
            _ => Err(self.unexpected_token(&token)),
        }
    }
}

fn token_name(kind: TokenKind) -> String {
    match kind {
        TokenKind::Ident(s) => format!("ident({s})"),
        TokenKind::Int(s) => format!("int({s})"),
        TokenKind::Float(s) => format!("float({s})"),
        TokenKind::String(_) => "string".to_string(),
        TokenKind::BoolT => "bool_t".to_string(),
        TokenKind::True => "true".to_string(),
        TokenKind::False => "false".to_string(),
        TokenKind::Eof => "EOF".to_string(),
        TokenKind::LParen => "(".into(),
        TokenKind::RParen => ")".into(),
        TokenKind::LBrace => "{".into(),
        TokenKind::RBrace => "}".into(),
        TokenKind::SemiColon => ";".into(),
        TokenKind::Comma => ",".into(),
        TokenKind::Dot => ".".into(),
        TokenKind::Plus => "+".into(),
        TokenKind::Minus => "-".into(),
        TokenKind::Star => "*".into(),
        TokenKind::Slash => "/".into(),
        TokenKind::Equal => "=".into(),
        TokenKind::EqualEqual => "==".into(),
        TokenKind::BangEqual => "!=".into(),
        TokenKind::Less => "<".into(),
        TokenKind::Greater => ">".into(),
        TokenKind::LessEqual => "<=".into(),
        TokenKind::GreaterEqual => ">=".into(),
        TokenKind::If => "if".into(),
        TokenKind::Else => "else".into(),
        TokenKind::While => "while".into(),
        TokenKind::Do => "do".into(),
        TokenKind::For => "for".into(),
        TokenKind::Fn => "fn".into(),
        TokenKind::Return => "return".into(),
        TokenKind::Break => "break".into(),
        TokenKind::Continue => "continue".into(),
        TokenKind::Class => "class".into(),
        TokenKind::New => "new".into(),
        TokenKind::SelfKw => "self".into(),
        TokenKind::IntT => "int_t".into(),
        TokenKind::FloatT => "float_t".into(),
        TokenKind::StringT => "string_t".into(),
        TokenKind::VoidT => "void_t".into(),
        TokenKind::LBrack => "[".into(),
        TokenKind::RBrack => "]".into(),
        other => format!("{other:?}"),
    }
}

fn expr_stack(values: &[ExprNode], ops: &[(&str, BinaryOp)]) -> String {
    let mut parts = Vec::new();
    for (i, v) in values.iter().enumerate() {
        parts.push(summarize_expr(v));
        if i < ops.len() {
            parts.push(ops[i].0.to_string());
        }
    }
    if parts.is_empty() {
        "<empty>".into()
    } else {
        parts.join(" ")
    }
}

fn summarize_expr(e: &ExprNode) -> String {
    match &e.kind {
        ExprKind::IntLit(n) => n.to_string(),
        ExprKind::FloatLit(n) => n.to_string(),
        ExprKind::StringLit(_) => "\"…\"".into(),
        ExprKind::BoolLit(value) => value.to_string(),
        ExprKind::ArrayLit(_) => "[...]".into(),
        ExprKind::Variable(s) => s.clone(),
        ExprKind::SelfRef => "self".into(),
        ExprKind::Binary { op, .. } => format!("(…{:?}…)", op),
        ExprKind::Assign { .. } => "(…=…)".into(),
        ExprKind::CompoundAssign { op, .. } => format!("(…{op:?}=…)"),
        ExprKind::PrefixUpdate { op, .. } => format!("({op:?}…)"),
        ExprKind::PostfixUpdate { op, .. } => format!("(…{op:?})"),
        ExprKind::Call { .. } => "call()".into(),
        ExprKind::Field { name, .. } => format!(".{name}"),
        ExprKind::Index { .. } => "index[]".into(),
        ExprKind::New { class, .. } => format!("new {class}"),
        ExprKind::DynamicCast(_) => "dynamic_cast".into(),
        ExprKind::Deref(_) => "(*…)".into(),
        ExprKind::AddressOf(_) => "(&…)".into(),
        ExprKind::Unary { .. } => "(-…)".into(),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_unary_plus_compound_assign_and_inc_dec() {
        let source =
            "fn void main() { int x = +1; x += 2; x -= 1; x *= 3; x /= 2; x++; x--; ++x; --x; }";
        let output = parse_with_trace("test", source).unwrap();
        assert_eq!(output.ast.len(), 1);
        assert!(parse_with_trace("test", "fn void main() { 1++; }").is_err());
        assert!(parse_with_trace("test", "fn void main() { ++1; }").is_err());
        assert!(parse_with_trace("test", "fn void main() { 1 += 2; }").is_err());
    }

    #[test]
    fn parses_multiple_declarators_in_stmt_and_for_init() {
        let source = "fn void main() { int a, b = 2; for (int i = 0, j = 0; i < 3; i = i + 1) {} }";
        let output = parse_with_trace("test", source).unwrap();
        assert_eq!(output.ast.len(), 1);
        assert!(parse_with_trace("test", "fn void main() { int a, ; }").is_err());
    }

    #[test]
    fn parses_pointer_deref_and_address_of() {
        let source = "fn void main() { Dog *d = &x; *d = 1; int y = *a * *b; }";
        let output = parse_with_trace("test", source).unwrap();
        assert_eq!(output.ast.len(), 1);
        assert!(parse_with_trace("test", "fn void main() { int p = &1; }").is_err());
        assert!(parse_with_trace("test", "fn void main() { 1 = 2; }").is_err());
        assert!(parse_with_trace("test", "fn void main() { a + b = 3; }").is_err());
        assert!(parse_with_trace("test", "fn void main() { foo() = 4; }").is_err());
        assert!(
            parse_with_trace(
                "test",
                "fn void main() { self.x = 1; arr[i] = 2; p.x = 3; }"
            )
            .is_ok()
        );
    }
}
