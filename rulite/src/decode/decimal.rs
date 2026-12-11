//! T-SQL `decimal` arithmetic for vpic.Conversion formulas,
//! ported 1:1 from `src/vpic/tsql-decimal.ts` (see that file for
//! the typing rules and the live-API verification note).

use num_bigint::BigInt;
use num_traits::{One, Signed, Zero};

#[derive(Debug, Clone)]
pub struct TsqlDecimal {
    /// value = mantissa / 10^scale
    pub mantissa: BigInt,
    pub precision: i64,
    pub scale: i64,
}

const MAX_PRECISION: i64 = 38;
const MIN_DIV_SCALE: i64 = 6;

fn pow10(n: i64) -> BigInt {
    let mut r = BigInt::one();
    for _ in 0..n {
        r *= 10;
    }
    r
}

pub fn parse_decimal_literal(text: &str) -> Result<TsqlDecimal, String> {
    // /^(\d*)(?:\.(\d*))?$/
    let (int_part, frac_part) = match text.split_once('.') {
        Some((a, b)) => (a, Some(b)),
        None => (text, None),
    };
    let valid = |s: &str| s.chars().all(|c| c.is_ascii_digit());
    if !valid(int_part) || frac_part.map(|f| !valid(f)).unwrap_or(false) {
        return Err(format!("invalid decimal literal: {text}"));
    }
    if int_part.is_empty() && frac_part.unwrap_or("").is_empty() {
        return Err(format!("invalid decimal literal: {text}"));
    }
    let int_digits = int_part.trim_start_matches('0');
    let frac = frac_part.unwrap_or("");
    let scale = frac.len() as i64;
    let precision = (int_digits.len() as i64 + scale).max(scale).max(1);
    let joined = format!("{int_digits}{frac}");
    let mantissa: BigInt = if joined.is_empty() {
        BigInt::zero()
    } else {
        joined
            .parse()
            .map_err(|_| format!("invalid decimal literal: {text}"))?
    };
    Ok(TsqlDecimal {
        mantissa,
        precision,
        scale,
    })
}

/// Divides and truncates toward zero (BigInt `/` semantics).
fn trunc_div(a: &BigInt, b: &BigInt) -> BigInt {
    a / b
}

/// Divides and rounds half away from zero.
fn round_div(a: &BigInt, b: &BigInt) -> BigInt {
    let negative = (a < &BigInt::zero()) != (b < &BigInt::zero());
    let abs_a = a.abs();
    let abs_b = b.abs();
    let mut q = &abs_a / &abs_b;
    if (&abs_a % &abs_b) * BigInt::from(2) >= abs_b {
        q += BigInt::one();
    }
    if negative {
        -q
    } else {
        q
    }
}

fn fit_precision(p: i64, s: i64) -> (i64, i64) {
    if p <= MAX_PRECISION {
        return (p, s);
    }
    let integral = p - s;
    (
        MAX_PRECISION,
        s.min((MAX_PRECISION - integral).max(MIN_DIV_SCALE)),
    )
}

fn with_scale(mantissa: &BigInt, from: i64, to: i64, round: bool) -> BigInt {
    if to >= from {
        mantissa * pow10(to - from)
    } else {
        let divisor = pow10(from - to);
        if round {
            round_div(mantissa, &divisor)
        } else {
            trunc_div(mantissa, &divisor)
        }
    }
}

pub fn add(a: &TsqlDecimal, b: &TsqlDecimal, subtract: bool) -> TsqlDecimal {
    let s0 = a.scale.max(b.scale);
    let p0 = (a.precision - a.scale).max(b.precision - b.scale) + s0 + 1;
    let (p, s) = fit_precision(p0, s0);
    let sum = &a.mantissa * pow10(s0 - a.scale)
        + (if subtract {
            -BigInt::one()
        } else {
            BigInt::one()
        }) * &b.mantissa
            * pow10(s0 - b.scale);
    TsqlDecimal {
        mantissa: with_scale(&sum, s0, s, true),
        precision: p,
        scale: s,
    }
}

pub fn mul(a: &TsqlDecimal, b: &TsqlDecimal) -> TsqlDecimal {
    let s0 = a.scale + b.scale;
    let (p, s) = fit_precision(a.precision + b.precision + 1, s0);
    TsqlDecimal {
        mantissa: with_scale(&(&a.mantissa * &b.mantissa), s0, s, true),
        precision: p,
        scale: s,
    }
}

pub fn div(a: &TsqlDecimal, b: &TsqlDecimal) -> Result<TsqlDecimal, String> {
    if b.mantissa.is_zero() {
        return Err("Divide by zero error encountered.".to_string());
    }
    let s0 = MIN_DIV_SCALE.max(a.scale + b.precision + 1);
    let (p, s) = fit_precision(a.precision - a.scale + b.scale + s0, s0);
    let shift = s + b.scale - a.scale;
    let (numerator, denominator) = if shift >= 0 {
        (&a.mantissa * pow10(shift), b.mantissa.clone())
    } else {
        (a.mantissa.clone(), &b.mantissa * pow10(-shift))
    };
    Ok(TsqlDecimal {
        mantissa: trunc_div(&numerator, &denominator),
        precision: p,
        scale: s,
    })
}

