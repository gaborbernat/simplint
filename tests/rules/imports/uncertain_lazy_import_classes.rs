use std::collections::BTreeMap;
use std::fmt::Write as _;

use test_case::test_case;

use super::cases::lazy_detectors;
use super::fixtures::OPERANDS;
use super::{LAZY_MAIN, LAZY_PYPROJECT, lazy_reports, modules_target, uncertain, uncertain_of, uncertain_target};
use crate::common;

// The target passes `pkg.other.SHARED` to `f`, which takes it packed in `*args` or `**kwargs`.
fn packed_target(other: &str) -> Vec<String> {
    let other = format!("SHARED = []\n\n\n{other}");
    modules_target(&[("pkg/other.py", other.as_str())], "from pkg.other import SHARED, f\n\nf(SHARED, key=SHARED)\n")
}

#[test_case("def f(*args, **kwargs):\n    args[0].clear()\n" ; "element_of_the_tuple")]
#[test_case("def f(*args, **kwargs):\n    for item in args:\n        item.clear()\n" ; "iterated_element")]
#[test_case("def f(*args, **kwargs):\n    kwargs.pop(\"key\").clear()\n" ; "popped_value")]
#[test_case("def f(*args, **kwargs):\n    first = args[0]\n    first.append(1)\n" ; "element_held_in_a_local")]
#[test_case("def g(x, key):\n    x.clear()\n\n\ndef f(*args, **kwargs):\n    g(*args, **kwargs)\n" ; "forwarded_to_a_mutating_callee")]
#[test_case("def f(*args, **kwargs):\n    def inner():\n        args[0].clear()\n\n    inner()\n" ; "element_in_a_closure")]
fn uncertain_lazy_import_reports_a_change_to_an_element_packed_arguments_hold(other: &str) {
    let effects = "`pkg.other.f` (call at `pkg/target.py:3`) unproven-function-call";
    assert_eq!(packed_target(other), [uncertain_target(effects)]);
}

#[test_case("def f(*args, **kwargs):\n    return len(args) + len(kwargs)\n" ; "sizes")]
#[test_case("def f(*args, **kwargs):\n    kwargs.pop(\"key\", None)\n    kwargs[\"other\"] = 1\n" ; "dict_changed")]
#[test_case(
    "def f(*args, **kwargs):\n    return (\"root\", kwargs.pop(\"key\")) if \"key\" in kwargs else (\"root\",)\n"
    ; "value_popped_and_kept"
)]
#[test_case(
    "class Base:\n    def __init__(self, *args, **kwargs):\n        super().__init__()\n\n\n\
     class C(Base):\n    def __init__(self, *args, **kwargs):\n        super().__init__(*args, **kwargs)\n\n\n\
     def f(*args, **kwargs):\n    return C(*args, **kwargs)\n"
    ; "forwarded_to_an_initializer_that_drops_them"
)]
fn uncertain_lazy_import_leaves_packed_arguments_changed_as_containers(other: &str) {
    assert_eq!(packed_target(other), Vec::<String>::new());
}

// The target subclasses `pkg.base.Base`, whose hooks `base` defines.
fn subclassed_target(base: &str) -> Vec<String> {
    let target = "from pkg.base import Base\n\n\nclass Column(Base):\n    name = \"column\"\n";
    modules_target(&[("pkg/base.py", base)], target)
}

#[test_case(
    "REG = []\n\n\nclass Base:\n    def __init_subclass__(cls):\n        REG.append(cls)\n",
    "`pkg.base.Base.__init_subclass__` (subclass-hook at `pkg/target.py:4`; changes `pkg.base.REG`)"
    ; "subclass_hook_registering_the_subclass"
)]
#[test_case(
    "class Base:\n    def __init_subclass__(cls):\n        cls.label = \"x\" + cls.name\n",
    "`pkg.base.Base.__init_subclass__` (subclass-hook at `pkg/target.py:4`) unproven-subclass-hook"
    ; "subclass_hook_combining_what_the_subclass_binds"
)]
#[test_case(
    "class Other(type):\n    pass\n\n\nclass Base:\n    def __init_subclass__(cls):\n        cls.__class__ = Other\n",
    "`pkg.base.Base.__init_subclass__` (subclass-hook at `pkg/target.py:4`) unproven-subclass-hook"
    ; "subclass_hook_swapping_the_class_of_the_subclass"
)]
#[test_case(
    "LOG = []\n\n\nclass Meta(type):\n    def __setattr__(cls, name, value):\n        LOG.append(name)\n\n\n\
     class Base(metaclass=Meta):\n    def __init_subclass__(cls):\n        cls.registry = {}\n",
    "`pkg.base.Base.__init_subclass__` (subclass-hook at `pkg/target.py:4`; changes `pkg.base.LOG`)"
    ; "subclass_hook_storing_through_a_metaclass_setattr"
)]
#[test_case(
    "import threading\n\n\nclass Base(threading.Thread):\n    def __init_subclass__(cls):\n        cls.registry = {}\n",
    "`pkg.base.Base.__init_subclass__` (subclass-hook at `pkg/target.py:4`) unproven-subclass-hook"
    ; "subclass_hook_storing_on_a_class_of_a_library_base"
)]
#[test_case(
    "from pkg import other\n\n\nclass Base(metaclass=other.META):\n    def __init_subclass__(cls):\n        \
     cls.registry = {}\n",
    "`pkg.base.Base.__init_subclass__` (subclass-hook at `pkg/target.py:4`) unproven-subclass-hook; \
     `pkg.other.META` (subclass-hook at `pkg/base.py:4`)"
    ; "subclass_hook_storing_on_a_class_of_an_unknown_metaclass"
)]
fn uncertain_lazy_import_reports_a_subclass_hook_changing_more_than_the_subclass(base: &str, effects: &str) {
    assert_eq!(subclassed_target(base), [uncertain_target(effects)]);
}

