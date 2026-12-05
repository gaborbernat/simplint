use super::{HASH, INDEX, ITERATE, MAPPING, ORDER, Protocol, Side, TRUTH};

// The dunder methods an entry runs on the positional argument at `from`, or with `..` on it and every one after it.
macro_rules! on {
    ($from:literal, $protocols:expr) => {
        RunsOn { from: $from, rest: false, each: false, protocols: $protocols }
    };
    ($from:literal.., $protocols:expr) => {
        RunsOn { from: $from, rest: true, each: false, protocols: $protocols }
    };
}

// The dunder methods an entry runs on each element of the positional argument at `from`.
macro_rules! each {
    ($from:literal, $protocols:expr) => {
        RunsOn { from: $from, rest: false, each: true, protocols: $protocols }
    };
}

macro_rules! runs {
    ($flags:expr, $($runs:expr),+) => {
        Flags { runs: &[$($runs),+], ..$flags }
    };
}

macro_rules! exhaustive {
    ($flags:expr) => {
        Flags { exhaustive: true, ..$flags }
    };
}

// Standard-library and builtin callables that change nothing outside the object they return and their flags allow,
// as the analysis counts calls: like a function body, an entry may raise on a bad argument. Three kinds of entry:
// - constructors of new objects, as `builtins.list`, `pathlib.Path` or an exception class;
// - functions of their arguments alone, as `builtins.len`, `math.sqrt` or `os.path.join`, which only joins strings;
// - decorators that return the function they are given or a descriptor that calls it, as `typing.final`, which marks
//   the function, so calling the decorated name runs the function's own body. A memoizing decorator, as
//   `functools.lru_cache`, keeps a cache of its own; the `re` functions keep one of compiled patterns.
// An entry written in Python may call any method of what it is passed, as `os.path.abspath` calls `startswith` on a
// string, so it is harmless only on builtin values; an `exhaustive` one, written in C or only storing or marking what
// it is given, runs on its arguments the dunder methods its flags name and nothing else. Each entry keeps at least one
// function body of the corpus harmless. A dataclass-style decorator is no entry: the facts read the `__init__` it
// writes from the class's fields. Sorted for a binary search.
const HARMLESS_CALLABLES: [(&str, Flags); 311] = [
    ("abc.ABC", exhaustive!(PURE)),
    ("abc.abstractmethod", exhaustive!(MUTATES)),
    ("argparse.ArgumentParser", PURE),
    ("argparse.Namespace", exhaustive!(PURE)),
    ("builtins.ArithmeticError", exhaustive!(PURE)),
    ("builtins.AssertionError", exhaustive!(PURE)),
    ("builtins.AttributeError", exhaustive!(PURE)),
    ("builtins.BaseException", exhaustive!(PURE)),
    ("builtins.BufferError", exhaustive!(PURE)),
    ("builtins.BytesWarning", exhaustive!(PURE)),
    ("builtins.ConnectionError", exhaustive!(PURE)),
    ("builtins.DeprecationWarning", exhaustive!(PURE)),
    ("builtins.EOFError", exhaustive!(PURE)),
    ("builtins.EncodingWarning", exhaustive!(PURE)),
    ("builtins.Exception", exhaustive!(PURE)),
    ("builtins.FileExistsError", exhaustive!(PURE)),
    ("builtins.FileNotFoundError", exhaustive!(PURE)),
    ("builtins.FutureWarning", exhaustive!(PURE)),
    ("builtins.ImportError", exhaustive!(PURE)),
    ("builtins.ImportWarning", exhaustive!(PURE)),
    ("builtins.IndexError", exhaustive!(PURE)),
    ("builtins.IsADirectoryError", exhaustive!(PURE)),
    ("builtins.KeyError", exhaustive!(PURE)),
    ("builtins.LookupError", exhaustive!(PURE)),
    ("builtins.ModuleNotFoundError", exhaustive!(PURE)),
    ("builtins.NameError", exhaustive!(PURE)),
    ("builtins.NotADirectoryError", exhaustive!(PURE)),
    ("builtins.NotImplementedError", exhaustive!(PURE)),
    ("builtins.OSError", exhaustive!(PURE)),
    ("builtins.OverflowError", exhaustive!(PURE)),
    ("builtins.PendingDeprecationWarning", exhaustive!(PURE)),
    ("builtins.PermissionError", exhaustive!(PURE)),
    ("builtins.RecursionError", exhaustive!(PURE)),
    ("builtins.ResourceWarning", exhaustive!(PURE)),
    ("builtins.RuntimeError", exhaustive!(PURE)),
    ("builtins.RuntimeWarning", exhaustive!(PURE)),
    ("builtins.StopIteration", exhaustive!(PURE)),
    ("builtins.SyntaxWarning", exhaustive!(PURE)),
    ("builtins.TimeoutError", exhaustive!(PURE)),
    ("builtins.TypeError", exhaustive!(PURE)),
    // Their `start` and `end` take an index.
    ("builtins.UnicodeDecodeError", PURE),
    ("builtins.UnicodeEncodeError", PURE),
    ("builtins.UnicodeError", exhaustive!(PURE)),
    ("builtins.UnicodeWarning", exhaustive!(PURE)),
    ("builtins.UserWarning", exhaustive!(PURE)),
    ("builtins.ValueError", exhaustive!(PURE)),
    ("builtins.Warning", exhaustive!(PURE)),
    ("builtins.ZeroDivisionError", exhaustive!(PURE)),
    ("builtins.abs", exhaustive!(runs!(PURE, on!(0, &[Protocol::Abs])))),
    ("builtins.all", exhaustive!(runs!(PURE, ITERATED, each!(0, TRUTH)))),
    ("builtins.any", exhaustive!(runs!(PURE, ITERATED, each!(0, TRUTH)))),
    ("builtins.ascii", exhaustive!(runs!(PURE, on!(0, &[Protocol::Repr])))),
    ("builtins.bin", exhaustive!(runs!(PURE, on!(0, INDEX)))),
    ("builtins.bool", exhaustive!(runs!(PURE, on!(0, &[Protocol::Bool])))),
    ("builtins.bytearray", exhaustive!(runs!(PURE, on!(0, BYTES)))),
    ("builtins.bytes", exhaustive!(runs!(PURE, on!(0, BYTES)))),
    ("builtins.callable", exhaustive!(PURE)),
    ("builtins.chr", exhaustive!(runs!(PURE, on!(0, INDEX)))),
    ("builtins.classmethod", exhaustive!(DEFERS)),
    // It takes the file name through `os.fspath()`, and a syntax tree by reading its nodes' attributes.
    ("builtins.compile", PURE),
    ("builtins.complex", exhaustive!(runs!(PURE, on!(0.., &[Protocol::Complex])))),
    ("builtins.dict", exhaustive!(runs!(PURE, MAPPED))),
    ("builtins.dict.fromkeys", exhaustive!(runs!(PURE, ITERATED, each!(0, HASH)))),
    ("builtins.divmod", exhaustive!(runs!(PURE, on!(0, &[Protocol::Divmod]), on!(1, &[Protocol::ReflectedDivmod])))),
    ("builtins.enumerate", exhaustive!(runs!(PURE, ITERATED, on!(1, INDEX)))),
    ("builtins.filter", exhaustive!(runs!(CALLS, on!(1, ITERATE)))),
    ("builtins.float", exhaustive!(runs!(PURE, FLOATED))),
    ("builtins.format", exhaustive!(runs!(PURE, on!(0, &[Protocol::Format])))),
    ("builtins.frozendict", exhaustive!(runs!(PURE, MAPPED))),
    ("builtins.frozenset", exhaustive!(runs!(PURE, ITERATED, each!(0, HASH)))),
    ("builtins.globals", exhaustive!(PURE)),
    ("builtins.hash", exhaustive!(runs!(PURE, on!(0, &[Protocol::Hash])))),
    ("builtins.hex", exhaustive!(runs!(PURE, on!(0, INDEX)))),
    ("builtins.id", exhaustive!(PURE)),
    ("builtins.int", exhaustive!(runs!(PURE, on!(0, &[Protocol::Int]), on!(1, INDEX)))),
    // Its `signed` asks the truth of what it is given.
    ("builtins.int.from_bytes", runs!(PURE, on!(0, BYTES))),
    ("builtins.isinstance", exhaustive!(runs!(PURE, on!(0, &[Protocol::Class]), on!(1, &[Protocol::InstanceCheck])))),
    ("builtins.issubclass", exhaustive!(runs!(PURE, on!(1, &[Protocol::SubclassCheck])))),
    // `iter(callable, sentinel)` calls the callable until it returns the sentinel.
    ("builtins.iter", exhaustive!(runs!(CALLS, ITERATED))),
    ("builtins.len", exhaustive!(runs!(PURE, on!(0, &[Protocol::Len])))),
    ("builtins.list", exhaustive!(runs!(PURE, SIZED))),
    ("builtins.locals", exhaustive!(PURE)),
    ("builtins.map", exhaustive!(runs!(CALLS, on!(1.., ITERATE)))),
    ("builtins.max", exhaustive!(runs!(CALLS, ITERATED, each!(0, ORDER), on!(0.., ORDER)))),
    ("builtins.min", exhaustive!(runs!(CALLS, ITERATED, each!(0, ORDER), on!(0.., ORDER)))),
    // It gives back its default as it is.
    ("builtins.next", exhaustive!(runs!(PURE, on!(0, &[Protocol::Next])))),
    ("builtins.object", exhaustive!(PURE)),
    ("builtins.oct", exhaustive!(runs!(PURE, on!(0, INDEX)))),
    ("builtins.ord", exhaustive!(PURE)),
    (
        "builtins.pow",
        exhaustive!(runs!(
            PURE,
            on!(0, &[Protocol::Operator(POW, Side::Left)]),
            on!(1, &[Protocol::Operator(POW, Side::Right)])
        )),
    ),
    ("builtins.property", exhaustive!(DEFERS)),
    ("builtins.range", exhaustive!(runs!(PURE, on!(0.., INDEX)))),
    ("builtins.repr", exhaustive!(runs!(PURE, on!(0, &[Protocol::Repr])))),
    ("builtins.reversed", exhaustive!(runs!(PURE, on!(0, &[Protocol::Reversed, Protocol::SequenceLen])))),
    ("builtins.round", exhaustive!(runs!(PURE, on!(0, &[Protocol::Round]), on!(1, INDEX)))),
    ("builtins.sentinel", exhaustive!(PURE)),
    ("builtins.set", exhaustive!(runs!(PURE, ITERATED, each!(0, HASH)))),
    ("builtins.slice", exhaustive!(PURE)),
    ("builtins.sorted", exhaustive!(runs!(CALLS, SIZED, each!(0, ORDER)))),
    ("builtins.staticmethod", exhaustive!(DEFERS)),
    ("builtins.str", exhaustive!(runs!(PURE, on!(0, &[Protocol::Str])))),
    // `sum()` adds each element to the running total, which starts at the second argument.
    (
        "builtins.sum",
        exhaustive!(runs!(PURE, ITERATED, each!(0, SUMMED), on!(1, &[Protocol::Operator(ADD, Side::Left)]))),
    ),
    ("builtins.super", exhaustive!(PURE)),
    ("builtins.tuple", exhaustive!(runs!(PURE, SIZED))),
    ("builtins.zip", exhaustive!(runs!(PURE, on!(0.., ITERATE)))),
    ("collections.ChainMap", exhaustive!(PURE)),
    ("collections.OrderedDict", exhaustive!(runs!(PURE, MAPPED))),
    ("collections.abc.Container", exhaustive!(PURE)),
    ("collections.abc.Hashable", exhaustive!(PURE)),
    ("collections.abc.Iterable", exhaustive!(PURE)),
    ("collections.abc.Iterator", exhaustive!(PURE)),
    ("collections.abc.Mapping", exhaustive!(PURE)),
    ("collections.abc.MutableMapping", exhaustive!(PURE)),
    ("collections.abc.MutableSequence", exhaustive!(PURE)),
    ("collections.abc.MutableSet", exhaustive!(PURE)),
    ("collections.abc.Sequence", exhaustive!(PURE)),
    ("collections.abc.Sized", exhaustive!(PURE)),
    ("collections.defaultdict", exhaustive!(runs!(DEFERS, on!(1, MAPPING)))),
    ("collections.deque", exhaustive!(runs!(PURE, ITERATED, on!(1, INDEX)))),
    ("contextlib.ExitStack", exhaustive!(PURE)),
    ("contextlib.contextmanager", exhaustive!(DEFERS)),
    ("contextvars.ContextVar", exhaustive!(PURE)),
    ("dataclasses.field", exhaustive!(DEFERS)),
    ("dataclasses.fields", PURE),
    ("dataclasses.is_dataclass", PURE),
    ("datetime.date", exhaustive!(runs!(PURE, on!(0.., INDEX)))),
    ("datetime.date.fromisoformat", exhaustive!(PURE)),
    ("datetime.date.today", exhaustive!(PURE)),
    ("datetime.datetime", exhaustive!(runs!(PURE, on!(0.., INDEX)))),
    ("datetime.datetime.fromisoformat", exhaustive!(PURE)),
    ("datetime.time", exhaustive!(runs!(PURE, on!(0.., INDEX)))),
    // It takes its amounts by keyword as numbers.
    ("datetime.timedelta", PURE),
    ("datetime.timezone", exhaustive!(PURE)),
    ("decimal.Decimal", exhaustive!(PURE)),
    ("enum.Enum", runs!(PURE, FUNCTIONAL)),
    ("enum.Flag", runs!(PURE, FUNCTIONAL)),
    ("enum.IntEnum", runs!(PURE, FUNCTIONAL)),
    ("enum.IntFlag", runs!(PURE, FUNCTIONAL)),
    ("enum.StrEnum", runs!(PURE, FUNCTIONAL)),
    ("enum.auto", exhaustive!(PURE)),
    ("enum.unique", exhaustive!(PURE)),
    ("fractions.Fraction", runs!(PURE, on!(0.., &[Protocol::IntegerRatio]))),
    ("functools.cache", exhaustive!(DEFERS)),
    ("functools.cached_property", exhaustive!(DEFERS)),
    ("functools.lru_cache", exhaustive!(DEFERS)),
    ("functools.partial", exhaustive!(DEFERS)),
    ("functools.total_ordering", exhaustive!(MUTATES)),
    ("functools.update_wrapper", exhaustive!(MUTATES)),
    ("functools.wraps", exhaustive!(PURE)),
    ("html.escape", PURE),
    ("inspect.isabstract", PURE),
    ("inspect.isasyncgenfunction", PURE),
    ("inspect.isclass", PURE),
    ("inspect.iscode", PURE),
    ("inspect.iscoroutinefunction", PURE),
    ("inspect.isfunction", PURE),
    ("inspect.isgeneratorfunction", PURE),
    ("inspect.ismethod", PURE),
    ("inspect.ismodule", PURE),
    ("inspect.isroutine", PURE),
    ("io.BytesIO", exhaustive!(runs!(PURE, on!(0, BUFFER)))),
    ("io.StringIO", exhaustive!(PURE)),
    // `chain` iterates each argument only once it is itself iterated, which the analysis counts as now.
    ("itertools.chain", exhaustive!(runs!(PURE, on!(0.., ITERATE)))),
    ("itertools.chain.from_iterable", exhaustive!(runs!(PURE, ITERATED))),
    ("itertools.combinations", exhaustive!(runs!(PURE, ITERATED, on!(1, INDEX)))),
    // It adds the step to the start.
    ("itertools.count", PURE),
    ("itertools.islice", exhaustive!(runs!(PURE, ITERATED, on!(1.., INDEX)))),
    ("itertools.product", exhaustive!(runs!(PURE, on!(0.., ITERATE)))),
    ("itertools.repeat", exhaustive!(runs!(PURE, on!(1, INDEX)))),
    ("json.loads", CALLS),
    ("logging.Filter", PURE),
    // These store what they are given on the handler or logger, whose methods run only when a record comes.
    ("logging.Handler.setFormatter", exhaustive!(MUTATES)),
    ("logging.Logger.addFilter", exhaustive!(MUTATES)),
    ("logging.Logger.addHandler", exhaustive!(MUTATES)),
    // Below the default `WARNING` level no handler emits a record, `lastResort` included; formatting one runs
    // `str()` or `repr()` on the message and its arguments.
    ("logging.Logger.debug", exhaustive!(runs!(PURE, on!(0.., &[Protocol::Str, Protocol::Repr])))),
    ("logging.Logger.info", exhaustive!(runs!(PURE, on!(0.., &[Protocol::Str, Protocol::Repr])))),
    ("logging.getLevelName", PURE),
    ("math.atan2", exhaustive!(runs!(PURE, on!(0.., FLOAT)))),
    ("math.ceil", exhaustive!(runs!(PURE, on!(0, &[Protocol::Ceil])))),
    ("math.copysign", exhaustive!(runs!(PURE, on!(0.., FLOAT)))),
    ("math.cos", exhaustive!(runs!(PURE, FLOATED))),
    ("math.degrees", exhaustive!(runs!(PURE, FLOATED))),
    ("math.exp", exhaustive!(runs!(PURE, FLOATED))),
    ("math.fabs", exhaustive!(runs!(PURE, FLOATED))),
    ("math.factorial", exhaustive!(runs!(PURE, on!(0, INDEX)))),
    ("math.floor", exhaustive!(runs!(PURE, on!(0, &[Protocol::Floor])))),
    ("math.fsum", exhaustive!(runs!(PURE, ITERATED, each!(0, FLOAT)))),
    ("math.gcd", exhaustive!(runs!(PURE, on!(0.., INDEX)))),
    ("math.hypot", exhaustive!(runs!(PURE, on!(0.., FLOAT)))),
    // Its tolerances come by keyword.
    ("math.isclose", runs!(PURE, on!(0.., FLOAT))),
    ("math.isfinite", exhaustive!(runs!(PURE, FLOATED))),
    ("math.isinf", exhaustive!(runs!(PURE, FLOATED))),
    ("math.isnan", exhaustive!(runs!(PURE, FLOATED))),
    ("math.isqrt", exhaustive!(runs!(PURE, on!(0, INDEX)))),
    ("math.log", exhaustive!(runs!(PURE, on!(0.., FLOAT)))),
    ("math.log10", exhaustive!(runs!(PURE, FLOATED))),
    ("math.log2", exhaustive!(runs!(PURE, FLOATED))),
    ("math.pow", exhaustive!(runs!(PURE, on!(0.., FLOAT)))),
    ("math.radians", exhaustive!(runs!(PURE, FLOATED))),
    ("math.sin", exhaustive!(runs!(PURE, FLOATED))),
    ("math.sqrt", exhaustive!(runs!(PURE, FLOATED))),
    ("math.tan", exhaustive!(runs!(PURE, FLOATED))),
    ("operator.attrgetter", exhaustive!(PURE)),
    ("operator.itemgetter", exhaustive!(PURE)),
    ("operator.methodcaller", exhaustive!(PURE)),
    ("os.environ.get", PURE),
    ("os.fspath", exhaustive!(runs!(PURE, PATH))),
    ("os.fstat", exhaustive!(runs!(PURE, on!(0, INDEX)))),
    ("os.getcwd", exhaustive!(PURE)),
    ("os.getenv", PURE),
    ("os.getpid", exhaustive!(PURE)),
    ("os.listdir", exhaustive!(runs!(PURE, PATH))),
    // Its `follow_symlinks` asks the truth of what it is given.
    ("os.lstat", runs!(PURE, PATH)),
    ("os.path.abspath", runs!(PURE, PATH)),
    ("os.path.basename", runs!(PURE, PATH)),
    ("os.path.dirname", runs!(PURE, PATH)),
    ("os.path.expanduser", runs!(PURE, PATH)),
    ("os.path.expandvars", runs!(PURE, PATH)),
    ("os.path.isabs", runs!(PURE, PATH)),
    ("os.path.join", runs!(PURE, PATHS)),
    ("os.path.normcase", runs!(PURE, PATH)),
    ("os.path.normpath", runs!(PURE, PATH)),
    ("os.path.realpath", runs!(PURE, PATH)),
    ("os.path.split", runs!(PURE, PATH)),
    ("os.path.splitext", runs!(PURE, PATH)),
    ("os.scandir", exhaustive!(runs!(PURE, PATH))),
    ("os.stat", runs!(PURE, PATH)),
    ("pathlib.Path", runs!(PURE, PATHS)),
    ("pathlib.Path.cwd", exhaustive!(PURE)),
    ("pathlib.PurePath", runs!(PURE, PATHS)),
    ("pathlib.PurePosixPath", runs!(PURE, PATHS)),
    ("pathlib.PureWindowsPath", runs!(PURE, PATHS)),
    ("platform.machine", exhaustive!(PURE)),
    ("platform.python_implementation", exhaustive!(PURE)),
    ("platform.python_version", exhaustive!(PURE)),
    ("platform.system", exhaustive!(PURE)),
    // Seeding with an object that is no number, string or bytes hashes it.
    ("random.Random", runs!(PURE, on!(0, HASH))),
    ("re.Pattern.findall", runs!(PURE, on!(0, BUFFER))),
    ("re.Pattern.finditer", runs!(PURE, on!(0, BUFFER))),
    ("re.Pattern.fullmatch", runs!(PURE, on!(0, BUFFER))),
    ("re.Pattern.match", runs!(PURE, on!(0, BUFFER))),
    ("re.Pattern.search", runs!(PURE, on!(0, BUFFER))),
    ("re.Pattern.split", runs!(PURE, on!(0, BUFFER))),
    ("re.Pattern.sub", runs!(CALLS, on!(1, BUFFER))),
    ("re.Pattern.subn", runs!(CALLS, on!(1, BUFFER))),
    ("re.RegexFlag", PURE),
    ("re.compile", PURE),
    ("re.escape", PURE),
    ("re.findall", runs!(PURE, SEARCHED)),
    ("re.finditer", runs!(PURE, SEARCHED)),
    ("re.fullmatch", runs!(PURE, SEARCHED)),
    ("re.match", runs!(PURE, SEARCHED)),
    ("re.search", runs!(PURE, SEARCHED)),
    ("re.split", runs!(PURE, SEARCHED)),
    ("re.sub", runs!(CALLS, on!(2, BUFFER))),
    ("re.subn", runs!(CALLS, on!(2, BUFFER))),
    ("shutil.get_terminal_size", PURE),
    ("stat.S_ISBLK", PURE),
    ("stat.S_ISCHR", PURE),
    ("stat.S_ISDIR", PURE),
    ("stat.S_ISFIFO", PURE),
    ("stat.S_ISLNK", PURE),
    ("stat.S_ISREG", PURE),
    ("stat.S_ISSOCK", PURE),
    ("struct.calcsize", exhaustive!(PURE)),
    ("struct.pack", exhaustive!(runs!(PURE, on!(1.., &[Protocol::Index, Protocol::Float])))),
    ("struct.unpack", exhaustive!(runs!(PURE, on!(1, BUFFER)))),
    ("sys.exc_info", exhaustive!(PURE)),
    ("sys.getdefaultencoding", exhaustive!(PURE)),
    ("sys.getrecursionlimit", exhaustive!(PURE)),
    ("sys.getrefcount", exhaustive!(PURE)),
    ("textwrap.dedent", PURE),
    // `indent()` calls its predicate on each line.
    ("textwrap.indent", CALLS),
    ("threading.Event", exhaustive!(PURE)),
    ("threading.Lock", exhaustive!(PURE)),
    ("threading.RLock", exhaustive!(PURE)),
    // A thread calls its target only once started.
    ("threading.Thread", DEFERS),
    ("time.monotonic", exhaustive!(PURE)),
    ("time.perf_counter", exhaustive!(PURE)),
    ("time.time", exhaustive!(PURE)),
    ("types.MappingProxyType", exhaustive!(PURE)),
    ("types.SimpleNamespace", exhaustive!(runs!(PURE, MAPPED))),
    ("typing.Generic", exhaustive!(PURE)),
    ("typing.NamedTuple", runs!(PURE, on!(1, ITERATE))),
    ("typing.NewType", PURE),
    ("typing.ParamSpec", PURE),
    ("typing.Protocol", exhaustive!(PURE)),
    ("typing.TypeVar", PURE),
    ("typing.TypedDict", runs!(PURE, on!(1, MAPPING))),
    ("typing.cast", exhaustive!(PURE)),
    ("typing.final", exhaustive!(MUTATES)),
    ("typing.get_args", PURE),
    ("typing.get_origin", PURE),
    ("typing.overload", exhaustive!(PURE)),
    ("typing.override", exhaustive!(MUTATES)),
    ("typing_extensions.Generic", exhaustive!(PURE)),
    ("typing_extensions.NamedTuple", runs!(PURE, on!(1, ITERATE))),
    ("typing_extensions.ParamSpec", PURE),
    ("typing_extensions.Protocol", exhaustive!(PURE)),
    // Its `__init__` warns only on the deprecated keyword `name` or positional `repr`.
    ("typing_extensions.Sentinel", PURE),
    ("typing_extensions.TypedDict", runs!(PURE, on!(1, MAPPING))),
    ("typing_extensions.deprecated", PURE),
    ("typing_extensions.final", exhaustive!(MUTATES)),
    ("typing_extensions.get_args", PURE),
    ("typing_extensions.get_origin", PURE),
    ("typing_extensions.override", exhaustive!(MUTATES)),
    ("uuid.UUID", PURE),
    ("uuid.uuid4", exhaustive!(PURE)),
    ("warnings.catch_warnings", exhaustive!(PURE)),
    ("weakref.WeakKeyDictionary", runs!(PURE, MAPPED)),
    ("weakref.ref", exhaustive!(DEFERS)),
];

