use super::LAZY_PYPROJECT;
use crate::common;

// A project beside a `.venv` holding `installed` in its `site-packages`.
pub(super) fn installed_project(
    settings: &str,
    files: &[(&str, &str)],
    installed: &[(&str, &str)],
) -> tempfile::TempDir {
    let pyproject = format!("{LAZY_PYPROJECT}\n{settings}");
    let root = common::project(&[&[("pyproject.toml", pyproject.as_str())], files].concat());
    common::python_environment(&root.path().join(".venv"), installed);
    root
}

// The entries a report prints for the items it lists, which leave out the one that accepts the whole report.
pub(super) fn item_entries(report: &str) -> Vec<String> {
    report
        .split('`')
        .filter(|part| {
            part.starts_with("ignore:") && !part.split(':').nth(2).is_some_and(|kind| kind.starts_with("SMP"))
        })
        .map(str::to_owned)
        .collect()
}

pub(super) const SIX: &str = "import sys\n\nsys.modules[__name__ + \".moves\"] = sys.modules[__name__]\n";
pub(super) const SIX_MAIN: &[(&str, &str)] = &[("pkg/__init__.py", ""), ("pkg/main.py", "lazy import six\n")];
pub(super) const SUBCLASS: &str = "from pkg.registry import Plugin\n\n\nclass Mine(Plugin):\n    pass\n";

pub(super) const SELECTOR_LIB: (&str, &str) =
    ("pkg/lib.py", "class Ordered:\n    pass\n\n\nclass Base:\n    pass\n\n\ndef make():\n    return Ordered\n");
pub(super) const REGISTRATION: &[(&str, &str)] =
    &[("pkg/target.py", "from pkg.lib import Base\n\n\nclass Mine(Base):\n    pass\n"), WALKER];
const WALKER: (&str, &str) = ("pkg/walker.py", "from pkg.lib import Base\n\nBase.__subclasses__()\n");

pub(super) const CONTAINERS: &str =
    "ITEMS = []\nTABLE: dict = {}\nNESTED = {\"a\": []}\nSEEN = {n for n in range(2)}\n";

pub(super) const SHAPES_SUBMODULE: (&str, &str) = ("lib/shapes.py", "class shapes:\n    pass\n");
pub(super) const IMPL: (&str, &str) = ("lib/_impl.py", "def run():\n    pass\n\n\ndef other():\n    pass\n");
pub(super) const FENCE: (&str, &str) = ("lib/fence.py", "def fence():\n    pass\n\n\ndef make_rule():\n    pass\n");
pub(super) const GUARDED_TARGET: (&str, &str) =
    ("pkg/target.py", "lazy import numpy.linalg\nlazy import json\n\n\ndef use():\n    return numpy, json\n");

// Code of each tier: a change, recursion the walk cannot prove ends, and a call of code outside the run it cannot read.
pub(super) const TIERED: (&str, &str) = (
    "pkg/lib.py",
    "import tempfile\n\nSTATE = []\n\n\ndef recursive(count):\n    return recursive(count - 1) if count else 0\n\n\n\
     def unread():\n    return tempfile.gettempdir()\n\n\n\
     def looping(function):\n    recursive(2)\n    return function\n\n\n\
     def reading(function):\n    tempfile.gettempdir()\n    return function\n\n\n\
     class Meta(type):\n    def __new__(mcs, name, bases, namespace):\n        STATE.append(name)\n        \
     return super().__new__(mcs, name, bases, namespace)\n\n\n\
     class Looping:\n    def __init_subclass__(cls):\n        recursive(2)\n\n\n\
     class Reading:\n    def __init_subclass__(cls):\n        tempfile.gettempdir()\n\n\n\
     class Counter:\n    def loop(self):\n        return recursive(2)\n\n    def temp(self):\n        \
     return tempfile.gettempdir()\n\n    @property\n    def where(self):\n        return tempfile.gettempdir()\n",
);

// A target that registers an `atexit` handler and runs `statements` with the names of `TIERED` imported.
macro_rules! tiered {
    ($statements:literal) => {
        (
            "pkg/target.py",
            concat!(
                "import atexit\n\nfrom pkg.lib import Counter, Looping, Meta, Reading, looping, reading, recursive, \
                 unread\n\natexit.register(print)\n",
                $statements,
                "\n"
            ),
        )
    };
}
pub(super) use tiered;

