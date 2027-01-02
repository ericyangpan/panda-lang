//! Checked Panda expressions with indexed locals and resolved call targets.

use crate::{
    Span,
    ast::{Access, Op},
};
use std::fmt;

impl serde::Serialize for crate::standard::Op {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.contract().name)
    }
}

impl crate::standard::Lane {
    pub(crate) fn ty(self) -> Type {
        match self {
            Self::Int => Type::Int,
            Self::Bool => Type::Bool,
            Self::Float => Type::Float,
            Self::Decimal => Type::Decimal,
            Self::Text => Type::Text,
            Self::Bytes => Type::ViewByte,
            Self::Strings => Type::ArrayText,
            Self::Unit => Type::Unit,
        }
    }
}

pub(crate) const ZLIB_ERRORS: [&str; 5] = [
    "InvalidLevel",
    "InvalidLength",
    "OutputTooSmall",
    "InvalidData",
    "LibraryFailure",
];

/// Bindings are introduced only by the trusted SDK resolver.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub(crate) enum Binding {
    Compress,
    Decompress,
}

impl Binding {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Compress => "compress",
            Self::Decompress => "decompress",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Serialize)]
pub(crate) enum JsonDirection {
    Decode,
    Encode,
}

/// Ordered Map[String, V] columns and the checked SDK insertion routine.
/// Encoding a map does not require a set! specialization.
#[derive(Clone, Copy, Debug, serde::Serialize, PartialEq, Eq)]
pub(crate) struct JsonMap {
    pub value: Type,
    pub insert: Option<usize>,
}

pub(crate) const MAP_CAPACITY: i64 = 8;

#[derive(Default, Debug, serde::Serialize, PartialEq, Eq)]
pub(crate) struct JsonLayout {
    pub directions: std::collections::BTreeSet<JsonDirection>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub map: Option<JsonMap>,
    /// Checked field defaults by ordinal. Only literals can occur here.
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub defaults: std::collections::BTreeMap<usize, Kind>,
}

#[derive(Debug, serde::Serialize, PartialEq, Eq)]
pub struct Module {
    #[serde(skip)]
    pub(crate) deep: bool,
    pub(crate) native_calls: std::collections::BTreeMap<usize, (Binding, Span)>,
    pub(crate) parameters: Vec<String>,
    pub(crate) domains: Vec<Refinement>,
    /// Variant boundaries as field ordinals, including a final sentinel.
    pub(crate) variants: std::collections::BTreeMap<usize, Vec<usize>>,
    pub unicode: bool,
    /// Only grapheme views require the full boundary machine.
    #[serde(skip)]
    pub(crate) graphemes: bool,
    pub hosts: std::collections::BTreeSet<Host>,
    pub records: Vec<Record>,
    /// Explicit JSON derivations, options and string-keyed maps, by direction.
    /// Manual codecs can have the same layout and a different wire format.
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub(crate) json_layouts: std::collections::BTreeMap<usize, JsonLayout>,
    /// Shared element layouts for arrays, exclusive buffers and read-only views.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub elements: Vec<Type>,
    /// Charge standard library storage operations to their public call sites.
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub(crate) library: std::collections::BTreeMap<usize, &'static str>,
    /// Exact bundled Map.set! targets. Profiling groups other helpers under
    /// the same name, so its operation label cannot identify a store.
    #[serde(skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    pub(crate) map_setters: std::collections::BTreeSet<usize>,
    pub enums: Vec<Enum>,
    pub outcomes: Vec<Outcome>,
    pub error_sets: Vec<Vec<usize>>,
    pub functions: Vec<Function>,
    /// Specialized targets keep the contract and visibility of their declaration.
    pub specializations: std::collections::BTreeMap<usize, usize>,
    pub entry: Option<usize>,
    /// Only declared entry failures can cross the program boundary.
    pub entry_errors: std::collections::BTreeMap<i32, String>,
}

#[derive(Debug, serde::Serialize, PartialEq, Eq)]
pub(crate) struct Refinement {
    pub name: String,
    pub base: Type,
    pub bounds: Option<(i64, i64)>,
    pub nominal: bool,
}

