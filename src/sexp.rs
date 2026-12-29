//! Reading and writing `planner/.sync.sexp`, an s-expression:
//!
//! `(("k3f9" :NOTE 46373 :STATE "todo" :TEXT "dentist" :TIME "15:00" :DATE 46373) ...)`
//!
//! Only what that file uses: lists, strings, integers and symbols
//! (keywords like `:NOTE`, and `NIL`).

use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Sexp {
    List(Vec<Sexp>),
    Str(String),
    Int(i64),
    /// A symbol, upper case as printed: `:NOTE`, `NIL`.
    Sym(String),
}

impl Sexp {
    pub fn nil() -> Sexp {
        Sexp::Sym("NIL".into())
    }

    pub fn is_nil(&self) -> bool {
        matches!(self, Sexp::Sym(s) if s == "NIL") || matches!(self, Sexp::List(v) if v.is_empty())
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Sexp::Str(s) => Some(s),
            _ => None,
        }
    }

    pub fn as_int(&self) -> Option<i64> {
        match self {
            Sexp::Int(n) => Some(*n),
            _ => None,
        }
    }

    pub fn as_list(&self) -> Option<&[Sexp]> {
        match self {
            Sexp::List(v) => Some(v),
            s if s.is_nil() => Some(&[]),
            _ => None,
        }
    }
}

#[derive(Debug)]
pub struct ParseError(pub String);

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "sexp: {}", self.0)
    }
}

impl std::error::Error for ParseError {}

pub fn parse(text: &str) -> Result<Sexp, ParseError> {
    let mut p = Parser { s: text.as_bytes(), i: 0, text };
    let v = p.value()?;
    p.skip_ws();
    if p.i != p.s.len() {
        return Err(ParseError(format!("trailing text at byte {}", p.i)));
    }
    Ok(v)
}

struct Parser<'a> {
    s: &'a [u8],
    i: usize,
    text: &'a str,
}

impl Parser<'_> {
    fn skip_ws(&mut self) {
        while self.i < self.s.len() && self.s[self.i].is_ascii_whitespace() {
            self.i += 1;
        }
    }

    fn value(&mut self) -> Result<Sexp, ParseError> {
        self.skip_ws();
        match self.s.get(self.i) {
            None => Err(ParseError("unexpected end".into())),
            Some(b'(') => {
                self.i += 1;
                let mut items = Vec::new();
                loop {
                    self.skip_ws();
                    match self.s.get(self.i) {
                        None => return Err(ParseError("unclosed (".into())),
                        Some(b')') => {
                            self.i += 1;
                            return Ok(Sexp::List(items));
                        }
                        _ => items.push(self.value()?),
                    }
                }
            }
            Some(b'"') => {
                self.i += 1;
                let mut out = String::new();
                let start = self.i;
                let mut seg = start;
                loop {
                    match self.s.get(self.i) {
                        None => return Err(ParseError("unclosed string".into())),
                        Some(b'"') => {
                            out.push_str(&self.text[seg..self.i]);
                            self.i += 1;
                            return Ok(Sexp::Str(out));
                        }
                        Some(b'\\') => {
                            out.push_str(&self.text[seg..self.i]);
                            self.i += 1;
                            // the next character, whatever it is (may be multibyte)
                            let rest = &self.text[self.i..];
                            let c = rest.chars().next().ok_or(ParseError("bad escape".into()))?;
                            out.push(c);
                            self.i += c.len_utf8();
                            seg = self.i;
                        }
                        Some(_) => self.i += 1,
                    }
                }
            }
            Some(_) => {
                let start = self.i;
                while self.i < self.s.len()
                    && !self.s[self.i].is_ascii_whitespace()
                    && !matches!(self.s[self.i], b'(' | b')' | b'"')
                {
                    self.i += 1;
                }
                let tok = &self.text[start..self.i];
                Ok(match tok.parse::<i64>() {
                    Ok(n) => Sexp::Int(n),
                    Err(_) => Sexp::Sym(tok.to_ascii_uppercase()),
                })
            }
        }
    }
}

/// One line, single spaces, `"` and `\` escaped in
/// strings, NIL for the empty list.
impl fmt::Display for Sexp {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Sexp::List(v) if v.is_empty() => write!(f, "NIL"),
            Sexp::List(v) => {
                write!(f, "(")?;
                for (k, x) in v.iter().enumerate() {
                    if k > 0 {
                        write!(f, " ")?;
                    }
                    write!(f, "{x}")?;
                }
                write!(f, ")")
            }
            Sexp::Str(s) => {
                write!(f, "\"")?;
                for c in s.chars() {
                    if c == '"' || c == '\\' {
                        write!(f, "\\")?;
                    }
                    write!(f, "{c}")?;
                }
                write!(f, "\"")
            }
            Sexp::Int(n) => write!(f, "{n}"),
            Sexp::Sym(s) => write!(f, "{s}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_sync_state() {
        let text = r#"(("ab12" :NOTE 46373 :STATE NIL :TEXT "room \"12\"" :TIME "16:00" :DATE 46373) ("cd34" :STATE "todo" :TEXT "buy milk" :TIME NIL :DATE 46377 :NOTE NIL))"#;
        let v = parse(text).unwrap();
        assert_eq!(v.to_string(), text);
        let records = v.as_list().unwrap();
        assert_eq!(records[0].as_list().unwrap()[0].as_str(), Some("ab12"));
    }

    #[test]
    fn empty_is_nil() {
        assert_eq!(parse("NIL").unwrap().as_list().unwrap().len(), 0);
        assert_eq!(Sexp::List(vec![]).to_string(), "NIL");
    }
}
