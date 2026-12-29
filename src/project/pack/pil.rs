//! Relocatable, closed subset of checked Panda expressions. Slot and field
//! indices have meaning only inside this object. No producer paths, parameter
//! bindings, private field names or test bodies are part of the encoding.
use crate::ast::Op;
use serde::{Deserialize, Serialize};

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Code {
    pub records: Vec<Record>,
    pub functions: Vec<Function>,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Record {
    pub module: String,
    pub name: Option<String>,
    pub construct: bool,
    pub encode: bool,
    pub decode: bool,
    pub fields: Vec<Field>,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Field {
    pub name: Option<String>,
    pub writable: bool,
    pub ty: Type,
    pub default: Option<Literal>,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Function {
    pub module: String,
    pub owner: Option<usize>,
    pub name: Option<String>,
    pub receiver: bool,
    pub params: Vec<Param>,
    pub result: Type,
    pub fails: Vec<String>,
    pub effects: Vec<String>,
    pub no_alloc: bool,
    pub body: Vec<Expr>,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Param {
    pub label: Option<String>,
    pub writable: bool,
    pub ty: Type,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum Type {
    Int,
    Float,
    Bool,
    String,
    Unit,
    Record(usize),
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum Literal {
    Int(i64),
    Float(u64),
    Bool(bool),
    String(String),
    Unit,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Expr {
    pub ty: Type,
    pub fallible: bool,
    pub op: Instruction,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) enum Instruction {
    Literal(Literal),
    Load(usize),
    Store(Box<Expr>, Box<Expr>),
    Field(Box<Expr>, usize),
    Construct(usize, Vec<Expr>),
    Call(usize, Vec<Expr>),
    Print(Box<Expr>),
    Binary(Op, Box<Expr>, Box<Expr>),
    Try(Box<Expr>),
    If(Box<Expr>, Vec<Expr>, Vec<Expr>),
    Discard(Box<Expr>),
}
