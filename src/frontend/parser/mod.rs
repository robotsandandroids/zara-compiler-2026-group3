#![allow(clippy::result_large_err)]

pub mod ast;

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

const PREFIX_BINDING_POWER: u8 = 9;

#[derive(Error, Debug, Diagnostic)]
pub enum ParseError {
    #[error("expected {expected}, found {found}")]
    #[diagnostic(
        code(parser::unexpected_token),
        help("this token cannot appear in this position")
    )]
    UnexpectedToken {
        expected: String,
        found: String,
        #[source_code]
        src: NamedSource<String>,
        #[label("expected {expected}, found {found}")]
        span: SourceSpan,
    },

    #[error("unexpected end of file")]
    #[diagnostic(
        code(parser::unexpected_eof),
        help("the parser expected more input to finish this statement")
    )]
    UnexpectedEof {
        #[source_code]
        src: NamedSource<String>,
        #[label("input ends here")]
        span: SourceSpan,
    },

    #[error("invalid integer literal")]
    #[diagnostic(
        code(parser::invalid_int),
        help("use an integer literal that fits in a 64-bit signed integer")
    )]
    InvalidInt {
        #[source_code]
        src: NamedSource<String>,
        #[label("this integer literal cannot be parsed as an `i64`")]
        span: SourceSpan,
    },

    #[error("invalid float literal")]
    #[diagnostic(
        code(parser::invalid_float),
        help("use a floating-point literal that can be represented as an `f64`")
    )]
    InvalidFloat {
        #[source_code]
        src: NamedSource<String>,
        #[label("this float literal cannot be parsed as an `f64`")]
        span: SourceSpan,
    },

    #[error("invalid array size")]
    #[diagnostic(
        code(parser::invalid_array_size),
        help("use a non-negative array size that fits in a `usize`")
    )]
    InvalidArraySize {
        #[source_code]
        src: NamedSource<String>,
        #[label("this array size is not a valid `usize`")]
        span: SourceSpan,
    },

    #[error("invalid assignment or update target")]
    #[diagnostic(
        code(parser::invalid_lvalue),
        help("expected a variable, field access, or array element")
    )]
    InvalidLvalue {
        #[source_code]
        src: NamedSource<String>,
        #[label("cannot assign to or update this expression")]
        span: SourceSpan,
    },

    #[error("comparison operators cannot be chained")]
    #[diagnostic(
        code(parser::chained_comparison),
        help("parenthesise one of the comparisons, e.g. `(a < b) < c`")
    )]
    ChainedComparison {
        #[source_code]
        src: NamedSource<String>,
        #[label("unexpected chained comparison operator")]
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

/// Parse a complete Zara source file into top-level declarations.
///
/// This is the recursive-descent counterpart to
/// [`crate::frontend::lr_parser::parse`]. Both entry points accept a source
/// name and source text and return the same [`Program`], so callers can switch
/// between them without other changes.
pub fn parse(source_name: &str, source: &str) -> Result<Program, ParseError> {
    let mut parser = Parser::new(Lexer::new(source_name, source));
    let result = parser.parse_program_inner();
    match parser.lexer.take_error() {
        Some(err) => Err(err.into()),
        None => result,
    }
}

/// Parse a complete Zara source file, recovering at declaration/statement boundaries
/// to report multiple syntax errors when possible.
pub fn parse_with_recovery(source_name: &str, source: &str) -> Result<Program, Vec<ParseError>> {
    let mut parser = Parser::new(Lexer::new(source_name, source));
    parser.recovering = true;
    let result = parser.parse_program_inner();
    if let Some(lex_err) = parser.lexer.take_error() {
        parser.errors.push(lex_err.into());
    }
    match result {
        Ok(program) if parser.errors.is_empty() => Ok(program),
        Ok(_) => Err(parser.errors),
        Err(err) => {
            parser.errors.push(err);
            Err(parser.errors)
        }
    }
}

struct Parser<'a> {
    lexer: Lexer<'a>,
    peeked: VecDeque<Token>,
    last_token_end: usize,
    recovering: bool,
    errors: Vec<ParseError>,
}

impl<'a> Parser<'a> {
    fn new(lexer: Lexer<'a>) -> Self {
        Self {
            lexer,
            peeked: VecDeque::new(),
            last_token_end: 0,
            recovering: false,
            errors: Vec::new(),
        }
    }

    fn fill_lookahead(&mut self, len: usize) {
        while self.peeked.len() < len {
            match self.lexer.next() {
                Some(token) => self.peeked.push_back(token),
                None => break,
            }
        }
    }

    fn peek_kind(&mut self) -> Option<TokenKind> {
        self.peek_kind_at(0)
    }

    fn peek_kind_at(&mut self, index: usize) -> Option<TokenKind> {
        self.fill_lookahead(index + 1);
        self.peeked.get(index).map(|token| token.kind.clone())
    }

    fn next_token(&mut self) -> Option<Token> {
        self.fill_lookahead(1);
        let token = self.peeked.pop_front();
        if let Some(ref t) = token {
            self.last_token_end = t.end_offset;
        }
        token
    }

    fn peek_offset(&mut self) -> Option<usize> {
        self.fill_lookahead(1);
        self.peeked.front().map(|token| token.offset)
    }

    fn span_from(&self, start: usize) -> SourceSpan {
        (start, self.last_token_end.saturating_sub(start)).into()
    }

    fn ensure_lvalue(&self, expr: &ExprNode, start: usize) -> Result<(), ParseError> {
        if is_lvalue(expr) {
            Ok(())
        } else {
            Err(ParseError::InvalidLvalue {
                src: self.lexer.named_source(),
                span: self.span_from(start),
            })
        }
    }

    fn peek_pos(&mut self) -> Option<Location> {
        self.fill_lookahead(1);
        self.peeked.front().map(|token| token.pos)
    }

    fn token_span(&self, token: &Token) -> SourceSpan {
        (token.offset, token.end_offset - token.offset).into()
    }

    fn unexpected_eof(&self) -> ParseError {
        ParseError::UnexpectedEof {
            src: self.lexer.named_source(),
            span: (self.lexer.source().len(), 0).into(),
        }
    }

    fn unexpected_token(&self, token: &Token, expected: impl Into<String>) -> ParseError {
        ParseError::UnexpectedToken {
            expected: expected.into(),
            found: format_token_kind(&token.kind),
            src: self.lexer.named_source(),
            span: self.token_span(token),
        }
    }

    fn synchronize_decl(&mut self) {
        while let Some(kind) = self.peek_kind() {
            match kind {
                TokenKind::Eof
                | TokenKind::Fn
                | TokenKind::Archetype
                | TokenKind::Class
                | TokenKind::Impl
                | TokenKind::Alias => break,
                TokenKind::SemiColon | TokenKind::RBrace => {
                    self.next_token();
                    break;
                }
                _ => {
                    self.next_token();
                }
            }
        }
    }

    fn synchronize_stmt(&mut self) {
        while let Some(kind) = self.peek_kind() {
            match kind {
                TokenKind::Eof | TokenKind::RBrace => break,
                TokenKind::SemiColon => {
                    self.next_token();
                    break;
                }
                TokenKind::If
                | TokenKind::While
                | TokenKind::Do
                | TokenKind::For
                | TokenKind::Return
                | TokenKind::Break
                | TokenKind::Continue
                | TokenKind::Alias => break,
                _ => {
                    self.next_token();
                }
            }
        }
    }

    fn parse_program_inner(&mut self) -> Result<Program, ParseError> {
        let mut declarations = Vec::new();
        while let Some(kind) = self.peek_kind() {
            if kind == TokenKind::Eof {
                self.next_token();
                break;
            }
            match self.parse_declaration() {
                Ok(decl) => declarations.push(decl),
                Err(err) if self.recovering => {
                    self.errors.push(err);
                    self.synchronize_decl();
                }
                Err(err) => return Err(err),
            }
        }
        Ok(declarations)
    }

    fn parse_declaration(&mut self) -> Result<DeclNode, ParseError> {
        match self.peek_kind() {
            Some(TokenKind::Fn) => {
                let function = self.parse_function_decl()?;
                Ok(Node::new(DeclKind::Function(function.kind), function.pos))
            }
            Some(TokenKind::Archetype) => self.parse_archetype_decl(),
            Some(TokenKind::Class) => self.parse_class_decl(),
            Some(TokenKind::Impl) => self.parse_impl_decl(),
            Some(TokenKind::Alias) => {
                let (pos, name, ty) = self.parse_type_alias_parts()?;
                Ok(Node::new(DeclKind::TypeAlias { name, ty }, pos))
            }
            _ => {
                let token = self.next_token().ok_or_else(|| self.unexpected_eof())?;
                Err(self.unexpected_token(&token, "a top-level declaration"))
            }
        }
    }

    fn parse_function_decl(&mut self) -> Result<FunctionNode, ParseError> {
        let fn_token = self.expect_token(TokenKind::Fn)?;
        let return_type = self.parse_type()?;
        let name = self.expect_ident()?;

        self.expect(TokenKind::LParen)?;
        let params = self.parse_params()?;
        self.expect(TokenKind::RParen)?;

        let body = match self.peek_kind() {
            Some(TokenKind::SemiColon) => {
                self.next_token();
                None
            }
            Some(_) => Some(self.parse_statement()?),
            None => return Err(self.unexpected_eof()),
        };

        Ok(Node::new(
            FunctionDecl {
                name,
                return_type,
                params,
                body,
            },
            fn_token.pos,
        ))
    }

