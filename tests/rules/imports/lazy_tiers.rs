use std::fmt::Write as _;

use test_case::test_case;

use super::cases::review_project;
use super::fixtures::{TIERED, item_entries, tiered};
use super::{
    AT_MAIN, EVERY_TIER, LAZY_MAIN, LAZY_PYPROJECT, lazy_diagnostics, printed_lazy_reports, uncertain, uncertain_of,
    uncertain_target,
};
use crate::common;

#[test_case("", "`pkg.lib.Meta` (subclass-hook at `pkg/target.py:10`; changes `pkg.lib.STATE`)" ; "default_unsafe_only")]
#[test_case("\"error::unproven\"", "`pkg.lib.recursive` (call at `pkg/target.py:6`) unproven-function-call; `pkg.lib.Meta` (subclass-hook at `pkg/target.py:10`; changes `pkg.lib.STATE`)" ; "unproven_on")]
#[test_case("\"error::unknown\"", "`pkg.lib.unread` (call at `pkg/target.py:7`); `pkg.lib.Meta` (subclass-hook at `pkg/target.py:10`; changes `pkg.lib.STATE`)" ; "unknown_on")]
#[test_case("\"error::unproven\", \"error::unknown\", \"ignore::unsafe\"", "`pkg.lib.recursive` (call at `pkg/target.py:6`) unproven-function-call; `pkg.lib.unread` (call at `pkg/target.py:7`)" ; "unsafe_off")]
#[test_case("\"error::unproven\", \"ignore::unproven-function-call\"", "`pkg.lib.Meta` (subclass-hook at `pkg/target.py:10`; changes `pkg.lib.STATE`)" ; "detector_off_in_a_tier_on")]
fn uncertain_lazy_import_grades_what_a_load_runs(entries: &str, effects: &str) {
    let settings = format!("[tool.simplint.imports]\nfilter-lazy-effects = [{entries}]\n");
    let target = tiered!("recursive(2)\nunread()\n\n\nclass Mine(metaclass=Meta):\n    pass");
    let files = [("pkg/__init__.py", ""), LAZY_MAIN, TIERED, target];
    assert_eq!(uncertain_of(&settings, "SMP319", &files), [uncertain_target(effects)]);
}

// Each method calls the next, so working out what a callee changes in what it is passed, and the parameters it
// demands, nests the whole chain, deeper than a thread's stack holds.
#[test_case("STATE.append(1)", "", "`pkg.lib.C.m0` (method at `pkg/target.py:3`; changes `pkg.lib.STATE`)" ; "unsafe")]
#[test_case(
    "return list(map(STATE.append, [1]))",
    "\"error::unproven\"",
    "`pkg.lib.C.m0` (method at `pkg/target.py:3`) unproven-method-call"
    ; "unproven"
)]
#[test_case(
    "return tempfile.gettempdir()",
    "\"error::unknown\"",
    "`pkg.lib.C.m0` (method at `pkg/target.py:3`)"
    ; "unknown"
)]
fn uncertain_lazy_import_grades_a_long_method_chain(last: &str, entries: &str, effects: &str) {
    let count = 20000;
    let mut lib = String::from("import tempfile\n\nSTATE = []\n\n\nclass C:\n");
    for at in 0..count - 1 {
        write!(lib, "    def m{at}(self):\n        self.m{}()\n\n", at + 1).expect("write to a string");
    }
    write!(lib, "    def m{}(self):\n        {last}\n", count - 1).expect("write to a string");
    let settings = format!("[tool.simplint.imports]\nfilter-lazy-effects = [{entries}]\n");
    let target = ("pkg/target.py", "from pkg.lib import C\n\nC().m0()\n");
    let files = [("pkg/__init__.py", ""), LAZY_MAIN, ("pkg/lib.py", &lib), target];
    assert_eq!(uncertain_of(&settings, "SMP319", &files), [uncertain_target(effects)]);
}

// Each function calls the next, so the module defines one per link; counting the module's bindings of each function's
// name over all of them took time quadratic in its definitions.
#[test]
fn uncertain_lazy_import_grades_a_long_function_chain() {
    let count = 50000;
    let mut lib = String::from("STATE = []\n");
    for at in 0..count - 1 {
        write!(lib, "\n\ndef f{at}():\n    f{}()\n", at + 1).expect("write to a string");
    }
    write!(lib, "\n\ndef f{}():\n    STATE.append(1)\n", count - 1).expect("write to a string");
    let target = ("pkg/target.py", "from pkg.lib import f0\n\nf0()\n");
    let files = [("pkg/__init__.py", ""), LAZY_MAIN, ("pkg/lib.py", &lib), target];
    let effects = "`pkg.lib.f0` (call at `pkg/target.py:3`; changes `pkg.lib.STATE`)";
    assert_eq!(uncertain_of("", "SMP319", &files), [uncertain_target(effects)]);
}

