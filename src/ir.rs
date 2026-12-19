//! Checked Panda expressions with indexed locals and resolved call targets.

use crate::{
    Span,
    ast::{Access, Op},
};
use std::fmt;

#[derive(Debug)]
pub struct Module {
    pub records: Vec<Record>,
    pub enums: Vec<Enum>,
    pub outcomes: Vec<Outcome>,
    pub error_sets: Vec<Vec<usize>>,
    pub functions: Vec<Function>,
    pub script: Function,
}

#[derive(Debug)]
pub struct Function {
    /// Parameters occupy the first slots, followed by block-local bindings.
    pub locals: Vec<Type>,
    pub params: Vec<Access>,
    pub mutable_params: Vec<usize>,
    /// Managed scalar fields to release when the invocation ends.
    pub drops: Vec<Place>,
    pub result: Type,
    pub fails: bool,
    pub body: Block,
}

pub type Block = Vec<Expr>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ty {
    Value(Type),

    Never,
}

impl fmt::Display for Ty {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Value(t) => write!(f, "{t:?}"),

            Self::Never => write!(f, "Never"),
        }
    }
}

#[derive(Debug)]
pub struct Expr {
    pub span: Span,
    pub ty: Ty,
    pub kind: Kind,
}

impl Expr {
    pub(crate) fn new(span: Span, ty: Ty, kind: Kind) -> Self {
        Self { span, ty, kind }
    }
}

#[derive(Debug, Clone, Copy)]
pub enum Target {
    Print,
    Constructor,
    Function(usize),
    Collection(Collection),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Collection {
    New,
    Length,
    Read,
    Write,
    Fill,
}

#[derive(Debug)]
pub enum Kind {
    Int(i64),
    Bool(bool),
    Array(Vec<i64>),
    Unit,
    Get(Place),
    Move(Place),
    Borrow(Place),
    Set(Place, Box<Expr>),
    Field(Box<Expr>, usize),
    Binary(Op, Box<Expr>, Box<Expr>),
    Call {
        target: Target,
        args: Vec<Expr>,
        writes: Vec<Place>,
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
    Try(Box<Expr>),
    Tag(i32),
    Fail(Box<Expr>),
    Switch {
        value: Box<Expr>,
        arms: Vec<(i32, Block)>,
        fallback: Block,
    },
    Match {
        error_slot: Option<usize>,
        value: Box<Expr>,
        slot: Option<usize>,
        ok: Block,
        err: Block,
    },
}

#[derive(Debug)]
pub enum Loop {
    Forever,
    While(Box<Expr>),
    For(usize, Box<Expr>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Type {
    Int,
    Bool,
    Unit,
    ArrayInt,
    Record(usize),
    Enum(usize),
    Errors(usize),
    Outcome(usize),
}

#[derive(Debug)]
pub struct Record {
    pub name: String,
    pub fields: Vec<Field>,
    pub scalars: Vec<Type>,
}

#[derive(Debug)]
pub struct Field {
    pub name: String,
    pub ty: Type,
    pub offset: usize,
}

#[derive(Debug, Clone, Copy)]
pub struct Place {
    pub slot: usize,
    pub offset: usize,
    pub ty: Type,
}

#[derive(Debug)]
pub struct Enum {
    pub name: String,
    pub variants: Vec<(String, i32)>,
}

/// The completed result of a fallible computation. The payload may itself
/// be a result. The final i32 tag always belongs to the outermost operation.
#[derive(Debug)]
pub struct Outcome {
    pub name: String,
    pub success: Type,
    pub errors: usize,
    pub scalars: Vec<Type>,
}

impl Type {
    pub fn managed(self) -> bool {
        matches!(self, Type::ArrayInt)
    }
}

impl Module {
    pub fn scalars<'t>(&'t self, ty: &'t Type) -> &'t [Type] {
        match *ty {
            Type::Record(id) => &self.records[id].scalars,
            Type::Outcome(id) => &self.outcomes[id].scalars,
            Type::Unit => &[],
            _ => std::slice::from_ref(ty),
        }
    }
}