    fn parse_archetype_decl(&mut self) -> Result<DeclNode, ParseError> {
        let archetype_token = self.expect_token(TokenKind::Archetype)?;
        let name = self.expect_ident()?;
        self.expect(TokenKind::LBrace)?;

        let mut methods = Vec::new();
        while !matches!(self.peek_kind(), Some(TokenKind::RBrace | TokenKind::Eof)) {
            methods.push(self.parse_function_decl()?);
        }
        self.expect(TokenKind::RBrace)?;

        Ok(Node::new(
            DeclKind::Archetype(ArchetypeDecl { name, methods }),
            archetype_token.pos,
        ))
    }

    fn parse_class_decl(&mut self) -> Result<DeclNode, ParseError> {
        let class_token = self.expect_token(TokenKind::Class)?;
        let name = self.expect_ident()?;

        let extends = if self.peek_kind() == Some(TokenKind::Extends) {
            self.next_token();
            Some(self.expect_ident()?)
        } else {
            None
        };

        self.expect(TokenKind::LBrace)?;
        let mut fields = Vec::new();
        while !matches!(self.peek_kind(), Some(TokenKind::RBrace | TokenKind::Eof)) {
            let ty = self.parse_type()?;
            let name = self.expect_ident()?;
            self.expect(TokenKind::SemiColon)?;
            fields.push(FieldDecl { ty, name });
        }
        self.expect(TokenKind::RBrace)?;

        Ok(Node::new(
            DeclKind::Class(ClassDecl {
                name,
                extends,
                fields,
            }),
            class_token.pos,
        ))
    }

    fn parse_impl_decl(&mut self) -> Result<DeclNode, ParseError> {
        let impl_token = self.expect_token(TokenKind::Impl)?;
        let first_name = self.expect_ident()?;

        // `impl Dog` implements methods on Dog. `impl Animal for Dog` implements
        // the Animal archetype on Dog, so the name after `for` is the target.
        let (target, archetype) = if self.peek_kind() == Some(TokenKind::For) {
            self.next_token();
            (self.expect_ident()?, Some(first_name))
        } else {
            (first_name, None)
        };

        self.expect(TokenKind::LBrace)?;
        let mut methods = Vec::new();
        while !matches!(self.peek_kind(), Some(TokenKind::RBrace | TokenKind::Eof)) {
            methods.push(self.parse_function_decl()?);
        }
        self.expect(TokenKind::RBrace)?;

        Ok(Node::new(
            DeclKind::Impl(ImplDecl {
                target,
                archetype,
                methods,
            }),
            impl_token.pos,
        ))
    }

    fn parse_params(&mut self) -> Result<Vec<Param>, ParseError> {
        let mut params = Vec::new();
        while self.peek_kind() != Some(TokenKind::RParen) {
            let ty = self.parse_type()?;
            let name = self.expect_ident()?;
            params.push(Param { ty, name });

            if self.peek_kind() != Some(TokenKind::Comma) {
                break;
            }
            self.next_token();
        }

        Ok(params)
    }

    fn parse_type(&mut self) -> Result<Type, ParseError> {
        let token = self.next_token().ok_or_else(|| self.unexpected_eof())?;
        let mut ty = match token.kind {
            TokenKind::VoidT => Type::Void,
            TokenKind::IntT => Type::Int,
            TokenKind::FloatT => Type::Float,
            TokenKind::StringT => Type::String,
            TokenKind::BoolT => Type::Bool,
            TokenKind::Ident(name) => Type::Named(name),
            _ => return Err(self.unexpected_token(&token, "a type")),
        };

        loop {
            match self.peek_kind() {
                Some(TokenKind::Star) => {
                    self.next_token();
                    ty = Type::Pointer(Box::new(ty));
                }
                Some(TokenKind::LBrack) => {
                    self.next_token();
                    let size = if self.peek_kind() == Some(TokenKind::RBrack) {
                        None
                    } else {
                        let size_token = self.next_token().ok_or_else(|| self.unexpected_eof())?;
                        let span = self.token_span(&size_token);
                        let size = match &size_token.kind {
                            TokenKind::Int(value) => {
                                crate::frontend::lexer::token::parse_usize_literal(value).map_err(
                                    |_| ParseError::InvalidArraySize {
                                        src: self.lexer.named_source(),
                                        span,
                                    },
                                )?
                            }
                            _ => return Err(self.unexpected_token(&size_token, "an array size")),
                        };
                        Some(size)
                    };
                    self.expect(TokenKind::RBrack)?;
                    ty = Type::Array(Box::new(ty), size);
                }
                _ => break,
            }
        }

        Ok(ty)
    }

    /// Returns true when the upcoming tokens can start a variable declaration.
    ///
    /// An identifier can also start an expression, so a user-defined type must
    /// be followed by another identifier (the variable name), optionally with
    /// pointer or array suffixes in between.
    fn looks_like_var_decl(&mut self) -> bool {
        match self.peek_kind() {
            Some(
                TokenKind::VoidT
                | TokenKind::IntT
                | TokenKind::FloatT
                | TokenKind::StringT
                | TokenKind::BoolT,
            ) => true,
            Some(TokenKind::Ident(_)) => {
                let mut index = 1;
                loop {
                    match self.peek_kind_at(index) {
                        Some(TokenKind::Star) => index += 1,
                        Some(TokenKind::LBrack) => {
                            index += 1;
                            if matches!(self.peek_kind_at(index), Some(TokenKind::Int(_))) {
                                index += 1;
                            }
                            if self.peek_kind_at(index) != Some(TokenKind::RBrack) {
                                return false;
                            }
                            index += 1;
                        }
                        _ => break,
                    }
                }
                matches!(self.peek_kind_at(index), Some(TokenKind::Ident(_)))
            }
            _ => false,
        }
    }

    fn parse_var_decl(&mut self) -> Result<StmtNode, ParseError> {
        let pos = self.peek_pos().ok_or_else(|| self.unexpected_eof())?;
        let ty = self.parse_type()?;
        let mut decls = Vec::new();

        loop {
            let name = self.expect_ident()?;
            let init = if self.peek_kind() == Some(TokenKind::Equal) {
                self.next_token();
                Some(self.parse_expr()?)
            } else {
                None
            };
            decls.push(VarDeclarator { name, init });

            if self.peek_kind() == Some(TokenKind::Comma) {
                self.next_token();
            } else {
                break;
            }
        }

        self.expect(TokenKind::SemiColon)?;
        let kind = if decls.len() == 1 {
            let decl = decls.pop().expect("single declarator");
            StmtKind::VarDecl {
                ty,
                name: decl.name,
                init: decl.init,
            }
        } else {
            StmtKind::VarDecls { ty, decls }
        };
        Ok(Node::new(kind, pos))
    }

    fn parse_type_alias_parts(&mut self) -> Result<(Location, String, Type), ParseError> {
        let alias_token = self.expect_token(TokenKind::Alias)?;
        let name = self.expect_ident()?;
        self.expect(TokenKind::Equal)?;
        let ty = self.parse_type()?;
        self.expect(TokenKind::SemiColon)?;
        Ok((alias_token.pos, name, ty))
    }

    fn parse_expr_stmt(&mut self) -> Result<StmtNode, ParseError> {
        let expr = self.parse_expr()?;
        let pos = expr.pos;
        self.expect(TokenKind::SemiColon)?;
        Ok(Node::new(StmtKind::Expr(expr), pos))
    }

    fn parse_return_stmt(&mut self, return_token: Token) -> Result<StmtNode, ParseError> {
        debug_assert!(return_token.kind == TokenKind::Return);
        let expr = if self.peek_kind() == Some(TokenKind::SemiColon) {
            None
        } else {
            Some(self.parse_expr()?)
        };
        self.expect(TokenKind::SemiColon)?;
        Ok(Node::new(StmtKind::Return(expr), return_token.pos))
    }

    fn parse_block_stmt(&mut self) -> Result<StmtNode, ParseError> {
        let brace = self.expect_token(TokenKind::LBrace)?;
        let mut stmts = Vec::new();
        self.parse_stmts_into(&mut stmts)?;
        self.expect(TokenKind::RBrace)?;
        Ok(Node::new(StmtKind::Block(stmts), brace.pos))
    }

    fn parse_if_stmt(&mut self) -> Result<StmtNode, ParseError> {
        let if_token = self.expect_token(TokenKind::If)?;
        self.expect(TokenKind::LParen)?;
        let condition = self.parse_expr()?;
        self.expect(TokenKind::RParen)?;

        let then_branch = Box::new(self.parse_statement()?);
        let else_branch = if self.peek_kind() == Some(TokenKind::Else) {
            self.next_token();
            Some(Box::new(self.parse_statement()?))
        } else {
            None
        };

        Ok(Node::new(
            StmtKind::If {
                condition,
                then_branch,
                else_branch,
            },
            if_token.pos,
        ))
    }

    fn parse_while_stmt(&mut self) -> Result<StmtNode, ParseError> {
        let while_token = self.expect_token(TokenKind::While)?;
        self.expect(TokenKind::LParen)?;
        let condition = self.parse_expr()?;
        self.expect(TokenKind::RParen)?;
        let body = Box::new(self.parse_statement()?);

        Ok(Node::new(
            StmtKind::While { condition, body },
            while_token.pos,
        ))
    }

    fn parse_do_while_stmt(&mut self) -> Result<StmtNode, ParseError> {
        let do_token = self.expect_token(TokenKind::Do)?;
        let body = Box::new(self.parse_statement()?);

        self.expect(TokenKind::While)?;
        self.expect(TokenKind::LParen)?;
        let condition = self.parse_expr()?;
        self.expect(TokenKind::RParen)?;
        self.expect(TokenKind::SemiColon)?;

        Ok(Node::new(
            StmtKind::DoWhile { body, condition },
            do_token.pos,
        ))
    }

