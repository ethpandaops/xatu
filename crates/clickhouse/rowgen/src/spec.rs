use std::collections::BTreeMap;

use anyhow::{Context, Result, bail};
use serde::Deserialize;

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Spec {
    #[serde(default)]
    pub(crate) aliases: BTreeMap<String, String>,
    #[serde(default)]
    pub(crate) convert: BTreeMap<String, String>,
    #[serde(default)]
    pub(crate) synonyms: BTreeMap<String, String>,
    pub(crate) tables: BTreeMap<String, TableSpec>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct TableSpec {
    #[serde(default)]
    pub(crate) custom: bool,
    #[serde(default)]
    pub(crate) telemetry: bool,
    #[serde(default)]
    pub(crate) events: Vec<String>,
    pub(crate) payload: Option<String>,
    pub(crate) additional: Option<String>,
    pub(crate) predicate: Option<String>,
    #[serde(default)]
    pub(crate) require: Vec<String>,
    #[serde(default)]
    pub(crate) roots: Vec<String>,
    #[serde(default)]
    pub(crate) additional_first: bool,
    #[serde(default)]
    pub(crate) convert: BTreeMap<String, String>,
    #[serde(default)]
    pub(crate) strip_prefix: Vec<String>,
    pub(crate) each: Option<String>,
    #[serde(default, rename = "let")]
    pub(crate) lets: Vec<BTreeMap<String, String>>,
    #[serde(default)]
    pub(crate) columns: BTreeMap<String, String>,
}

impl TableSpec {
    pub(crate) fn lets(&self) -> Result<Vec<(String, String)>> {
        let mut out = Vec::new();
        for entry in &self.lets {
            if entry.len() != 1 {
                bail!("each `let` entry must have exactly one name");
            }
            out.extend(entry.iter().map(|(k, v)| (k.clone(), v.clone())));
        }
        Ok(out)
    }
}

pub(crate) fn load(path: &std::path::Path) -> Result<Spec> {
    let raw = std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    serde_yaml::from_str(&raw).with_context(|| format!("parsing {}", path.display()))
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Expr {
    Path(Vec<String>),
    Var(String, Vec<String>),
    Call(String, Vec<Expr>, Vec<String>),
    Str(String),
    Int(i64),
    Bool(bool),
}

pub(crate) fn parse(src: &str) -> Result<Expr> {
    let mut p = Parser {
        s: src.as_bytes(),
        i: 0,
    };
    let e = p.expr().with_context(|| format!("parsing expression `{src}`"))?;
    p.ws();
    if p.i != p.s.len() {
        bail!("trailing input in expression `{src}` at {}", p.i);
    }
    Ok(e)
}

struct Parser<'a> {
    s: &'a [u8],
    i: usize,
}

impl Parser<'_> {
    fn ws(&mut self) {
        while self.i < self.s.len() && self.s[self.i].is_ascii_whitespace() {
            self.i += 1;
        }
    }

    fn peek(&mut self) -> Option<u8> {
        self.ws();
        self.s.get(self.i).copied()
    }

    fn ident(&mut self) -> Result<String> {
        self.ws();
        let start = self.i;
        while self.i < self.s.len() && (self.s[self.i].is_ascii_alphanumeric() || self.s[self.i] == b'_') {
            self.i += 1;
        }
        if start == self.i {
            bail!("expected identifier at {}", self.i);
        }
        Ok(String::from_utf8_lossy(&self.s[start..self.i]).into_owned())
    }

    fn fields(&mut self) -> Result<Vec<String>> {
        let mut out = Vec::new();
        while self.peek() == Some(b'.') {
            self.i += 1;
            out.push(self.ident()?);
        }
        Ok(out)
    }

    fn expr(&mut self) -> Result<Expr> {
        match self.peek() {
            Some(b'"') => {
                self.i += 1;
                let start = self.i;
                while self.i < self.s.len() && self.s[self.i] != b'"' {
                    self.i += 1;
                }
                let v = String::from_utf8_lossy(&self.s[start..self.i]).into_owned();
                self.i += 1;
                Ok(Expr::Str(v))
            }
            Some(b'$') => {
                self.i += 1;
                let name = self.ident()?;
                Ok(Expr::Var(name, self.fields()?))
            }
            Some(c) if c.is_ascii_digit() || c == b'-' => {
                let start = self.i;
                self.i += 1;
                while self.i < self.s.len() && self.s[self.i].is_ascii_digit() {
                    self.i += 1;
                }
                Ok(Expr::Int(
                    String::from_utf8_lossy(&self.s[start..self.i]).parse()?,
                ))
            }
            Some(_) => {
                let name = self.ident()?;
                if name == "true" || name == "false" {
                    return Ok(Expr::Bool(name == "true"));
                }
                if self.peek() == Some(b'(') {
                    self.i += 1;
                    let mut args = Vec::new();
                    if self.peek() == Some(b')') {
                        self.i += 1;
                    } else {
                        loop {
                            args.push(self.expr()?);
                            match self.peek() {
                                Some(b',') => self.i += 1,
                                Some(b')') => {
                                    self.i += 1;
                                    break;
                                }
                                _ => bail!("expected `,` or `)` at {}", self.i),
                            }
                        }
                    }
                    return Ok(Expr::Call(name, args, self.fields()?));
                }
                let mut path = vec![name];
                path.extend(self.fields()?);
                Ok(Expr::Path(path))
            }
            None => bail!("unexpected end of expression"),
        }
    }
}