#[test_case(
    tiered!("WHERE = Counter().where"),
    &["`pkg.lib.Counter.where` (method, read at `pkg/target.py:6`) attribute-read"]
    ; "property_read_on_an_instance"
)]
#[test_case(
    tiered!("COUNTER = Counter()\nWHERE = COUNTER.where"),
    &["`pkg.lib.Counter.where` (method, read at `pkg/target.py:7`) attribute-read"]
    ; "property_read_through_a_name"
)]
#[test_case(tiered!("LOOP = Counter().loop"), &[] ; "method_read_not_called")]
#[test_case(
    tiered!("\n\n@reading\ndef wrapped():\n    pass"),
    &["`pkg.lib.reading` (decorator at `pkg/target.py:8`) unknown-decorator-call"]
    ; "decorator_on_a_function"
)]
#[test_case(
    tiered!("\n\n@reading\nclass Wrapped:\n    pass"),
    &["`pkg.lib.reading` (decorator at `pkg/target.py:8`) unknown-decorator-call"]
    ; "decorator_on_a_class"
)]
#[test_case(
    tiered!("\n\ndef later():\n    @reading\n    def wrapped():\n        pass"),
    &[]
    ; "decorator_in_a_function_not_called"
)]
fn uncertain_lazy_import_reports_unknown_code_a_read_or_decorator_runs(target: (&str, &str), effects: &[&str]) {
    let settings = "[tool.simplint.imports]\nfilter-lazy-effects = [\"error::unknown\"]\n";
    let expected: Vec<String> = effects.iter().map(|effects| uncertain_target(effects)).collect();
    assert_eq!(uncertain_of(settings, "SMP319", &[("pkg/__init__.py", ""), LAZY_MAIN, TIERED, target]), expected);
}

// Callees whose verdict joins what they reach, each named by the detector of its tier.
const GRADED: (&str, &str) = (
    "pkg/other.py",
    "import atexit\nimport functools\nimport tempfile\n\nfrom pkg.lib import Counter, recursive, unread\n\nSTATE = []\n\n\n\
     def late():\n    tempfile.gettempdir()\n    STATE.append(1)\n\n\n\
     def mixed():\n    unread()\n    recursive(2)\n    STATE.append(1)\n\n\n\
     def hooks():\n    atexit.register(print)\n\n\n\
     def ordered():\n    return functools.total_ordering(Counter)\n\n\n\
     def mapping():\n    return list(map(STATE.append, [1]))\n\n\n\
     def wraps_unknown():\n    return unread()\n\n\n\
     class Built(metaclass=tempfile.SpooledTemporaryFile):\n    pass\n\n\n\
     def builds():\n    return Built()\n\n\n\
     def imports_unread():\n    import pkg.runs_compiled\n\n\n\
     def measure(name):\n    return len(name)\n\n\n\
     def imports_unfitted():\n    import pkg.runs_unfitted\n",
);

#[test_case("late", "unsafe-function-call" ; "change_after_an_unknown_call")]
#[test_case("mixed", "unsafe-function-call" ; "unsafe_outweighs_unknown_and_unproven")]
#[test_case("hooks", "unsafe-function-call" ; "process_call")]
#[test_case("ordered", "unsafe-function-call" ; "mutating_callable_on_a_shared_object")]
#[test_case("mapping", "unproven-function-call" ; "callback_not_proven")]
#[test_case("wraps_unknown", "unknown-function-call" ; "unknown_outweighs_harmless")]
#[test_case("builds", "unknown-function-call" ; "class_whose_metaclass_is_outside_the_run")]
#[test_case("imports_unread", "unknown-function-call" ; "import_whose_load_runs_unread_code")]
#[test_case("imports_unfitted", "unproven-function-call" ; "import_whose_load_passes_what_a_callee_cannot_take")]
fn uncertain_lazy_import_grades_a_callee_by_what_it_reaches(callee: &str, detector: &str) {
    let target = format!("from pkg.other import {callee}\n\n{callee}()\n");
    let files = [
        ("pkg/__init__.py", ""),
        LAZY_MAIN,
        TIERED,
        GRADED,
        ("pkg/compiled.pyi", "def run() -> None: ...\n"),
        ("pkg/runs_compiled.py", "from pkg.compiled import run\n\nrun()\n"),
        ("pkg/runs_unfitted.py", "from pkg.lib import Counter\nfrom pkg.other import measure\n\nmeasure(Counter())\n"),
        ("pkg/target.py", target.as_str()),
    ];
    let pyproject = format!("{LAZY_PYPROJECT}\n[tool.simplint.imports]\nfilter-lazy-effects = [{EVERY_TIER}]\n");
    let root = common::project(&[&[("pyproject.toml", pyproject.as_str())], &files[..]].concat());
    let reports = printed_lazy_reports(root.path(), "SMP319", &["--no-cache"]);
    let entries: Vec<Vec<String>> = reports.iter().map(|report| item_entries(report)).collect();
    assert_eq!(entries, [[format!("ignore:pkg.other.{callee}:{detector}:pkg.target")]]);
}

