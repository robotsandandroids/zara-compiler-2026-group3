#[derive(PartialEq, Debug, Clone)]
pub enum TokenKind {
    Amp,
    AmpAmp,
    Pipe,
    PipePipe,
    Caret,
    Tilde,
    Percent,
    SemiColon,
    LBrack,
    RBrack,
    LParen,
    RParen,
    LBrace,
    RBrace,
    Equal,
    EqualEqual,
    Bang,
    BangEqual,
    Plus,
    PlusPlus,
    PlusEqual,
    Star,
    StarEqual,
    Slash,
    SlashEqual,
    Minus,
    MinusMinus,
    MinusEqual,
    Dot,
    Comma,
    Less,
    Greater,
    LessEqual,
    GreaterEqual,
    String(String),
    True,
    False,
    Int(String),
    Float(String),
    Ident(String),
    Extends,
    Class,
    New,
    SelfKw,
    DynamicCast,
    Impl,
    For,
    VoidT,
    FloatT,
    IntT,
    StringT,
    BoolT,
    Alias,
    Fn,
    If,
    Else,
    While,
    Do,
    Archetype,
    Return,
    Break,
    Continue,
    Eof,
    Illegal(char),
}

use utils::Location;

#[derive(PartialEq, Debug)]
pub struct Token {
    pub kind: TokenKind,
    pub pos: Location,
    /// Byte offset where this token starts in the source.
    pub offset: usize,
    /// Byte offset immediately after this token in the source.
    pub end_offset: usize,
}

/// Parses a decimal or `0x`/`0X` hexadecimal integer literal into `i64`.
pub fn parse_int_literal(s: &str) -> Result<i64, std::num::ParseIntError> {
    if let Some(hex) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        i64::from_str_radix(hex, 16)
    } else {
        s.parse::<i64>()
    }
}

/// Parses a decimal or `0x`/`0X` hexadecimal integer literal into `usize`.
pub fn parse_usize_literal(s: &str) -> Result<usize, std::num::ParseIntError> {
    if let Some(hex) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        usize::from_str_radix(hex, 16)
    } else {
        s.parse::<usize>()
    }
}
