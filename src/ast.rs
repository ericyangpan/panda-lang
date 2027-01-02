//! Syntax before name resolution. Names and operations retain their source spans.

use crate::Span;
use std::collections::{BTreeMap, BTreeSet};

#[derive(
    Debug,
    Clone,
    Copy,
    Default,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    serde::Serialize,
    serde::Deserialize,
)]
#[serde(rename_all = "lowercase")]
pub enum Visibility {
    #[default]
    Private,
    #[serde(rename = "pkg")]
    Package,
    #[serde(rename = "pub")]
    Public,
}

impl Visibility {
    pub fn prefix(self) -> &'static str {
        match self {
            Self::Private => "",
            Self::Package => "pkg ",
            Self::Public => "pub ",
        }
    }
}

impl Module {
    pub fn visibility(&self, at: Span) -> Visibility {
        self.access.get(&at.start).copied().unwrap_or_default()
    }

    /// Minimum visibility needed to reach a declaration from a use site.
    pub(crate) fn boundary(&self, from: Span, to: Span) -> Visibility {
        let origin = |s: Span| self.origins.range(..=s.start).next_back().map(|(_, id)| id);
        match (origin(from), origin(to)) {
            (Some(a), Some(b)) if a != b => {
                if a.split('.').next() == b.split('.').next() {
                    Visibility::Package
                } else {
                    Visibility::Public
                }
            }
            _ => Visibility::Private,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Module {
    pub(crate) access: BTreeMap<usize, Visibility>,
    pub(crate) origins: BTreeMap<usize, String>,
    /// Resolved module and enum imports by file base, including empty scopes.
    /// Pattern diagnostics need the spelling available in the matching file.
    pub(crate) variant_imports: BTreeMap<usize, BTreeSet<String>>,
    /// Conservative parser estimate used to select a compiler worker stack.
    pub(crate) deep: bool,
    pub constants: Vec<(Name, Expr)>,
    pub records: Vec<Record>,
    pub domains: Vec<Domain>,
    pub enums: Vec<Enum>,
    pub effects: Vec<(Name, Vec<Name>)>,
    pub errors: Vec<(Name, Vec<Name>)>,
    pub restrictions: Vec<(Name, Vec<Name>)>,
    pub interfaces: Vec<Interface>,
    /// Interfaces and aliases used only for static conformance and generic bounds.
    pub(crate) bound_only: BTreeSet<String>,
    pub implementations: Vec<Implementation>,
    pub functions: Vec<Function>,
    /// Standard wrappers and derived bodies can be regenerated from the
    /// contract at a link boundary.
    pub generated_from: Option<usize>,
    /// Index of the root application entry, absent for libraries.
    pub entry: Option<usize>,
}

#[derive(Debug, Clone)]
pub struct Interface {
    pub name: Name,
    pub within: Vec<Name>,
    pub associated: Vec<Associated>,
    pub type_level: bool,
}

#[derive(Debug, Clone)]
pub struct Implementation {
    pub derive: Option<Span>,
    pub associated: Vec<Associated>,
    pub type_level: bool,
    pub owner: Name,
    pub interface: Name,
}

impl Interface {
    pub(crate) fn has_layout(&self, module: &Module) -> bool {
        !self.type_level
            && self.associated.is_empty()
            && !module.bound_only.contains(&self.name.text)
    }
}

#[derive(Debug, Clone)]
pub struct Associated {
    pub name: Name,
    pub kind: AssociatedKind,
}

#[derive(Debug, Clone)]
pub enum AssociatedKind {
    Alias(Option<Type>),
    Errors(Vec<Name>),
    Effects {
        within: Vec<Name>,
        value: Option<Vec<Name>>,
    },
}

#[derive(Debug, Clone)]
pub struct Enum {
    pub name: Name,
    pub generics: Vec<Name>,
    pub variants: Vec<Name>,
    /// Parameter lists in declaration order. Empty variants have no parentheses.
    pub payloads: Vec<Vec<Parameter>>,
}

#[derive(Debug, Clone)]
pub struct Domain {
    pub name: Name,
    pub nominal: bool,
    pub base: Type,
    pub validator: Option<Name>,
}

#[derive(Debug, Clone)]
pub struct Record {
    pub name: Name,
    pub generics: Vec<Name>,
    pub init: Visibility,
    pub fields: Vec<Field>,
}

#[derive(Debug, Clone)]
pub struct Field {
    pub name: Name,
    pub ty: Type,
    pub visibility: Visibility,
    pub mutable: bool,
    pub default: Option<Expr>,
}

#[derive(Debug, Clone)]
pub struct Function {
    pub(crate) binding: Option<crate::ir::Binding>,
    /// Leading parameters bound by the enclosing extend block.
    pub owner_parameters: usize,
    pub generics: Vec<Name>,
    pub bounds: BTreeMap<String, Name>,
    pub owner: Option<Name>,
    pub implementation: Option<Name>,
    pub name: Name,
    pub params: Vec<Parameter>,
    pub result: Type,
    pub result_span: Option<Span>,
    pub fails: Vec<Name>,
    pub effects: Vec<Name>,
    pub forbids: Vec<Name>,
    pub body: Block,
}

impl Function {
    /// Only interface requirements can omit a function body.
    pub(crate) fn requirement(&self) -> bool {
        self.owner.is_some() && self.body.is_empty()
    }

    pub(crate) fn test_entry(&self) -> bool {
        self.documentation_test()
            || self.owner.is_none()
                && self
                    .name
                    .text
                    .rsplit('.')
                    .next()
                    .unwrap()
                    .starts_with("test_")
    }

    pub(crate) fn documentation_test(&self) -> bool {
        // A source identifier cannot include the example separator.
        self.name.text.contains('#')
    }

    pub(crate) fn type_method(&self) -> bool {
        self.owner.is_some() && self.params.first().is_none_or(|p| p.name.text != "@")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Type {
    Infer(Span),
    Interval(Span, i64, i64),
    Result(Span, Box<Type>, Vec<Name>),
    Named(Name),
    Applied(Name, Vec<Type>),
    ArrayInt,
    ArrayText,
    BufferInt,
    ViewInt,
    BufferByte,
    ViewByte,
    Byte(Span),
    Int,
    Float,
    Decimal,
    Text,
    Bool,
    Unit,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Name {
    pub text: String,
    pub span: Span,
}

impl Name {
    /// Only the built-in generic error constructor uses an applied name
    /// in a failure set. The target remains fully module-qualified.
    pub(crate) fn invalid_target(&self) -> Option<&str> {
        self.text.strip_prefix("Invalid[")?.strip_suffix(']')
    }
}

#[derive(Debug, Clone)]
pub struct Pattern {
    pub name: Name,
    pub fields: Vec<(Option<Name>, Pattern)>,
}

impl Pattern {
    pub(crate) fn binding(&self) -> bool {
        self.fields.is_empty()
            && self.name.text != "_"
            && !self.name.text.contains('.')
            && !self.name.text.starts_with(char::is_uppercase)
    }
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
    Closure {
        params: Vec<Parameter>,
        body: Block,
    },
    Int(i64),
    Float(u64),
    Decimal(u128),
    IntLimit(i64),
    Text(String),
    Bool(bool),
    Array(Vec<i64>),
    Elements(Vec<Expr>),
    Unit,
    Name(Name),
    Field(Box<Expr>, Name),
    As(Box<Expr>, Name),
    Call {
        type_args: Vec<Type>,
        receiver: Option<Box<Expr>>,
        marker: Option<Span>,
        /// Offset immediately after the closing parenthesis.
        end: usize,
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
        annotation: Option<Box<Type>>,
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
        arms: Vec<(Pattern, Block)>,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Op {
    Add,
    Sub,
    Mul,
    Div,
    Floor,
    Mod,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub enum Access {
    Value,
    Mut,
    Take,
}

#[derive(Debug, Clone)]
pub struct Parameter {
    /// None for an implicit receiver or a compiler-generated input.
    pub label: Option<Name>,
    pub label_required: bool,
    pub default: Option<Expr>,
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

impl Expr {
    /// Walk the complete syntax tree, including never-executed branches.
    pub(crate) fn visit(&self, visit: &mut impl FnMut(&Expr)) {
        fn block(body: &Block, visit: &mut impl FnMut(&Expr)) {
            for expr in body {
                expr.visit(visit);
            }
        }
        use Kind::*;
        visit(self);
        match &self.kind {
            Closure { params, body } => {
                for default in params.iter().filter_map(|p| p.default.as_ref()) {
                    default.visit(visit);
                }
                block(body, visit);
            }
            Sequence(body) | Elements(body) => block(body, visit),
            As(x, _) | Field(x, _) | Take(x) | Try(x) | Discard(x) | Fail(x) | Break(Some(x)) => {
                x.visit(visit)
            }
            Call { receiver, args, .. } => {
                if let Some(receiver) = receiver {
                    receiver.visit(visit);
                }
                for arg in args {
                    arg.value.visit(visit);
                }
            }
            Binary { left, right, .. }
            | Assign {
                target: left,
                value: right,
                ..
            } => {
                left.visit(visit);
                right.visit(visit);
            }
            Loop {
                control,
                body,
                otherwise,
            } => {
                match control {
                    self::Loop::For(_, x) | self::Loop::While(x) => x.visit(visit),
                    self::Loop::Forever => {}
                }
                block(body, visit);
                block(otherwise, visit);
            }
            If {
                condition,
                then,
                otherwise,
            } => {
                condition.visit(visit);
                block(then, visit);
                block(otherwise, visit);
            }
            Switch { value, arms } => {
                value.visit(visit);
                for (_, body) in arms {
                    block(body, visit);
                }
            }
            Int(_) | Float(_) | Decimal(_) | IntLimit(_) | Text(_) | Bool(_) | Array(_) | Unit
            | Name(_) | Continue | Break(None) => {}
        }
    }
}