// Callees whose change makes a call unsafe when it outlives the call, each by its cause, and those it leaves unproven.
const CAUSES: (&str, &str) = (
    "pkg/causes.py",
    "import functools\nimport os\n\nimport pkg.store\n\ntry:\n    import json as codec\nexcept ImportError:\n    import pickle as codec\n\n\
     HANDLERS = []\nTABLE = {}\n\n\n\
     class Registry:\n    items = []\n\n    def register(self, item):\n        self.items.append(item)\n\n    \
     def renew(self):\n        self.register(2)\n\n    \
     @property\n    def size(self):\n        self.items.append(0)\n        return 1\n\n    \
     @classmethod\n    def add(cls, item):\n        cls.items.append(item)\n\n\n\
     class Box:\n    def __init__(self):\n        self.cache = {}\n        self.cache[\"made\"] = 1\n\n\n\
     class Child(Box):\n    def __init__(self):\n        Box.__init__(self)\n\n\n\
     REGISTRY = Registry()\nregister = REGISTRY.register\nadd = Registry.add\n\n\n\
     def adds():\n    Registry.add(1)\n\n\n\
     def adds_bound():\n    add(1)\n\n\n\
     def push(items):\n    items.append(1)\n\n\n\
     SET = object.__setattr__\n\n\n\
     def binds(item):\n    return SET.__get__(item)\n\n\n\
     def own_global(item):\n    HANDLERS.append(item)\n\n\n\
     def registers_item():\n    REGISTRY.register(1)\n\n\n\
     def registers_bound():\n    register(1)\n\n\n\
     def tweak():\n    codec.flag = True\n\n\n\
     def factory():\n    global COUNT\n    COUNT = 1\n\n    def inner():\n        pass\n\n    return inner\n\n\n\
     def other_module(item):\n    pkg.store.REG.append(item)\n\n\n\
     def rebinds():\n    global COUNT\n    COUNT = 1\n\n\n\
     def shares():\n    return functools.total_ordering(Registry)\n\n\n\
     def changes_directory():\n    os.chdir(\"/\")\n\n\n\
     def imports_effect():\n    import pkg.side\n\n\n\
     def fill(table, key):\n    table[key] = 1\n\n\n\
     def registers():\n    fill(TABLE, \"k\")\n\n\n\
     def forwards(table):\n    fill(table, \"k\")\n    fill(table, \"j\")\n\n\n\
     def orders(cls):\n    return functools.total_ordering(cls)\n\n\n\
     def orders_made():\n    return functools.total_ordering(make())\n\n\n\
     def configure():\n    Registry.flag = True\n\n\n\
     def validate(value):\n    if value < 0:\n        raise ValueError(value)\n    return value\n\n\n\
     def tag(function):\n    function.tagged = True\n    return function\n\n\n\
     def make():\n    return Registry()\n\n\n\
     def other():\n    make().flag = True\n\n\n\
     def wraps_nothing():\n    return functools.wraps(make)()\n",
);