#[test_case(
    "REG = []\n\n\nclass Meta(type):\n    def __init__(cls, name, bases, namespace):\n        REG.append(cls)\n\n\n\
     class Base(metaclass=Meta):\n    pass\n"
    ; "metaclass_registering_the_class"
)]
#[test_case(
    "REG = []\n\n\nclass Meta(type):\n    def mro(cls):\n        REG.append(cls)\n        return super().mro()\n\n\n\
     class Base(metaclass=Meta):\n    pass\n"
    ; "metaclass_ordering_the_lookup"
)]
fn uncertain_lazy_import_reports_a_metaclass_a_base_brings(base: &str) {
    let effects = "`pkg.base.Meta` (subclass-hook at `pkg/target.py:4`; changes `pkg.base.REG`)";
    assert_eq!(subclassed_target(base), [uncertain_target(effects)]);
}

const META_INIT: &str = "REG = []\n\n\nclass Meta(type):\n    def __init__(cls, name, bases, namespace):\n        \
                         REG.append(cls)\n\n\n";
const META_HOOK: &str = "`pkg.base.Meta` (subclass-hook at `pkg/target.py:4`; changes `pkg.base.REG`)";
const INIT_SUBCLASS_HOOK: &str =
    "`pkg.base.Base.__init_subclass__` (subclass-hook at `pkg/target.py:4`; changes `pkg.base.REG`)";

// Subclassing a base runs the metaclass it brings and its `__init_subclass__`, each reported under its own detector.
#[test_case("class Base(metaclass=Meta):\n    pass\n", "ignore::process-call", &[META_HOOK] ; "metaclass")]
#[test_case("class Base(metaclass=Meta):\n    pass\n", "ignore::metaclass", &[] ; "metaclass_ignored")]
#[test_case("class Base(metaclass=Meta):\n    pass\n", "ignore::init-subclass", &[META_HOOK] ; "metaclass_kept")]
#[test_case(
    "class Base(metaclass=Meta):\n    def __init_subclass__(cls):\n        REG.append(cls)\n", "ignore::process-call",
    &[INIT_SUBCLASS_HOOK, META_HOOK] ; "metaclass_and_init_subclass"
)]
#[test_case(
    "class Base(metaclass=Meta):\n    def __init_subclass__(cls):\n        REG.append(cls)\n", "ignore::metaclass",
    &[INIT_SUBCLASS_HOOK] ; "metaclass_and_init_subclass_without_the_metaclass"
)]
#[test_case(
    "class Base(metaclass=Meta):\n    def __init_subclass__(cls):\n        REG.append(cls)\n", "ignore::init-subclass",
    &[META_HOOK] ; "metaclass_and_init_subclass_without_the_hook"
)]
fn uncertain_lazy_import_names_each_hook_a_base_brings(base: &str, ignored: &str, effects: &[&str]) {
    let settings = format!("[tool.simplint.imports]\nfilter-lazy-effects = [\"{ignored}\"]\n");
    let files = [
        ("pkg/__init__.py", ""),
        LAZY_MAIN,
        ("pkg/base.py", &format!("{META_INIT}{base}")),
        ("pkg/target.py", "from pkg.base import Base\n\n\nclass Column(Base):\n    pass\n"),
    ];
    let expected = (!effects.is_empty()).then(|| uncertain_target(&effects.join("; ")));
    assert_eq!(uncertain_of(&settings, "SMP319", &files), Vec::from_iter(expected));
}

#[test_case(
    "class Base:\n    def __init_subclass__(cls):\n        cls.registry = {}\n        cls.size = len(cls.__mro__)\n        \
     super().__init_subclass__()\n"
    ; "subclass_hook_storing_on_the_subclass"
)]
#[test_case(
    "class Base:\n    def __init_subclass__(cls):\n        if \"name\" in cls.__dict__:\n            cls.label = cls.__name__\n"
    ; "subclass_hook_reading_what_type_keeps"
)]
#[test_case("class Base:\n    def __init_subclass__(cls):\n        label = cls.name\n" ; "subclass_hook_reading_the_subclass")]
#[test_case("class Meta(type):\n    pass\n\n\nclass Base(metaclass=Meta):\n    pass\n" ; "metaclass_of_type")]
#[test_case(
    "import abc\n\n\nclass Meta(abc.ABCMeta):\n    pass\n\n\nclass Base(metaclass=Meta):\n    pass\n"
    ; "metaclass_of_abc_meta"
)]
#[test_case(
    "import os\n\n\nclass Meta(type):\n    def __init__(cls, name, bases, namespace):\n        \
     super().__init__(name, bases, namespace)\n        cls._cache = {}\n        cls._pid = os.getpid()\n\n\n\
     class Base(metaclass=Meta):\n    pass\n"
    ; "metaclass_initializer_storing_on_the_class"
)]
#[test_case(
    "import os\n\n\nclass Meta(type):\n    def __init__(cls, *args, **kwargs):\n        super().__init__(*args, **kwargs)\n        \
     cls._cache = {}\n        cls._pid = os.getpid()\n\n\nclass Base(metaclass=Meta):\n    pass\n"
    ; "metaclass_initializer_forwarding_what_it_is_passed"
)]
fn uncertain_lazy_import_leaves_a_subclass_hook_changing_only_the_subclass(base: &str) {
    assert_eq!(subclassed_target(base), Vec::<String>::new());
}

