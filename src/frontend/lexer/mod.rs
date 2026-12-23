pub mod token;
use token::*;

use miette::{Diagnostic, NamedSource, SourceSpan};
use std::iter::Peekable;
use std::str::CharIndices;
use thiserror::Error;
use utils::Location;

#[derive(Error, Debug, Diagnostic)]
pub enum LexError {
    #[error("unclosed string literal")]
    #[diagnostic(
        code(lexer::unclosed_string),
        help("add a closing `\"` to terminate the string")
    )]
    UnclosedString {
        #[source_code]
        src: NamedSource<String>,
        #[label("string starts here and never ends")]
        span: SourceSpan,
    },

    #[error("unclosed block comment")]
    #[diagnostic(
        code(lexer::unclosed_block_comment),
        help("add `*/` to close this block comment")
    )]
    UnclosedBlockComment {
        #[source_code]
        src: NamedSource<String>,
        #[label("this block comment is never closed")]
        span: SourceSpan,
    },

    #[error("illegal character `{ch}`")]
    #[diagnostic(
        code(lexer::illegal_character),
        help("remove this character or replace it with a valid Zara token")
    )]
    IllegalCharacter {
        #[source_code]
        src: NamedSource<String>,
        #[label("this character is not part of Zara's syntax")]
        span: SourceSpan,
        ch: char,
    },

    #[error("{message}")]
    #[diagnostic(code(lexer::bracket_error))]
    BracketError {
        #[source_code]
        src: NamedSource<String>,
        message: String,
        #[help]
        help: String,
        #[label("{primary_label}")]
        primary_span: SourceSpan,
        primary_label: String,
        #[label("{secondary_label}")]
        secondary_span: Option<SourceSpan>,
        secondary_label: String,
    },
}

struct OpenBracket {
    ch: char,
    offset: usize,
}

pub struct Lexer<'a> {
    src: &'a str,
    name: &'a str,
    chars: Peekable<CharIndices<'a>>,
    offset: usize,
    token_start: usize,
    row: u32,
    col: u32,
    bracket_stack: Vec<OpenBracket>,
    error: Option<LexError>,
}

impl<'a> Lexer<'a> {
    pub fn new(name: &'a str, src: &'a str) -> Self {
        Self {
            src,
            name,
            chars: src.char_indices().peekable(),
            offset: 0,
            token_start: 0,
            row: 1,
            col: 0,
            bracket_stack: Vec::new(),
            error: None,
        }
    }

    fn peek(&mut self) -> Option<char> {
        self.chars.peek().map(|&(_, c)| c)
    }

    /// Peeks at the character after the current one without advancing.
    fn peek_next(&self) -> Option<char> {
        self.src[self.offset..].chars().nth(1)
    }

    /// Advances through a comment, keeping line/column tracking correct.
    fn advance_in_comment(&mut self) -> char {
        let c = self.advance();
        if c == '\n' {
            self.row += 1;
            self.col = 0;
        }
        c
    }

    /// Skips the rest of a `//` comment, including the terminating newline.
    fn skip_line_comment(&mut self) {
        while let Some(c) = self.peek() {
            if c == '\n' {
                self.advance_in_comment();
                break;
            }
            self.advance();
        }
    }

    /// Skips a `/* ... */` comment. `start` is the byte offset of the opening `/`.
    fn skip_block_comment(&mut self, start: usize) {
        while let Some(c) = self.peek() {
            if c == '*' {
                self.advance();
                if self.peek() == Some('/') {
                    self.advance();
                    return;
                }
            } else {
                self.advance_in_comment();
            }
        }

        self.set_error(LexError::UnclosedBlockComment {
            src: self.named_source(),
            span: (start, self.offset - start).into(),
        });
    }

    fn check(
        &mut self,
        expected_char: char,
        default_kind: TokenKind,
        expected_kind: TokenKind,
    ) -> Token {
        if self.peek() == Some(expected_char) {
            return self.take_compound_token(expected_kind);
        }
        self.make_token(default_kind)
    }

    fn check_either(
        &mut self,
        first_char: char,
        first_kind: TokenKind,
        second_char: char,
        second_kind: TokenKind,
        default_kind: TokenKind,
    ) -> Token {
        match self.peek() {
            Some(c) if c == first_char => self.take_compound_token(first_kind),
            Some(c) if c == second_char => self.take_compound_token(second_kind),
            _ => self.make_token(default_kind),
        }
    }

