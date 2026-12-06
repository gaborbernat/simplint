// The dunder-protocol vocabulary a form of a statement or an expression runs, and the method each names.
use ruff_python_ast as ast;

use crate::syntax::{COMPARISON_DUNDERS, OPERATOR_DUNDERS};

// A dunder method Python calls on an object for a form of a statement or an expression rather than by name.
#[derive(Clone, Copy, PartialEq, Eq, Debug, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
pub enum Protocol {
    Enter,
    Exit,
    Iter,
    Next,
    GetItem,
    SetItem,
    DelItem,
    Call,
    Contains,
    Bool,
    Len,
    Hash,
    Str,
    Repr,
    Format,
    Index,
    Int,
    Float,
    Fspath,
    Reversed,
    Neg,
    Pos,
    Invert,
    Abs,
    Bytes,
    Buffer,
    Complex,
    Round,
    Ceil,
    Floor,
    // `dict()` and its kin take a mapping by calling its `keys`, then reading each key.
    Keys,
    Divmod,
    ReflectedDivmod,
    // `isinstance()` and `issubclass()` run these on the class they are given, from its metaclass.
    InstanceCheck,
    SubclassCheck,
    Compare(Comparison),
    // A binary operator by its position in `OPERATOR_DUNDERS`, on the left operand, the right one, or in place.
    Operator(u8, Side),
    // An attribute a class statement binds to an instance, when the class is built.
    SetName,
    // `fractions.Fraction()` asks a number that is no rational its exact ratio.
    IntegerRatio,
    // `reversed()` of a class without `__reversed__` walks it as a sequence, from its length down.
    SequenceLen,
    // `isinstance()` reads the object's `__class__` when its type is no subclass, which a property may define.
    Class,
    // `copy.copy()` and `copy.deepcopy()` run an object's own copy hook.
    Copy,
    DeepCopy,
    // Reading a descriptor from the class it is set on.
    Get,
    // Any method at all, as a library function written in Python may call on what it is passed: harmless only on a
    // builtin value.
    Any,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
pub enum Comparison {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
pub enum Side {
    Left,
    Right,
    InPlace,
}

// The method of each protocol but the comparisons and the binary operators, which their own tables name.
const METHODS: [(Protocol, &str); 42] = [
    (Protocol::Enter, "__enter__"),
    (Protocol::Exit, "__exit__"),
    (Protocol::Iter, "__iter__"),
    (Protocol::Next, "__next__"),
    (Protocol::GetItem, "__getitem__"),
    (Protocol::SetItem, "__setitem__"),
    (Protocol::DelItem, "__delitem__"),
    (Protocol::Call, "__call__"),
    (Protocol::Contains, "__contains__"),
    (Protocol::Bool, "__bool__"),
    (Protocol::Len, "__len__"),
    (Protocol::Hash, "__hash__"),
    (Protocol::Str, "__str__"),
    (Protocol::Repr, "__repr__"),
    (Protocol::Format, "__format__"),
    (Protocol::Index, "__index__"),
    (Protocol::Int, "__int__"),
    (Protocol::Float, "__float__"),
    (Protocol::Fspath, "__fspath__"),
    (Protocol::Reversed, "__reversed__"),
    (Protocol::Neg, "__neg__"),
    (Protocol::Pos, "__pos__"),
    (Protocol::Invert, "__invert__"),
    (Protocol::Abs, "__abs__"),
    (Protocol::Bytes, "__bytes__"),
    (Protocol::Buffer, "__buffer__"),
    (Protocol::Complex, "__complex__"),
    (Protocol::Round, "__round__"),
    (Protocol::Ceil, "__ceil__"),
    (Protocol::Floor, "__floor__"),
    (Protocol::Keys, "keys"),
    (Protocol::Divmod, "__divmod__"),
    (Protocol::ReflectedDivmod, "__rdivmod__"),
    (Protocol::InstanceCheck, "__instancecheck__"),
    (Protocol::SubclassCheck, "__subclasscheck__"),
    (Protocol::SetName, "__set_name__"),
    (Protocol::IntegerRatio, "as_integer_ratio"),
    (Protocol::SequenceLen, "__len__"),
    (Protocol::Class, "__class__"),
    (Protocol::Copy, "__copy__"),
    (Protocol::DeepCopy, "__deepcopy__"),
    (Protocol::Get, "__get__"),
];

impl Protocol {
    pub(in crate::project) fn operator(operator: ast::Operator, side: Side) -> Self {
        let at = OPERATOR_DUNDERS.iter().position(|(known, _)| *known == operator).expect("every operator is listed");
        Self::Operator(u8::try_from(at).expect("the operators fit a byte"), side)
    }

    // The callee a form on `owner` runs, as a report names it: the object itself for any method.
    pub(in crate::project) fn on(self, owner: &str) -> String {
        if self == Self::Any { owner.to_owned() } else { format!("{owner}.{}", self.method()) }
    }

    pub(in crate::project) fn method(self) -> &'static str {
        match self {
            Self::Compare(comparison) => COMPARISON_DUNDERS[comparison as usize],
            Self::Operator(at, side) => OPERATOR_DUNDERS[usize::from(at)].1[side as usize],
            protocol => METHODS.iter().find(|(known, _)| *known == protocol).expect("every protocol is named").1,
        }
    }

    // The method whose presence keeps this one from running, as a class's own `__reversed__` keeps `reversed()` from
    // asking its length.
    pub(in crate::project) fn unless(self) -> Option<Self> {
        (self == Self::SequenceLen).then_some(Self::Reversed)
    }

    // `__next__` belongs to the iterator `__iter__` returns, which is the instance only when its class defines one.
    pub(in crate::project) fn optional(self) -> bool {
        self == Self::Next
    }

    // Looping over an iterator, as `in` on one does, takes its elements and leaves it changed.
    pub(in crate::project) fn advances(self) -> bool {
        matches!(self, Self::Iter | Self::Next | Self::Contains)
    }

    // What Python runs when the class defines no such method: `in` iterates, iterating and `reversed()` index, truth
    // asks the length, `format()` and `str()` fall to `repr()`, `int()` and `float()` to `__index__`, `complex()`,
    // `math.ceil()` and `math.floor()` to `float()`, `bytes()` to the buffer then `__index__`, a mapping without `keys`
    // is iterated, and an in-place operator falls to the plain one.
    pub(in crate::project) fn fallback(self) -> Option<Self> {
        match self {
            Self::Contains | Self::Keys => Some(Self::Iter),
            Self::Iter | Self::Reversed => Some(Self::GetItem),
            Self::Bool => Some(Self::Len),
            Self::Format => Some(Self::Str),
            Self::Str => Some(Self::Repr),
            Self::Int | Self::Float | Self::Buffer => Some(Self::Index),
            Self::Complex | Self::Ceil | Self::Floor => Some(Self::Float),
            Self::Bytes => Some(Self::Buffer),
            Self::Operator(at, Side::InPlace) => Some(Self::Operator(at, Side::Left)),
            _ => None,
        }
    }
}