// `pkg.api` holds the alias, which the target subscripts a generic class of the run with, as tox's `Loader[TomlTypes]`.
fn generic_alias_target(alias: &str) -> Vec<String> {
    let api = format!(
        "from typing import Generic, TypeAlias, TypeVar\nfrom pkg.other import Deps, Other\n\nT = TypeVar(\"T\")\nOBJ = \
         Deps()\n\n\nclass Local:\n    pass\n\n\n{alias}\n\n\nclass Loader(Generic[T]):\n    pass\n"
    );
    modules_target(
        &[("pkg/other.py", OPERANDS), ("pkg/api.py", api.as_str())],
        "from pkg.api import Args, Loader\n\n\nclass Toml(Loader[Args]):\n    pass\n",
    )
}

#[test_case("Args: TypeAlias = OBJ | None" ; "variable_in_a_union")]
fn uncertain_lazy_import_reports_a_generic_subscripted_with_an_alias_of_objects(alias: &str) {
    let effects = "`pkg.api.Args.__hash__` (method at `pkg/target.py:4`) unknown-object; \
                   `pkg.api.Args.__index__` (method at `pkg/target.py:4`) unknown-object";
    assert_eq!(generic_alias_target(alias), [uncertain_target(effects)]);
}

#[test_case("Args: TypeAlias = dict[str, \"Args\"] | list[\"Args\"] | str | Deps | Other | None" ; "union_of_imported_classes")]
#[test_case("Args: TypeAlias = list[Local] | None" ; "subscript_of_an_own_class")]
#[test_case("Args: TypeAlias = Deps" ; "project_class")]
fn uncertain_lazy_import_leaves_a_generic_subscripted_with_an_alias_of_classes(alias: &str) {
    assert_eq!(generic_alias_target(alias), Vec::<String>::new());
}

const SETATTR: &str = "    def __setattr__(self, name, value):\n        other.LOG.append(name)\n        \
                       object.__setattr__(self, name, value)\n";
const ACCESSORS: &str =
    "    def _get(self):\n        return 1\n\n    def _set(self, value):\n        other.LOG.append(value)\n\n";

// `pkg.helper.C`'s initializer stores on the instance it builds, which runs what the class's `body` hooks to the store.
fn stored_target(body: &str, store: &str) -> Vec<String> {
    let helper = format!("from pkg import other\n\n\nclass C:\n{body}\n    def __init__(self):\n        {store}\n");
    let modules = [("pkg/other.py", "LOG = []\n"), ("pkg/helper.py", helper.as_str())];
    modules_target(&modules, "from pkg.helper import C\n\nC()\n")
}

#[test_case(&format!("{ACCESSORS}    a = property(_get, _set)\n"), "self.a = 1" ; "property_call_setter")]
#[test_case(&format!("{ACCESSORS}    a = property(fget=_get, fset=_set)\n"), "self.a = 1" ; "property_call_setter_keyword")]
#[test_case(&format!("{ACCESSORS}    a = property(_get, _set)\n"), "object.__setattr__(self, \"a\", 1)" ; "property_call_setter_past_setattr")]
#[test_case(SETATTR, "setattr(self, \"a\", 1)" ; "setattr_override")]
fn uncertain_lazy_import_reports_what_an_initializer_store_runs(body: &str, store: &str) {
    let effects = "`pkg.helper.C` (call at `pkg/target.py:3`; changes `pkg.other.LOG`)";
    assert_eq!(stored_target(body, store), [uncertain_target(effects)]);
}

#[test_case(SETATTR, "object.__setattr__(self, \"a\", 1)" ; "setattr_override_skipped")]
#[test_case(&format!("{ACCESSORS}    a = property(_get)\n"), "self.a = 1" ; "property_call_without_setter")]
#[test_case(&format!("{ACCESSORS}    a = property(_get, _set)\n"), "self.b = 1" ; "other_attribute")]
#[test_case("    pass\n", "setattr(self, \"a\", 1)" ; "plain_class")]
fn uncertain_lazy_import_leaves_an_initializer_store_nothing_hooks(body: &str, store: &str) {
    assert_eq!(stored_target(body, store), Vec::<String>::new());
}