#[test_case("own_global(1)", "`pkg.causes.own_global` (call at `pkg/target.py:3`; changes `pkg.causes.HANDLERS`) `ignore:pkg.causes.own_global:unsafe-function-call:pkg.target`" ; "own_module_global")]
#[test_case("other_module(1)", "`pkg.causes.other_module` (call at `pkg/target.py:3`; changes `pkg.store.REG`) `ignore:pkg.causes.other_module:unsafe-function-call:pkg.target`" ; "another_modules_name")]
#[test_case("rebinds()", "`pkg.causes.rebinds` (call at `pkg/target.py:3`; rebinds `pkg.causes.COUNT`) `ignore:pkg.causes.rebinds:unsafe-function-call:pkg.target`" ; "global_store")]
#[test_case("shares()", "`pkg.causes.shares` (call at `pkg/target.py:3`; passes `pkg.causes.Registry` to `functools.total_ordering`) `ignore:pkg.causes.shares:unsafe-function-call:pkg.target`" ; "mutating_builtin_given_a_shared_object")]
#[test_case("changes_directory()", "`pkg.causes.changes_directory` (call at `pkg/target.py:3`; calls `os.chdir`) `ignore:pkg.causes.changes_directory:unsafe-function-call:pkg.target`" ; "process_call")]
#[test_case("imports_effect()", "`pkg.causes.imports_effect` (call at `pkg/target.py:3`; imports `pkg.side`, whose load changes `os.environ`) `ignore:pkg.causes.imports_effect:unsafe-function-call:pkg.target`" ; "import_of_a_module_with_load_effects")]
#[test_case("fill(TABLE, \"k\")", "`pkg.causes.fill` (call at `pkg/target.py:3`; changes `pkg.causes.TABLE`) `ignore:pkg.causes.fill:unsafe-function-call:pkg.target`" ; "parameter_given_a_module_object")]
#[test_case("registers()", "`pkg.causes.registers` (call at `pkg/target.py:3`; changes `pkg.causes.TABLE`) `ignore:pkg.causes.registers:unsafe-function-call:pkg.target`" ; "body_passing_a_module_object")]
#[test_case("forwards(TABLE)", "`pkg.causes.forwards` (call at `pkg/target.py:3`; changes `pkg.causes.TABLE`) `ignore:pkg.causes.forwards:unsafe-function-call:pkg.target`" ; "parameter_passed_on")]
#[test_case("orders(Registry)", "`pkg.causes.orders` (call at `pkg/target.py:3`; calls a method of `pkg.causes.Registry`) `ignore:pkg.causes.orders:unsafe-function-call:pkg.target`" ; "mutating_builtin_given_a_parameter")]
#[test_case("REGISTRY.renew()", "`pkg.causes.Registry.renew` (call at `pkg/target.py:3`; changes `pkg.causes.REGISTRY`) `ignore:pkg.causes.Registry.renew:unsafe-function-call:pkg.target`" ; "receiver_passed_on")]
#[test_case("CHILD = Child()", "`pkg.causes.Child` (call at `pkg/target.py:3`) `ignore:pkg.causes.Child:unproven-function-call:pkg.target`" ; "initializer_called_through_its_class")]
#[test_case("REGISTRY.register(1)", "`pkg.causes.Registry.register` (call at `pkg/target.py:3`; changes `pkg.causes.REGISTRY`) `ignore:pkg.causes.Registry.register:unsafe-function-call:pkg.target`" ; "receiver_a_module_instance")]
#[test_case("Registry.add(1)", "`pkg.causes.Registry.add` (call at `pkg/target.py:3`; changes `pkg.causes.Registry`) `ignore:pkg.causes.Registry.add:unsafe-function-call:pkg.target`" ; "classmethod_receiver_an_existing_class")]
#[test_case("configure()", "`pkg.causes.configure` (call at `pkg/target.py:3`; changes `pkg.causes.Registry`) `ignore:pkg.causes.configure:unsafe-function-call:pkg.target`" ; "class_attribute_of_another_class")]
#[test_case("validate(1)", "`pkg.causes.validate` (call at `pkg/target.py:3`) `ignore:pkg.causes.validate:unproven-function-call:pkg.target`" ; "uncaught_raise")]
#[test_case("fill({}, \"k\")", "`pkg.causes.fill` (call at `pkg/target.py:3`) `ignore:pkg.causes.fill:unproven-function-call:pkg.target`" ; "parameter_given_a_fresh_object")]
#[test_case("BOX = Box()", "`pkg.causes.Box` (call at `pkg/target.py:3`) `ignore:pkg.causes.Box:unproven-function-call:pkg.target`" ; "receiver_the_instance_a_constructor_builds")]
#[test_case("tag(print)", "`pkg.causes.tag` (call at `pkg/target.py:3`) `ignore:pkg.causes.tag:unproven-function-call:pkg.target`" ; "decorator_changing_what_it_decorates")]
#[test_case("fill(make(), \"k\")", "`pkg.causes.fill` (call at `pkg/target.py:3`) `ignore:pkg.causes.fill:unproven-function-call:pkg.target`" ; "parameter_given_what_a_call_returned")]
#[test_case("other()", "`pkg.causes.other` (call at `pkg/target.py:3`) `ignore:pkg.causes.other:unproven-function-call:pkg.target`" ; "change_to_what_a_call_returned")]
#[test_case("wraps_nothing()", "`pkg.causes.wraps_nothing` (call at `pkg/target.py:3`) `ignore:pkg.causes.wraps_nothing:unproven-function-call:pkg.target`" ; "wraps_without_a_function")]
#[test_case("orders_made()", "`pkg.causes.orders_made` (call at `pkg/target.py:3`) `ignore:pkg.causes.orders_made:unproven-function-call:pkg.target`" ; "mutating_builtin_given_what_a_call_returned")]
#[test_case("registers_item()", "`pkg.causes.registers_item` (call at `pkg/target.py:3`; changes `pkg.causes.REGISTRY`) `ignore:pkg.causes.registers_item:unsafe-function-call:pkg.target`" ; "body_calling_a_method_of_a_module_instance")]
#[test_case("registers_bound()", "`pkg.causes.registers_bound` (call at `pkg/target.py:3`) `ignore:pkg.causes.registers_bound:unproven-function-call:pkg.target`" ; "body_calling_a_bound_method")]
#[test_case("tweak()", "`pkg.causes.tweak` (call at `pkg/target.py:3`) `ignore:pkg.causes.tweak:unproven-function-call:pkg.target`" ; "change_to_a_name_two_imports_bind")]
#[test_case("factory()()", "`pkg.causes.factory` (call at `pkg/target.py:3`; rebinds `pkg.causes.COUNT`) `ignore:pkg.causes.factory:unsafe-function-call:pkg.target`; `pkg.causes.factory.<locals>.inner` (method at `pkg/target.py:3`) `ignore:pkg.causes.factory.<locals>.inner:unproven-method-call:pkg.target`" ; "closure_after_a_settled_change")]
#[test_case("fill(table=TABLE, key=\"k\")", "`pkg.causes.fill` (call at `pkg/target.py:3`; changes `pkg.causes.TABLE`) `ignore:pkg.causes.fill:unsafe-function-call:pkg.target`" ; "parameter_given_by_keyword")]
#[test_case("def go(table):\n    fill(table, \"k\")\n\n\ngo(TABLE)", "`pkg.target.go` (call at `pkg/target.py:7`; changes `pkg.causes.TABLE`) `ignore:pkg.target.go:unsafe-function-call:pkg.target`" ; "parameter_passed_through_an_own_function")]
#[test_case("def go():\n    fill(TABLE, \"k\")\n\n\ngo()", "`pkg.causes.fill` (call at `pkg/target.py:7`; changes `pkg.causes.TABLE`) `ignore:pkg.causes.fill:unsafe-function-call:pkg.target`" ; "own_function_passing_a_module_object")]
#[test_case("def go():\n    fill({}, \"k\")\n\n\ngo()", "`pkg.causes.fill` (call at `pkg/target.py:7`) `ignore:pkg.causes.fill:unproven-function-call:pkg.target`" ; "own_function_passing_a_fresh_object")]
#[test_case("def go():\n    return REGISTRY.size\n\n\ngo()", "`pkg.causes.Registry.size` (call at `pkg/target.py:7`) `ignore:pkg.causes.Registry.size:unproven-function-call:pkg.target`" ; "own_function_reading_a_property")]
#[test_case("def go():\n    push([])\n    validate(1)\n\n\ngo()", "`pkg.causes.validate` (call at `pkg/target.py:8`) `ignore:pkg.causes.validate:unproven-function-call:pkg.target`" ; "own_function_passing_a_list_it_builds")]
#[test_case("binds(1)", "`pkg.causes.binds` (call at `pkg/target.py:3`) `ignore:pkg.causes.binds:unproven-function-call:pkg.target`" ; "descriptor_binding_of_a_module_value")]
#[test_case("adds()","`pkg.causes.adds` (call at `pkg/target.py:3`; changes `pkg.causes.Registry`) `ignore:pkg.causes.adds:unsafe-function-call:pkg.target`" ; "body_calling_a_classmethod_through_its_class")]
#[test_case("adds_bound()", "`pkg.causes.adds_bound` (call at `pkg/target.py:3`; changes `pkg.causes.Registry`) `ignore:pkg.causes.adds_bound:unsafe-function-call:pkg.target`" ; "body_calling_a_classmethod_alias")]
#[test_case("REG = Registry()\nREG.register(1)", "`pkg.causes.Registry.register` (method at `pkg/target.py:4`) `ignore:pkg.causes.Registry.register:unproven-method-call:pkg.target`" ; "receiver_an_instance_the_module_builds")]
#[test_case("SIZE = REGISTRY.size", "`pkg.causes.Registry.size` (method, read at `pkg/target.py:3`; changes `pkg.causes.REGISTRY`) `ignore:pkg.causes.Registry.size:unsafe-method-call:pkg.target`" ; "receiver_an_imported_instance_read")]
#[test_case("Registry.register(REGISTRY, 1)", "`pkg.causes.Registry.register` (call at `pkg/target.py:3`; changes `pkg.causes.REGISTRY`) `ignore:pkg.causes.Registry.register:unsafe-function-call:pkg.target`" ; "method_called_through_its_class")]
#[test_case("register(1)", "`pkg.causes.register` (call at `pkg/target.py:3`) `ignore:pkg.causes.register:unknown-function-call:pkg.target`" ; "bound_method_called")]
fn uncertain_lazy_import_grades_a_change_by_what_it_changes(statement: &str, effects: &str) {
    let target = format!(
        "from pkg.causes import REGISTRY, TABLE, Box, Child, Registry, adds, adds_bound, binds, changes_directory, \
         configure, \
         factory, fill, forwards, imports_effect, make, orders, orders_made, other, other_module, own_global, push, \
         rebinds, register, registers, registers_bound, registers_item, shares, tag, tweak, validate, \
         wraps_nothing\n\n{statement}\n"
    );
    let files = [
        ("pyproject.toml", LAZY_PYPROJECT),
        ("pkg/__init__.py", ""),
        LAZY_MAIN,
        ("pkg/store.py", "REG = []\n"),
        ("pkg/side.py", "import os\n\nos.environ[\"X\"] = \"1\"\n"),
        CAUSES,
        ("pkg/target.py", target.as_str()),
    ];
    let root = common::project(&files);
    let reports = printed_lazy_reports(root.path(), "SMP319", &["--no-cache"]);
    assert_eq!(reports, [uncertain_target(effects)]);
}