#[derive(Debug, Clone, serde::Serialize, PartialEq, Eq)]
pub struct Function {
    /// Resolved contract after type and associated-effect substitution.
    pub effects: crate::effects::Effects,
    /// Effective implementation ceiling for a generated dispatch body.
    pub(crate) allowed: crate::effects::Effects,
    pub(crate) failures: Option<usize>,
    pub(crate) no_alloc: bool,
    pub(crate) published: bool,
    /// Parameters occupy the first slots, followed by block-local bindings.
    pub locals: Vec<Type>,
    pub params: Vec<Access>,
    pub mutable_params: Vec<usize>,
    /// Managed value parameters that can use the caller's reference directly.
    /// A recoverable exit can never follow a write to any such parameter.
    #[serde(skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    pub direct_params: std::collections::BTreeSet<usize>,
    /// Immutable inputs that keep their owner in the calling frame.
    #[serde(skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    pub shared_params: std::collections::BTreeSet<usize>,
    /// Slots that accept writes beyond the initial definition.
    pub(crate) writable: std::collections::BTreeSet<usize>,
    /// Source obligations for Result parameters, local bindings and patterns.
    /// Lowering temporaries are checked through their consuming expression.
    #[serde(skip)]
    pub(crate) result_bindings: std::collections::BTreeMap<usize, Span>,
    /// Managed scalar fields to release when the invocation ends.
    pub drops: Vec<Place>,
    /// Map borrowed views, including checked slices, to the owning binding.
    pub view_sources: std::collections::BTreeMap<usize, Place>,
    pub result: Type,
    pub fails: bool,
    pub body: Block,
}

pub type Block = Vec<Expr>;