// `show` iterates what it is given, which is `(E,)`, and `E`'s `upper` changes module state.
fn annotated_target(annotation: &str) -> Vec<String> {
    let helper = format!("def show(items: {annotation}):\n    for item in items:\n        item.upper()\n");
    let other = "LOG = []\n\n\nclass R:\n    def upper(self):\n        LOG.append(1)\n\n\nE = R()\n";
    let modules = [("pkg/helper.py", helper.as_str()), ("pkg/other.py", other)];
    modules_target(&modules, "from pkg.helper import show\nfrom pkg.other import E\n\nshow((E,))\n")
}

#[test_case("tuple" ; "bare_tuple")]
#[test_case("tuple[object, ...]" ; "tuple_of_objects")]
#[test_case("frozenset[object]" ; "frozenset_of_objects")]
fn uncertain_lazy_import_reports_an_annotation_of_any_object(annotation: &str) {
    let effects = "`pkg.helper.show` (call at `pkg/target.py:4`) unproven-function-call";
    assert_eq!(annotated_target(annotation), [uncertain_target(effects)]);
}

#[test_case("tuple[str, ...]" ; "tuple_of_strings")]
#[test_case("tuple[str, int]" ; "pair")]
#[test_case("frozenset[str]" ; "frozenset_of_strings")]
#[test_case("str | None" ; "optional_string")]
fn uncertain_lazy_import_leaves_an_annotation_of_builtin_immutables(annotation: &str) {
    assert_eq!(annotated_target(annotation), Vec::<String>::new());
}

// `INST.p` runs the property getter of the class `__new__` made `INST` of, which `C`'s changes module state.
fn allocated_target(made: &str) -> Vec<String> {
    let helper = format!(
        "from pkg import other\n\n\nclass C:\n    @property\n    def p(self):\n        other.LOG.append(1)\n\n\n\
         class Quiet:\n    p = 1\n\n\nKINDS = [C]\nINST = {made}\n"
    );
    modules_target(
        &[("pkg/helper.py", helper.as_str()), ("pkg/other.py", "LOG = []\n")],
        "from pkg.helper import INST\n\nINST.p\n",
    )
}

#[test_case("C.__new__(C)" ; "own_new")]
#[test_case("object.__new__(C)" ; "object_new")]
#[test_case("C.__new__(*KINDS)" ; "unnamed_class")]
fn uncertain_lazy_import_reports_an_instance_new_made(made: &str) {
    let effects = "`pkg.helper.C.p` (method, read at `pkg/target.py:3`; changes `pkg.other.LOG`)";
    assert_eq!(allocated_target(made), [uncertain_target(effects)]);
}

#[test_case("Quiet.__new__(Quiet)" ; "own_new")]
#[test_case("C.__new__(Quiet)" ; "named_class")]
fn uncertain_lazy_import_leaves_an_instance_new_made_of_a_plain_class(made: &str) {
    assert_eq!(allocated_target(made), Vec::<String>::new());
}

// `run` calls `get` on what the alias holds; `Box`'s own `get` and the object its `__class_getitem__` returns both
// change module state.
fn aliased_target(alias: &str) -> Vec<String> {
    let helper = format!(
        "from typing import Callable, Optional, TypeAlias\nfrom pkg.other import Box\n\n{alias}\n\n\ndef run():\n    return Alias.get(\"x\")\n"
    );
    let other = "LOG = []\n\n\nclass Evil:\n    def get(self, key):\n        LOG.append(key)\n\n\nclass Box:\n    \
                 def __class_getitem__(cls, key):\n        return Evil()\n\n    @classmethod\n    def get(cls, key):\n        \
                 LOG.append(key)\n";
    modules_target(
        &[("pkg/helper.py", helper.as_str()), ("pkg/other.py", other)],
        "from pkg.helper import run\nrun()\n",
    )
}

#[test_case("Alias: TypeAlias = Box", "`pkg.helper.run` (call at `pkg/target.py:2`; changes `pkg.other.LOG`)" ; "project_class")]
#[test_case(
    "Alias: TypeAlias = Box[int]",
    "`pkg.helper.run` (call at `pkg/target.py:2`; changes `pkg.other.LOG`)"
    ; "project_class_subscripted"
)]
fn uncertain_lazy_import_reports_a_type_alias_of_a_project_class(alias: &str, effects: &str) {
    assert_eq!(aliased_target(alias), [uncertain_target(effects)]);
}

#[test_case("Alias: TypeAlias = int | None" ; "union")]
#[test_case("Alias: TypeAlias = Optional[list[str]]" ; "typing_subscript")]
#[test_case("Alias: TypeAlias = \"Box\"" ; "forward_reference")]
#[test_case("Alias: TypeAlias = Callable[[int], str]" ; "callable_parameters")]
#[test_case("type Alias = int | None" ; "type_statement")]
#[test_case("type Alias = Box[int]" ; "type_statement_of_a_project_class")]
fn uncertain_lazy_import_leaves_a_type_alias_holding_no_project_object(alias: &str) {
    assert_eq!(aliased_target(alias), Vec::<String>::new());
}

const BOX_DOUBLE: &str = "    @property\n    def double(self) -> int:\n        return self._x * 2\n";
const DOUBLE_READ: &str = "`pkg.other.Box.double` (method, read at `pkg/target.py:3`) unproven-method-call";