    fn parse_for_stmt(&mut self) -> Result<StmtNode, ParseError> {
        let for_token = self.expect_token(TokenKind::For)?;
        self.expect(TokenKind::LParen)?;

        let init = if self.peek_kind() == Some(TokenKind::SemiColon) {
            self.next_token();
            None
        } else if self.looks_like_var_decl() {
            Some(Box::new(self.parse_var_decl()?))
        } else {
            Some(Box::new(self.parse_expr_stmt()?))
        };

        let condition = if self.peek_kind() == Some(TokenKind::SemiColon) {
            self.next_token();
            None
        } else {
            let condition = self.parse_expr()?;
            self.expect(TokenKind::SemiColon)?;
            Some(condition)
        };

        let update = if self.peek_kind() == Some(TokenKind::RParen) {
            None
        } else {
            Some(self.parse_expr()?)
        };

        self.expect(TokenKind::RParen)?;
        let body = Box::new(self.parse_statement()?);

        Ok(Node::new(
            StmtKind::For {
                init,
                condition,
                update,
                body,
            },
            for_token.pos,
        ))
    }

    fn parse_statement(&mut self) -> Result<StmtNode, ParseError> {
        match self.peek_kind() {
            Some(TokenKind::SemiColon) => {
                let token = self.next_token().expect("semicolon token was peeked");
                Ok(Node::new(StmtKind::Empty, token.pos))
            }
            Some(TokenKind::LBrace) => self.parse_block_stmt(),
            Some(TokenKind::If) => self.parse_if_stmt(),
            Some(TokenKind::While) => self.parse_while_stmt(),
            Some(TokenKind::Do) => self.parse_do_while_stmt(),
            Some(TokenKind::For) => self.parse_for_stmt(),
            Some(TokenKind::Return) => {
                let token = self.next_token().expect("return token was peeked");
                self.parse_return_stmt(token)
            }
            Some(TokenKind::Break) => {
                let token = self.next_token().expect("break token was peeked");
                self.expect(TokenKind::SemiColon)?;
                Ok(Node::new(StmtKind::Break, token.pos))
            }
            Some(TokenKind::Continue) => {
                let token = self.next_token().expect("continue token was peeked");
                self.expect(TokenKind::SemiColon)?;
                Ok(Node::new(StmtKind::Continue, token.pos))
            }
            Some(TokenKind::Alias) => {
                let (pos, name, ty) = self.parse_type_alias_parts()?;
                Ok(Node::new(StmtKind::TypeAlias { name, ty }, pos))
            }
            _ if self.looks_like_var_decl() => self.parse_var_decl(),
            _ => self.parse_expr_stmt(),
        }
    }

    fn parse_stmts_into(&mut self, stmts: &mut Vec<StmtNode>) -> Result<(), ParseError> {
        while let Some(kind) = self.peek_kind() {
            match kind {
                TokenKind::RBrace | TokenKind::Eof => break,
                TokenKind::SemiColon => {
                    self.next_token();
                }
                _ => match self.parse_statement() {
                    Ok(stmt) => stmts.push(stmt),
                    Err(err) if self.recovering => {
                        self.errors.push(err);
                        self.synchronize_stmt();
                    }
                    Err(err) => return Err(err),
                },
            }
        }
        Ok(())
    }

    #[cfg(test)]
    fn parse(&mut self) -> Vec<StmtNode> {
        let mut stmts = Vec::new();
        // TODO: handle these errors better
        let result = self.parse_stmts_into(&mut stmts);
        if let Some(err) = self.lexer.take_error() {
            panic!("lexical error in test input: {err:?}");
        }
        result.unwrap();
        stmts
    }

    fn parse_expr(&mut self) -> Result<ExprNode, ParseError> {
        self.parse_expr_bp(0)
    }

    fn parse_expr_bp(&mut self, min_bp: u8) -> Result<ExprNode, ParseError> {
        let lhs_start = self.peek_offset().unwrap_or(self.last_token_end);
        let mut lhs = self.parse_prefix()?;

        // Postfix operators bind tighter than any infix operator.
        loop {
            match self.peek_kind() {
                Some(TokenKind::LParen) => {
                    self.next_token();
                    let args = self.parse_arguments()?;
                    self.expect(TokenKind::RParen)?;
                    let pos = lhs.pos;
                    lhs = Node::new(
                        ExprKind::Call {
                            callee: Box::new(lhs),
                            args,
                        },
                        pos,
                    );
                }
                Some(TokenKind::Dot) => {
                    self.next_token();
                    let name = self.expect_ident()?;
                    let pos = lhs.pos;
                    lhs = Node::new(
                        ExprKind::Field {
                            object: Box::new(lhs),
                            name,
                        },
                        pos,
                    );
                }
                Some(TokenKind::LBrack) => {
                    self.next_token();
                    let index = self.parse_expr()?;
                    self.expect(TokenKind::RBrack)?;
                    let pos = lhs.pos;
                    lhs = Node::new(
                        ExprKind::Index {
                            array: Box::new(lhs),
                            index: Box::new(index),
                        },
                        pos,
                    );
                }
                Some(TokenKind::PlusPlus | TokenKind::MinusMinus) => {
                    self.ensure_lvalue(&lhs, lhs_start)?;
                    let op_token = self.next_token().expect("update token was peeked");
                    let op = match op_token.kind {
                        TokenKind::PlusPlus => UpdateOp::Inc,
                        TokenKind::MinusMinus => UpdateOp::Dec,
                        _ => unreachable!(),
                    };
                    let pos = lhs.pos;
                    lhs = Node::new(
                        ExprKind::PostfixUpdate {
                            op,
                            expr: Box::new(lhs),
                        },
                        pos,
                    );
                }
                _ => break,
            }
        }

        while let Some(kind) = self.peek_kind() {
            // Assignment is right-associative and lower precedence than all
            // binary operators, so only parse it at the outer expression level.
            if kind == TokenKind::Equal {
                if min_bp > 0 {
                    break;
                }
                self.ensure_lvalue(&lhs, lhs_start)?;
                self.next_token().expect("equal token was peeked");
                let value = self.parse_expr_bp(0)?;
                let pos = lhs.pos;
                lhs = Node::new(
                    ExprKind::Assign {
                        target: Box::new(lhs),
                        value: Box::new(value),
                    },
                    pos,
                );
                continue;
            }

            if let Some(op) = compound_assign_op(&kind) {
                if min_bp > 0 {
                    break;
                }
                self.ensure_lvalue(&lhs, lhs_start)?;
                self.next_token().expect("compound assign token was peeked");
                let value = self.parse_expr_bp(0)?;
                let pos = lhs.pos;
                lhs = Node::new(
                    ExprKind::CompoundAssign {
                        op,
                        target: Box::new(lhs),
                        value: Box::new(value),
                    },
                    pos,
                );
                continue;
            }

            let Some((op, lbp, rbp)) = infix_binding_power(&kind) else {
                break;
            };
            if lbp < min_bp {
                break;
            }

            self.next_token().expect("operator token was peeked");
            let rhs = self.parse_expr_bp(rbp)?;
            let pos = lhs.pos;
            lhs = Node::new(
                ExprKind::Binary {
                    op,
                    left: Box::new(lhs),
                    right: Box::new(rhs),
                },
                pos,
            );

            if is_comparison(op)
                && let Some(next_kind) = self.peek_kind()
                && infix_binding_power(&next_kind)
                    .is_some_and(|(next_op, _, _)| is_comparison(next_op))
            {
                let next_tok = self.next_token().expect("comparison token was peeked");
                return Err(ParseError::ChainedComparison {
                    src: self.lexer.named_source(),
                    span: self.token_span(&next_tok),
                });
            }
        }

        Ok(lhs)
    }

    fn parse_arguments(&mut self) -> Result<Vec<ExprNode>, ParseError> {
        let mut args = Vec::new();
        while self.peek_kind() != Some(TokenKind::RParen) {
            args.push(self.parse_expr()?);
            if self.peek_kind() != Some(TokenKind::Comma) {
                break;
            }
            self.next_token();
        }

        Ok(args)
    }