pub(super) const HELPER: &str = "import abc\nimport functools\nimport os\nimport tempfile\nimport typing\n\n\
STATE = []\n\n\n\
def mutate_parameter(items=STATE):\n    items.append(1)\n\n\n\
def write_global():\n    global COUNT\n    COUNT = 1\n\n\n\
def raises():\n    raise ValueError(\"bad\")\n\n\n\
def caught():\n    try:\n        raise ValueError(\"bad\")\n    except ValueError:\n        return 1\n\n\n\
def recursive(count):\n    return recursive(count - 1) if count else 0\n\n\n\
def unresolved():\n    return tempfile.gettempdir()\n\n\n\
def pure(name):\n    return len(name)\n\n\n\
def forwards(name):\n    return pure(name)\n\n\n\
def keep(function):\n    return function\n\n\n\
def mark(function):\n    function.marked = True\n    return function\n\n\n\
def set_module(module):\n    def wrapper(function):\n        if module is not None:\n            \
function.__module__ = module\n        return function\n\n    return wrapper\n\n\n\
def register(function):\n    function.registered = True\n    STATE.append(function)\n    return function\n\n\n\
def mark_positional(function, /):\n    function.marked = True\n    return function\n\n\n\
def set_module_cast(module):\n    def wrapper(function):\n        function.__module__ = module\n        \
return typing.cast(\"F\", function)\n\n    return wrapper\n\n\n\
def mark_cast_other(function):\n    function.marked = True\n    return typing.cast(\"F\", STATE)\n\n\n\
def mark_cast_keyword(function):\n    function.marked = True\n    return typing.cast(\"F\", val=function)\n\n\n\
def mark_temp(function):\n    function.temp = tempfile.gettempdir()\n    return function\n\n\n\
def imports_marked():\n    import pkg.marked\n\n\n\
def mark_calling(function):\n    function.marked = True\n    mutate_module()\n    return function\n\n\n\
def dispatch(dispatcher=None, module=None):\n    def decorator(implementation):\n        \
STATE.append(implementation)\n        return implementation\n\n    return decorator\n\n\n\
dispatched = functools.partial(dispatch, module=\"pkg\")\n\
mutating = functools.partial(mutate_module)\n\
kept = functools.partial(pure, \"x\")\n\
reused = functools.partial(mutating)\n\
appending = functools.partial(STATE.append, 1)\n\
measuring = functools.partial(len, \"x\")\n\
removing = functools.partial(os.remove, \"x\")\n\n\n\
def calls_partial():\n    return mutating()\n\n\n\
def calls_kept():\n    return kept()\n\n\n\
def mutate_module():\n    STATE.append(1)\n\n\n\
class Counter:\n    def __init__(self):\n        self.count = 0\n\n    def bump(self):\n        \
STATE.append(self)\n\n    def peek(self):\n        return self.count\n\n    @property\n    def size(self):\n        \
STATE.append(self)\n        return 1\n\n    @property\n    def quiet(self):\n        return self.count\n\n    \
@property\n    def loud(self):\n        return self.size\n\n\n\
class Hooked:\n    def __init_subclass__(cls):\n        STATE.append(cls)\n\n\n\
class Meta(type):\n    def __new__(mcs, name, bases, namespace):\n        STATE.append(name)\n        \
return super().__new__(mcs, name, bases, namespace)\n\n\n\
class Metered(metaclass=Meta):\n    pass\n\n\n\
class Abstract(metaclass=abc.ABCMeta):\n    pass\n\n\n\
def bare():\n    try:\n        raise ValueError(\"bad\")\n    except:\n        return 1\n\n\n\
wrapped = keep(pure)\nFactory = type(\"Factory\", (), {})\nKept = keep(Counter)\n\n\n\
def builds():\n    return Factory()\n\n\n\
from pathlib import Path as Where\nfrom typing import final\nfrom tempfile import gettempdir as temp\n\n\n\
def located():\n    return Where(\"x\")\n\n\n\
def current():\n    return temp()\n\n\n\
def imports_dirty():\n    import pkg.dirty\n\n\n\
def imports_clean():\n    from pkg import clean\n\n    return clean.VALUE\n\n\n\
def imports_outside():\n    import json\n\n    return json\n\n\n\
import dataclasses\n\nimport attr\n\n\n\
@dataclasses.dataclass\nclass Plain:\n    items: list = dataclasses.field(default_factory=list)\n\n\n\
@dataclasses.dataclass\nclass Noisy:\n    items: list = dataclasses.field(default_factory=mutate_module)\n\n\n\
@dataclasses.dataclass\nclass Posted:\n    def __post_init__(self):\n        STATE.append(self)\n\n\n\
@attr.define\nclass Built:\n    items: list = attr.Factory(mutate_module)\n\n\n\
@dataclasses.dataclass\nclass Fresh:\n    items: list = dataclasses.field(default_factory=lambda: [])\n\n\n\
@dataclasses.dataclass\nclass Picked:\n    items: list = dataclasses.field(default_factory=FACTORIES[0])\n\n\n\
def imports_unknown():\n    import pkg.unknown\n\n\n\
def relative_outside():\n    from .... import nothing\n\n    return nothing\n";

pub(super) const COMPILED: &str = "def run() -> None: ...\n\
class Engine:\n    size: int\n    def start(self) -> None: ...\n\
class HMAC: ...\n\
def Make() -> None: ...\n\
Widget: type\n\
make: object\n";