impl Function {
    /// A plain place needs no snapshot if the remaining operands cannot
    /// replace it, transfer it or invoke code before the callee starts.
    pub(crate) fn shared_place(&self, args: &[Expr], index: usize) -> Option<Place> {
        if self.shared_params.contains(&index)
            && let Kind::Get(p) = args[index].kind
            && args[index + 1..].iter().all(Expr::simple_operand)
        {
            Some(p)
        } else {
            None
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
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

#[derive(Debug, Clone, serde::Serialize, PartialEq, Eq)]
pub struct Expr {
    pub span: Span,
    pub ty: Ty,
    pub kind: Kind,
}

impl Expr {
    /// A direct loop or count cannot observe the array returned by `words()`.
    /// Both backends can retain its input once and consume the spans on demand.
    pub(crate) fn word_source(&self) -> Option<&Expr> {
        match &self.kind {
            Kind::Call {
                target: Target::Collection(Collection::Words),
                args,
                ..
            } => args.first(),
            _ => None,
        }
    }

    /// Evaluating these operands cannot transfer storage or modify a binding.
    pub(crate) fn simple_operand(&self) -> bool {
        matches!(
            self.kind,
            Kind::Int(_)
                | Kind::Get(_)
                | Kind::Unit
                | Kind::Tag(_)
                | Kind::Text(_)
                | Kind::Bool(_)
                | Kind::Float(_)
                | Kind::Decimal(_)
        )
    }

    pub(crate) fn new(span: Span, ty: Ty, kind: Kind) -> Self {
        Self { span, ty, kind }
    }
}

// Keep 128-bit coefficient and exponent bits exact in JSON readers.
fn decimal_bits<S: serde::Serializer>(bits: &u128, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(&format!("0x{bits:032x}"))
}

/// Primitive runtime imports in deterministic ABI order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Serialize)]
pub enum Host {
    PrintInt,
    PrintFloat,
    PrintDecimal,
    PrintText,
    ReadStdin,
    ReadLine,
    ReadFile,
    ReadFileBytes,
    CreateFile,
    NetworkRequest,
    Standard(crate::standard::Op),
    Json,
    DecimalArithmetic,
    DecimalCompare,
    DecimalToFloat,
    DecimalToInt,
    FloatToDecimal,
}

#[derive(Debug, Clone, Copy, serde::Serialize, PartialEq, Eq)]
pub enum Numeric {
    FloatToInt { round: bool },
    IntToFloat { round: bool },
    IntToDecimal,
    FloatToDecimal { round: bool },
    DecimalToInt { round: bool },
    DecimalToFloat { round: bool },
    DecimalArithmetic { operation: i32, scale: u32 },
    DecimalCompare(Op),
}

impl Numeric {
    pub(crate) fn host(self) -> Option<Host> {
        Some(match self {
            Self::DecimalArithmetic { .. } => Host::DecimalArithmetic,
            Self::DecimalCompare(_) => Host::DecimalCompare,
            Self::DecimalToInt { .. } => Host::DecimalToInt,
            Self::DecimalToFloat { .. } => Host::DecimalToFloat,
            Self::FloatToDecimal { .. } => Host::FloatToDecimal,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Copy, serde::Serialize, PartialEq, Eq)]
pub enum Target {
    Assert,
    Host(Host),
    Numeric(Numeric),
    Json(crate::json::Op),
    /// A static domain conversion with unchanged physical representation.
    Retype,
    /// The checker proved every mathematical result fits the Int domain.
    Proven {
        op: Op,
        lower: i64,
        upper: i64,
    },
    TextCompare {
        exact: bool,
    },
    Constructor,
    /// Only the selected fields are evaluated. Inactive lanes carry no references.
    Variant {
        layout: usize,
        start: usize,
        tag: i32,
    },
    Success,
    Failure(Type),
    Require,
    Function(usize),
    Collection(Collection),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub enum Collection {
    Elements(Type),
    Append,
    /// Move the last handle out of an unshared array, if present.
    PopOwned,
    TrimLast,
    Allocate {
        ty: Type,
        checked: bool,
    },
    Count,
    Words,
    KeyHash,
    KeyEqual,
    Freeze,
    Thaw,
    View,
    Slice,
    Length,
    Read,
    Write,
    Fill,
}

#[derive(Debug, Clone, serde::Serialize, PartialEq, Eq)]
pub enum Kind {
    Sequence(Block),
    Int(i64),
    Float(u64),
    Decimal(#[serde(serialize_with = "decimal_bits")] u128),
    Text(String),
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
    /// A declaration-only call target, unreachable from any concrete invocation.
    Unreachable,
    If {
        condition: Box<Expr>,
        then: Block,
        otherwise: Block,
    },
    Try(Box<Expr>),
    Discard(Box<Expr>),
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

#[derive(Debug, Clone, serde::Serialize, PartialEq, Eq)]
pub enum Loop {
    Forever,
    While(Box<Expr>),
    For(usize, Box<Expr>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize)]
pub enum Type {
    Int,
    Float,
    Decimal,
    Domain {
        id: usize,
        text: bool,
    },
    Text,
    Bool,
    Unit,
    ArrayInt,
    ArrayText,
    Array(usize),
    /// An array whose elements are transferred, never copied.
    OwnedArray(usize),
    BufferInt,
    BufferRows(usize),
    ViewInt,
    ViewRows(usize),
    BufferByte,
    ViewByte,
    Scalars,
    Graphemes,
    Record(usize),
    Choice(usize),
    /// An opaque type used only when checking a generic declaration.
    Parameter(usize),
    Enum(usize),
    Errors(usize),
    Outcome(usize),
}

#[derive(Debug, serde::Serialize, PartialEq, Eq)]
pub struct Record {
    pub tagged: bool,
    pub name: String,
    pub fields: Vec<Field>,
    pub scalars: Vec<Type>,
}

#[derive(Debug, serde::Serialize, PartialEq, Eq)]
pub struct Field {
    pub mutable: bool,
    pub name: String,
    pub ty: Type,
    pub offset: usize,
}

#[derive(Debug, Clone, Copy, serde::Serialize, PartialEq, Eq)]
pub struct Place {
    pub slot: usize,
    pub offset: usize,
    pub ty: Type,
    /// First immutable field along this projection. Several independent
    /// accesses can originate at one generated declaration.
    pub immutable: Option<Span>,
}

impl Place {
    pub(crate) fn new(slot: usize, offset: usize, ty: Type) -> Self {
        Self {
            slot,
            offset,
            ty,
            immutable: None,
        }
    }
}

#[derive(Debug, serde::Serialize, PartialEq, Eq)]
pub struct Enum {
    pub name: String,
    pub variants: Vec<(String, i32)>,
}

/// The completed result of a fallible computation. The payload may itself
/// be a result. The final i32 tag always belongs to the outermost operation.
#[derive(Debug, serde::Serialize, PartialEq, Eq)]
pub struct Outcome {
    pub name: String,
    pub success: Type,
    pub errors: usize,
    pub scalars: Vec<Type>,
}

pub(crate) const MAX_LENGTH: i64 = 16_777_216;

/// SplitMix64 finalizer for the low bits used by the map's power-of-two
/// index. Both emitters apply the same xor-shifts and wrapping products.
pub(crate) const KEY_STAGES: [(u32, u64); 3] = [
    (30, 0xbf58_476d_1ce4_e5b9),
    (27, 0x94d0_49bb_1331_11eb),
    (31, 1),
];

impl Type {
    pub fn array_element(self, elements: &[Type]) -> Option<Type> {
        match self {
            Type::ArrayInt => Some(Type::Int),
            Type::ArrayText => Some(Type::Text),
            Type::Array(id) | Type::OwnedArray(id) => elements.get(id).copied(),
            _ => None,
        }
    }

    /// Reads expose a Byte as Int, but a byte view has a distinct layout.
    pub fn row_element(self, elements: &[Type]) -> Option<Type> {
        match self {
            Type::BufferInt | Type::ViewInt | Type::BufferByte | Type::ViewByte => Some(Type::Int),
            Type::BufferRows(id) | Type::ViewRows(id) => elements.get(id).copied(),
            _ => self.array_element(elements),
        }
    }

    // A generic use is checked again for each specialization.
    pub(crate) fn supports_array_search(self) -> bool {
        matches!(
            self,
            Type::Int
                | Type::Float
                | Type::Decimal
                | Type::Bool
                | Type::Text
                | Type::Domain { .. }
                | Type::Enum(_)
                | Type::Parameter(_)
        )
    }

    pub(crate) fn map_key(self) -> bool {
        matches!(
            self,
            Type::Int
                | Type::Bool
                | Type::Text
                | Type::Enum(_)
                | Type::Domain { .. }
                | Type::Parameter(_)
        )
    }

    pub fn exclusive(self) -> bool {
        self.buffer() || matches!(self, Type::OwnedArray(_))
    }

    pub(crate) fn buffer(self) -> bool {
        matches!(
            self,
            Type::BufferInt | Type::BufferRows(_) | Type::BufferByte
        )
    }
    pub fn view(self) -> bool {
        matches!(
            self,
            Type::ViewInt | Type::ViewRows(_) | Type::ViewByte | Type::Scalars | Type::Graphemes
        )
    }
    pub fn byte_storage(self) -> bool {
        matches!(self, Type::ViewByte | Type::BufferByte)
    }
    pub fn managed(self) -> bool {
        matches!(
            self,
            Type::ArrayInt
                | Type::Array(_)
                | Type::OwnedArray(_)
                | Type::ArrayText
                | Type::BufferInt
                | Type::BufferRows(_)
                | Type::BufferByte
                | Type::Text
                | Type::Domain { text: true, .. }
        )
    }
}

impl Module {
    pub fn needs_zlib(&self) -> bool {
        !self.native_calls.is_empty()
    }

    pub(crate) fn require_wasm(&self) -> crate::diagnostic::Result<()> {
        if let Some(&(binding, span)) = self.native_calls.values().min_by_key(|(_, at)| at.start) {
            return Err(span.issue(crate::Code::BACKEND,format!("zlib.{} requires a native zlib target, unavailable on Wasm",binding.name()))
                .with(serde_json::json!({"target":"wasm","dependency":"zlib","supportedTargets":["native"]})));
        }
        Ok(())
    }

    pub(crate) fn require_entry(&self) -> Result<usize, crate::Diagnostic> {
        self.entry.ok_or_else(|| {
            Span { start: 0, end: 0 }.issue(
                crate::Code::ENTRY,
                "an executable requires 'fn main()' in the root module",
            )
        })
    }

    pub fn scalars<'t>(&'t self, ty: &'t Type) -> &'t [Type] {
        match *ty {
            Type::Record(id) | Type::Choice(id) => &self.records[id].scalars,
            Type::Outcome(id) => &self.outcomes[id].scalars,
            Type::Unit => &[],
            Type::Decimal => &[Type::Int, Type::Int],
            _ => std::slice::from_ref(ty),
        }
    }
}

impl Expr {
    pub(crate) fn visit_mut(&mut self, visit: &mut impl FnMut(&mut Expr)) {
        fn block(items: &mut Block, visit: &mut impl FnMut(&mut Expr)) {
            for expr in items {
                expr.visit_mut(visit);
            }
        }
        visit(self);
        match &mut self.kind {
            Kind::Set(_, inner)
            | Kind::Field(inner, _)
            | Kind::Try(inner)
            | Kind::Discard(inner)
            | Kind::Fail(inner)
            | Kind::Break(Some(inner)) => inner.visit_mut(visit),
            Kind::Binary(_, left, right) => {
                left.visit_mut(visit);
                right.visit_mut(visit);
            }
            Kind::Call { args, .. } | Kind::Sequence(args) => block(args, visit),
            Kind::Loop {
                control,
                body,
                otherwise,
            } => {
                match control {
                    Loop::While(inner) | Loop::For(_, inner) => inner.visit_mut(visit),
                    Loop::Forever => {}
                }
                block(body, visit);
                block(otherwise, visit);
            }
            Kind::If {
                condition,
                then,
                otherwise,
            } => {
                condition.visit_mut(visit);
                block(then, visit);
                block(otherwise, visit);
            }
            Kind::Match { value, ok, err, .. } => {
                value.visit_mut(visit);
                block(ok, visit);
                block(err, visit);
            }
            Kind::Switch {
                value,
                arms,
                fallback,
            } => {
                value.visit_mut(visit);
                for (_, arm) in arms {
                    block(arm, visit);
                }
                block(fallback, visit);
            }
            Kind::Int(_)
            | Kind::Float(_)
            | Kind::Decimal(_)
            | Kind::Text(_)
            | Kind::Bool(_)
            | Kind::Array(_)
            | Kind::Unit
            | Kind::Get(_)
            | Kind::Move(_)
            | Kind::Borrow(_)
            | Kind::Tag(_)
            | Kind::Break(None)
            | Kind::Continue
            | Kind::Unreachable => {}
        }
    }
}
