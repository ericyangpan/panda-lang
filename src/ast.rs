//! Syntax before name resolution. Names and operations retain their source spans.

use crate::Span;

#[derive(Debug, Clone, Default)]
pub struct Module {
    pub constants: Vec<(Name, Expr)>,
    pub records: Vec<Record>,
    pub enums: Vec<Enum>,
    pub effects: Vec<(Name, Vec<Name>)>,
    pub functions: Vec<Function>,
    /// Index of the root application entry, absent for libraries.
    pub entry: Option<usize>,
}

#[derive(Debug, Clone)]
pub struct Enum {
    pub name: Name,
    pub variants: Vec<Name>,
}

#[derive(Debug, Clone)]
pub struct Record {
    pub name: Name,
    pub fields: Vec<(Name, Type)>,
}

#[derive(Debug, Clone)]
pub struct Function {
    pub owner: Option<Name>,
    pub name: Name,
    pub params: Vec<Parameter>,
    pub result: Type,
    pub fails: Vec<Name>,
    pub effects: Vec<Name>,
    pub body: Block,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Type {
    Result(Span, Box<Type>, Vec<Name>),
    Named(Name),
    ArrayInt,
    BufferInt,
    ViewInt,
    Int,
    Text,
    Bool,
    Unit,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Name {
    pub text: String,
    pub span: Span,
}

pub type Block = Vec<Expr>;

#[derive(Debug, Clone)]
pub struct Expr {
    pub kind: Kind,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub enum Kind {
    /// A pipeline evaluates the input before any stage arguments.
    Sequence(Block),
    Int(i64),
    Text(String),
    Bool(bool),
    Array(Vec<i64>),
    Unit,
    Name(Name),
    Field(Box<Expr>, Name),
    Call {
        receiver: Option<Box<Expr>>,
        marker: Option<Span>,
        /// End of the call when followed by a member access. Inserting a
        /// marker here requires parentheses around just this call.
        chain_end: Option<usize>,
        name: Name,
        args: Vec<Argument>,
    },
    Binary {
        op: Op,
        left: Box<Expr>,
        right: Box<Expr>,
    },
    Take(Box<Expr>),
    Try(Box<Expr>),
    Discard(Box<Expr>),
    Fail(Box<Expr>),
    Assign {
        mode: Assignment,
        target: Box<Expr>,
        value: Box<Expr>,
    },
    Loop {
        control: Loop,
        body: Block,
        otherwise: Block,
    },
    Break(Option<Box<Expr>>),
    Continue,
    If {
        condition: Box<Expr>,
        then: Block,
        otherwise: Block,
    },
    Switch {
        value: Box<Expr>,
        arms: Vec<(Name, Block)>,
    },
    Match {
        error: Option<Name>,
        value: Box<Expr>,
        binding: Option<Name>,
        ok: Block,
        err: Block,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Assignment {
    Constant,
    Immutable,
    Plain,
    Mutable,
    Update,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Add,
    Sub,
    Mul,
    Less,
    LessEqual,
    GreaterEqual,
    Greater,
    Equal,
}

#[derive(Debug, Clone)]
pub enum Loop {
    Forever,
    While(Box<Expr>),
    For(Name, Box<Expr>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    Value,
    Mut,
    Take,
}

#[derive(Debug, Clone)]
pub struct Parameter {
    pub label: Option<Name>,
    pub access: Access,
    pub name: Name,
    pub ty: Type,
}

#[derive(Debug, Clone)]
pub struct Argument {
    pub label: Option<Name>,
    /// Before any parentheses around the argument expression.
    pub start: usize,
    pub range_end: bool,
    pub marker: Option<Span>,
    pub value: Expr,
}