fn typed_attribute(other: &str, value: &str) -> Vec<String> {
    let name = value.split(['(', '.']).next().expect("the value starts with a name");
    let target = format!("from pkg.other import {name}\n\nVALUE = {value}\n");
    let files = [("pkg/__init__.py", ""), LAZY_MAIN, ("pkg/other.py", other), ("pkg/target.py", &target)];
    uncertain_of("", "SMP319", &files)
}

#[test_case(
    &format!("class Box:\n    def __init__(self, x: int) -> None:\n        self._x = x\n\n    @staticmethod\n    def make():\n        return 1\n\n{BOX_DOUBLE}"),
    "Box(2).double"
    ; "parameter_annotated_immutable"
)]
#[test_case(
    &format!("class Box:\n    def __init__(self, x) -> None:\n        self._x: int = x\n\n{BOX_DOUBLE}"),
    "Box(2).double"
    ; "store_annotated_immutable"
)]
#[test_case(
    "import enum\n\n\nclass Color(enum.IntEnum):\n    RED = 1\n\n    def label(self) -> str:\n        return self._name_.lower()\n",
    "Color.RED.label()"
    ; "enum_member_name"
)]
#[test_case(
    "import enum\n\n\nclass Color(enum.ReprEnum):\n    RED = 1\n\n    def label(self) -> str:\n        return self._name_.lower()\n",
    "Color.RED.label()"
    ; "repr_enum_member_name"
)]
#[test_case(
    "import logging\n\nlogger = logging.getLogger(__name__)\n\n\ndef compute(x: int) -> int:\n    logger.info(\"compute %s\", x)\n    return x\n",
    "compute(2)"
    ; "logger_info"
)]
fn uncertain_lazy_import_leaves_a_typed_attribute(other: &str, value: &str) {
    assert_eq!(typed_attribute(other, value), Vec::<String>::new());
}

#[test_case(
    &format!("class Box:\n    def __init__(self, x) -> None:\n        self._x = x\n\n{BOX_DOUBLE}"),
    "Box(2).double", DOUBLE_READ
    ; "parameter_unannotated"
)]
#[test_case(
    &format!("class Box:\n    def __init__(self, x: int) -> None:\n        self._x = x\n\n    def reset(self, x: int) -> None:\n        for x in range(2):\n            self._x = x\n\n{BOX_DOUBLE}"),
    "Box(2).double", DOUBLE_READ
    ; "parameter_rebound_in_a_loop"
)]
#[test_case(
    &format!("class Box:\n    def __init__(self, x: int) -> None:\n        self._x = x\n\n    def load(self, x: str) -> None:\n        with open(x) as x:\n            self._x = x\n\n{BOX_DOUBLE}"),
    "Box(2).double", DOUBLE_READ
    ; "parameter_rebound_by_with"
)]
#[test_case(
    &format!("class Box:\n    def __init__(self, x: int) -> None:\n        self._x = x\n\n    def grow(self) -> None:\n        self._x += 1\n\n{BOX_DOUBLE}"),
    "Box(2).double", DOUBLE_READ
    ; "augmented_store"
)]
#[test_case(
    &format!("class Box:\n    def __init__(self, x: int) -> None:\n        self._x = x\n\n    def later(self, x: int):\n        def store():\n            self._x = x\n\n        return store\n\n{BOX_DOUBLE}"),
    "Box(2).double", DOUBLE_READ
    ; "store_in_a_nested_function"
)]
#[test_case(
    &format!("class Box:\n    def __init__(self, x: int) -> None:\n        self._x = self._y = x\n\n{BOX_DOUBLE}"),
    "Box(2).double", DOUBLE_READ
    ; "chained_store"
)]
#[test_case(
    "import enum\n\n\nclass Color(enum.Enum):\n    RED = 1\n\n    def name(self):\n        return 1\n\n    def label(self) -> str:\n        return self.name.lower()\n",
    "Color.RED.label()", "`pkg.other.Color.label` (call at `pkg/target.py:3`) unproven-function-call"
    ; "method_shadows_the_name"
)]
#[test_case(
    "class Color:\n    def label(self) -> str:\n        return self.name.lower()\n",
    "Color().label()", "`pkg.other.Color.label` (method at `pkg/target.py:3`) unproven-method-call"
    ; "name_outside_an_enum"
)]
#[test_case(
    "import logging\n\nlogger = logging.getLogger(__name__)\n\n\ndef compute(x: int) -> int:\n    logger.warning(\"compute %s\", x)\n    return x\n",
    "compute(2)", "`pkg.other.compute` (call at `pkg/target.py:3`)"
    ; "logger_warning"
)]
fn uncertain_lazy_import_reports_a_typed_attribute(other: &str, value: &str, effect: &str) {
    assert_eq!(typed_attribute(other, value), [uncertain_target(effect)]);
}

// A token type whose `__getattr__` builds a child token for each new capitalized name.
const TOKEN_TYPE: &str = "class _TokenType(tuple):\n    parent = None\n\n    def __init__(self, *args):\n        \
                          self.subtypes = set()\n\n    def __getattr__(self, val):\n        \
                          if not val or not val[0].isupper():\n            return tuple.__getattribute__(self, val)\n        \
                          new = _TokenType(self + (val,))\n        setattr(self, val, new)\n        \
                          self.subtypes.add(new)\n        new.parent = self\n        return new\n\n\n\
                          Token = _TokenType()\nText = Token.Text\nWhitespace = Text.Whitespace\nToken.Token = Token\n\
                          STANDARD = {Token: \"\", Whitespace: \"w\"}\n";