    fn parse_prefix(&mut self) -> Result<ExprNode, ParseError> {
        let token = self.next_token().ok_or_else(|| self.unexpected_eof())?;
        let span = self.token_span(&token);
        match token.kind {
            TokenKind::Int(s) => {
                let value = crate::frontend::lexer::token::parse_int_literal(&s).map_err(|_| {
                    ParseError::InvalidInt {
                        src: self.lexer.named_source(),
                        span,
                    }
                })?;
                Ok(Node::new(ExprKind::IntLit(value), token.pos))
            }
            TokenKind::Float(s) => {
                let value = s.parse::<f64>().map_err(|_| ParseError::InvalidFloat {
                    src: self.lexer.named_source(),
                    span,
                })?;
                Ok(Node::new(ExprKind::FloatLit(value), token.pos))
            }
            TokenKind::String(s) => Ok(Node::new(ExprKind::StringLit(s), token.pos)),
            TokenKind::True => Ok(Node::new(ExprKind::BoolLit(true), token.pos)),
            TokenKind::False => Ok(Node::new(ExprKind::BoolLit(false), token.pos)),
            TokenKind::Ident(name) => Ok(Node::new(ExprKind::Variable(name), token.pos)),
            TokenKind::SelfKw => Ok(Node::new(ExprKind::SelfRef, token.pos)),
            TokenKind::New => {
                let class = self.expect_ident()?;
                self.expect(TokenKind::LParen)?;
                let args = self.parse_arguments()?;
                self.expect(TokenKind::RParen)?;
                Ok(Node::new(ExprKind::New { class, args }, token.pos))
            }
            TokenKind::DynamicCast => {
                self.expect(TokenKind::LParen)?;
                let expr = self.parse_expr_bp(0)?;
                self.expect(TokenKind::RParen)?;
                Ok(Node::new(ExprKind::DynamicCast(Box::new(expr)), token.pos))
            }
            TokenKind::Plus => {
                let expr = self.parse_expr_bp(PREFIX_BINDING_POWER)?;
                Ok(Node::new(
                    ExprKind::Unary {
                        op: UnaryOp::Pos,
                        expr: Box::new(expr),
                    },
                    token.pos,
                ))
            }
            TokenKind::Minus => {
                let expr = self.parse_expr_bp(PREFIX_BINDING_POWER)?;
                Ok(Node::new(
                    ExprKind::Unary {
                        op: UnaryOp::Neg,
                        expr: Box::new(expr),
                    },
                    token.pos,
                ))
            }
            TokenKind::PlusPlus | TokenKind::MinusMinus => {
                let target_start = self.peek_offset().unwrap_or(self.last_token_end);
                let expr = self.parse_expr_bp(PREFIX_BINDING_POWER)?;
                self.ensure_lvalue(&expr, target_start)?;
                let op = match token.kind {
                    TokenKind::PlusPlus => UpdateOp::Inc,
                    TokenKind::MinusMinus => UpdateOp::Dec,
                    _ => unreachable!(),
                };
                Ok(Node::new(
                    ExprKind::PrefixUpdate {
                        op,
                        expr: Box::new(expr),
                    },
                    token.pos,
                ))
            }
            TokenKind::Bang => {
                let expr = self.parse_expr_bp(PREFIX_BINDING_POWER)?;
                Ok(Node::new(
                    ExprKind::Unary {
                        op: UnaryOp::Not,
                        expr: Box::new(expr),
                    },
                    token.pos,
                ))
            }
            TokenKind::Star => {
                let expr = self.parse_expr_bp(PREFIX_BINDING_POWER)?;
                Ok(Node::new(ExprKind::Deref(Box::new(expr)), token.pos))
            }
            TokenKind::Amp => {
                let target_start = self.peek_offset().unwrap_or(self.last_token_end);
                let expr = self.parse_expr_bp(PREFIX_BINDING_POWER)?;
                self.ensure_lvalue(&expr, target_start)?;
                Ok(Node::new(ExprKind::AddressOf(Box::new(expr)), token.pos))
            }
            TokenKind::LParen => {
                let expr = self.parse_expr_bp(0)?;
                self.expect(TokenKind::RParen)?;
                Ok(expr)
            }
            TokenKind::LBrack => {
                let mut elements = Vec::new();
                while self.peek_kind() != Some(TokenKind::RBrack) {
                    elements.push(self.parse_expr()?);
                    if self.peek_kind() != Some(TokenKind::Comma) {
                        break;
                    }
                    self.next_token();
                }
                self.expect(TokenKind::RBrack)?;
                Ok(Node::new(ExprKind::ArrayLit(elements), token.pos))
            }
            _ => Err(self.unexpected_token(&token, "an expression")),
        }
    }

    fn expect_token(&mut self, kind: TokenKind) -> Result<Token, ParseError> {
        let token = self.next_token().ok_or_else(|| self.unexpected_eof())?;
        if token.kind != kind {
            return Err(self.unexpected_token(&token, format_token_kind(&kind)));
        }
        Ok(token)
    }

    fn expect(&mut self, kind: TokenKind) -> Result<(), ParseError> {
        self.expect_token(kind).map(|_| ())
    }

    fn expect_ident(&mut self) -> Result<String, ParseError> {
        let token = self.next_token().ok_or_else(|| self.unexpected_eof())?;
        match token.kind {
            TokenKind::Ident(name) => Ok(name),
            _ => Err(self.unexpected_token(&token, "an identifier")),
        }
    }
}