    fn take_compound_token(&mut self, kind: TokenKind) -> Token {
        let pos = Location {
            row: self.row,
            col: self.col,
        };
        self.advance();
        Token {
            kind,
            pos,
            offset: self.token_start,
            end_offset: self.offset,
        }
    }

    fn return_keyword_or_ident(&mut self, ident: String) -> Token {
        let len = ident.len() as u32 - 1;
        self.col -= len;
        let token = match ident.as_str() {
            "archetype" => self.make_token(TokenKind::Archetype),
            "class" => self.make_token(TokenKind::Class),
            "do" => self.make_token(TokenKind::Do),
            "extends" => self.make_token(TokenKind::Extends),
            "fn" => self.make_token(TokenKind::Fn),
            "for" => self.make_token(TokenKind::For),
            "float" => self.make_token(TokenKind::FloatT),
            "if" => self.make_token(TokenKind::If),
            "else" => self.make_token(TokenKind::Else),
            "int" => self.make_token(TokenKind::IntT),
            "string" => self.make_token(TokenKind::StringT),
            "bool" => self.make_token(TokenKind::BoolT),
            "true" => self.make_token(TokenKind::True),
            "false" => self.make_token(TokenKind::False),
            "alias" => self.make_token(TokenKind::Alias),
            "impl" => self.make_token(TokenKind::Impl),
            "new" => self.make_token(TokenKind::New),
            "self" => self.make_token(TokenKind::SelfKw),
            "dynamic_cast" => self.make_token(TokenKind::DynamicCast),
            "return" => self.make_token(TokenKind::Return),
            "break" => self.make_token(TokenKind::Break),
            "continue" => self.make_token(TokenKind::Continue),
            "void" => self.make_token(TokenKind::VoidT),
            "while" => self.make_token(TokenKind::While),
            _ => self.make_token(TokenKind::Ident(ident)),
        };
        self.col += len;
        token
    }

    fn set_error(&mut self, err: LexError) {
        if self.error.is_none() {
            self.error = Some(err);
        }
    }

    /// Takes the first lexical error encountered, if any.
    ///
    /// Lexing stops after the first error, so at most one error is stored.
    pub fn take_error(&mut self) -> Option<LexError> {
        self.error.take()
    }

    pub(crate) fn named_source(&self) -> NamedSource<String> {
        NamedSource::new(self.name, self.src.to_string())
    }

    #[allow(dead_code)]
    pub(crate) fn source(&self) -> &str {
        self.src
    }

    fn closer_for(opener: char) -> char {
        match opener {
            '(' => ')',
            '[' => ']',
            '{' => '}',
            _ => unreachable!(),
        }
    }

    fn push_bracket(&mut self, ch: char) {
        self.bracket_stack.push(OpenBracket {
            ch,
            offset: self.offset - ch.len_utf8(),
        });
    }

    fn pop_bracket(&mut self, found: char) {
        let close_offset = self.offset - found.len_utf8();
        match self.bracket_stack.pop() {
            None => {
                self.set_error(LexError::BracketError {
                    src: self.named_source(),
                    message: format!("unmatched closing `{found}`"),
                    help: format!(
                        "remove this `{found}` or add a matching opening bracket before it"
                    ),
                    primary_span: (close_offset, found.len_utf8()).into(),
                    primary_label: format!("unexpected `{found}` with no matching opener"),
                    secondary_span: None,
                    secondary_label: String::new(),
                });
            }
            Some(open) => {
                let expected = Self::closer_for(open.ch);
                if found != expected {
                    self.set_error(LexError::BracketError {
                        src: self.named_source(),
                        message: format!(
                            "mismatched bracket: expected `{expected}`, found `{found}`"
                        ),
                        help: format!(
                            "replace `{found}` with `{expected}`, or fix the opening bracket"
                        ),
                        primary_span: (close_offset, found.len_utf8()).into(),
                        primary_label: format!("this `{found}` does not close the opener"),
                        secondary_span: Some((open.offset, open.ch.len_utf8()).into()),
                        secondary_label: "opener is here".to_string(),
                    });
                }
            }
        }
    }

    fn check_unclosed(&mut self) {
        if let Some(open) = self.bracket_stack.pop() {
            let closer = Self::closer_for(open.ch);
            self.set_error(LexError::BracketError {
                src: self.named_source(),
                message: format!("unclosed `{}`", open.ch),
                help: format!("add a closing `{closer}` to match this `{}`", open.ch),
                primary_span: (open.offset, open.ch.len_utf8()).into(),
                primary_label: format!("`{}` opened here is never closed", open.ch),
                secondary_span: None,
                secondary_label: String::new(),
            });
        }
    }