// A store on no dotted name, and a read on an instance a callable outside the module made.
const TOKEN_SPARE: &str =
    "_TokenType().Spare = None\n\nimport collections\n\nCOUNTS = collections.Counter()\nSPARE = COUNTS.Spare\n";
const TOKEN_READS: &str = "`pkg.token.Text` (method at `pkg/token.py:19`) unknown-object; \
                           `pkg.token.Whitespace` (method at `pkg/token.py:21`) unknown-object";
const TOKEN_READS_ONE_LINE_DOWN: &str = "`pkg.token.Text` (method at `pkg/token.py:20`) unknown-object; \
                                         `pkg.token.Whitespace` (method at `pkg/token.py:22`) unknown-object";

fn token_reports(token: &str) -> Vec<String> {
    let files = [
        ("pkg/__init__.py", ""),
        ("pkg/main.py", "lazy import pkg.token\nlazy import pkg.terminal\n"),
        ("pkg/token.py", token),
        ("pkg/terminal.py", "from pkg.token import Whitespace\n\nCOLORS = {Whitespace: \"gray\"}\n"),
    ];
    uncertain_of("", "SMP319", &files)
}

const TOKEN_HASHED: &str = "`pkg.token.Whitespace.__hash__` (method at `pkg/terminal.py:3`) unknown-object";

#[test_case(TOKEN_TYPE ; "child_tokens")]
#[test_case(&format!("{TOKEN_TYPE}{TOKEN_SPARE}") ; "stores_and_reads_beside_the_tokens")]
fn uncertain_lazy_import_leaves_reads_through_a_getattr_hook(token: &str) {
    assert_eq!(token_reports(token), Vec::<String>::new());
}

#[test]
fn uncertain_lazy_import_reports_a_stored_attribute_hashed_by_another_module() {
    let token = TOKEN_TYPE.replace("Token.Token = Token", "Token.Text = object()");
    assert_eq!(token_reports(&token), [uncertain("pkg/main.py:2:13-2:25", "pkg.terminal", TOKEN_HASHED)]);
}

#[test_case(&TOKEN_TYPE.replace("return new", "return dict()"), TOKEN_READS ; "hook_builds_another_object")]
#[test_case(
    &TOKEN_TYPE.replace("return new", "return new if val else _Other()\n\n\nclass _Other:\n    pass"),
    "`pkg.token.Text` (method at `pkg/token.py:23`) unknown-object; `pkg.token.Whitespace` (method at `pkg/token.py:25`) unknown-object"
    ; "hook_returns_a_conditional"
)]
#[test_case(
    &TOKEN_TYPE
        .replace("        new = _TokenType", "        if val == \"Other\":\n            return _Other()\n        new = _TokenType")
        .replace("Token = _TokenType()", "class _Other:\n    pass\n\n\nToken = _TokenType()"),
    "`pkg.token.Text` (method at `pkg/token.py:25`) unknown-object; `pkg.token.Whitespace` (method at `pkg/token.py:27`) unknown-object"
    ; "hook_builds_two_classes"
)]
#[test_case(&TOKEN_TYPE.replace("return new", "return"), TOKEN_READS ; "hook_returns_none")]
#[test_case(
    &TOKEN_TYPE.replace("        new = _TokenType(self + (val,))", "        if val:\n            new = _TokenType(self + (val,))"),
    TOKEN_READS_ONE_LINE_DOWN
    ; "local_bound_in_a_block"
)]
#[test_case(&TOKEN_TYPE.replace("def __getattr__", "def lookup"), TOKEN_READS ; "no_hook")]
#[test_case(
    &TOKEN_TYPE.replace(
        "    parent = None",
        "    \"\"\"Doc.\"\"\"\n\n    parent = None\n    parent += None\n\n    class Inner:\n        pass\n\n    Text: int = 0",
    ),
    "`pkg.token.Text` (method at `pkg/token.py:27`) unknown-object; `pkg.token.Whitespace` (method at `pkg/token.py:29`) unknown-object"
    ; "class_annotates_the_name"
)]
#[test_case(
    &TOKEN_TYPE.replace("        setattr", "        new = _TokenType(())\n        setattr"), TOKEN_READS_ONE_LINE_DOWN
    ; "local_bound_twice"
)]
#[test_case(
    &TOKEN_TYPE.replace("tuple.__getattribute__(self, val)", "tuple.__getattribute__(self, \"parent\")"), TOKEN_READS
    ; "hook_reads_another_name"
)]
#[test_case(
    &TOKEN_TYPE.replace("Text.Whitespace", "Text.whitespace"),
    "`pkg.token.Whitespace` (method at `pkg/token.py:21`) unknown-object"
    ; "lowercase_attribute"
)]
#[test_case(
    &TOKEN_TYPE.replace("    parent = None", "    parent = None\n    Text = None"), TOKEN_READS_ONE_LINE_DOWN
    ; "class_binds_the_name"
)]
#[test_case(
    &TOKEN_TYPE.replace("    parent = None", "    parent = None\n\n    def __getattribute__(self, val):\n        return 1"),
    "`pkg.token.Text` (method at `pkg/token.py:22`) unknown-object; `pkg.token.Whitespace` (method at `pkg/token.py:24`) unknown-object"
    ; "class_defines_getattribute"
)]
#[test_case(
    &TOKEN_TYPE.replace("class _TokenType", "@staticmethod\nclass _TokenType"), TOKEN_READS_ONE_LINE_DOWN
    ; "decorated_class"
)]
#[test_case(
    &TOKEN_TYPE.replace("(tuple)", "(Base)").replace("class _TokenType", "class Base:\n    pass\n\n\nclass _TokenType"),
    "`pkg.token.Text` (method at `pkg/token.py:23`) unknown-object; `pkg.token.Whitespace` (method at `pkg/token.py:25`) unknown-object"
    ; "base_of_the_run"
)]
#[test_case(
    &TOKEN_TYPE.replace("__getattr__(self, val)", "__getattr__(self, val, other=None)"), TOKEN_READS
    ; "hook_takes_more_parameters"
)]
#[test_case(
    &TOKEN_TYPE.replace("Token = _TokenType()", "Token = _TokenType().parent"),
    "`pkg.token.Token` (method, x2, first at `pkg/token.py:18`) unknown-object; `pkg.token.Text` (method at `pkg/token.py:19`) unknown-object; \
     `pkg.token.Whitespace` (method at `pkg/token.py:21`) unknown-object"
    ; "instance_from_a_chain"
)]
fn uncertain_lazy_import_reads_through_a_getattr_hook(token: &str, token_effects: &str) {
    // `pkg.terminal` loads `pkg.token` eagerly, so its lazy import defers what the token module runs too.
    let terminal_effects = format!("{TOKEN_HASHED}; {token_effects}");
    assert_eq!(
        token_reports(token),
        [
            uncertain("pkg/main.py:1:13-1:22", "pkg.token", token_effects),
            uncertain("pkg/main.py:2:13-2:25", "pkg.terminal", &terminal_effects)
        ]
    );
}