const CACHE_FILLED: &str = "`pkg.cache.install` (call at `pkg/target.py:3`; fills `pkg.cache.CACHE` once) \
                            `ignore:pkg.cache.install:unproven-function-call:pkg.target`";

#[test_case("if CACHE is None:\n        CACHE = 1", CACHE_FILLED ; "is_none")]
#[test_case("if not CACHE:\n        CACHE = 1", CACHE_FILLED ; "not_set")]
#[test_case("if CACHE is _SENTINEL:\n        CACHE = 1", CACHE_FILLED ; "is_sentinel")]
#[test_case("if CACHE is not None:\n        return CACHE\n    CACHE = 1", CACHE_FILLED ; "early_return")]
#[test_case("if CACHE is None or OTHER is None:\n        CACHE = 1\n        OTHER = 2", CACHE_FILLED ; "either_empty")]
#[test_case("with LOCK:\n        if CACHE is None:\n            CACHE = 1", CACHE_FILLED ; "under_a_lock")]
#[test_case("try:\n        if CACHE is None:\n            CACHE = 1\n    except ValueError:\n        pass", CACHE_FILLED ; "inside_try")]
#[test_case("if OTHER:\n        raise ValueError\n    if CACHE is None:\n        CACHE = 1", CACHE_FILLED ; "after_a_raise")]
#[test_case(
    "if CACHE is None:\n        CACHE = 1\n    inspect.currentframe()",
    "`pkg.cache.install` (call at `pkg/target.py:3`) `ignore:pkg.cache.install:unknown-function-call:pkg.target`"
    ; "besides_code_not_read"
)]
#[test_case(
    "if CACHE is None:\n        CACHE = 1\n    OTHER = 2",
    "`pkg.cache.install` (call at `pkg/target.py:3`; rebinds `pkg.cache.OTHER`) \
     `ignore:pkg.cache.install:unsafe-function-call:pkg.target`"
    ; "unguarded_neighbour"
)]
#[test_case(
    "if CACHE is None:\n        pass\n    else:\n        CACHE = 1",
    "`pkg.cache.install` (call at `pkg/target.py:3`; rebinds `pkg.cache.CACHE`) \
     `ignore:pkg.cache.install:unsafe-function-call:pkg.target`"
    ; "store_when_set"
)]
#[test_case(
    "if OTHER is None:\n        CACHE = 1",
    "`pkg.cache.install` (call at `pkg/target.py:3`; rebinds `pkg.cache.CACHE`) \
     `ignore:pkg.cache.install:unsafe-function-call:pkg.target`"
    ; "guard_on_another_name"
)]
#[test_case(
    "if CACHE is None and OTHER:\n        CACHE = 1",
    "`pkg.cache.install` (call at `pkg/target.py:3`; rebinds `pkg.cache.CACHE`) \
     `ignore:pkg.cache.install:unsafe-function-call:pkg.target`"
    ; "guard_joined_by_and"
)]
#[test_case(
    "if pkg.store.REG is None:\n        pkg.store.REG = 1",
    "`pkg.cache.install` (call at `pkg/target.py:3`; changes `pkg.store`) \
     `ignore:pkg.cache.install:unsafe-function-call:pkg.target`"
    ; "another_modules_global"
)]
fn uncertain_lazy_import_leaves_a_global_filled_once_unproven(body: &str, effects: &str) {
    let cache = format!(
        "import inspect\nimport threading\n\nimport pkg.store\n\n_SENTINEL = object()\nLOCK = threading.Lock()\nCACHE = _SENTINEL\n\
         OTHER = None\n\n\ndef install():\n    global CACHE, OTHER\n    {body}\n"
    );
    let files = [
        ("pyproject.toml", LAZY_PYPROJECT),
        ("pkg/__init__.py", ""),
        LAZY_MAIN,
        ("pkg/store.py", "REG = None\n"),
        ("pkg/cache.py", cache.as_str()),
        ("pkg/target.py", "from pkg.cache import install\n\ninstall()\n"),
    ];
    let root = common::project(&files);
    let reports = printed_lazy_reports(root.path(), "SMP319", &["--no-cache"]);
    assert_eq!(reports, [uncertain_target(effects)]);
}

