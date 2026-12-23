//! Adapter between the existing Zara lexer and rustlr's tokenizer interface.

use super::ast::Ast;
use crate::frontend::lexer::LexError;
use crate::frontend::lexer::Lexer;
use crate::frontend::lexer::token::TokenKind;
use rustlr::lexer_interface::{TerminalToken, Tokenizer};

pub struct ZaraTokenizer<'a> {
    lexer: Lexer<'a>,
    name: &'a str,
    line: usize,
    column: usize,
    error: Option<LexError>,
}

impl<'a> ZaraTokenizer<'a> {
    pub fn new(name: &'a str, source: &'a str) -> Self {
        Self {
            lexer: Lexer::new(name, source),
            name,
            line: 1,
            column: 1,
            error: None,
        }
    }

    pub fn take_error(&mut self) -> Option<LexError> {
        self.error.take()
    }
}

impl<'a> Tokenizer<'a, Ast> for ZaraTokenizer<'a> {
    fn nextsym(&mut self) -> Option<TerminalToken<'a, Ast>> {
        let token = match self.lexer.next() {
            Some(token) => token,
            None => {
                if self.error.is_none() {
                    self.error = self.lexer.take_error();
                }
                return None;
            }
        };

        let (sym, value): (&'static str, Ast) = match token.kind {
            TokenKind::Eof => return None,

            TokenKind::Int(s) => (
                "INT_LIT",
                Ast::Int(crate::frontend::lexer::token::parse_int_literal(&s).unwrap_or(0)),
            ),
            TokenKind::Float(s) => ("FLOAT_LIT", Ast::Float(s.parse().unwrap_or(0.0))),
            TokenKind::String(s) => ("STRING_LIT", Ast::Str(s)),
            TokenKind::True => ("TRUE", Ast::Bool(true)),
            TokenKind::False => ("FALSE", Ast::Bool(false)),

            TokenKind::Ident(s) => ("IDENT", Ast::Ident(s)),

            TokenKind::If => ("IF", Ast::Empty),
            TokenKind::Else => ("ELSE", Ast::Empty),
            TokenKind::Do => ("DO", Ast::Empty),
            TokenKind::SelfKw => ("IDENT", Ast::Ident("self".into())),
            TokenKind::DynamicCast => ("IDENT", Ast::Ident("dynamic_cast".into())),

            TokenKind::SemiColon => ("SEMI", Ast::Empty),
            TokenKind::LBrack => ("LBRACK", Ast::Empty),
            TokenKind::RBrack => ("RBRACK", Ast::Empty),
            TokenKind::LParen => ("LPAREN", Ast::Empty),
            TokenKind::RParen => ("RPAREN", Ast::Empty),
            TokenKind::LBrace => ("LBRACE", Ast::Empty),
            TokenKind::RBrace => ("RBRACE", Ast::Empty),
            TokenKind::Equal => ("ASSIGN", Ast::Empty),
            TokenKind::EqualEqual => ("EQEQ", Ast::Empty),
            TokenKind::Bang => ("NOT", Ast::Empty),
            TokenKind::BangEqual => ("NEQ", Ast::Empty),
            TokenKind::Plus => ("PLUS", Ast::Empty),
            TokenKind::PlusPlus => ("PLUSPLUS", Ast::Empty),
            TokenKind::PlusEqual => ("PLUSEQ", Ast::Empty),
            TokenKind::Star => ("STAR", Ast::Empty),
            TokenKind::StarEqual => ("STAREQ", Ast::Empty),
            TokenKind::Slash => ("SLASH", Ast::Empty),
            TokenKind::SlashEqual => ("SLASHEQ", Ast::Empty),
            TokenKind::Minus => ("MINUS", Ast::Empty),
            TokenKind::MinusMinus => ("MINUSMINUS", Ast::Empty),
            TokenKind::MinusEqual => ("MINUSEQ", Ast::Empty),
            TokenKind::Dot => ("DOT", Ast::Empty),
            TokenKind::Comma => ("COMMA", Ast::Empty),
            TokenKind::Less => ("LT", Ast::Empty),
            TokenKind::Greater => ("GT", Ast::Empty),
            TokenKind::LessEqual => ("LE", Ast::Empty),
            TokenKind::GreaterEqual => ("GE", Ast::Empty),
            TokenKind::Amp => ("AMP", Ast::Empty),
            TokenKind::AmpAmp => ("ANDAND", Ast::Empty),
            TokenKind::Pipe => ("PIPE", Ast::Empty),
            TokenKind::PipePipe => ("OROR", Ast::Empty),
            TokenKind::Caret => ("CARET", Ast::Empty),
            TokenKind::Tilde => ("TILDE", Ast::Empty),
            TokenKind::Percent => ("PERCENT", Ast::Empty),

            // Recognised by the lexer, but not yet produced by this grammar.
            // Declaring the terminals makes them clean parse errors instead of
            // unknown-symbol failures.
            TokenKind::Extends => ("EXTENDS", Ast::Empty),
            TokenKind::Class => ("CLASS", Ast::Empty),
            TokenKind::New => ("NEW", Ast::Empty),
            TokenKind::Impl => ("IMPL", Ast::Empty),
            TokenKind::For => ("FOR", Ast::Empty),
            TokenKind::VoidT => ("VOID_T", Ast::Type("void".into())),
            TokenKind::FloatT => ("FLOAT_T", Ast::Type("float".into())),
            TokenKind::IntT => ("INT_T", Ast::Type("int".into())),
            TokenKind::StringT => ("STRING_T", Ast::Type("string".into())),
            TokenKind::BoolT => ("BOOL_T", Ast::Type("bool".into())),
            TokenKind::Alias => ("ALIAS", Ast::Empty),
            TokenKind::Fn => ("FN", Ast::Empty),
            TokenKind::While => ("WHILE", Ast::Empty),
            TokenKind::Archetype => ("ARCHETYPE", Ast::Empty),
            TokenKind::Return => ("RETURN", Ast::Empty),
            TokenKind::Break => ("BREAK", Ast::Empty),
            TokenKind::Continue => ("CONTINUE", Ast::Empty),

            TokenKind::Illegal(c) => ("ILLEGAL", Ast::Str(c.to_string())),
        };

        self.line = token.pos.row as usize;
        self.column = token.pos.col as usize;

        Some(TerminalToken::new(sym, value, self.line, self.column))
    }

    fn linenum(&self) -> usize {
        self.line
    }

    fn column(&self) -> usize {
        self.column
    }

    fn source(&self) -> &str {
        self.name
    }
}