pub fn negate(a: &TsqlDecimal) -> TsqlDecimal {
    TsqlDecimal {
        mantissa: -&a.mantissa,
        precision: a.precision,
        scale: a.scale,
    }
}

/// CAST(decimal AS varchar): all scale digits, leading "0." for |x| < 1.
pub fn decimal_to_string(d: &TsqlDecimal) -> String {
    let negative = d.mantissa < BigInt::zero();
    let mut digits = d.mantissa.abs().to_string();
    while (digits.len() as i64) < d.scale + 1 {
        digits = format!("0{digits}");
    }
    let split = digits.len() - d.scale as usize;
    let int_part = &digits[..split];
    let frac = &digits[split..];
    let text = if d.scale > 0 {
        format!("{int_part}.{frac}")
    } else {
        int_part.to_string()
    };
    if negative && !d.mantissa.is_zero() {
        format!("-{text}")
    } else {
        text
    }
}

#[derive(Debug, Clone)]
enum Token {
    Num(TsqlDecimal),
    Op(char),
}

fn tokenize(expr: &str) -> Result<Vec<Token>, String> {
    let chars: Vec<char> = expr.chars().collect();
    let mut tokens = Vec::new();
    let mut pos = 0usize;
    while pos < chars.len() {
        // skip whitespace like the sticky regex's \s*
        while pos < chars.len() && chars[pos].is_whitespace() {
            pos += 1;
        }
        if pos >= chars.len() {
            break;
        }
        let c = chars[pos];
        if c.is_ascii_digit() || c == '.' {
            let start = pos;
            let mut seen_dot = false;
            while pos < chars.len() {
                let ch = chars[pos];
                if ch.is_ascii_digit() {
                    pos += 1;
                } else if ch == '.' && !seen_dot {
                    seen_dot = true;
                    pos += 1;
                } else {
                    break;
                }
            }
            let text: String = chars[start..pos].iter().collect();
            tokens.push(Token::Num(parse_decimal_literal(&text)?));
        } else if "+-*/()".contains(c) {
            tokens.push(Token::Op(c));
            pos += 1;
        } else {
            return Err(format!("unexpected input at {pos}: {expr}"));
        }
    }
    Ok(tokens)
}

struct Parser {
    tokens: Vec<Token>,
    i: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.i)
    }
    fn next(&mut self) -> Option<Token> {
        let t = self.tokens.get(self.i).cloned();
        if t.is_some() {
            self.i += 1;
        }
        t
    }
    fn primary(&mut self) -> Result<TsqlDecimal, String> {
        match self.next() {
            None => Err("unexpected end of expression".to_string()),
            Some(Token::Num(v)) => Ok(v),
            Some(Token::Op('(')) => {
                let v = self.expression()?;
                match self.next() {
                    Some(Token::Op(')')) => Ok(v),
                    _ => Err("missing ')'".to_string()),
                }
            }
            Some(Token::Op('-')) => Ok(negate(&self.primary()?)),
            Some(Token::Op('+')) => self.primary(),
            Some(Token::Op(c)) => Err(format!("unexpected operator {c}")),
        }
    }
    fn term(&mut self) -> Result<TsqlDecimal, String> {
        let mut left = self.primary()?;
        while let Some(Token::Op(c)) = self.peek() {
            if *c != '*' && *c != '/' {
                break;
            }
            let op = *c;
            self.i += 1;
            let right = self.primary()?;
            left = if op == '*' {
                mul(&left, &right)
            } else {
                div(&left, &right)?
            };
        }
        Ok(left)
    }
    fn expression(&mut self) -> Result<TsqlDecimal, String> {
        let mut left = self.term()?;
        while let Some(Token::Op(c)) = self.peek() {
            if *c != '+' && *c != '-' {
                break;
            }
            let op = *c;
            self.i += 1;
            let right = self.term()?;
            left = add(&left, &right, op == '-');
        }
        Ok(left)
    }
}

/// Evaluates + - * / and parentheses over decimal literals, the
/// only shapes vpic.Conversion formulas take once '#x#' is
/// substituted. Errors otherwise (the decoder then stores '0',
/// as the source does on any SQL error).
pub fn evaluate_decimal_expression(expr: &str) -> Result<String, String> {
    let tokens = tokenize(expr)?;
    let mut parser = Parser { tokens, i: 0 };
    let result = parser.expression()?;
    if parser.i != parser.tokens.len() {
        return Err("trailing input".to_string());
    }
    Ok(decimal_to_string(&result))
}