// A registry whose `register` changes it and whose `find` only reads it, with a decorator that registers and a module
// whose load registers through it, which `dtype` imports in its body.
const REGISTRY_BASE: (&str, &str) = (
    "pkg/base.py",
    "class Registry:\n    def __init__(self):\n        self.dtypes = []\n\n    def register(self, dtype):\n        \
     self.dtypes.append(dtype)\n\n    def find(self, dtype):\n        for dtype_type in self.dtypes:\n            \
     return dtype_type\n        return None\n\n\n_registry = Registry()\n\n\n\
     def register_extension_dtype(cls):\n    _registry.register(cls)\n    return cls\n",
);
const REGISTRY_STRINGS: (&str, &str) = (
    "pkg/strings.py",
    "from pkg.base import register_extension_dtype\n\n\n@register_extension_dtype\nclass StringDtype:\n    pass\n",
);
const REGISTRY_COMMON: (&str, &str) = (
    "pkg/common.py",
    "from pkg.base import _registry as registry\n\n\n\
     def dtype(name):\n    if name is str:\n        from pkg.strings import StringDtype\n\n        return StringDtype()\n    \
     return registry.find(name)\n\n\n\
     def lookup(name):\n    return registry.find(name)\n\n\n\
     def string_dtype():\n    from pkg.strings import StringDtype\n\n    return StringDtype\n\n\n\
     def both_dtypes():\n    from pkg.strings import StringDtype\n    from pkg.numbers import IntDtype\n\n    \
     return StringDtype, IntDtype\n\n\n\
     def first():\n    return string_dtype()\n\n\n\
     def second():\n    return string_dtype()\n\n\n\
     def via_both():\n    return first(), second()\n",
);
const REGISTRY_NUMBERS: (&str, &str) = (
    "pkg/numbers.py",
    "from pkg.base import register_extension_dtype\n\n\n@register_extension_dtype\nclass IntDtype:\n    pass\n",
);
const BOTH_DTYPES: &str = "from pkg.common import both_dtypes\n\nBOTH = both_dtypes()\n";
const DTYPE: &str = "from pkg.common import dtype\n\nINT = dtype(\"int64\")\n";

