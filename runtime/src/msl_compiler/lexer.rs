//! Metal Shading Language (MSL) tokenizer with basic preprocessor stripping.

#[derive(Clone, Debug, PartialEq)]
pub enum Token {
    Ident(String),
    IntLit(i64, bool), // (value, is_unsigned)
    FloatLit(f64, bool), // (value, is_half)
    // Punctuation
    LParen,
    RParen,
    LBrace,
    RBrace,
    LBracket,
    RBracket,
    Semi,
    Comma,
    Dot,
    Colon,
    ColonColon,
    Question,
    Arrow,
    // Operators
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    Amp,
    Pipe,
    Caret,
    Tilde,
    Bang,
    Eq,
    EqEq,
    BangEq,
    Lt,
    LtEq,
    Gt,
    GtEq,
    Shl,
    Shr,
    AmpAmp,
    PipePipe,
    PlusEq,
    MinusEq,
    StarEq,
    SlashEq,
    PercentEq,
    AmpEq,
    PipeEq,
    CaretEq,
    PlusPlus,
    MinusMinus,
    Eof,
}

pub fn tokenize(src: &str) -> Result<Vec<Token>, String> {
    use std::collections::HashMap;
    // Pass 1: strip comments and preprocessor directives (#include, #pragma, etc.)
    // while preserving simple `#define NAME VALUE` object-like macros.
    // Slice clean source spans directly so multi-byte UTF-8 characters remain intact.
    let mut macros: HashMap<&str, &str> = HashMap::new();
    let mut cleaned = String::with_capacity(src.len());
    let bytes = src.as_bytes();
    let mut i = 0;
    let mut chunk_start = 0;
    let mut at_line_start = true;
    while i < bytes.len() {
        let b = bytes[i];
        // Line comment
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
            cleaned.push_str(&src[chunk_start..i]);
            i += 2;
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            chunk_start = i;
            continue;
        }
        // Block comment
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            cleaned.push_str(&src[chunk_start..i]);
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                if bytes[i] == b'\n' {
                    cleaned.push('\n');
                }
                i += 1;
            }
            i = (i + 2).min(bytes.len());
            chunk_start = i;
            continue;
        }
        if at_line_start && b == b'#' {
            cleaned.push_str(&src[chunk_start..i]);
            let line_start = i;
            while i < bytes.len() {
                if bytes[i] == b'\\' && i + 1 < bytes.len() && bytes[i + 1] == b'\n' {
                    i += 2;
                    continue;
                }
                if bytes[i] == b'\n' {
                    break;
                }
                i += 1;
            }
            let directive = src[line_start..i].trim();
            if let Some(rest) = directive.strip_prefix("#define") {
                let rest = rest.trim();
                if let Some(sp) = rest.find(|c: char| c.is_whitespace()) {
                    let name = rest[..sp].trim();
                    let val = rest[sp..].trim();
                    if !name.contains('(') && !name.is_empty() && !val.is_empty() {
                        macros.insert(name, val);
                    }
                }
            }
            chunk_start = i;
            continue;
        }
        if b == b'\n' {
            at_line_start = true;
        } else if !b.is_ascii_whitespace() {
            at_line_start = false;
        }
        i += 1;
    }
    cleaned.push_str(&src[chunk_start..]);

    // Apply simple object-like macros in a single O(N) pass if any exist.
    let text = if macros.is_empty() {
        cleaned
    } else {
        expand_macros(&cleaned, &macros)
    };

    // Pass 2: lex tokens
    let mut tokens = Vec::new();
    let b = text.as_bytes();
    let mut p = 0;
    while p < b.len() {
        let c = b[p];
        if c.is_ascii_whitespace() {
            p += 1;
            continue;
        }
        // Identifier or keyword
        if c.is_ascii_alphabetic() || c == b'_' {
            let start = p;
            while p < b.len() && (b[p].is_ascii_alphanumeric() || b[p] == b'_') {
                p += 1;
            }
            tokens.push(Token::Ident(text[start..p].to_owned()));
            continue;
        }
        // Number (int or float, including .5)
        if c.is_ascii_digit() || (c == b'.' && p + 1 < b.len() && b[p + 1].is_ascii_digit()) {
            let start = p;
            if c == b'0' && p + 1 < b.len() && (b[p + 1] == b'x' || b[p + 1] == b'X') {
                p += 2;
                while p < b.len() && b[p].is_ascii_hexdigit() {
                    p += 1;
                }
                let hex = &text[start + 2..p];
                let mut is_u = false;
                while p < b.len() && matches!(b[p], b'u' | b'U' | b'l' | b'L') {
                    if matches!(b[p], b'u' | b'U') {
                        is_u = true;
                    }
                    p += 1;
                }
                let v = i64::from_str_radix(hex, 16)
                    .or_else(|_| u64::from_str_radix(hex, 16).map(|u| u as i64))
                    .map_err(|_| format!("invalid hex literal: 0x{hex}"))?;
                tokens.push(Token::IntLit(v, is_u));
                continue;
            }
            let mut is_float = c == b'.';
            while p < b.len() && b[p].is_ascii_digit() {
                p += 1;
            }
            if p < b.len() && b[p] == b'.' {
                is_float = true;
                p += 1;
                while p < b.len() && b[p].is_ascii_digit() {
                    p += 1;
                }
            }
            if p < b.len() && (b[p] == b'e' || b[p] == b'E') {
                is_float = true;
                p += 1;
                if p < b.len() && (b[p] == b'+' || b[p] == b'-') {
                    p += 1;
                }
                while p < b.len() && b[p].is_ascii_digit() {
                    p += 1;
                }
            }
            let num_str = &text[start..p];
            if p < b.len() && matches!(b[p], b'f' | b'F' | b'h' | b'H') {
                let is_half = matches!(b[p], b'h' | b'H');
                p += 1;
                let v: f64 = num_str
                    .parse()
                    .map_err(|_| format!("invalid float literal: {num_str}"))?;
                tokens.push(Token::FloatLit(v, is_half));
            } else if is_float {
                let v: f64 = num_str
                    .parse()
                    .map_err(|_| format!("invalid float literal: {num_str}"))?;
                tokens.push(Token::FloatLit(v, false));
            } else {
                let mut is_u = false;
                while p < b.len() && matches!(b[p], b'u' | b'U' | b'l' | b'L') {
                    if matches!(b[p], b'u' | b'U') {
                        is_u = true;
                    }
                    p += 1;
                }
                let v: i64 = num_str
                    .parse::<i64>()
                    .or_else(|_| num_str.parse::<u64>().map(|u| u as i64))
                    .map_err(|_| format!("invalid int literal: {num_str}"))?;
                tokens.push(Token::IntLit(v, is_u));
            }
            continue;
        }
        // Two-char operators
        let next = if p + 1 < b.len() { b[p + 1] } else { 0 };
        let two = match (c, next) {
            (b':', b':') => Some(Token::ColonColon),
            (b'-', b'>') => Some(Token::Arrow),
            (b'=', b'=') => Some(Token::EqEq),
            (b'!', b'=') => Some(Token::BangEq),
            (b'<', b'=') => Some(Token::LtEq),
            (b'>', b'=') => Some(Token::GtEq),
            (b'<', b'<') => Some(Token::Shl),
            (b'>', b'>') => Some(Token::Shr),
            (b'&', b'&') => Some(Token::AmpAmp),
            (b'|', b'|') => Some(Token::PipePipe),
            (b'+', b'=') => Some(Token::PlusEq),
            (b'-', b'=') => Some(Token::MinusEq),
            (b'*', b'=') => Some(Token::StarEq),
            (b'/', b'=') => Some(Token::SlashEq),
            (b'%', b'=') => Some(Token::PercentEq),
            (b'&', b'=') => Some(Token::AmpEq),
            (b'|', b'=') => Some(Token::PipeEq),
            (b'^', b'=') => Some(Token::CaretEq),
            (b'+', b'+') => Some(Token::PlusPlus),
            (b'-', b'-') => Some(Token::MinusMinus),
            _ => None,
        };
        if let Some(tok) = two {
            tokens.push(tok);
            p += 2;
            continue;
        }
        // Single-char punctuation/operators
        let one = match c {
            b'(' => Token::LParen,
            b')' => Token::RParen,
            b'{' => Token::LBrace,
            b'}' => Token::RBrace,
            b'[' => Token::LBracket,
            b']' => Token::RBracket,
            b';' => Token::Semi,
            b',' => Token::Comma,
            b'.' => Token::Dot,
            b':' => Token::Colon,
            b'?' => Token::Question,
            b'+' => Token::Plus,
            b'-' => Token::Minus,
            b'*' => Token::Star,
            b'/' => Token::Slash,
            b'%' => Token::Percent,
            b'&' => Token::Amp,
            b'|' => Token::Pipe,
            b'^' => Token::Caret,
            b'~' => Token::Tilde,
            b'!' => Token::Bang,
            b'=' => Token::Eq,
            b'<' => Token::Lt,
            b'>' => Token::Gt,
            _ => {
                let ch = text[p..].chars().next().unwrap_or(c as char);
                return Err(format!("unexpected character '{ch}' at offset {p}"));
            }
        };
        tokens.push(one);
        p += 1;
    }
    tokens.push(Token::Eof);
    Ok(tokens)
}

fn expand_macros(src: &str, macros: &std::collections::HashMap<&str, &str>) -> String {
    let mut out = String::with_capacity(src.len());
    let b = src.as_bytes();
    let mut i = 0;
    let mut copy_from = 0;
    while i < b.len() {
        if b[i].is_ascii_alphabetic() || b[i] == b'_' {
            let start = i;
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                i += 1;
            }
            let word = &src[start..i];
            if let Some(&replacement) = macros.get(word) {
                out.push_str(&src[copy_from..start]);
                out.push_str(replacement);
                copy_from = i;
            }
        } else {
            i += 1;
        }
    }
    out.push_str(&src[copy_from..]);
    out
}