const MEMOIZE: &str = "def memoize(func):\n    def wrapper(*args):\n        return func(*args)\n\n";
const MEMOIZED: &str = "from pkg.helper import memoize\n\n\n@memoize\ndef build(name):\n    return name\n";

fn decorated(helper: &str, target: &str) -> Vec<String> {
    let files = [("pkg/__init__.py", ""), LAZY_MAIN, ("pkg/helper.py", helper), ("pkg/target.py", target)];
    uncertain_of("", "SMP319", &files)
}

#[test_case(&format!("{MEMOIZE}    wrapper.__name__ = func.__name__\n    return wrapper\n") ; "name_copied")]
#[test_case(
    &format!("{MEMOIZE}    wrapper.__doc__ = f\"{{func.__module__}}.{{func.__qualname__}}\"\n    return wrapper\n")
    ; "metadata_formatted"
)]
#[test_case(
    &format!("def _named(func):\n    return func.__qualname__\n\n\n{MEMOIZE}    wrapper.__doc__ = _named(func)\n    return wrapper\n")
    ; "metadata_read_by_a_helper"
)]
#[test_case(
    &format!("{MEMOIZE}    wrapper.__name__ = func.__name__\n    func.cache = {{}}\n    return wrapper\n")
    ; "metadata_and_a_store"
)]
fn uncertain_lazy_import_leaves_a_decorator_reading_metadata(helper: &str) {
    assert_eq!(decorated(helper, MEMOIZED), Vec::<String>::new());
}

#[test_case(
    "def register(cls):\n    NAMES.append(cls.__qualname__)\n    return cls\n\n\nNAMES = []\n",
    "from pkg.helper import register\n\n\n@register\nclass Plugin:\n    pass\n",
    "`pkg.helper.register` (decorator at `pkg/target.py:4`; changes `pkg.helper.NAMES`)"
    ; "class_name_stored_in_shared_list"
)]
#[test_case(
    &format!("def _named(func):\n    return func.__dict__\n\n\n{MEMOIZE}    wrapper.__doc__ = func.__doc__ or _named(func)\n    return wrapper\n"),
    MEMOIZED, "`pkg.helper.memoize` (decorator at `pkg/target.py:4`) unproven-decorator-call"
    ; "helper_reads_other_attributes"
)]
#[test_case(
    &format!("{MEMOIZE}    wrapper.__wrapped__ = func.__wrapped__\n    return wrapper\n"), MEMOIZED,
    "`pkg.helper.memoize` (decorator at `pkg/target.py:4`) unproven-decorator-call"
    ; "other_attribute"
)]
#[test_case(
    "def describe(func):\n    return func.__name__\n",
    "from pkg.helper import describe\n\n\ndef build():\n    pass\n\n\nNAME = describe(build)\n",
    "`pkg.helper.describe` (call at `pkg/target.py:8`) unproven-function-call"
    ; "called_not_decorating"
)]
fn uncertain_lazy_import_decorator_reads_metadata(helper: &str, target: &str, effect: &str) {
    assert_eq!(decorated(helper, target), [uncertain_target(effect)]);
}