#[test_case(
    "lazy import pkg.target\n",
    "from pkg.base import register_extension_dtype\n\n\n@register_extension_dtype\nclass Mine:\n    pass\n",
    AT_MAIN,
    "`pkg.base.register_extension_dtype` (decorator at `pkg/target.py:4`; changes `pkg.base._registry`) \
     `ignore:pkg.base.register_extension_dtype:unsafe-decorator-call:pkg.target`"
    ; "decorator_registering"
)]
#[test_case(
    "lazy import pkg.target\n",
    "from pkg.common import lookup\n\nINT = lookup(\"int64\")\n",
    AT_MAIN,
    "`pkg.common.lookup` (call at `pkg/target.py:3`) `ignore:pkg.common.lookup:unproven-function-call:pkg.target`"
    ; "lookup_reading"
)]
#[test_case(
    "lazy import pkg.target\n",
    DTYPE,
    AT_MAIN,
    "`pkg.common.dtype` (call at `pkg/target.py:3`; imports `pkg.strings`, whose load changes `pkg.base._registry`) \
     `ignore:pkg.common.dtype:unsafe-function-call:pkg.target`"
    ; "function_importing_a_registering_module"
)]
#[test_case(
    "import pkg.strings\nlazy import pkg.target\n",
    DTYPE,
    "pkg/main.py:2:13-2:23",
    "`pkg.common.dtype` (call at `pkg/target.py:3`) `ignore:pkg.common.dtype:unproven-function-call:pkg.target`"
    ; "function_importing_a_module_the_importer_loaded"
)]
#[test_case(
    "lazy import pkg.target\n",
    "from pkg.strings import StringDtype\n\nDTYPE = StringDtype()\n",
    AT_MAIN,
    "`pkg.base.register_extension_dtype` (decorator at `pkg/strings.py:4`; changes `pkg.base._registry`) \
     `ignore:pkg.base.register_extension_dtype:unsafe-decorator-call:pkg.target`"
    ; "registered_class_called"
)]
#[test_case(
    "import pkg.strings\nlazy import pkg.target\n",
    BOTH_DTYPES,
    "pkg/main.py:2:13-2:23",
    "`pkg.common.both_dtypes` (call at `pkg/target.py:3`; imports `pkg.numbers`, whose load changes \
     `pkg.base._registry`) `ignore:pkg.common.both_dtypes:unsafe-function-call:pkg.target`"
    ; "function_importing_one_loaded_module_and_one_not"
)]
#[test_case(
    "import pkg.numbers\nlazy import pkg.target\n",
    BOTH_DTYPES,
    "pkg/main.py:2:13-2:23",
    "`pkg.common.both_dtypes` (call at `pkg/target.py:3`; imports `pkg.strings`, whose load changes \
     `pkg.base._registry`) `ignore:pkg.common.both_dtypes:unsafe-function-call:pkg.target`"
    ; "function_importing_the_other_module_loaded"
)]
#[test_case(
    "lazy import pkg.target\n",
    "from pkg.common import via_both\n\nBOTH = via_both()\n",
    AT_MAIN,
    "`pkg.common.via_both` (call at `pkg/target.py:3`; imports `pkg.strings`, whose load changes \
     `pkg.base._registry`) `ignore:pkg.common.via_both:unsafe-function-call:pkg.target`"
    ; "functions_reaching_one_import_two_ways"
)]
fn uncertain_lazy_import_grades_a_registry(main: &str, target: &str, at: &str, effects: &str) {
    let root = common::project(&[
        ("pyproject.toml", LAZY_PYPROJECT),
        ("pkg/__init__.py", ""),
        ("pkg/main.py", main),
        REGISTRY_BASE,
        REGISTRY_STRINGS,
        REGISTRY_NUMBERS,
        REGISTRY_COMMON,
        ("pkg/target.py", target),
    ]);
    let reports = printed_lazy_reports(root.path(), "SMP319", &["--no-cache"]);
    assert_eq!(reports, [uncertain(at, "pkg.target", effects)]);
}