// What an entry does with its arguments beyond reading them. `mutates`: it sets attributes on the object it is given
// first, as `functools.total_ordering` adds methods, which is harmless only on an object the caller has just made, as
// the definition it decorates. `calls`: whether it calls the functions it is given, so each must be harmless too.
// `runs`: the dunder methods it runs on its positional arguments, which run the project's code when an argument is an
// instance of one of its classes. `exhaustive`: `runs` names all it runs on any argument, else it may run any method.
#[derive(Clone, Copy)]
pub(in crate::project) struct Flags {
    pub(in crate::project) mutates: bool,
    pub(in crate::project) calls: Calls,
    pub(in crate::project) runs: &'static [RunsOn],
    pub(in crate::project) exhaustive: bool,
}

impl Flags {
    // Whether a call this entry judges harmless is so for `other` too, as one of two classes a name may hold.
    pub(in crate::project) fn covers(self, other: Self) -> bool {
        (self.mutates || !other.mutates)
            && (other.calls == Calls::Never || other.calls == self.calls)
            && (other.exhaustive || !self.exhaustive)
            && other.runs.iter().all(|run| self.runs.contains(run))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::project) enum Calls {
    Never,
    // While the call runs, as `key=` or `re.sub`'s replacement.
    Now,
    // Once its result is used, as a `defaultdict` factory or the function a `partial` holds.
    Later,
}

#[derive(Clone, Copy, PartialEq)]
pub(in crate::project) struct RunsOn {
    pub(in crate::project) from: usize,
    pub(in crate::project) rest: bool,
    // On each element the argument yields rather than on the argument.
    pub(in crate::project) each: bool,
    pub(in crate::project) protocols: &'static [Protocol],
}

const PURE: Flags = Flags { mutates: false, calls: Calls::Never, runs: &[], exhaustive: false };
const MUTATES: Flags = Flags { mutates: true, calls: Calls::Never, runs: &[], exhaustive: false };
const CALLS: Flags = Flags { mutates: false, calls: Calls::Now, runs: &[], exhaustive: false };
const DEFERS: Flags = Flags { mutates: false, calls: Calls::Later, runs: &[], exhaustive: false };

const FLOAT: &[Protocol] = &[Protocol::Float];
const BUFFER: &[Protocol] = &[Protocol::Buffer];
const FSPATH: &[Protocol] = &[Protocol::Fspath];
// `bytes()` asks `__bytes__`, then the buffer, then `__index__`, and iterates an object that has none.
const BYTES: &[Protocol] = &[Protocol::Bytes, Protocol::Iter, Protocol::Next];
// The places of `+` and `**` in `OPERATOR_DUNDERS`.
const ADD: u8 = 0;
const POW: u8 = 6;
const SUMMED: &[Protocol] = &[Protocol::Operator(ADD, Side::Left), Protocol::Operator(ADD, Side::Right)];
const ITERATED: RunsOn = on!(0, ITERATE);
// `list()`, `tuple()` and `sorted()` size the list they build from the argument's length first.
const SIZED: RunsOn = on!(0, &[Protocol::Iter, Protocol::Next, Protocol::Len]);
const FLOATED: RunsOn = on!(0, FLOAT);
const MAPPED: RunsOn = on!(0, MAPPING);
const PATH: RunsOn = on!(0, FSPATH);
const PATHS: RunsOn = on!(0.., FSPATH);
// An enum class called with a name and its members, as `Enum("Color", members)`, iterates the members.
const FUNCTIONAL: RunsOn = on!(1, ITERATE);
const SEARCHED: RunsOn = on!(1, BUFFER);

pub(in crate::project) fn harmless_callable(name: &str) -> Option<Flags> {
    HARMLESS_CALLABLES.binary_search_by_key(&name, |(entry, _)| entry).ok().map(|found| HARMLESS_CALLABLES[found].1)
}

// Context manager classes whose construction, `__enter__` and `__exit__` change nothing outside the instance, as
// `suppress`, which swallows the exceptions it names. Left out on purpose: `threading.Lock` and the other locks, whose
// `__enter__` takes a lock other threads share and may block or deadlock; `warnings.catch_warnings`,
// `contextlib.redirect_stdout`, `contextlib.chdir` and `decimal.localcontext`, which swap process- or thread-wide state
// for the block; `contextlib.closing` and `contextlib.ExitStack`, which call code they are given; and `open` or
// `tempfile.TemporaryDirectory`, which touch the file system. `nullcontext` is harmless too, but the corpus uses it
// only as one side of a conditional expression, which the analysis does not follow.
pub(in crate::project) const HARMLESS_CONTEXT_MANAGERS: [&str; 1] = ["contextlib.suppress"];

// Metaclasses whose `__call__` only builds the instance, so calling a class that names one runs nothing more.
pub(in crate::project) const HARMLESS_METACLASSES: [&str; 4] =
    ["abc.ABCMeta", "builtins.type", "enum.EnumMeta", "enum.EnumType"];

// The callables that make a class attribute run the function they are given when it is read.
pub(in crate::project) const PROPERTIES: [&str; 2] = ["builtins.property", "functools.cached_property"];

// The helpers `typing.NamedTuple` gives its classes, which build or read tuples of the fields.
pub(in crate::project) const NAMED_TUPLE_HELPERS: [&str; 7] =
    ["_asdict", "_field_defaults", "_fields", "_make", "_replace", "count", "index"];

// The hooks an enum's inherited methods call: `Enum.__format__` formats `str(self)`, and a `Flag` operator builds its
// result through the class, whose lookup falls back to `_missing_`.
pub(in crate::project) const ENUM_HOOKS: [(&str, &[&str]); 8] = [
    ("__and__", &["_missing_"]),
    ("__format__", &["__str__"]),
    ("__invert__", &["_missing_"]),
    ("__or__", &["_missing_"]),
    ("__rand__", &["_missing_"]),
    ("__ror__", &["_missing_"]),
    ("__rxor__", &["_missing_"]),
    ("__xor__", &["_missing_"]),
];

// The hooks a `NamedTuple`'s helpers call: `_asdict` iterates the instance, `_make` takes its length, and `_replace`
// iterates it into `_make`.
pub(in crate::project) const NAMED_TUPLE_HOOKS: [(&str, &[&str]); 3] =
    [("_asdict", &["__iter__"]), ("_make", &["__len__"]), ("_replace", &["__iter__", "__len__", "_make"])];

// The modules whose classes a class of the run may take as bases without a metaclass beyond `ABCMeta` and `type`, or
// one of `typing`'s that only checks instances.
pub(in crate::project) const ABSTRACT_BASE_MODULES: [&str; 4] = ["abc", "builtins", "collections.abc", "typing"];

// Bases outside the run whose dunder methods run no code of the project, with the enum bases: a subclass that defines
// none behaves as they do, as the builtin types do.
pub(in crate::project) const PLAIN_BASES: [&str; 9] = [
    "abc.ABC",
    "typing.Generic",
    "typing.NamedTuple",
    "typing.Protocol",
    "typing.TypedDict",
    "typing_extensions.Generic",
    "typing_extensions.NamedTuple",
    "typing_extensions.Protocol",
    "typing_extensions.TypedDict",
];

// Callables outside the run that build a container, which iterating leaves as it was.
pub(in crate::project) const CONTAINERS: [&str; 14] = [
    "builtins.bytes",
    "builtins.dict",
    "builtins.frozenset",
    "builtins.list",
    "builtins.range",
    "builtins.set",
    "builtins.sorted",
    "builtins.str",
    "builtins.tuple",
    "collections.Counter",
    "collections.OrderedDict",
    "collections.defaultdict",
    "collections.deque",
    "types.MappingProxyType",
];

pub(super) fn reads_only(method: &str) -> bool {
    READ_ONLY_METHODS.contains(&method)
}

pub(in crate::project) fn changes_its_receiver(method: &str) -> bool {
    receiver_change(method).is_some()
}

pub(in crate::project) fn fills_its_receiver(method: &str) -> bool {
    receiver_change(method).is_some_and(|change| change.fills)
}

pub(crate) fn changes_a_shared_row(method: &str) -> bool {
    receiver_change(method).is_some_and(|change| change.shared_row)
}

fn receiver_change(method: &str) -> Option<ReceiverChange> {
    RECEIVER_CHANGES.binary_search_by_key(&method, |&(name, _)| name).ok().map(|at| RECEIVER_CHANGES[at].1)
}

// What a method that changes the object it is called on does besides. `fills`: it puts its arguments in the object.
// `shared_row`: `shared-mutable-repetition` counts it as changing an element of a repeated list, a set the released
// rule keeps as it is.
#[derive(Clone, Copy)]
struct ReceiverChange {
    fills: bool,
    shared_row: bool,
}

const CHANGES: ReceiverChange = ReceiverChange { fills: false, shared_row: false };
const FILLS: ReceiverChange = ReceiverChange { fills: true, shared_row: false };
const ROW: ReceiverChange = ReceiverChange { fills: false, shared_row: true };
const FILLS_ROW: ReceiverChange = ReceiverChange { fills: true, shared_row: true };

// The methods of builtin containers, `deque` and `OrderedDict` and the dunder methods of any value that change the
// object they are called on, sorted.
const RECEIVER_CHANGES: [(&str, ReceiverChange); 37] = [
    ("__delattr__", CHANGES),
    ("__delitem__", CHANGES),
    ("__iadd__", CHANGES),
    ("__iand__", CHANGES),
    ("__ifloordiv__", CHANGES),
    ("__ilshift__", CHANGES),
    ("__imod__", CHANGES),
    ("__imul__", CHANGES),
    ("__ior__", CHANGES),
    ("__ipow__", CHANGES),
    ("__irshift__", CHANGES),
    ("__isub__", CHANGES),
    ("__itruediv__", CHANGES),
    ("__ixor__", CHANGES),
    ("__setattr__", CHANGES),
    ("__setitem__", FILLS),
    ("add", FILLS_ROW),
    ("append", FILLS_ROW),
    ("appendleft", FILLS_ROW),
    ("clear", ROW),
    ("difference_update", ROW),
    ("discard", ROW),
    ("extend", FILLS_ROW),
    ("extendleft", FILLS_ROW),
    ("insert", FILLS_ROW),
    ("intersection_update", ROW),
    ("move_to_end", CHANGES),
    ("pop", ROW),
    ("popitem", ROW),
    ("popleft", CHANGES),
    ("remove", ROW),
    ("reverse", ROW),
    ("rotate", CHANGES),
    ("setdefault", FILLS_ROW),
    ("sort", ROW),
    ("symmetric_difference_update", ROW),
    ("update", FILLS_ROW),
];

// The methods of the builtin containers, strings and numbers that only read the object, whatever its contents, and
// return a builtin value or one the object holds.
pub(in crate::project) const READ_ONLY_METHODS: [&str; 70] = [
    "as_integer_ratio",
    "bit_count",
    "bit_length",
    "capitalize",
    "casefold",
    "center",
    "conjugate",
    "copy",
    "count",
    "decode",
    "difference",
    "encode",
    "endswith",
    "expandtabs",
    "find",
    "format",
    "format_map",
    "fromhex",
    "get",
    "hex",
    "index",
    "intersection",
    "is_integer",
    "isalnum",
    "isalpha",
    "isascii",
    "isdecimal",
    "isdigit",
    "isdisjoint",
    "isidentifier",
    "islower",
    "isnumeric",
    "isprintable",
    "isspace",
    "issubset",
    "issuperset",
    "istitle",
    "isupper",
    "items",
    "join",
    "keys",
    "ljust",
    "lower",
    "lstrip",
    "maketrans",
    "partition",
    "removeprefix",
    "removesuffix",
    "replace",
    "rfind",
    "rindex",
    "rjust",
    "rpartition",
    "rsplit",
    "rstrip",
    "split",
    "splitlines",
    "startswith",
    "strip",
    "swapcase",
    "symmetric_difference",
    "title",
    "to_bytes",
    "tobytes",
    "tolist",
    "translate",
    "union",
    "upper",
    "values",
    "zfill",
];

#[cfg(test)]
mod tests {
    use ruff_python_ast as ast;
    use test_case::test_case;

    use super::{
        ADD, HARMLESS_CALLABLES, HARMLESS_CONTEXT_MANAGERS, HARMLESS_METACLASSES, POW, Protocol, RECEIVER_CHANGES, Side,
    };

    #[test_case(&HARMLESS_CALLABLES.map(|(name, _)| name) ; "callables")]
    #[test_case(&RECEIVER_CHANGES.map(|(name, _)| name) ; "receiver_changes")]
    #[test_case(&HARMLESS_CONTEXT_MANAGERS ; "context_managers")]
    #[test_case(&HARMLESS_METACLASSES ; "metaclasses")]
    fn table_is_sorted_without_duplicates(table: &[&str]) {
        assert!(table.windows(2).all(|pair| pair[0] < pair[1]), "{table:?}");
    }

    #[test_case(ast::Operator::Add, ADD ; "add")]
    #[test_case(ast::Operator::Pow, POW ; "pow")]
    fn operator_place_names_the_operator(operator: ast::Operator, place: u8) {
        assert_eq!(Protocol::operator(operator, Side::Left), Protocol::Operator(place, Side::Left));
    }
}