// A class whose bases declare a metaclass and a subclass of it is built by the subclass, which runs the `__new__` it
// inherits as its own.
#[test]
fn uncertain_lazy_import_names_only_the_metaclass_that_builds_the_class() {
    let meta = "LOG = []\n\n\nclass Meta(type):\n    def __new__(mcs, name, bases, namespace):\n        \
                LOG.append(name)\n        return super().__new__(mcs, name, bases, namespace)\n\n\n\
                class CallMeta(Meta):\n    def __call__(cls, *args, **kwargs):\n        \
                return super().__call__(*args, **kwargs)\n\n\nclass Base(metaclass=Meta):\n    pass\n\n\n\
                class Derived(Base, metaclass=CallMeta):\n    pass\n";
    let files = [
        ("pkg/__init__.py", ""),
        LAZY_MAIN,
        ("pkg/meta.py", meta),
        ("pkg/target.py", "from pkg.meta import Derived\n\n\nclass Mine(Derived):\n    pass\n"),
    ];
    let effect = "`pkg.meta.CallMeta` (subclass-hook at `pkg/target.py:4`; changes `pkg.meta.LOG`)";
    assert_eq!(uncertain_of("", "SMP319", &files), [uncertain_target(effect)]);
}

// A report lists its first five items and counts the rest.
const FIVE_PROCESS_CALLS: &str =
    "SMP318:process-call,SMP318:process-call,SMP318:process-call,SMP318:process-call,SMP318:process-call";

#[test_case(250, 250, FIVE_PROCESS_CALLS ; "chain_250")]
#[test_case(500, 500, FIVE_PROCESS_CALLS ; "chain_500")]
#[test_case(1000, 1000, FIVE_PROCESS_CALLS ; "chain_1000")]
#[test_case(2000, 2000, FIVE_PROCESS_CALLS ; "chain_2000")]
#[test_case(2000, 0, "" ; "chain_nocall_2000")]
fn side_effect_lazy_import_review_call_chain(length: usize, calls: usize, codes: &str) {
    let mut target = String::from("import atexit\n");
    for at in 0..length - 1 {
        write!(target, "\n\ndef f{at}():\n    f{}()\n", at + 1).expect("write to a string");
    }
    write!(target, "\n\ndef f{}():\n    atexit.register(print)\n\n\n", length - 1).expect("write to a string");
    for at in 0..calls {
        writeln!(target, "f{at}()").expect("write to a string");
    }
    let files = [("pyproject.toml", LAZY_PYPROJECT), ("pkg/__init__.py", ""), LAZY_MAIN, ("pkg/target.py", &target)];
    assert_eq!(lazy_detectors(common::project(&files).path()), codes);
}

// The modules import each other in a ring, so the order the index visits them in must not leak into the reports.
#[test]
fn uncertain_lazy_import_reports_a_ring_of_modules_alike_on_every_run() {
    let count = 60;
    let mut files = BTreeMap::from([
        ("pyproject.toml".to_owned(), LAZY_PYPROJECT.to_owned()),
        ("pkg/__init__.py".to_owned(), String::new()),
        (
            "pkg/reg.py".to_owned(),
            "STATE = []\n\n\ndef register(x):\n    STATE.append(x)\n    return x\n\n\ndef quiet(x):\n    return x\n"
                .to_owned(),
        ),
    ]);
    let mut main = String::new();
    for at in 0..count {
        writeln!(main, "lazy import pkg.sub{at}.mod").expect("write to a string");
        let call = ["register", "quiet", "quiet"][at % 3];
        files.insert(format!("pkg/sub{at}/__init__.py"), String::new());
        files.insert(
            format!("pkg/sub{at}/mod.py"),
            format!(
                "from pkg.reg import register, quiet\nfrom pkg.sub{}.mod import helper as other\n\n\ndef helper(x):\n    \
                 if x:\n        return other(x - 1)\n    return {call}(x)\n\n\nVALUE = other({at})\n",
                (at + 1) % count
            ),
        );
    }
    files.insert("pkg/main.py".to_owned(), main);
    let root = common::project(&files.iter().map(|(path, text)| (path, text.as_str())).collect::<Vec<_>>());
    let run = || lazy_reports(root.path(), "SMP319", &["--no-cache"]);
    let first = run();
    assert_eq!((first.len(), run()), (count, first));
}

// The warm run reads the judgement the cold run stored, so both report alike.
#[test_case("def f():\n    return register\n", 0 ; "helper_returning_the_callable")]
#[test_case("def f():\n    return register(f)\n", 1 ; "helper_calling_it")]
fn uncertain_lazy_import_reports_alike_from_the_cache(helper: &str, reports: usize) {
    let root = common::project(&[
        ("pyproject.toml", LAZY_PYPROJECT),
        ("pkg/__init__.py", ""),
        LAZY_MAIN,
        ("pkg/reg.py", "HANDLERS = []\n\n\ndef register(handler):\n    HANDLERS.append(handler)\n    return handler\n"),
        ("pkg/helper.py", &format!("from pkg.reg import register\n\n\n{helper}")),
        ("pkg/target.py", "from pkg.helper import f\n\nf()\n"),
    ]);
    let run = || lazy_reports(root.path(), "SMP319", &[]);
    let cold = run();
    assert_eq!((cold.len(), run()), (reports, cold));
}