pub(super) const HOOKED_BASE: (&str, &str) = (
    "pkg/api.py",
    "REGISTRY = []\n\n\nclass Base:\n    def __init_subclass__(cls, **kwargs):\n        REGISTRY.append(cls)\n",
);
pub(super) const HOOKED_LOCK: (&str, &str) =
    ("pkg/native/win.py", "from pkg.api import Base\n\n\nclass Lock(Base):\n    pass\n");

pub(super) const NUM: (&str, &str) = (
    "pkg/conf.py",
    "LOG = []\n\n\nclass Num:\n    def __add__(self, other):\n        LOG.append(1)\n        return 1\n\n    \
     def __radd__(self, other):\n        LOG.append(1)\n        return 1\n\n    def __eq__(self, other):\n        \
     LOG.append(1)\n        return True\n\n    def __hash__(self):\n        LOG.append(1)\n        return 1\n\n    \
     def __bool__(self):\n        LOG.append(1)\n        return True\n\n    def __format__(self, spec):\n        \
     LOG.append(1)\n        return \"\"\n\n    def __repr__(self):\n        LOG.append(1)\n        return \"\"\n\n    \
     def __len__(self):\n        LOG.append(1)\n        return 1\n\n    def __neg__(self):\n        \
     LOG.append(1)\n        return 1\n\n    def __index__(self):\n        LOG.append(1)\n        return 1\n\n    \
     def __reversed__(self):\n        LOG.append(1)\n        return iter(())\n\n\nINST = Num()\n",
);
pub(super) const CALL_F: &str = "from pkg.helper import f\n\nf()\n";
pub(super) const CALLED_F: &str = "`pkg.helper.f` (call at `pkg/target.py:3`) unproven-function-call";
pub(super) const SHARED_OBJECT: (&str, &str) = ("pkg/reg.py", "class Shared:\n    pass\n\n\nSHARED = Shared()\n");

// Printing an instance of `Deps` changes module state, as does printing the class `Typed`, through its metaclass.
pub(super) const OPERANDS: &str = "LOG = []\n\n\nclass Deps:\n    def __str__(self):\n        LOG.append(1)\n        \
                        return \"\"\n\n    def __or__(self, other):\n        return self\n\n\nclass Other:\n    \
                        pass\n\n\nclass Meta(type):\n    def __repr__(cls):\n        LOG.append(1)\n        \
                        return \"\"\n\n\nclass Typed(metaclass=Meta):\n    pass\n\n\nINST = Deps()\nOTHER = Deps()\n";
pub(super) const INSTALL: &str = "from pkg.reg import install\n\ninstall()\n";
pub(super) const INSTALL_RUN: &str = "from pkg.reg import install\n\ninstall()()\n";
pub(super) const INSTALLED: &str = "`pkg.reg.install` (call at `pkg/target.py:3`) unproven-function-call";
pub(super) const BUILD_C: &str = "from pkg.other import C\n\nC()\n";
pub(super) const BUILT_C: &str = "`pkg.other.C` (call at `pkg/target.py:3`; changes `pkg.other.SHARED`)";
pub(super) const BUILT_C_UNNAMED: &str = "`pkg.other.C` (call at `pkg/target.py:3`) unproven-function-call";
pub(super) const REGISTER: (&str, &str) = (
    "pkg/reg.py",
    "STATE = []\n\n\ndef register(x):\n    STATE.append(x)\n    return x\n\n\ndef quiet(x):\n    return x\n",
);
// A class whose method registers in its module.
pub(super) const KEY: &str =
    "REGISTRY = []\n\n\nclass Key:\n    def listen(self, *args):\n        REGISTRY.append(1)\n\n\n";
pub(super) const REGISTRY: (&str, &str) = (
    "pkg/reg.py",
    "STATE = []\n\n\nclass Registry:\n    def __iter__(self):\n        STATE.append(1)\n        return iter(())\n\n    \
     def __getitem__(self, key):\n        STATE.append(key)\n        return key\n\n    \
     def __setitem__(self, key, value):\n        STATE.append(key)\n\n    \
     def __delitem__(self, key):\n        STATE.append(key)\n\n    \
     def __call__(self):\n        STATE.append(1)\n",
);
pub(super) const STAR: (&str, &str) = (
    "pkg/reg.py",
    "STATE = []\nSETTINGS = {}\n\n\ndef install(*args):\n    STATE.append(args)\n\n\nclass Thing:\n    \
     def grow(self):\n        STATE.append(self)\n\n\nTHING = Thing()\n",
);
pub(super) const SIDE: (&str, &str) =
    ("pkg/side.py", "import os\n\n\ndef _setup():\n    os.environ[\"X\"] = \"1\"\n\n\n_setup()\n");
pub(super) const PROPERTY: (&str, &str) = (
    "pkg/thing.py",
    "STATE = []\n\n\nclass Thing:\n    @property\n    def value(self):\n        STATE.append(1)\n        return 1\n",
);
pub(super) const CTX: (&str, &str) = (
    "pkg/reg.py",
    "STATE = []\n\n\nclass Ctx:\n    def __enter__(self):\n        STATE.append(1)\n        return self\n\n    \
     def __exit__(self, *args):\n        return None\n",
);