fn format_token_kind(kind: &TokenKind) -> String {
    match kind {
        TokenKind::SemiColon => "`;`".into(),
        TokenKind::Comma => "`,`".into(),
        TokenKind::Dot => "`.`".into(),
        TokenKind::LParen => "`(`".into(),
        TokenKind::RParen => "`)`".into(),
        TokenKind::LBrace => "`{`".into(),
        TokenKind::RBrace => "`}`".into(),
        TokenKind::LBrack => "`[`".into(),
        TokenKind::RBrack => "`]`".into(),
        TokenKind::Equal => "`=`".into(),
        TokenKind::Ident(s) => format!("identifier `{s}`"),
        TokenKind::Int(s) => format!("integer `{s}`"),
        TokenKind::Float(s) => format!("float `{s}`"),
        TokenKind::String(s) => format!("string \"{s}\""),
        TokenKind::Eof => "end of file".into(),
        other => format!("`{other:?}`"),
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

fn compound_assign_op(kind: &TokenKind) -> Option<CompoundAssignOp> {
    match kind {
        TokenKind::PlusEqual => Some(CompoundAssignOp::Add),
        TokenKind::MinusEqual => Some(CompoundAssignOp::Sub),
        TokenKind::StarEqual => Some(CompoundAssignOp::Mul),
        TokenKind::SlashEqual => Some(CompoundAssignOp::Div),
        _ => None,
    }
}

fn is_comparison(op: BinaryOp) -> bool {
    matches!(
        op,
        BinaryOp::Eq | BinaryOp::Ne | BinaryOp::Lt | BinaryOp::Le | BinaryOp::Gt | BinaryOp::Ge
    )
}

/// Returns the operator and its left/right binding powers.
///
/// Higher binding powers bind tighter. The right binding power is one greater
/// than the left so operators at the same precedence parse left-associatively.
/// Comparison operators all share the same precedence and are non-associative,
/// matching `CmpExpr` in `zara_lr.grammar`.
fn infix_binding_power(kind: &TokenKind) -> Option<(BinaryOp, u8, u8)> {
    let (op, lbp, rbp) = match kind {
        TokenKind::EqualEqual => (BinaryOp::Eq, 3, 4),
        TokenKind::BangEqual => (BinaryOp::Ne, 3, 4),
        TokenKind::Less => (BinaryOp::Lt, 3, 4),
        TokenKind::LessEqual => (BinaryOp::Le, 3, 4),
        TokenKind::Greater => (BinaryOp::Gt, 3, 4),
        TokenKind::GreaterEqual => (BinaryOp::Ge, 3, 4),
        TokenKind::Plus => (BinaryOp::Add, 5, 6),
        TokenKind::Minus => (BinaryOp::Sub, 5, 6),
        TokenKind::Star => (BinaryOp::Mul, 7, 8),
        TokenKind::Slash => (BinaryOp::Div, 7, 8),
        _ => return None,
    };
    Some((op, lbp, rbp))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frontend::parser::ast::ExprKind::*;
    use crate::frontend::parser::ast::StmtKind::*;
    use crate::frontend::parser::ast::{BinaryOp, UnaryOp};

    fn ast<K>(kind: K, pos: Location) -> Node<K> {
        Node { kind, pos }
    }

    fn loc(row: u32, col: u32) -> Location {
        Location { row, col }
    }

    fn binary(op: BinaryOp, left: ExprNode, right: ExprNode, pos: Location) -> ExprNode {
        ast(
            Binary {
                op,
                left: Box::new(left),
                right: Box::new(right),
            },
            pos,
        )
    }

    #[test]
    fn parse_return_stmt() {
        let test_str = "return 69;";
        let mut parser = Parser::new(Lexer::new("test", test_str));
        let nodes = parser.parse();
        assert_eq!(
            ast(
                Return(Some(ast(IntLit(69), Location { row: 1, col: 8 }))),
                Location { row: 1, col: 1 }
            ),
            nodes[0]
        );
    }

    #[test]
    fn parse_return_float_stmt() {
        let test_str = "return 2.5;";
        let mut parser = Parser::new(Lexer::new("test", test_str));
        let nodes = parser.parse();
        assert_eq!(
            ast(
                Return(Some(ast(FloatLit(2.5), Location { row: 1, col: 8 }))),
                Location { row: 1, col: 1 }
            ),
            nodes[0]
        );
    }

    #[test]
    fn parse_bare_return_stmt() {
        let test_str = "return;";
        let mut parser = Parser::new(Lexer::new("test", test_str));
        let nodes = parser.parse();
        assert_eq!(ast(Return(None), loc(1, 1)), nodes[0]);
    }

    #[test]
    fn parse_binary_precedence() {
        let test_str = "return 1 + 2 * 3;";
        let mut parser = Parser::new(Lexer::new("test", test_str));
        let nodes = parser.parse();
        assert_eq!(
            ast(
                Return(Some(binary(
                    BinaryOp::Add,
                    ast(IntLit(1), loc(1, 8)),
                    binary(
                        BinaryOp::Mul,
                        ast(IntLit(2), loc(1, 12)),
                        ast(IntLit(3), loc(1, 16)),
                        loc(1, 12),
                    ),
                    loc(1, 8),
                ))),
                loc(1, 1),
            ),
            nodes[0]
        );
    }

    #[test]
    fn parse_binary_left_associativity() {
        let test_str = "return 1 - 2 - 3;";
        let mut parser = Parser::new(Lexer::new("test", test_str));
        let nodes = parser.parse();
        assert_eq!(
            ast(
                Return(Some(binary(
                    BinaryOp::Sub,
                    binary(
                        BinaryOp::Sub,
                        ast(IntLit(1), loc(1, 8)),
                        ast(IntLit(2), loc(1, 12)),
                        loc(1, 8),
                    ),
                    ast(IntLit(3), loc(1, 16)),
                    loc(1, 8),
                ))),
                loc(1, 1),
            ),
            nodes[0]
        );
    }

    #[test]
    fn parse_var_decl_with_initializer() {
        let test_str = "int x = 69;";
        let mut parser = Parser::new(Lexer::new("test", test_str));
        let nodes = parser.parse();
        assert_eq!(
            ast(
                VarDecl {
                    ty: Type::Int,
                    name: "x".to_string(),
                    init: Some(ast(IntLit(69), loc(1, 9))),
                },
                loc(1, 1),
            ),
            nodes[0]
        );
    }

    #[test]
    fn parse_var_decl_without_initializer() {
        let test_str = "int x;";
        let mut parser = Parser::new(Lexer::new("test", test_str));
        let nodes = parser.parse();
        assert_eq!(
            ast(
                VarDecl {
                    ty: Type::Int,
                    name: "x".to_string(),
                    init: None,
                },
                loc(1, 1),
            ),
            nodes[0]
        );
    }

    #[test]
    fn parse_float_var_decl() {
        let test_str = "float pi = 2.5;";
        let mut parser = Parser::new(Lexer::new("test", test_str));
        let nodes = parser.parse();
        assert_eq!(
            ast(
                VarDecl {
                    ty: Type::Float,
                    name: "pi".to_string(),
                    init: Some(ast(FloatLit(2.5), loc(1, 12))),
                },
                loc(1, 1),
            ),
            nodes[0]
        );
    }

    #[test]
    fn parse_string_var_decl() {
        let test_str = "string name;";
        let mut parser = Parser::new(Lexer::new("test", test_str));
        let nodes = parser.parse();
        assert_eq!(
            ast(
                VarDecl {
                    ty: Type::String,
                    name: "name".to_string(),
                    init: None,
                },
                loc(1, 1),
            ),
            nodes[0]
        );
    }

    #[test]
    fn parse_bool_var_decl() {
        let test_str = "bool flag = true;";
        let mut parser = Parser::new(Lexer::new("test", test_str));
        let nodes = parser.parse();
        assert_eq!(
            ast(
                VarDecl {
                    ty: Type::Bool,
                    name: "flag".to_string(),
                    init: Some(ast(BoolLit(true), loc(1, 13))),
                },
                loc(1, 1),
            ),
            nodes[0]
        );
    }

    #[test]
    fn parse_pointer_var_decl() {
        let test_str = "Dog *dog;";
        let mut parser = Parser::new(Lexer::new("test", test_str));
        let nodes = parser.parse();
        assert_eq!(
            ast(
                VarDecl {
                    ty: Type::Pointer(Box::new(Type::Named("Dog".to_string()))),
                    name: "dog".to_string(),
                    init: None,
                },
                loc(1, 1),
            ),
            nodes[0]
        );
    }

    #[test]
    fn parse_variable_references_in_expression() {
        let test_str = "return x + y;";
        let mut parser = Parser::new(Lexer::new("test", test_str));
        let nodes = parser.parse();
        assert_eq!(
            ast(
                Return(Some(binary(
                    BinaryOp::Add,
                    ast(Variable("x".to_string()), loc(1, 8)),
                    ast(Variable("y".to_string()), loc(1, 12)),
                    loc(1, 8),
                ))),
                loc(1, 1),
            ),
            nodes[0]
        );
    }

    #[test]
    fn parse_type_alias() {
        let test_str = "alias Age = int;";
        let mut parser = Parser::new(Lexer::new("test", test_str));
        let nodes = parser.parse();
        assert_eq!(
            ast(
                TypeAlias {
                    name: "Age".to_string(),
                    ty: Type::Int,
                },
                loc(1, 1),
            ),
            nodes[0]
        );
    }

    #[test]
    fn parse_type_alias_to_pointer() {
        let test_str = "alias DogPtr = Dog *;";
        let mut parser = Parser::new(Lexer::new("test", test_str));
        let nodes = parser.parse();
        assert_eq!(
            ast(
                TypeAlias {
                    name: "DogPtr".to_string(),
                    ty: Type::Pointer(Box::new(Type::Named("Dog".to_string()))),
                },
                loc(1, 1),
            ),
            nodes[0]
        );
    }

    #[test]
    fn parse_type_alias_to_string() {
        let test_str = "alias Text = string;";
        let mut parser = Parser::new(Lexer::new("test", test_str));
        let nodes = parser.parse();
        assert_eq!(
            ast(
                TypeAlias {
                    name: "Text".to_string(),
                    ty: Type::String,
                },
                loc(1, 1),
            ),
            nodes[0]
        );
    }

    #[test]
    fn parse_expression_statement() {
        let test_str = "x + y;";
        let mut parser = Parser::new(Lexer::new("test", test_str));
        let nodes = parser.parse();
        assert_eq!(
            ast(
                Expr(binary(
                    BinaryOp::Add,
                    ast(Variable("x".to_string()), loc(1, 1)),
                    ast(Variable("y".to_string()), loc(1, 5)),
                    loc(1, 1),
                )),
                loc(1, 1),
            ),
            nodes[0]
        );
    }

    #[test]
    fn parse_multiple_var_decls() {
        let test_str = "int x = 69;\nint y = 420;";
        let mut parser = Parser::new(Lexer::new("test", test_str));
        let nodes = parser.parse();
        assert_eq!(nodes.len(), 2);
        assert_eq!(
            ast(
                VarDecl {
                    ty: Type::Int,
                    name: "y".to_string(),
                    init: Some(ast(IntLit(420), loc(2, 9))),
                },
                loc(2, 1),
            ),
            nodes[1]
        );
    }

    #[test]
    fn parse_grouping_and_unary_precedence() {
        let test_str = "return -(1 + 2) * 3;";
        let mut parser = Parser::new(Lexer::new("test", test_str));
        let nodes = parser.parse();
        assert_eq!(
            ast(
                Return(Some(binary(
                    BinaryOp::Mul,
                    ast(
                        Unary {
                            op: UnaryOp::Neg,
                            expr: Box::new(binary(
                                BinaryOp::Add,
                                ast(IntLit(1), loc(1, 10)),
                                ast(IntLit(2), loc(1, 14)),
                                loc(1, 10),
                            )),
                        },
                        loc(1, 8),
                    ),
                    ast(IntLit(3), loc(1, 19)),
                    loc(1, 8),
                ))),
                loc(1, 1),
            ),
            nodes[0]
        );
    }

    #[test]
    fn parse_function_with_block_body() {
        let program = parse("test", "fn void main() { return 1; }").unwrap();
        assert_eq!(program.len(), 1);

        let DeclKind::Function(function) = &program[0].kind else {
            panic!("expected a function");
        };
        assert_eq!(function.name, "main");
        assert_eq!(function.return_type, Type::Void);
        assert!(function.params.is_empty());
        assert!(matches!(
            function.body,
            Some(Node {
                kind: StmtKind::Block(_),
                ..
            })
        ));
    }

    #[test]
    fn parse_function_with_parameters_and_single_statement_body() {
        let program = parse("test", "fn int add(int a, int b) return a + b;").unwrap();

        let DeclKind::Function(function) = &program[0].kind else {
            panic!("expected a function");
        };
        assert_eq!(function.name, "add");
        assert_eq!(function.return_type, Type::Int);
        assert_eq!(
            function.params,
            vec![
                Param {
                    ty: Type::Int,
                    name: "a".to_string(),
                },
                Param {
                    ty: Type::Int,
                    name: "b".to_string(),
                },
            ]
        );
        assert!(matches!(
            function.body,
            Some(Node {
                kind: StmtKind::Return(_),
                ..
            })
        ));
    }

    #[test]
    fn parse_call_expression() {
        let program = parse("test", "fn void main() { writeln(\"hi\"); }").unwrap();
        let DeclKind::Function(function) = &program[0].kind else {
            panic!("expected a function");
        };
        let Some(Node {
            kind: StmtKind::Block(stmts),
            ..
        }) = &function.body
        else {
            panic!("expected a block body");
        };
        let StmtKind::Expr(Node {
            kind: ExprKind::Call { callee, args },
            ..
        }) = &stmts[0].kind
        else {
            panic!("expected a call expression");
        };
        assert!(matches!(callee.kind, ExprKind::Variable(ref name) if name == "writeln"));
        assert_eq!(args.len(), 1);
        assert!(matches!(args[0].kind, ExprKind::StringLit(ref s) if s == "hi"));
    }

    #[test]
    fn parse_source_with_comments() {
        let source = r#"
            // leading comment
            fn void main() {
                int x = 1; // trailing comment
                /* block comment */ int y = 2;
                /*
                 * multi-line block comment
                 */
                return x + y;
            }
        "#;
        let program = parse("test", source).unwrap();
        assert_eq!(program.len(), 1);

        let DeclKind::Function(function) = &program[0].kind else {
            panic!("expected a function");
        };
        let Some(Node {
            kind: StmtKind::Block(stmts),
            ..
        }) = &function.body
        else {
            panic!("expected a block body");
        };
        assert_eq!(stmts.len(), 3);
        assert!(matches!(stmts[0].kind, StmtKind::VarDecl { .. }));
        assert!(matches!(stmts[1].kind, StmtKind::VarDecl { .. }));
        assert!(matches!(stmts[2].kind, StmtKind::Return(_)));
    }

    #[test]
    fn parse_propagates_lexical_errors() {
        let err = parse("test", "fn void main() { int x = @; }").unwrap_err();
        assert!(matches!(
            err,
            ParseError::Lex(lex) if matches!(*lex, LexError::IllegalCharacter { ch: '@', .. })
        ));

        let err = parse("test", "fn void main() { writeln(\"oops); }").unwrap_err();
        assert!(matches!(
            err,
            ParseError::Lex(lex) if matches!(*lex, LexError::UnclosedString { .. })
        ));

        let err = parse("test", "fn void main() {").unwrap_err();
        assert!(matches!(
            err,
            ParseError::Lex(lex) if matches!(*lex, LexError::BracketError { .. })
        ));
    }

    #[test]
    fn parse_if_block_and_inline_if() {
        let source = r#"
            fn void main() {
                if (x > 2) {
                    writeln("big");
                }
                if (x == 3) writeln("three");
                else writeln("other");
            }
        "#;
        let program = parse("test", source).unwrap();
        let DeclKind::Function(function) = &program[0].kind else {
            panic!("expected a function");
        };
        let Some(Node {
            kind: StmtKind::Block(stmts),
            ..
        }) = &function.body
        else {
            panic!("expected a block body");
        };
        assert_eq!(stmts.len(), 2);
        assert!(matches!(stmts[0].kind, StmtKind::If { .. }));
        assert!(matches!(
            stmts[1].kind,
            StmtKind::If {
                else_branch: Some(_),
                ..
            }
        ));
    }

    #[test]
    fn parse_assignment_expression() {
        let program = parse("test", "fn void main() { x = 1 + 2; }").unwrap();
        let DeclKind::Function(function) = &program[0].kind else {
            panic!("expected a function");
        };
        let Some(Node {
            kind: StmtKind::Block(stmts),
            ..
        }) = &function.body
        else {
            panic!("expected a block body");
        };
        let StmtKind::Expr(Node {
            kind: ExprKind::Assign { target, value },
            ..
        }) = &stmts[0].kind
        else {
            panic!("expected an assignment expression");
        };
        assert!(matches!(target.kind, ExprKind::Variable(ref name) if name == "x"));
        assert!(matches!(
            value.kind,
            ExprKind::Binary {
                op: BinaryOp::Add,
                ..
            }
        ));
    }

    #[test]
    fn parse_class_with_fields() {
        let program = parse("test", "class Dog { string name; int age; }").unwrap();
        assert_eq!(program.len(), 1);

        let DeclKind::Class(class) = &program[0].kind else {
            panic!("expected a class");
        };
        assert_eq!(class.name, "Dog");
        assert_eq!(class.extends, None);
        assert_eq!(class.fields.len(), 2);
        assert_eq!(class.fields[0].ty, Type::String);
        assert_eq!(class.fields[0].name, "name");
        assert_eq!(class.fields[1].ty, Type::Int);
        assert_eq!(class.fields[1].name, "age");
    }

    #[test]
    fn parse_class_extends() {
        let program = parse("test", "class Chiwawa extends Dog {}").unwrap();
        assert_eq!(program.len(), 1);

        let DeclKind::Class(class) = &program[0].kind else {
            panic!("expected a class");
        };
        assert_eq!(class.name, "Chiwawa");
        assert_eq!(class.extends.as_deref(), Some("Dog"));
        assert!(class.fields.is_empty());
    }

    #[test]
    fn parse_archetype() {
        let program = parse(
            "test",
            "archetype Animal { fn void breathe(); fn void move(); }",
        )
        .unwrap();
        assert_eq!(program.len(), 1);

        let DeclKind::Archetype(archetype) = &program[0].kind else {
            panic!("expected an archetype");
        };
        assert_eq!(archetype.name, "Animal");
        assert_eq!(archetype.methods.len(), 2);
        assert_eq!(archetype.methods[0].kind.name, "breathe");
        assert_eq!(archetype.methods[0].kind.return_type, Type::Void);
        assert!(archetype.methods[0].kind.body.is_none());
        assert_eq!(archetype.methods[1].kind.name, "move");
    }

    #[test]
    fn parse_impl() {
        let program = parse("test", "impl Dog { fn void bark() {} }").unwrap();
        assert_eq!(program.len(), 1);

        let DeclKind::Impl(implementation) = &program[0].kind else {
            panic!("expected an impl block");
        };
        assert_eq!(implementation.target, "Dog");
        assert_eq!(implementation.archetype, None);
        assert_eq!(implementation.methods.len(), 1);
        assert_eq!(implementation.methods[0].kind.name, "bark");
    }

    #[test]
    fn parse_impl_for_archetype() {
        let program = parse("test", "impl Animal for Dog { fn void move() {} }").unwrap();
        assert_eq!(program.len(), 1);

        let DeclKind::Impl(implementation) = &program[0].kind else {
            panic!("expected an impl block");
        };
        assert_eq!(implementation.target, "Dog");
        assert_eq!(implementation.archetype.as_deref(), Some("Animal"));
        assert_eq!(implementation.methods.len(), 1);
        assert_eq!(implementation.methods[0].kind.name, "move");
    }

    #[test]
    fn parse_new_expression() {
        let program = parse(
            "test",
            "fn void main() { Animal *animal = new Dog(\"Samo\"); }",
        )
        .unwrap();
        let DeclKind::Function(function) = &program[0].kind else {
            panic!("expected a function");
        };
        let Some(Node {
            kind: StmtKind::Block(stmts),
            ..
        }) = &function.body
        else {
            panic!("expected a block body");
        };

        let StmtKind::VarDecl {
            init: Some(init), ..
        } = &stmts[0].kind
        else {
            panic!("expected an initialized variable");
        };
        let ExprKind::New { class, args } = &init.kind else {
            panic!("expected a new expression");
        };
        assert_eq!(class, "Dog");
        assert_eq!(args.len(), 1);
        assert!(matches!(args[0].kind, ExprKind::StringLit(ref s) if s == "Samo"));
    }

    #[test]
    fn parse_self_expression() {
        let program = parse("test", "fn void main() { self.name; }").unwrap();
        let DeclKind::Function(function) = &program[0].kind else {
            panic!("expected a function");
        };
        let Some(Node {
            kind: StmtKind::Block(stmts),
            ..
        }) = &function.body
        else {
            panic!("expected a block body");
        };

        let StmtKind::Expr(Node {
            kind: ExprKind::Field { object, name },
            ..
        }) = &stmts[0].kind
        else {
            panic!("expected a field access");
        };
        assert_eq!(name, "name");
        assert!(matches!(object.kind, ExprKind::SelfRef));
    }

    #[test]
    fn parse_dynamic_cast_expression() {
        let program = parse(
            "test",
            "fn void main() { Dog *dog = dynamic_cast(animal); }",
        )
        .unwrap();
        let DeclKind::Function(function) = &program[0].kind else {
            panic!("expected a function");
        };
        let Some(Node {
            kind: StmtKind::Block(stmts),
            ..
        }) = &function.body
        else {
            panic!("expected a block body");
        };

        let StmtKind::VarDecl {
            init: Some(init), ..
        } = &stmts[0].kind
        else {
            panic!("expected an initialized variable");
        };
        let ExprKind::DynamicCast(inner) = &init.kind else {
            panic!("expected a dynamic_cast expression");
        };
        assert!(matches!(inner.kind, ExprKind::Variable(ref name) if name == "animal"));
    }

    #[test]
    fn parse_loops_with_block_and_inline_bodies() {
        let source = r#"
            fn void main() {
                int i = 0;
                while (i < 3) { i = i + 1; }
                while (i < 5) i = i + 1;
                for (int j = 0; j < 2; j = j + 1) { writeln("{}", j); }
                for (; i < 7; i = i + 1) writeln("{}", i);
                do { i = i + 1; } while (i < 9);
                do i = i + 1; while (i < 10);
            }
        "#;
        let program = parse("test", source).unwrap();
        let DeclKind::Function(function) = &program[0].kind else {
            panic!("expected a function");
        };
        let Some(Node {
            kind: StmtKind::Block(stmts),
            ..
        }) = &function.body
        else {
            panic!("expected a block body");
        };

        assert_eq!(stmts.len(), 7);
        assert!(matches!(stmts[1].kind, StmtKind::While { .. }));
        assert!(matches!(stmts[2].kind, StmtKind::While { .. }));
        assert!(matches!(
            stmts[3].kind,
            StmtKind::For { ref init, .. } if init.is_some()
        ));
        assert!(matches!(
            stmts[4].kind,
            StmtKind::For {
                init: None,
                condition: Some(_),
                update: Some(_),
                ..
            }
        ));
        assert!(matches!(stmts[5].kind, StmtKind::DoWhile { .. }));
        assert!(matches!(stmts[6].kind, StmtKind::DoWhile { .. }));
    }

    #[test]
    fn parse_loops_example() {
        let source = r#"fn void main() {
    int i = 0;

    while (i < 3) {
        writeln("{}", i);
        i = i + 1;
    }

    while (i < 6) i = i + 1;

    for (int j = 0; j < 3; j = j + 1) {
        writeln("{}", j);
    }

    for (; i < 8; i = i + 1) writeln("{}", i);

    do {
        writeln("{}", i);
        i = i + 1;
    } while (i < 10);

    do writeln("done"); while (i < 0);
}
"#;
        let program = parse("loops.zara", source).unwrap();
        let DeclKind::Function(function) = &program[0].kind else {
            panic!("expected a function");
        };
        let Some(Node {
            kind: StmtKind::Block(stmts),
            ..
        }) = &function.body
        else {
            panic!("expected a block body");
        };
        assert_eq!(stmts.len(), 7);
    }

    #[test]
    fn parse_break_and_continue_in_loops() {
        let source = r#"fn void main() {
            while (1) { break; }
            do { continue; } while (1);
            for (;;) { break; }
        }"#;
        let program = parse("test", source).unwrap();
        let DeclKind::Function(function) = &program[0].kind else {
            panic!("expected a function");
        };
        let Some(Node {
            kind: StmtKind::Block(stmts),
            ..
        }) = &function.body
        else {
            panic!("expected a block body");
        };

        assert!(matches!(
            &stmts[0].kind,
            StmtKind::While { body, .. }
                if matches!(&body.kind, StmtKind::Block(inner) if matches!(inner[0].kind, StmtKind::Break))
        ));
        assert!(matches!(
            &stmts[1].kind,
            StmtKind::DoWhile { body, .. }
                if matches!(&body.kind, StmtKind::Block(inner) if matches!(inner[0].kind, StmtKind::Continue))
        ));
        assert!(matches!(
            &stmts[2].kind,
            StmtKind::For { body, .. }
                if matches!(&body.kind, StmtKind::Block(inner) if matches!(inner[0].kind, StmtKind::Break))
        ));
    }

    #[test]
    fn parse_array_types_literals_and_indexing() {
        let source = r#"
            fn void main() {
                int[] numbers = [1, 2];
                Dog[3] dogs;
                int *[] pointers;
                numbers[0] = numbers[1];
            }
        "#;
        let program = parse("test", source).unwrap();
        let DeclKind::Function(function) = &program[0].kind else {
            panic!("expected a function");
        };
        let Some(Node {
            kind: StmtKind::Block(stmts),
            ..
        }) = &function.body
        else {
            panic!("expected a block body");
        };

        let StmtKind::VarDecl { ty, init, .. } = &stmts[0].kind else {
            panic!("expected a variable declaration");
        };
        assert_eq!(*ty, Type::Array(Box::new(Type::Int), None));
        assert!(matches!(
            init,
            Some(Node {
                kind: ExprKind::ArrayLit(elements),
                ..
            }) if elements.len() == 2
        ));

        let StmtKind::VarDecl { ty, .. } = &stmts[1].kind else {
            panic!("expected a variable declaration");
        };
        assert_eq!(
            *ty,
            Type::Array(Box::new(Type::Named("Dog".to_string())), Some(3))
        );

        let StmtKind::VarDecl { ty, .. } = &stmts[2].kind else {
            panic!("expected a variable declaration");
        };
        assert_eq!(
            *ty,
            Type::Array(Box::new(Type::Pointer(Box::new(Type::Int))), None)
        );

        let StmtKind::Expr(Node {
            kind: ExprKind::Assign { target, value },
            ..
        }) = &stmts[3].kind
        else {
            panic!("expected an index assignment");
        };
        assert!(matches!(target.kind, ExprKind::Index { .. }));
        assert!(matches!(value.kind, ExprKind::Index { .. }));
    }

    #[test]
    fn parse_empty_and_nested_array_literals() {
        let program = parse(
            "test",
            "fn void main() { int[][] matrix = [[], [1, 2]]; matrix[0][1] = 3; }",
        )
        .unwrap();
        let DeclKind::Function(function) = &program[0].kind else {
            panic!("expected a function");
        };
        let Some(Node {
            kind: StmtKind::Block(stmts),
            ..
        }) = &function.body
        else {
            panic!("expected a block body");
        };

        let StmtKind::VarDecl { ty, init, .. } = &stmts[0].kind else {
            panic!("expected a variable declaration");
        };
        assert_eq!(
            *ty,
            Type::Array(Box::new(Type::Array(Box::new(Type::Int), None)), None)
        );
        let Some(Node {
            kind: ExprKind::ArrayLit(elements),
            ..
        }) = init
        else {
            panic!("expected an array literal");
        };
        assert_eq!(elements.len(), 2);
        assert!(matches!(elements[0].kind, ExprKind::ArrayLit(ref v) if v.is_empty()));

        let StmtKind::Expr(Node {
            kind: ExprKind::Assign { target, .. },
            ..
        }) = &stmts[1].kind
        else {
            panic!("expected an index assignment");
        };
        let ExprKind::Index { array, .. } = &target.kind else {
            panic!("expected a nested index expression");
        };
        assert!(matches!(array.kind, ExprKind::Index { .. }));
    }

    #[test]
    fn parse_index_binds_tighter_than_arithmetic() {
        let program = parse(
            "test",
            "fn void main() { int total = numbers[0] + numbers[1]; }",
        )
        .unwrap();
        let DeclKind::Function(function) = &program[0].kind else {
            panic!("expected a function");
        };
        let Some(Node {
            kind: StmtKind::Block(stmts),
            ..
        }) = &function.body
        else {
            panic!("expected a block body");
        };
        let StmtKind::VarDecl {
            init: Some(init), ..
        } = &stmts[0].kind
        else {
            panic!("expected a variable declaration");
        };
        let ExprKind::Binary { op, left, right } = &init.kind else {
            panic!("expected a binary expression");
        };
        assert_eq!(*op, BinaryOp::Add);
        assert!(matches!(left.kind, ExprKind::Index { .. }));
        assert!(matches!(right.kind, ExprKind::Index { .. }));
    }

    #[test]
    fn rejects_oversized_array_size() {
        let err = parse(
            "test",
            "fn void main() { int[99999999999999999999999999] xs; }",
        )
        .unwrap_err();
        assert!(matches!(err, ParseError::InvalidArraySize { .. }));
    }

    #[test]
    fn parse_arrays_example() {
        let source = r#"fn void main() {
    int[] numbers = [1, 2, 3];
    int[4] fixed = [1, 2, 3, 4];
    string[] names = ["ada", "grace"];

    int total = numbers[0] + numbers[2];
    numbers[0] = 10;

    writeln("{}", total);
    writeln("{}", numbers[0]);
    writeln("{}", names[1]);
    writeln("{}", fixed[3]);
}
"#;
        let program = parse("arrays.zara", source).unwrap();
        let DeclKind::Function(function) = &program[0].kind else {
            panic!("expected a function");
        };
        let Some(Node {
            kind: StmtKind::Block(stmts),
            ..
        }) = &function.body
        else {
            panic!("expected a block body");
        };
        assert_eq!(stmts.len(), 9);
    }

    #[test]
    fn parse_empty_statement_bodies() {
        let source = r#"
            fn void proto();
            fn void main() {
                while (x);
                if (x);
                if (x) ; else ;
                for (int i = 0; i < 3; i = i + 1);
                for (;;);
                do; while (x);
            }
        "#;
        let program = parse("test", source).unwrap();
        assert_eq!(program.len(), 2);

        let DeclKind::Function(proto) = &program[0].kind else {
            panic!("expected prototype function");
        };
        assert!(proto.body.is_none());

        let DeclKind::Function(main_fn) = &program[1].kind else {
            panic!("expected main function");
        };
        let Some(Node {
            kind: StmtKind::Block(stmts),
            ..
        }) = &main_fn.body
        else {
            panic!("expected a block body");
        };

        assert_eq!(stmts.len(), 6);
        assert!(matches!(
            &stmts[0].kind,
            StmtKind::While { body, .. } if matches!(body.kind, StmtKind::Empty)
        ));
        assert!(matches!(
            &stmts[1].kind,
            StmtKind::If { then_branch, else_branch: None, .. }
                if matches!(then_branch.kind, StmtKind::Empty)
        ));
        assert!(matches!(
            &stmts[2].kind,
            StmtKind::If { then_branch, else_branch: Some(else_branch), .. }
                if matches!(then_branch.kind, StmtKind::Empty)
                    && matches!(else_branch.kind, StmtKind::Empty)
        ));
        assert!(matches!(
            &stmts[3].kind,
            StmtKind::For { body, .. } if matches!(body.kind, StmtKind::Empty)
        ));
        assert!(matches!(
            &stmts[4].kind,
            StmtKind::For { init: None, condition: None, update: None, body }
                if matches!(body.kind, StmtKind::Empty)
        ));
        assert!(matches!(
            &stmts[5].kind,
            StmtKind::DoWhile { body, .. } if matches!(body.kind, StmtKind::Empty)
        ));
    }

    #[test]
    fn reports_accurate_spans_for_operators_strings_and_multibyte_idents() {
        let cases = [
            ("fn void main() { ==; }", "=="),
            ("fn void main() { !=; }", "!="),
            ("fn void main() { <=; }", "<="),
            ("fn void main() { >=; }", ">="),
            (r#"fn void main() { x "a\nb"; }"#, r#""a\nb""#),
            ("fn void main() { x = 1 aé; }", "aé"),
        ];

        for (source, expected_lexeme) in cases {
            let err = parse("test", source).unwrap_err();
            let ParseError::UnexpectedToken { span, .. } = err else {
                panic!("expected UnexpectedToken for `{source}`, got {err:?}");
            };
            let start = span.offset();
            let end = start + span.len();
            assert_eq!(
                &source[start..end],
                expected_lexeme,
                "wrong span for `{source}`"
            );
        }
    }

    #[test]
    fn parse_unary_plus_compound_assign_and_inc_dec() {
        let source = r#"
fn void main() {
    int x = +1;
    x += 2;
    x -= 1;
    x *= 3;
    x /= 2;
    x++;
    x--;
    ++x;
    --x;
    for (int i = 0; i < 10; i++) {
        arr[i] += +1;
        obj.count++;
    }
}
"#;
        let program = parse("test", source).unwrap();
        let DeclKind::Function(func) = &program[0].kind else {
            panic!("expected function");
        };
        let Some(body) = &func.body else {
            panic!("expected body");
        };
        let StmtKind::Block(stmts) = &body.kind else {
            panic!("expected block");
        };
        assert!(matches!(
            &stmts[0].kind,
            StmtKind::VarDecl {
                init: Some(ExprNode {
                    kind: ExprKind::Unary {
                        op: UnaryOp::Pos,
                        ..
                    },
                    ..
                }),
                ..
            }
        ));
        assert!(matches!(
            &stmts[1].kind,
            StmtKind::Expr(ExprNode {
                kind: ExprKind::CompoundAssign {
                    op: CompoundAssignOp::Add,
                    ..
                },
                ..
            })
        ));
        assert!(matches!(
            &stmts[2].kind,
            StmtKind::Expr(ExprNode {
                kind: ExprKind::CompoundAssign {
                    op: CompoundAssignOp::Sub,
                    ..
                },
                ..
            })
        ));
        assert!(matches!(
            &stmts[3].kind,
            StmtKind::Expr(ExprNode {
                kind: ExprKind::CompoundAssign {
                    op: CompoundAssignOp::Mul,
                    ..
                },
                ..
            })
        ));
        assert!(matches!(
            &stmts[4].kind,
            StmtKind::Expr(ExprNode {
                kind: ExprKind::CompoundAssign {
                    op: CompoundAssignOp::Div,
                    ..
                },
                ..
            })
        ));
        assert!(matches!(
            &stmts[5].kind,
            StmtKind::Expr(ExprNode {
                kind: ExprKind::PostfixUpdate {
                    op: UpdateOp::Inc,
                    ..
                },
                ..
            })
        ));
        assert!(matches!(
            &stmts[6].kind,
            StmtKind::Expr(ExprNode {
                kind: ExprKind::PostfixUpdate {
                    op: UpdateOp::Dec,
                    ..
                },
                ..
            })
        ));
        assert!(matches!(
            &stmts[7].kind,
            StmtKind::Expr(ExprNode {
                kind: ExprKind::PrefixUpdate {
                    op: UpdateOp::Inc,
                    ..
                },
                ..
            })
        ));
        assert!(matches!(
            &stmts[8].kind,
            StmtKind::Expr(ExprNode {
                kind: ExprKind::PrefixUpdate {
                    op: UpdateOp::Dec,
                    ..
                },
                ..
            })
        ));
    }

    #[test]
    fn parse_inc_dec_precedence_and_lvalue_validation() {
        let mut parser = Parser::new(Lexer::new("test", "-x++;"));
        let stmts = parser.parse();
        assert!(matches!(
            &stmts[0].kind,
            StmtKind::Expr(ExprNode {
                kind: ExprKind::Unary {
                    op: UnaryOp::Neg,
                    expr,
                },
                ..
            }) if matches!(
                expr.kind,
                ExprKind::PostfixUpdate { op: UpdateOp::Inc, .. }
            )
        ));

        for invalid in [
            "fn void main() { 1++; }",
            "fn void main() { ++1; }",
            "fn void main() { (x + 1)++; }",
            "fn void main() { --(x + 1); }",
            "fn void main() { 1 += 2; }",
            "fn void main() { (x + 1) = 2; }",
        ] {
            let err = parse("test", invalid).unwrap_err();
            assert!(
                matches!(err, ParseError::InvalidLvalue { .. }),
                "expected InvalidLvalue for `{invalid}`, got {err:?}"
            );
        }
    }

    #[test]
    fn parse_multiple_declarators_in_var_decl() {
        let test_str = "int a, b = 2, c;";
        let mut parser = Parser::new(Lexer::new("test", test_str));
        let nodes = parser.parse();
        assert_eq!(
            nodes[0],
            ast(
                StmtKind::VarDecls {
                    ty: Type::Int,
                    decls: vec![
                        VarDeclarator {
                            name: "a".to_string(),
                            init: None,
                        },
                        VarDeclarator {
                            name: "b".to_string(),
                            init: Some(ast(IntLit(2), loc(1, 12))),
                        },
                        VarDeclarator {
                            name: "c".to_string(),
                            init: None,
                        },
                    ],
                },
                loc(1, 1),
            )
        );
    }

    #[test]
    fn parse_multiple_declarators_in_for_init() {
        let test_str = "for (int i = 0, j = 1; i < 10; i = i + 1) {}";
        let mut parser = Parser::new(Lexer::new("test", test_str));
        let nodes = parser.parse();
        let StmtKind::For {
            init: Some(init), ..
        } = &nodes[0].kind
        else {
            panic!("expected For with init, got {:?}", nodes[0].kind);
        };
        assert_eq!(
            init.kind,
            StmtKind::VarDecls {
                ty: Type::Int,
                decls: vec![
                    VarDeclarator {
                        name: "i".to_string(),
                        init: Some(ast(IntLit(0), loc(1, 14))),
                    },
                    VarDeclarator {
                        name: "j".to_string(),
                        init: Some(ast(IntLit(1), loc(1, 21))),
                    },
                ],
            }
        );
    }

    #[test]
    fn rejects_trailing_comma_in_var_decl() {
        assert!(parse("test", "fn void main() { int a, ; }").is_err());
        assert!(
            parse(
                "test",
                "fn void main() { for (int i = 0, ; i < 10; i = i + 1) {} }"
            )
            .is_err()
        );
    }

    #[test]
    fn parse_pointer_deref_and_address_of() {
        let source = r#"
fn void main() {
    Dog *d = &x;
    *d = 1;
    int y = *a * *b;
    (*d)++;
    *d += 2;
}
"#;
        let program = parse("test", source).unwrap();
        let DeclKind::Function(func) = &program[0].kind else {
            panic!("expected function");
        };
        let Some(body) = &func.body else {
            panic!("expected body");
        };
        let StmtKind::Block(stmts) = &body.kind else {
            panic!("expected block");
        };

        assert!(matches!(
            &stmts[0].kind,
            StmtKind::VarDecl {
                ty: Type::Pointer(_),
                init: Some(ExprNode {
                    kind: AddressOf(_),
                    ..
                }),
                ..
            }
        ));
        assert!(matches!(
            &stmts[1].kind,
            StmtKind::Expr(ExprNode {
                kind: ExprKind::Assign { target, .. },
                ..
            }) if matches!(target.kind, Deref(_))
        ));
        assert!(matches!(
            &stmts[2].kind,
            StmtKind::VarDecl {
                init: Some(ExprNode {
                    kind: Binary { op: BinaryOp::Mul, left, right },
                    ..
                }),
                ..
            } if matches!(left.kind, Deref(_)) && matches!(right.kind, Deref(_))
        ));
        assert!(matches!(
            &stmts[3].kind,
            StmtKind::Expr(ExprNode {
                kind: PostfixUpdate { op: UpdateOp::Inc, expr },
                ..
            }) if matches!(expr.kind, Deref(_))
        ));
        assert!(matches!(
            &stmts[4].kind,
            StmtKind::Expr(ExprNode {
                kind: CompoundAssign { op: CompoundAssignOp::Add, target, .. },
                ..
            }) if matches!(target.kind, Deref(_))
        ));

        assert!(matches!(
            parse("test", "fn void main() { int x = &1; }").unwrap_err(),
            ParseError::InvalidLvalue { .. }
        ));
        assert!(matches!(
            parse("test", "fn void main() { &x = 1; }").unwrap_err(),
            ParseError::InvalidLvalue { .. }
        ));
        assert!(parse("test", "fn void main() { int x = a & b; }").is_err());
    }

    #[test]
    fn rejects_top_level_statements() {
        let err = parse("test", "int x = 1;").unwrap_err();
        assert!(matches!(err, ParseError::UnexpectedToken { .. }));

        let err = parse("test", "x = 1;").unwrap_err();
        assert!(matches!(err, ParseError::UnexpectedToken { .. }));
    }

    #[test]
    fn rejects_invalid_assignment_targets_and_accepts_valid_lvalues() {
        let valid = "fn void main() { self.x = 1; arr[i] = 2; p.x = 3; }";
        assert!(parse("test", valid).is_ok());

        for (source, expected_target) in [
            ("fn void main() { 1 = 2; }", "1"),
            ("fn void main() { a + b = 3; }", "a + b"),
            ("fn void main() { foo() = 4; }", "foo()"),
            ("fn void main() { self = x; }", "self"),
        ] {
            let err = parse("test", source).unwrap_err();
            let ParseError::InvalidLvalue { span, .. } = err else {
                panic!("expected InvalidLvalue for `{source}`, got {err:?}");
            };
            let start = span.offset();
            let end = start + span.len();
            assert_eq!(
                &source[start..end],
                expected_target,
                "wrong span for `{source}`"
            );
        }
    }

    #[test]
    fn rejects_chained_comparisons_and_allows_parenthesised_comparisons() {
        for source in [
            "fn void main() { bool x = a < b < c; }",
            "fn void main() { bool x = a == b == c; }",
            "fn void main() { bool x = a < b == c; }",
            "fn void main() { bool x = a == b < c; }",
        ] {
            let err = parse("test", source).unwrap_err();
            assert!(
                matches!(err, ParseError::ChainedComparison { .. }),
                "expected ChainedComparison for `{source}`, got {err:?}"
            );
        }

        let valid = "fn void main() { bool x = (a < b) < c; }";
        let program = parse("test", valid).unwrap();
        let DeclKind::Function(func) = &program[0].kind else {
            panic!("expected function");
        };
        let StmtKind::Block(stmts) = &func.body.as_ref().unwrap().kind else {
            panic!("expected block");
        };
        let StmtKind::VarDecl {
            init: Some(init), ..
        } = &stmts[0].kind
        else {
            panic!("expected var decl with init");
        };
        assert!(matches!(
            &init.kind,
            Binary {
                op: BinaryOp::Lt,
                left,
                right,
            } if matches!(
                &left.kind,
                Binary { op: BinaryOp::Lt, .. }
            ) && matches!(&right.kind, Variable(name) if name == "c")
        ));
    }

    #[test]
    fn reports_expected_and_found_tokens_and_recovers_multiple_errors() {
        let err = parse("test", "fn void main() { int x = 1 }").unwrap_err();
        assert_eq!(err.to_string(), "expected `;`, found `}`");

        let errs = parse_with_recovery(
            "test",
            r#"
            fn void first() {
                int x = 1
                int y = ;
            }
            fn void second() {
                return 1
            }
            "#,
        )
        .unwrap_err();
        assert!(
            errs.len() >= 2,
            "expected multiple recovered errors, got {:?}",
            errs
        );
    }

    #[test]
    fn allows_trailing_commas_in_params_args_and_array_literals() {
        let source = r#"
fn int add(int a, int b,) {
    return a + b;
}
fn void main() {
    int[2] xs = [1, 2,];
    int sum = add(1, 2,);
    Dog d = new Dog("Samo",);
    writeln("done",);
}
"#;
        let program = parse("test", source).unwrap();
        assert_eq!(program.len(), 2);
        assert!(parse("test", "fn void main() { writeln(,); }").is_err());
        assert!(parse("test", "fn void f(,) {}").is_err());
        assert!(parse("test", "fn void main() { int[] x = [,]; }").is_err());
    }
}