// Importing a module that has loaded before the call runs changes nothing: the importer's eager imports or the
// target's own load it first, and the target's then defers what that load runs.
#[test_case("import pkg.strings\nlazy import pkg.target\n", "", &[] ; "importer_loads_it")]
#[test_case(
    "lazy import pkg.target\n",
    "import pkg.strings\n",
    &[uncertain_target(
        "`pkg.base.register_extension_dtype` (decorator at `pkg/strings.py:4`; changes `pkg.base._registry`) \
         `ignore:pkg.base.register_extension_dtype:unsafe-decorator-call:pkg.target`"
    )]
    ; "target_loads_it"
)]
#[test_case(
    "lazy import pkg.target\n",
    "import pkg.strings\nfrom pkg.common import dtype\n\nINT = dtype(\"int64\")\n",
    &[uncertain_target(
        "`pkg.common.dtype` (call at `pkg/target.py:4`) `ignore:pkg.common.dtype:unproven-function-call:pkg.target`; \
         `pkg.base.register_extension_dtype` (decorator at `pkg/strings.py:4`; changes `pkg.base._registry`) \
         `ignore:pkg.base.register_extension_dtype:unsafe-decorator-call:pkg.target`"
    )]
    ; "target_loads_it_before_a_call_doing_more"
)]
fn uncertain_lazy_import_leaves_an_import_of_a_loaded_module(main: &str, preamble: &str, expected: &[String]) {
    let target = format!("{preamble}from pkg.common import string_dtype\n\nSTRING = string_dtype()\n");
    let root = common::project(&[
        ("pyproject.toml", LAZY_PYPROJECT),
        ("pkg/__init__.py", ""),
        ("pkg/main.py", main),
        REGISTRY_BASE,
        REGISTRY_STRINGS,
        REGISTRY_NUMBERS,
        REGISTRY_COMMON,
        ("pkg/target.py", target.as_str()),
    ]);
    assert_eq!(printed_lazy_reports(root.path(), "SMP319", &["--no-cache"]), expected);
}

// A class decorator that hands back the class it is given leaves the class in place, so calling the class runs the
// class alone; one that rebinds its parameter first may hand back anything.
#[test_case("    return cls\n", &[] ; "handing_the_class_back")]
#[test_case(
    "    cls = type(cls.__name__, (cls,), {})\n    return cls\n",
    &[uncertain_target(
        "`pkg.reg.Thing` (call at `pkg/target.py:3`; changes `pkg.reg.REGISTRY`) \
         `ignore:pkg.reg.Thing:unsafe-function-call:pkg.target`"
    )]
    ; "rebinding_its_parameter"
)]
fn uncertain_lazy_import_calls_a_decorated_class(returned: &str, expected: &[String]) {
    let reg = format!(
        "REGISTRY = []\n\n\ndef register(cls):\n    REGISTRY.append(cls)\n{returned}\n\n@register\nclass Thing:\n    pass\n"
    );
    let root = common::project(&[
        ("pyproject.toml", LAZY_PYPROJECT),
        ("pkg/__init__.py", ""),
        LAZY_MAIN,
        ("pkg/reg.py", reg.as_str()),
        ("pkg/target.py", "from pkg.reg import Thing\n\nTHING = Thing()\n"),
    ]);
    assert_eq!(printed_lazy_reports(root.path(), "SMP319", &["--no-cache"]), expected);
}

// `warnings.catch_warnings` puts back on exit the filters a call inside it changes, leaving only what the manager
// itself runs, which the walk does not read.
#[test_case("    with warnings.catch_warnings():\n        warnings.simplefilter(\"ignore\")\n", "unknown" ; "inside_catch_warnings")]
#[test_case("    with warnings.catch_warnings(), LOCK:\n        warnings.simplefilter(\"ignore\")\n", "unknown" ; "beside_another_manager")]
#[test_case("    with LOCK:\n        warnings.simplefilter(\"ignore\")\n", "unsafe" ; "inside_another_manager")]
#[test_case("    warnings.simplefilter(\"ignore\")\n", "unsafe" ; "outside_any_manager")]
fn uncertain_lazy_import_judges_a_warning_filter_by_what_restores_it(body: &str, tier: &str) {
    let helper = format!("import threading\nimport warnings\n\nLOCK = threading.Lock()\n\n\ndef quiet():\n{body}");
    let root = common::project(&[
        ("pyproject.toml", LAZY_PYPROJECT),
        ("pkg/__init__.py", ""),
        LAZY_MAIN,
        ("pkg/helper.py", &helper),
        ("pkg/target.py", "from pkg.helper import quiet\n\nquiet()\n"),
    ]);
    let printed = printed_lazy_reports(root.path(), "SMP319", &["--no-cache"]);
    let entries: Vec<Vec<String>> = printed.iter().map(|report| item_entries(report)).collect();
    assert_eq!(entries, [[format!("ignore:pkg.helper.quiet:{tier}-function-call:pkg.target")]]);
}

// A callee that raises on what it is passed validates it, which the default tiers leave unreported.
#[test_case("fp/fn_validate_raise", "pkg.other.require_positive" ; "function_raising")]
#[test_case("fp/dc_instantiate_other_post_init_raise", "pkg.other.Config" ; "dataclass_post_init_raising")]
fn uncertain_lazy_import_leaves_a_validating_callee_unproven(name: &str, callee: &str) {
    let root = review_project(name);
    let printed = printed_lazy_reports(root.path(), "SMP319", &["--no-cache"]);
    let entries: Vec<Vec<String>> = printed.iter().map(|report| item_entries(report)).collect();
    let default = lazy_diagnostics(root.path(), "SMP319", &["--no-cache"]);
    assert_eq!((entries, default.len()), (vec![vec![format!("ignore:{callee}:unproven-function-call:pkg.target")]], 0));
}