    fn next_token(&mut self) -> Token {
        self.skip_whitespace();
        self.token_start = self.offset;
        if self.is_at_end() {
            self.check_unclosed();
            return self.make_token(TokenKind::Eof);
        }
        let c = self.advance();
        match c {
            ',' => self.make_token(TokenKind::Comma),
            '&' => self.check('&', TokenKind::Amp, TokenKind::AmpAmp),
            '|' => self.check('|', TokenKind::Pipe, TokenKind::PipePipe),
            '^' => self.make_token(TokenKind::Caret),
            '~' => self.make_token(TokenKind::Tilde),
            '%' => self.make_token(TokenKind::Percent),
            '.' => self.make_token(TokenKind::Dot),
            ';' => self.make_token(TokenKind::SemiColon),
            '(' => {
                self.push_bracket('(');
                self.make_token(TokenKind::LParen)
            }
            ')' => {
                self.pop_bracket(')');
                self.make_token(TokenKind::RParen)
            }
            '[' => {
                self.push_bracket('[');
                self.make_token(TokenKind::LBrack)
            }
            ']' => {
                self.pop_bracket(']');
                self.make_token(TokenKind::RBrack)
            }
            '{' => {
                self.push_bracket('{');
                self.make_token(TokenKind::LBrace)
            }
            '}' => {
                self.pop_bracket('}');
                self.make_token(TokenKind::RBrace)
            }
            '+' => self.check_either(
                '+',
                TokenKind::PlusPlus,
                '=',
                TokenKind::PlusEqual,
                TokenKind::Plus,
            ),
            '*' => self.check('=', TokenKind::Star, TokenKind::StarEqual),
            '-' => self.check_either(
                '-',
                TokenKind::MinusMinus,
                '=',
                TokenKind::MinusEqual,
                TokenKind::Minus,
            ),
            '/' => self.check('=', TokenKind::Slash, TokenKind::SlashEqual),
            '!' => self.check('=', TokenKind::Bang, TokenKind::BangEqual),
            '=' => self.check('=', TokenKind::Equal, TokenKind::EqualEqual),
            '>' => self.check('=', TokenKind::Greater, TokenKind::GreaterEqual),
            '<' => self.check('=', TokenKind::Less, TokenKind::LessEqual),
            '"' => {
                let start = self.offset - 1;
                let start_col = self.col;
                let mut str = String::new();
                while let Some(x) = self.peek()
                    && x != '"'
                {
                    self.advance();
                    // if you encounter a slash, look ahead one token and compare if they're
                    // supported sequences. if not interpret it as a literal string.
                    if x != '\\' {
                        str.push(x);
                        continue;
                    }
                    let Some(next) = self.peek() else {
                        break;
                    };
                    self.advance();

                    match next {
                        'n' => str.push('\n'),
                        't' => str.push('\t'),
                        '0' => str.push('\0'),
                        '"' => str.push('"'),
                        'r' => str.push('\r'),
                        '\\' => str.push('\\'),
                        _ => {
                            continue;
                        }
                    }
                }
                if self.is_at_end() {
                    self.set_error(LexError::UnclosedString {
                        src: self.named_source(),
                        span: (start, self.offset - start).into(),
                    });
                    return self.make_token(TokenKind::Eof);
                }
                self.advance();
                let end_col = self.col;
                self.col = start_col;
                let token = self.make_token(TokenKind::String(str));
                self.col = end_col;
                token
            }
            '0'..='9' => {
                let mut num = String::new();
                num.push(c);
                let mut is_float = false;
                if c == '0' && matches!(self.peek(), Some('x' | 'X')) {
                    let prefix = self.advance();
                    num.push(prefix);
                    let mut has_digits = false;
                    while let Some(x) = self.peek()
                        && x.is_ascii_hexdigit()
                    {
                        has_digits = true;
                        num.push(x);
                        self.advance();
                    }
                    if !has_digits {
                        self.set_error(LexError::IllegalCharacter {
                            src: self.named_source(),
                            span: (self.token_start, num.len()).into(),
                            ch: prefix,
                        });
                    }
                } else {
                    while let Some(x) = self.peek()
                        && x.is_numeric()
                    {
                        num.push(x);
                        self.advance();
                    }
                    if self.peek() == Some('.') {
                        is_float = true;
                        num.push('.');
                        self.advance();
                        while let Some(x) = self.peek()
                            && x.is_numeric()
                        {
                            num.push(x);
                            self.advance();
                        }
                    }
                }
                let len = num.len() as u32 - 1;
                self.col -= len;
                let kind = if is_float {
                    TokenKind::Float(num)
                } else {
                    TokenKind::Int(num)
                };
                let token = self.make_token(kind);
                self.col += len;
                token
            }
            'a'..='z' | 'A'..='Z' | '_' => {
                let mut ident = String::new();
                ident.push(c);
                while let Some(x) = self.peek()
                    && (x.is_alphanumeric() || x == '_')
                {
                    ident.push(x);
                    self.advance();
                }
                self.return_keyword_or_ident(ident)
            }
            _ => {
                self.set_error(LexError::IllegalCharacter {
                    src: self.named_source(),
                    span: (self.token_start, c.len_utf8()).into(),
                    ch: c,
                });
                self.make_token(TokenKind::Illegal(c))
            }
        }
    }

    fn skip_whitespace(&mut self) {
        loop {
            match self.peek() {
                None => {
                    self.col += 1;
                    break;
                }
                Some(' ' | '\r' | '\t') => {
                    self.advance();
                }
                Some('\n') => {
                    self.row += 1;
                    self.advance();
                    self.col = 0;
                }
                Some('/') => match self.peek_next() {
                    Some('/') => {
                        self.advance();
                        self.advance();
                        self.skip_line_comment();
                    }
                    Some('*') => {
                        let start = self.offset;
                        self.advance();
                        self.advance();
                        self.skip_block_comment(start);
                    }
                    _ => break,
                },
                Some(_) => break,
            }
        }
    }

    fn advance(&mut self) -> char {
        self.col += 1;
        let (i, c) = self.chars.next().expect("advance called at end of input");
        self.offset = i + c.len_utf8();
        c
    }

    fn is_at_end(&mut self) -> bool {
        self.chars.peek().is_none()
    }

    fn make_token(&self, kind: TokenKind) -> Token {
        let pos = Location {
            row: self.row,
            col: self.col,
        };
        Token {
            kind,
            pos,
            offset: self.token_start,
            end_offset: self.offset,
        }
    }
}

impl<'a> Iterator for Lexer<'a> {
    type Item = Token;
    fn next(&mut self) -> Option<Self::Item> {
        if self.error.is_some() {
            return None;
        }
        if self.is_at_end() {
            self.check_unclosed();
            return None;
        }
        let token = self.next_token();
        if self.error.is_some() {
            None
        } else {
            Some(token)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn token_byte_len(kind: &TokenKind) -> usize {
        match kind {
            TokenKind::EqualEqual
            | TokenKind::BangEqual
            | TokenKind::LessEqual
            | TokenKind::GreaterEqual
            | TokenKind::PlusEqual
            | TokenKind::MinusEqual
            | TokenKind::StarEqual
            | TokenKind::SlashEqual
            | TokenKind::PlusPlus
            | TokenKind::MinusMinus => 2,
            TokenKind::String(s) => s.len() + 2,
            TokenKind::Int(s) | TokenKind::Float(s) | TokenKind::Ident(s) => s.len(),
            TokenKind::Illegal(c) => c.len_utf8(),
            TokenKind::Eof => 0,
            TokenKind::Extends => "extends".len(),
            TokenKind::Class => "class".len(),
            TokenKind::New => "new".len(),
            TokenKind::SelfKw => "self".len(),
            TokenKind::DynamicCast => "dynamic_cast".len(),
            TokenKind::Impl => "impl".len(),
            TokenKind::For => "for".len(),
            TokenKind::VoidT => "void".len(),
            TokenKind::FloatT => "float".len(),
            TokenKind::IntT => "int".len(),
            TokenKind::StringT => "string".len(),
            TokenKind::BoolT => "bool".len(),
            TokenKind::True => "true".len(),
            TokenKind::False => "false".len(),
            TokenKind::Alias => "alias".len(),
            TokenKind::Fn => "fn".len(),
            TokenKind::If => "if".len(),
            TokenKind::Else => "else".len(),
            TokenKind::While => "while".len(),
            TokenKind::Do => "do".len(),
            TokenKind::Archetype => "archetype".len(),
            TokenKind::Return => "return".len(),
            TokenKind::Break => "break".len(),
            TokenKind::Continue => "continue".len(),
            _ => 1,
        }
    }

    fn tok(kind: TokenKind, row: u32, col: u32, offset: usize) -> Token {
        let end_offset = offset + token_byte_len(&kind);
        Token {
            kind,
            pos: Location { row, col },
            offset,
            end_offset,
        }
    }

    #[test]
    fn single_punctuations() {
        use TokenKind::*;
        let mut lexer = Lexer::new("test", ";()\n{}=!+*-/.><&,[]");
        assert_eq!(tok(SemiColon, 1, 1, 0), lexer.next_token());
        assert_eq!(tok(LParen, 1, 2, 1), lexer.next_token());
        assert_eq!(tok(RParen, 1, 3, 2), lexer.next_token());
        assert_eq!(tok(LBrace, 2, 1, 4), lexer.next_token());
        assert_eq!(tok(RBrace, 2, 2, 5), lexer.next_token());
        assert_eq!(tok(Equal, 2, 3, 6), lexer.next_token());
        assert_eq!(tok(Bang, 2, 4, 7), lexer.next_token());
        assert_eq!(tok(Plus, 2, 5, 8), lexer.next_token());
        assert_eq!(tok(Star, 2, 6, 9), lexer.next_token());
        assert_eq!(tok(Minus, 2, 7, 10), lexer.next_token());
        assert_eq!(tok(Slash, 2, 8, 11), lexer.next_token());
        assert_eq!(tok(Dot, 2, 9, 12), lexer.next_token());
        assert_eq!(tok(Greater, 2, 10, 13), lexer.next_token());
        assert_eq!(tok(Less, 2, 11, 14), lexer.next_token());
        assert_eq!(tok(Amp, 2, 12, 15), lexer.next_token());
        assert_eq!(tok(Comma, 2, 13, 16), lexer.next_token());
        assert_eq!(tok(LBrack, 2, 14, 17), lexer.next_token());
        assert_eq!(tok(RBrack, 2, 15, 18), lexer.next_token());
    }

    #[test]
    fn compound_punctuations() {
        use TokenKind::*;
        let mut lexer = Lexer::new("test", "==\n!=\n>=\n<=\n+=\n-=\n*=\n/=\n++\n--");
        assert_eq!(tok(EqualEqual, 1, 1, 0), lexer.next_token());
        assert_eq!(tok(BangEqual, 2, 1, 3), lexer.next_token());
        assert_eq!(tok(GreaterEqual, 3, 1, 6), lexer.next_token());
        assert_eq!(tok(LessEqual, 4, 1, 9), lexer.next_token());
        assert_eq!(tok(PlusEqual, 5, 1, 12), lexer.next_token());
        assert_eq!(tok(MinusEqual, 6, 1, 15), lexer.next_token());
        assert_eq!(tok(StarEqual, 7, 1, 18), lexer.next_token());
        assert_eq!(tok(SlashEqual, 8, 1, 21), lexer.next_token());
        assert_eq!(tok(PlusPlus, 9, 1, 24), lexer.next_token());
        assert_eq!(tok(MinusMinus, 10, 1, 27), lexer.next_token());
    }

    #[test]
    fn strings() {
        use TokenKind::*;
        let mut lexer = Lexer::new("test", "\"hello world\"");
        assert_eq!(
            tok(String("hello world".to_string()), 1, 1, 0),
            lexer.next_token()
        );
    }

    #[test]
    fn escaped_strings_keep_their_start_position() {
        use TokenKind::*;
        let mut lexer = Lexer::new("test", "int x = \"a\\tb\";");
        assert_eq!(tok(IntT, 1, 1, 0), lexer.next_token());
        assert_eq!(tok(Ident("x".to_string()), 1, 5, 4), lexer.next_token());
        assert_eq!(tok(Equal, 1, 7, 6), lexer.next_token());

        let string = lexer.next_token();
        assert_eq!(string.kind, String("a\tb".to_string()));
        assert_eq!(string.pos, Location { row: 1, col: 9 });
        assert_eq!(string.offset, 8);
        assert_eq!(string.end_offset, 14);

        assert_eq!(tok(SemiColon, 1, 15, 14), lexer.next_token());
    }

    #[test]
    fn numbers() {
        use TokenKind::*;
        let mut lexer = Lexer::new("test", "69.420\n73");
        assert_eq!(
            tok(Float("69.420".to_string()), 1, 1, 0),
            lexer.next_token()
        );
        assert_eq!(tok(Int("73".to_string()), 2, 1, 7), lexer.next_token());
    }

    #[test]
    fn idents() {
        use TokenKind::*;
        let mut lexer = Lexer::new("test", "ur_mom\nUrDad");
        assert_eq!(
            tok(Ident("ur_mom".to_string()), 1, 1, 0),
            lexer.next_token()
        );
        assert_eq!(tok(Ident("UrDad".to_string()), 2, 1, 7), lexer.next_token());
    }

    #[test]
    fn keywords() {
        use TokenKind::*;
        let mut lexer = Lexer::new(
            "test",
            "class\nint\narchetype\nfloat\nfn\nif\nelse\nvoid\nimpl\nfor\nwhile\nextends\nnew\nreturn\nstring\nalias\n",
        );
        assert_eq!(tok(Class, 1, 1, 0), lexer.next_token());
        assert_eq!(tok(IntT, 2, 1, 6), lexer.next_token());
        assert_eq!(tok(Archetype, 3, 1, 10), lexer.next_token());
        assert_eq!(tok(FloatT, 4, 1, 20), lexer.next_token());
        assert_eq!(tok(Fn, 5, 1, 26), lexer.next_token());
        assert_eq!(tok(If, 6, 1, 29), lexer.next_token());
        assert_eq!(tok(Else, 7, 1, 32), lexer.next_token());
        assert_eq!(tok(VoidT, 8, 1, 37), lexer.next_token());
        assert_eq!(tok(Impl, 9, 1, 42), lexer.next_token());
        assert_eq!(tok(For, 10, 1, 47), lexer.next_token());
        assert_eq!(tok(While, 11, 1, 51), lexer.next_token());
        assert_eq!(tok(Extends, 12, 1, 57), lexer.next_token());
        assert_eq!(tok(New, 13, 1, 65), lexer.next_token());
        assert_eq!(tok(Return, 14, 1, 69), lexer.next_token());
        assert_eq!(tok(StringT, 15, 1, 76), lexer.next_token());
        assert_eq!(tok(Alias, 16, 1, 83), lexer.next_token());
    }

    #[test]
    fn bool_keyword_and_literals() {
        use TokenKind::*;
        let mut lexer = Lexer::new("test", "bool true false");
        assert_eq!(tok(BoolT, 1, 1, 0), lexer.next_token());
        assert_eq!(tok(True, 1, 6, 5), lexer.next_token());
        assert_eq!(tok(False, 1, 11, 10), lexer.next_token());
    }

    #[test]
    fn class_expression_keywords() {
        use TokenKind::*;
        let mut lexer = Lexer::new("test", "self dynamic_cast");
        assert_eq!(tok(SelfKw, 1, 1, 0), lexer.next_token());
        assert_eq!(tok(DynamicCast, 1, 6, 5), lexer.next_token());
    }

    #[test]
    fn loop_keyword() {
        use TokenKind::*;
        let mut lexer = Lexer::new("test", "do");
        assert_eq!(tok(Do, 1, 1, 0), lexer.next_token());
    }

    #[test]
    fn loop_control_keywords() {
        use TokenKind::*;
        let mut lexer = Lexer::new("test", "break continue");
        assert_eq!(tok(Break, 1, 1, 0), lexer.next_token());
        assert_eq!(tok(Continue, 1, 7, 6), lexer.next_token());
    }

    #[test]
    fn line_comments_are_skipped() {
        use TokenKind::*;
        let mut lexer = Lexer::new("test", "// hi\nint x;");
        assert_eq!(tok(IntT, 2, 1, 6), lexer.next_token());
        assert_eq!(tok(Ident("x".to_string()), 2, 5, 10), lexer.next_token());
        assert_eq!(tok(SemiColon, 2, 6, 11), lexer.next_token());
    }

    #[test]
    fn line_comment_at_end_of_file_is_skipped() {
        use TokenKind::*;
        let kinds: Vec<_> = Lexer::new("test", "int x; // done")
            .map(|token| token.kind)
            .collect();
        assert_eq!(kinds, vec![IntT, Ident("x".to_string()), SemiColon, Eof]);
    }

    #[test]
    fn block_comments_are_skipped() {
        use TokenKind::*;
        let mut lexer = Lexer::new("test", "/* hi */ int x;");
        assert_eq!(tok(IntT, 1, 10, 9), lexer.next_token());
        assert_eq!(tok(Ident("x".to_string()), 1, 14, 13), lexer.next_token());
        assert_eq!(tok(SemiColon, 1, 15, 14), lexer.next_token());
    }

    #[test]
    fn multiline_block_comments_track_positions() {
        use TokenKind::*;
        let mut lexer = Lexer::new("test", "/* a\nb */int x;");
        assert_eq!(tok(IntT, 2, 5, 9), lexer.next_token());
        assert_eq!(tok(Ident("x".to_string()), 2, 9, 13), lexer.next_token());
    }

    #[test]
    fn comments_can_appear_between_tokens() {
        use TokenKind::*;
        let kinds: Vec<_> = Lexer::new("test", "// one\nint/* two */x; // three\n/* four */int y;")
            .map(|token| token.kind)
            .collect();
        assert_eq!(
            kinds,
            vec![
                IntT,
                Ident("x".to_string()),
                SemiColon,
                IntT,
                Ident("y".to_string()),
                SemiColon,
            ]
        );
    }

    #[test]
    fn illegal_character_is_reported() {
        let mut lexer = Lexer::new("test", "@");
        assert!(lexer.next().is_none());
        assert!(matches!(
            lexer.take_error(),
            Some(LexError::IllegalCharacter { ch: '@', .. })
        ));
    }

    #[test]
    fn unclosed_string_is_reported() {
        let mut lexer = Lexer::new("test", "\"oops");
        assert!(lexer.next().is_none());
        assert!(matches!(
            lexer.take_error(),
            Some(LexError::UnclosedString { .. })
        ));
    }

    #[test]
    fn unclosed_block_comment_is_reported() {
        let mut lexer = Lexer::new("test", "/* never closed");
        assert!(lexer.next().is_none());
        assert!(matches!(
            lexer.take_error(),
            Some(LexError::UnclosedBlockComment { .. })
        ));
    }

    #[test]
    fn unmatched_closing_bracket_is_reported() {
        let mut lexer = Lexer::new("test", "(]");
        assert!(lexer.next().is_some());
        assert!(lexer.next().is_none());
        assert!(matches!(
            lexer.take_error(),
            Some(LexError::BracketError { message, .. }) if message.contains("mismatched")
        ));
    }

    #[test]
    fn unclosed_bracket_is_reported_at_eof() {
        let mut lexer = Lexer::new("test", "(");
        assert!(lexer.next().is_some());
        assert!(lexer.next().is_none());
        assert!(matches!(
            lexer.take_error(),
            Some(LexError::BracketError { message, .. }) if message.contains("unclosed")
        ));
    }

    #[test]
    fn balanced_brackets_ok() {
        use TokenKind::*;
        let src = "([{}])";
        let tokens: Vec<_> = Lexer::new("test", src).collect();
        assert_eq!(
            tokens.iter().map(|t| &t.kind).collect::<Vec<_>>(),
            vec![&LParen, &LBrack, &LBrace, &RBrace, &RBrack, &RParen]
        );
    }

    #[test]
    fn balanced_multiple_pairs() {
        use TokenKind::*;
        let src = "() [] {}";
        let tokens: Vec<_> = Lexer::new("test", src).collect();
        let kinds: Vec<_> = tokens.iter().map(|t| &t.kind).collect();
        assert_eq!(
            kinds,
            vec![&LParen, &RParen, &LBrack, &RBrack, &LBrace, &RBrace]
        );
    }

    #[test]
    fn hex_literals_and_invalid_prefix() {
        let mut lexer = Lexer::new("test", "0xFF 0X1a2B 0x0");
        let kinds: Vec<_> = lexer.by_ref().map(|t| t.kind).collect();
        assert!(lexer.take_error().is_none());
        assert_eq!(
            kinds,
            vec![
                TokenKind::Int("0xFF".into()),
                TokenKind::Int("0X1a2B".into()),
                TokenKind::Int("0x0".into()),
            ]
        );
        assert_eq!(token::parse_int_literal("0xFF").unwrap(), 255);
        assert_eq!(token::parse_int_literal("0X1a2B").unwrap(), 0x1a2B);

        let mut bad = Lexer::new("test", "0x");
        let _ = bad.by_ref().collect::<Vec<_>>();
        assert!(bad.take_error().is_some());
    }
}
