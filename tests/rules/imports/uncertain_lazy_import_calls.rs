use test_case::test_case;

use super::fixtures::{
    BUILD_C, BUILT_C, BUILT_C_UNNAMED, COMPILED, CONTAINERS, CTX, HELPER, HOOKED_BASE, HOOKED_LOCK, INSTALL,
    INSTALL_RUN, INSTALLED, KEY, PROPERTY, REGISTRY, SHARED_OBJECT, SIDE, STAR,
};
use super::{
    LAZY_MAIN, LAZY_PYPROJECT, deferred, deferred_target, every_tier, lazy_diagnostics, lazy_reports, modules_target,
    uncertain, uncertain_of, uncertain_target,
};
use crate::common;

const INSTALL_UNKNOWN: &str = "`pkg.reg.install` (call at `pkg/target.py:3`) unknown-function-call";

// `pkg.reg.f` changes a container of its module or `pkg.store`'s through a local that holds it, which the target's
// `call` of it runs.
fn alias_changing_target(signature: &str, body: &str, call: &str) -> Vec<String> {
    let reg = format!(
        "import contextlib\n\nfrom pkg.store import ITEMS\n\nHANDLERS = []\nTABLE = {{\"a\": []}}\nCOUNT = 0\n\n\n\
         def f({signature}):\n    {body}\n"
    );
    let target = format!("from pkg.reg import f\n\nARGS = (1, [])\n{call}\n");
    modules_target(&[("pkg/store.py", CONTAINERS), ("pkg/reg.py", reg.as_str())], &target)
}

#[test_case("item", "h = HANDLERS\n    h.append(item)", "changes `pkg.reg.HANDLERS`" ; "assigned")]
#[test_case("item", "a = HANDLERS\n    b = a\n    b.append(item)", "changes `pkg.reg.HANDLERS`" ; "alias_of_an_alias")]
#[test_case("item", "a, b = HANDLERS, TABLE\n    a.append(item)", "changes `pkg.reg.HANDLERS`" ; "unpacked")]
#[test_case("item", "first, *rest = [HANDLERS, 1, 2]\n    first.append(item)", "changes `pkg.reg.HANDLERS`" ; "unpacked_before_a_star")]
#[test_case("item", "[*rest, last] = (1, 2, HANDLERS)\n    last.append(item)", "changes `pkg.reg.HANDLERS`" ; "unpacked_after_a_star")]
#[test_case("item", "for h in (HANDLERS,):\n        h.append(item)", "changes `pkg.reg.HANDLERS`" ; "loop_over_a_display")]
#[test_case("item", "for h in [HANDLERS]:\n        h.append(item)", "changes `pkg.reg.HANDLERS`" ; "loop_over_a_list")]
#[test_case("item", "b = (t := TABLE[\"a\"])\n    b.append(item)", "changes `pkg.reg.TABLE`" ; "element_through_a_walrus")]
#[test_case("item", "h = HANDLERS if item else []\n    h.append(item)", "changes `pkg.reg.HANDLERS`" ; "conditional")]
#[test_case("item", "(h := HANDLERS).append(item)", "changes `pkg.reg.HANDLERS`" ; "walrus")]
#[test_case("item", "with contextlib.nullcontext(HANDLERS) as h:\n        h.append(item)", "changes `pkg.reg.HANDLERS`" ; "with_nullcontext")]
#[test_case("item", "match HANDLERS:\n        case list() as h:\n            h.append(item)", "changes `pkg.reg.HANDLERS`" ; "match_capture")]
#[test_case("item", "h = HANDLERS\n    h += [item]", "changes `pkg.reg.HANDLERS`" ; "augmented_list")]
#[test_case("item", "t = TABLE\n    t |= {\"k\": item}", "changes `pkg.reg.TABLE`" ; "augmented_dict")]
#[test_case("item", "b = TABLE[\"a\"]\n    b.append(item)", "changes `pkg.reg.TABLE`" ; "element")]
#[test_case("item", "h = ITEMS\n    h.append(item)", "calls a method of `pkg.store.ITEMS`" ; "imported")]
#[test_case("item, into=TABLE", "into[\"k\"] = item", "changes `pkg.reg.TABLE`" ; "default_argument")]
#[test_case("item, into=ITEMS", "into.append(item)", "calls a method of `pkg.store.ITEMS`" ; "default_argument_imported")]
#[test_case("item, into=TABLE[\"a\"]", "into.append(item)", "calls a method of `pkg.reg.TABLE`" ; "default_argument_element")]
fn uncertain_lazy_import_reports_a_change_through_a_local_alias(signature: &str, body: &str, cause: &str) {
    let effects = format!("`pkg.reg.f` (call at `pkg/target.py:4`; {cause})");
    assert_eq!(alias_changing_target(signature, body, "f(1)"), [uncertain_target(&effects)]);
}

// What an augmented assignment to an alias of a number, or of a name another module binds, or a cycle of aliases, or
// another context manager gives, or an unpacking around a star of values too few or spread, is not told; a default
// changes nothing when the call passes the argument, may not when it spreads its arguments, and one naming its own
// parameter reads a name the body hides. No change is found, and the call stays unproven, or unknown where it runs code
// the walk does not read.
#[test_case("item", "n = COUNT\n    n += item", "f(1)" ; "augmented_number")]
#[test_case("item", "h = ITEMS\n    h += [item]", "f(1)" ; "augmented_imported")]
#[test_case("item", "a = b\n    b = c\n    c = d\n    d = a\n    a.append(item)", "f(1)" ; "alias_cycle")]
#[test_case("item", "a, b, *c = [HANDLERS]\n    a.append(item)", "f(1)" ; "unpacking_too_few_around_a_star")]
#[test_case("item", "a, *b = [HANDLERS, *ITEMS]\n    a.append(item)", "f(1)" ; "unpacking_a_spread_around_a_star")]
#[test_case("item, into=TABLE", "into[\"k\"] = item", "f(1, [])" ; "default_argument_passed")]
#[test_case("item, into=TABLE", "into[\"k\"] = item", "f(*ARGS)" ; "default_argument_spread")]
#[test_case("item, HANDLERS=HANDLERS", "HANDLERS.append(item)", "f(1)" ; "default_naming_its_parameter")]
fn uncertain_lazy_import_leaves_an_alias_it_cannot_tell(signature: &str, body: &str, call: &str) {
    let effects = "`pkg.reg.f` (call at `pkg/target.py:4`) unproven-function-call";
    assert_eq!(alias_changing_target(signature, body, call), [uncertain_target(effects)]);
}

#[test]
fn uncertain_lazy_import_leaves_an_alias_another_context_manager_gives() {
    let body = "with contextlib.closing(item) as h:\n        h.append(item)";
    let effects = "`pkg.reg.f` (call at `pkg/target.py:4`) unknown-function-call";
    assert_eq!(alias_changing_target("item", body, "f(1)"), [uncertain_target(effects)]);
}

// `pkg.reg.f` changes a class or object of its module or `pkg.store`'s, which the target's call of it runs.
fn object_changing_target(body: &str, target: &str) -> Vec<String> {
    let reg = format!(
        "import abc\nimport functools\n\nfrom pkg.store import Box\n\n\n@functools.singledispatch\ndef render(value):\n    \
         return value\n\n\nclass Plugin(abc.ABC):\n    pass\n\n\nclass Collect:\n    seen = []\n\n\nSHARED = Collect()\n\n\n\
         def counter():\n    count = 0\n\n    def inc():\n        nonlocal count\n        count += 1\n        return count\n\n    \
         return inc\n\n\ninc = counter()\ntick = counter()\n\n\ndef reset():\n    global tick\n    tick = None\n\n\n\
         def build():\n    return len\n\n\nmade = build()\n\n\ndef f(item):\n    {body}\n    return item\n"
    );
    let files = [("pkg/store.py", "class Box:\n    items = []\n"), ("pkg/reg.py", reg.as_str())];
    modules_target(&files, target)
}

#[test_case("Collect.seen.append(item)", "changes `pkg.reg.Collect.seen`" ; "method_of_a_class_attribute")]
#[test_case("Box.items.append(item)", "changes `pkg.store.Box.items`" ; "method_of_an_imported_class_attribute")]
#[test_case("setattr(Collect, \"seen\", [item])", "changes `pkg.reg.Collect`" ; "setattr_of_a_literal_name")]
#[test_case("setattr(Collect, item.__name__, item)", "changes `pkg.reg.Collect`" ; "setattr_of_a_computed_name")]
#[test_case("delattr(Collect, \"seen\")", "changes `pkg.reg.Collect`" ; "delattr")]
#[test_case("type.__setattr__(Collect, \"x\", item)", "changes `pkg.reg.Collect`" ; "unbound_type_setattr")]
#[test_case("object.__setattr__(SHARED, \"x\", item)", "changes `pkg.reg.SHARED`" ; "unbound_object_setattr")]
#[test_case("Plugin.register(item)", "changes `pkg.reg.Plugin`" ; "abc_register")]
#[test_case("render.register(int, item)", "changes `pkg.reg.render`" ; "singledispatch_register")]
fn uncertain_lazy_import_reports_a_change_to_a_class_or_object(body: &str, cause: &str) {
    let effects = format!("`pkg.reg.f` (call at `pkg/target.py:3`; {cause})");
    assert_eq!(object_changing_target(body, "from pkg.reg import f\n\nf(1)\n"), [uncertain_target(&effects)]);
}

// A closure a module's function returned keeps a cell of that function's call, which a `nonlocal` store changes for
// every caller, however the target takes the closure.
#[test_case("from pkg.reg import inc\n\ninc()\n" ; "from_import")]
#[test_case("from pkg.reg import *\n\ninc()\n" ; "star_import")]
fn uncertain_lazy_import_reports_a_nonlocal_store_of_a_returned_closure(target: &str) {
    assert_eq!(
        object_changing_target("pass", target),
        [uncertain_target("`pkg.reg.counter.<locals>.inc` (call at `pkg/target.py:3`; rebinds `count`)")]
    );
}

// What a starred `setattr` stores on, what a factory returning no closure made and a variable a function rebinds are
// not told.
#[test_case("setattr(*item)", "from pkg.reg import f\n\nf(1)\n", "`pkg.reg.f` (call at `pkg/target.py:3`)" ; "starred_setattr")]
#[test_case("pass", "from pkg.reg import made\n\nmade()\n", "`pkg.reg.made` (call at `pkg/target.py:3`)" ; "made_by_a_factory_of_no_closure")]
#[test_case("pass", "from pkg.reg import tick\n\ntick()\n", "`pkg.reg.tick` (call at `pkg/target.py:3`)" ; "made_variable_rebound")]
fn uncertain_lazy_import_leaves_an_object_it_cannot_tell(body: &str, target: &str, effects: &str) {
    assert_eq!(object_changing_target(body, target), [uncertain_target(effects)]);
}

// `setattr` on the definition a decorator is handed stores on that definition, as a plain store does.
#[test]
fn uncertain_lazy_import_leaves_a_setattr_on_the_decorated_definition() {
    let reg = "def tag(function):\n    setattr(function, \"tagged\", True)\n    return function\n";
    let target = "from pkg.reg import tag\n\n\n@tag\ndef handler():\n    pass\n";
    assert_eq!(modules_target(&[("pkg/reg.py", reg)], target), Vec::<String>::new());
}

// An item of a container that holds an object of the run may define the method, whose code SMP319 then judges.
#[test]
fn uncertain_lazy_import_reports_a_method_of_an_object_item() {
    let store =
        "LOG = []\n\n\nclass Box:\n    def append(self, item):\n        LOG.append(item)\n\n\nBOXES = {\"a\": Box()}\n";
    let files = [
        ("pkg/__init__.py", ""),
        LAZY_MAIN,
        ("pkg/store.py", store),
        ("pkg/target.py", "from pkg.store import BOXES\n\nBOXES[\"a\"].append(1)\n"),
    ];
    assert_eq!(
        uncertain_of("", "SMP319", &files),
        [uncertain_target("`pkg.store.BOXES[\"a\"].append` (call at `pkg/target.py:3`) unknown-object")]
    );
}

// The call that makes what fills the container is code of its own, which the fill on its line does not stand for.
#[test]
fn uncertain_lazy_import_reports_a_call_on_the_line_of_a_fill() {
    let files = [
        ("pkg/__init__.py", ""),
        LAZY_MAIN,
        ("pkg/store.py", CONTAINERS),
        ("pkg/helper.py", "LOG = []\n\n\ndef make():\n    LOG.append(1)\n    return 1\n"),
        ("pkg/target.py", "from pkg.helper import make\nfrom pkg.store import ITEMS\n\nITEMS += [make()]\n"),
    ];
    let change = "`pkg/target.py:4` imported-module-assignment: calls `__iadd__` on `pkg.store.ITEMS`, which changes it in \
                  place";
    assert_eq!(
        uncertain_of("", "SMP318,SMP319", &files),
        [
            deferred_target(change),
            uncertain_target("`pkg.helper.make` (call at `pkg/target.py:4`; changes `pkg.helper.LOG`)")
        ]
    );
}

#[test]
fn uncertain_lazy_import_reports_a_method_of_a_compiled_modules_variable() {
    let modules = [("pkg/native.pyi", "ITEMS: list[int]\n")];
    assert_eq!(
        modules_target(&modules, "from pkg.native import ITEMS\n\nITEMS.append(1)\n"),
        [uncertain_target("`pkg.native.ITEMS.append` (call at `pkg/target.py:3`)")]
    );
}

#[test]
fn uncertain_lazy_import_reports_a_function_importing_a_module_that_fills_a_container() {
    let modules = [
        ("pkg/store.py", CONTAINERS),
        ("pkg/filler.py", "from pkg.store import ITEMS\n\nITEMS.append(1)\n"),
        ("pkg/helper.py", "def load():\n    import pkg.filler\n"),
    ];
    assert_eq!(
        modules_target(&modules, "from pkg.helper import load\n\nload()\n"),
        [uncertain_target(
            "`pkg.helper.load` (call at `pkg/target.py:3`; imports `pkg.filler`, whose load changes `pkg.store.ITEMS`)"
        )]
    );
}

#[test]
fn uncertain_lazy_import_reports_a_function_of_another_module_filling_a_container() {
    let modules = [
        ("pkg/store.py", CONTAINERS),
        ("pkg/helper.py", "from pkg.store import ITEMS\n\n\ndef add(item):\n    ITEMS.append(item)\n"),
    ];
    assert_eq!(
        modules_target(&modules, "from pkg.helper import add\n\nadd(1)\n"),
        [uncertain_target("`pkg.helper.add` (call at `pkg/target.py:3`; changes `pkg.store.ITEMS`)")]
    );
}

// A package whose modules run code of other modules in each way SMP319 tells apart, with its own `registry.py`.
#[test]
fn uncertain_lazy_import_effects_fixture_unsafe() {
    let files = [
        ("pkg/__init__.py", ""),
        (
            "pkg/main.py",
            "lazy import pkg.handlers\nlazy import pkg.subclassed\nlazy import pkg.version\nlazy from pkg import wrapper\n",
        ),
        (
            "pkg/registry.py",
            "_HANDLERS = []\n\n\ndef register(function):\n    _HANDLERS.append(function)\n    return function\n\n\n\
             class Plugin:\n    registry = []\n\n    def __init_subclass__(cls, **kwargs):\n        \
             super().__init_subclass__(**kwargs)\n        Plugin.registry.append(cls)\n",
        ),
        ("pkg/handlers.py", "from pkg.registry import register\n\n\n@register\ndef on_start():\n    pass\n"),
        ("pkg/subclassed.py", "from pkg.registry import Plugin\n\n\nclass Mine(Plugin):\n    pass\n"),
        (
            "pkg/version.py",
            "import importlib.resources\n\nVERSION = importlib.resources.files(\"pkg\").joinpath(\"VERSION\").read_text()\n",
        ),
        ("pkg/wrapper.py", "import pkg.plugin\n"),
        ("pkg/plugin.py", "VALUE = 1\n"),
    ];
    assert_eq!(
        uncertain_of("", "SMP319", &files),
        [
            uncertain(
                "pkg/main.py:1:13-1:25",
                "pkg.handlers",
                "`pkg.registry.register` (decorator at `pkg/handlers.py:4`; changes `pkg.registry._HANDLERS`)"
            ),
            uncertain(
                "pkg/main.py:2:13-2:27",
                "pkg.subclassed",
                "`pkg.registry.Plugin.__init_subclass__` (subclass-hook at `pkg/subclassed.py:4`; changes \
                 `pkg.registry.Plugin.registry`)"
            ),
        ]
    );
}

fn helper_target(target: &str) -> Vec<String> {
    let files = [
        ("pkg/__init__.py", "from pkg.helper import mutate_parameter\n"),
        LAZY_MAIN,
        ("pkg/helper.py", HELPER),
        ("pkg/target.py", target),
        ("pkg/compiled.pyi", COMPILED),
        ("pkg/empty.pyi", ""),
        ("pkg/dirty.py", "from pkg.helper import mutate_module\n\nmutate_module()\n"),
        ("pkg/clean.py", "VALUE = 1\n"),
        ("pkg/marked.py", "from pkg.helper import mark\n\n\n@mark\ndef marked():\n    pass\n"),
        (
            "pkg/partials.py",
            "from pkg.helper import measuring, removing\n\n\n\
def calls_measuring():\n    return measuring()\n\n\n\
def calls_removing():\n    return removing()\n",
        ),
        ("pkg/unknown.py", "from pkg.helper import Kept\n\nKept()\n"),
        ("pkg/compat.py", "from pkg.helper import Where\n"),
        ("pkg/cycle_a.py", "from pkg.cycle_b import loop\n"),
        ("pkg/cycle_b.py", "from pkg.cycle_a import loop\n"),
    ];
    uncertain_of("", "SMP319", &files)
}

#[test_case("from pkg.helper import mutate_parameter\n\nmutate_parameter()\n", "`pkg.helper.mutate_parameter` (call at `pkg/target.py:3`; calls a method of `pkg.helper.STATE`)" ; "parameter_mutation")]
#[test_case("from pkg.helper import mutate_module\n\nmutate_module()\n", "`pkg.helper.mutate_module` (call at `pkg/target.py:3`; changes `pkg.helper.STATE`)" ; "module_mutation")]
#[test_case("from pkg.helper import write_global\n\nwrite_global()\n", "`pkg.helper.write_global` (call at `pkg/target.py:3`; rebinds `pkg.helper.COUNT`)" ; "global_write")]
#[test_case("from pkg.helper import raises\n\nraises()\n", "`pkg.helper.raises` (call at `pkg/target.py:3`) unproven-function-call" ; "raise_outside_a_handler")]
#[test_case("from pkg.helper import recursive\n\nrecursive(2)\n", "`pkg.helper.recursive` (call at `pkg/target.py:3`) unproven-function-call" ; "recursion")]
#[test_case("from pkg.helper import unresolved\n\nunresolved()\n", "`pkg.helper.unresolved` (call at `pkg/target.py:3`)" ; "unresolved_call")]
#[test_case("from pkg import mutate_parameter\n\nmutate_parameter()\n", "`pkg.helper.mutate_parameter` (call at `pkg/target.py:3`; calls a method of `pkg.helper.STATE`)" ; "reexport")]
#[test_case("from pkg.helper import Counter\n\nCOUNTER = Counter()\nCOUNTER.bump()\n", "`pkg.helper.Counter.bump` (method at `pkg/target.py:4`; changes `pkg.helper.STATE`)" ; "method_call")]
#[test_case("from pkg.helper import Counter\n\nSIZE = Counter().size\n", "`pkg.helper.Counter.size` (method, read at `pkg/target.py:3`; changes `pkg.helper.STATE`)" ; "property_read")]
#[test_case("from pkg.helper import Counter\n\nLOUD = Counter().loud\n", "`pkg.helper.Counter.loud` (method, read at `pkg/target.py:3`; changes `pkg.helper.STATE`)" ; "property_reading_a_property")]
#[test_case("from pkg.helper import mutate_module\n\n\n@mutate_module\ndef wrapped():\n    pass\n", "`pkg.helper.mutate_module` (decorator at `pkg/target.py:4`; changes `pkg.helper.STATE`)" ; "decorator")]
#[test_case("import pkg.clean\nfrom pkg.helper import mark\n\nmark(pkg.clean)\n", "`pkg.helper.mark` (call at `pkg/target.py:4`; changes `pkg.clean`)" ; "marking_decorator_called_on_an_imported_object")]
#[test_case("import pkg.clean\nfrom pkg.helper import set_module\n\nset_module(\"x\")(pkg.clean)\n", "`pkg.helper.set_module` (call at `pkg/target.py:4`) unproven-function-call; `pkg.helper.set_module().__call__` (method at `pkg/target.py:4`) unknown-object" ; "marking_factory_called_on_an_imported_object")]
#[test_case("from pkg.helper import register\n\n\n@register\ndef wrapped():\n    pass\n", "`pkg.helper.register` (decorator at `pkg/target.py:4`; changes `pkg.helper.STATE`)" ; "marking_decorator_that_also_registers")]
#[test_case("from pkg.helper import mark\n\n\n@mark(1)\ndef wrapped():\n    pass\n", "`pkg.helper.mark` (decorator at `pkg/target.py:4`) unproven-decorator-call" ; "marking_decorator_called_as_a_factory")]
#[test_case("from pkg.helper import set_module\n\n\n@set_module\ndef wrapped():\n    pass\n", "`pkg.helper.set_module` (decorator at `pkg/target.py:4`) unproven-decorator-call" ; "marking_factory_applied_plain")]
#[test_case("from pkg.helper import mark_temp\n\n\n@mark_temp\ndef wrapped():\n    pass\n", "`pkg.helper.mark_temp` (decorator at `pkg/target.py:4`)" ; "marking_decorator_calling_unknown_code")]
#[test_case("from pkg.helper import mark_calling\n\n\n@mark_calling\ndef wrapped():\n    pass\n", "`pkg.helper.mark_calling` (decorator at `pkg/target.py:4`; changes `pkg.helper.STATE`)" ; "marking_decorator_calling_a_dirty_function")]
#[test_case("from pkg.helper import dispatched\n\n\n@dispatched(len)\ndef wrapped():\n    pass\n", "`pkg.helper.dispatch` (decorator at `pkg/target.py:4`; changes `pkg.helper.STATE`)" ; "partial_decorator_of_another_module")]
#[test_case("import functools\n\nfrom pkg.helper import dispatch\n\nlocal = functools.partial(dispatch, module=\"pkg\")\n\n\n@local(len)\ndef wrapped():\n    pass\n", "`pkg.helper.dispatch` (decorator at `pkg/target.py:8`; changes `pkg.helper.STATE`)" ; "partial_decorator_of_the_module_itself")]
#[test_case("from functools import partial\n\nfrom pkg.helper import mutate_module\n\nlocal = partial(mutate_module)\nlocal()\n", "`pkg.helper.mutate_module` (call at `pkg/target.py:6`; changes `pkg.helper.STATE`)" ; "partial_imported_by_name")]
#[test_case("from pkg.helper import mutating\n\nmutating()\n", "`pkg.helper.mutate_module` (call at `pkg/target.py:3`; changes `pkg.helper.STATE`)" ; "partial_called")]
#[test_case("from pkg.helper import calls_partial\n\ncalls_partial()\n", "`pkg.helper.calls_partial` (call at `pkg/target.py:3`; changes `pkg.helper.STATE`)" ; "body_calling_a_partial")]
#[test_case("from pkg.helper import reused\n\nreused()\n", "`pkg.helper.mutate_module` (call at `pkg/target.py:3`; changes `pkg.helper.STATE`)" ; "partial_of_a_partial")]
#[test_case("from pkg.helper import appending\n\nappending()\n", "`pkg.helper.appending` (call at `pkg/target.py:3`)" ; "partial_of_an_unknown_function")]
#[test_case("from pkg.partials import calls_removing\n\ncalls_removing()\n", "`pkg.partials.calls_removing` (call at `pkg/target.py:3`)" ; "body_calling_a_partial_of_an_outside_function")]
#[test_case("from pkg.helper import Hooked\n\n\nclass Mine(Hooked):\n    pass\n", "`pkg.helper.Hooked.__init_subclass__` (subclass-hook at `pkg/target.py:4`; changes `pkg.helper.STATE`)" ; "init_subclass")]
#[test_case("from pkg.helper import Hooked\n\n\nclass Base(Hooked):\n    pass\n\n\nclass Mine(Base):\n    pass\n", "`pkg.helper.Hooked.__init_subclass__` (subclass-hook, x2, first at `pkg/target.py:4`; changes `pkg.helper.STATE`)" ; "inherited_init_subclass")]
#[test_case("from pkg.helper import Meta\n\n\nclass Mine(metaclass=Meta):\n    pass\n", "`pkg.helper.Meta` (subclass-hook at `pkg/target.py:4`; changes `pkg.helper.STATE`)" ; "metaclass_keyword")]
#[test_case("from pkg.helper import Counter\n\n\nclass Holder:\n    counter = Counter()\n    counter.bump()\n", "`pkg.helper.Counter.bump` (method at `pkg/target.py:6`; changes `pkg.helper.STATE`)" ; "class_body_instance")]
#[test_case("from pkg.helper import Counter\n\nCOUNTER = Counter()\nCOUNTER.missing()\n", "`pkg.helper.Counter.missing` (method at `pkg/target.py:4`)" ; "method_nothing_defines")]
#[test_case("from pkg.helper import wrapped\n\nwrapped()\n", "`pkg.helper.wrapped` (call at `pkg/target.py:3`)" ; "unread_function")]
#[test_case("import pkg.helper\n\npkg.helper()\n", "`pkg.helper` (call at `pkg/target.py:3`)" ; "module_called")]
#[test_case("from pkg.helper import Kept\n\nMADE = Kept()\nMADE.go()\n", "`pkg.helper.Kept` (call at `pkg/target.py:3`); `pkg.helper.Kept.go` (method at `pkg/target.py:4`)" ; "project_made_value")]
#[test_case("from pkg.helper import builds\n\nbuilds()\n", "`pkg.helper.builds` (call at `pkg/target.py:3`) unproven-function-call" ; "body_calling_an_outside_call_result")]
#[test_case("from pkg.helper import current\n\ncurrent()\n", "`pkg.helper.current` (call at `pkg/target.py:3`)" ; "body_calling_a_reexported_outside_name")]
#[test_case("from pkg.compiled import run\n\nrun()\n", "`pkg.compiled.run` (call at `pkg/target.py:3`)" ; "stub_only_module")]
#[test_case("from pkg.compiled import Make\n\nMake()\n", "`pkg.compiled.Make` (call at `pkg/target.py:3`)" ; "compiled_function_with_a_class_name")]
#[test_case("from pkg.compiled import make\n\nmake()\n", "`pkg.compiled.make` (call at `pkg/target.py:3`)" ; "compiled_name_the_stub_does_not_define")]
#[test_case("from pkg import compiled\n\ncompiled.Engine.build()\n", "`pkg.compiled.Engine.build` (call at `pkg/target.py:3`)" ; "compiled_class_attribute_called")]
#[test_case("from pkg.compiled import Engine\n\n\n@Engine\ndef wrapped():\n    pass\n", "`pkg.compiled.Engine` (decorator at `pkg/target.py:4`)" ; "compiled_class_as_a_decorator")]
#[test_case("from pkg.compiled import Engine\n\nENGINE = Engine()\nENGINE.start()\n", "`pkg.compiled.Engine.start` (method at `pkg/target.py:4`)" ; "compiled_instance_method")]
#[test_case("from pkg.compiled import Engine\n\nSIZE = Engine().size\n", "`pkg.compiled.Engine.size` (method, read at `pkg/target.py:3`) attribute-read" ; "compiled_instance_read")]
#[test_case("from pkg.helper import imports_dirty\n\nimports_dirty()\n", "`pkg.helper.imports_dirty` (call at `pkg/target.py:3`; imports `pkg.dirty`, whose load changes `pkg.helper.STATE`)" ; "body_importing_a_dirty_module")]
#[test_case("from pkg.helper import Noisy\n\nNOISY = Noisy()\n", "`pkg.helper.Noisy` (call at `pkg/target.py:3`; changes `pkg.helper.STATE`)" ; "dataclass_default_factory")]
#[test_case("from pkg.helper import Posted\n\nPOSTED = Posted()\n", "`pkg.helper.Posted` (call at `pkg/target.py:3`; changes `pkg.helper.STATE`)" ; "dataclass_post_init")]
#[test_case("from pkg.helper import Built\n\nBUILT = Built()\n", "`pkg.helper.Built` (call at `pkg/target.py:3`; changes `pkg.helper.STATE`)" ; "attrs_factory")]
#[test_case("from pkg.helper import Picked\n\nPICKED = Picked()\n", "`pkg.helper.Picked` (call at `pkg/target.py:3`) unproven-function-call" ; "dataclass_unnamed_factory")]
#[test_case("from pkg.helper import imports_unknown\n\nimports_unknown()\n", "`pkg.helper.imports_unknown` (call at `pkg/target.py:3`)" ; "body_importing_a_module_with_an_unknown_call")]
#[test_case("from pkg.cycle_a import loop\n\nloop()\n", "`pkg.cycle_a.loop` (call at `pkg/target.py:3`)" ; "reexport_cycle")]
#[test_case("from pkg.helper import Counter\n\nCOUNTER = Counter()\nCOUNTER.size()\n", "`pkg.helper.Counter.size` (method, read at `pkg/target.py:4`; changes `pkg.helper.STATE`)" ; "property_called")]
#[test_case("from pkg.helper import Counter\n\nCounter().size()\n", "`pkg.helper.Counter.size` (method, read at `pkg/target.py:3`; changes `pkg.helper.STATE`)" ; "property_called_on_an_instance_built_in_place")]
#[test_case(
    "from pkg.helper import Counter\n\nCOUNTER = Counter()\n\n\n@COUNTER.size\ndef wrapped():\n    pass\n",
    "`pkg.helper.Counter.size` (method, read at `pkg/target.py:6`; changes `pkg.helper.STATE`)"
    ; "property_used_as_a_decorator"
)]
#[test_case(
    "from pkg.helper import Counter\n\n\nclass Mine(Counter):\n    @Counter.bump.setter\n    def size(self, value):\n        pass\n",
    "`pkg.helper.Counter.bump.setter` (decorator at `pkg/target.py:5`)"
    ; "setter_of_a_method_read_through_its_class"
)]
#[test_case(
    "from pkg.helper import Counter\n\n\nclass Mine(Counter):\n    @Counter.size.fget\n    def size(self, value):\n        pass\n",
    "`pkg.helper.Counter.size.fget` (decorator at `pkg/target.py:5`)"
    ; "getter_function_of_a_property_read_through_its_class"
)]
fn uncertain_lazy_import_reports(target: &str, effects: &str) {
    assert_eq!(helper_target(target), [uncertain_target(effects)]);
}

#[test]
fn uncertain_lazy_import_reports_a_metaclass_a_base_brings() {
    let target = "from pkg.helper import Metered\n\n\nclass Mine(Metered):\n    pass\n";
    let effects = "`pkg.helper.Meta` (subclass-hook at `pkg/target.py:4`; changes `pkg.helper.STATE`)";
    assert_eq!(helper_target(target), [uncertain_target(effects)]);
}

// `_vendor` holds vendored packages, two in the `jaraco` namespace, as setuptools does; `functools` as `jaraco.text`
// imports it is the standard library's, though `jaraco/functools` sits beside `jaraco/text`.
#[test]
fn uncertain_lazy_import_resolves_a_vendored_namespace_from_its_vendor_root() {
    let files = [
        ("pkg/__init__.py", ""),
        ("pkg/app.py", "lazy import jaraco.text\n"),
        ("pkg/_vendor/packaging/__init__.py", ""),
        (
            "pkg/_vendor/jaraco/functools/__init__.py",
            "import sys\n\n\ndef method_cache(func):\n    sys.path.append(\"x\")\n    return func\n",
        ),
        (
            "pkg/_vendor/jaraco/text/__init__.py",
            "lazy import functools\nlazy from jaraco.functools import method_cache\n\n\nclass F:\n    @method_cache\n    \
             def casefold(self):\n        return 1\n\n\n@functools.singledispatch\ndef g(x):\n    return x\n",
        ),
    ];
    assert_eq!(
        uncertain_of("", "SMP319", &files),
        [uncertain(
            "pkg/app.py:1:13-1:24",
            "jaraco.text",
            "`jaraco.functools.method_cache` (decorator at `pkg/_vendor/jaraco/text/__init__.py:6`; calls `sys.path.append`)"
        )]
    );
}

// `tests` holds a module beside its `helpers` package, so `helpers` keeps its name there, though the project root above
// it holds `pkg` too.
#[test]
fn uncertain_lazy_import_names_a_package_beside_test_modules() {
    let files = [
        ("pkg/__init__.py", ""),
        ("tests/helpers/__init__.py", "from helpers.tools import mark\n\n\n@mark\ndef wrapped():\n    pass\n"),
        ("tests/helpers/tools.py", "import sys\n\n\ndef mark(func):\n    sys.path.append(\"x\")\n    return func\n"),
        ("tests/test_app.py", "lazy import helpers\n"),
    ];
    assert_eq!(
        uncertain_of("", "SMP319", &files),
        [uncertain(
            "tests/test_app.py:1:13-1:20",
            "helpers",
            "`helpers.tools.mark` (decorator at `tests/helpers/__init__.py:4`; calls `sys.path.append`)"
        )]
    );
}

#[test_case("from pkg.helper import caught\n\ncaught()\n" ; "raise_inside_a_matching_handler")]
#[test_case("from pkg.helper import pure\n\npure(\"x\")\n" ; "harmless_stdlib_call")]
#[test_case("from pkg.helper import forwards\n\nforwards(\"x\")\n" ; "harmless_project_call")]
#[test_case("from pkg.helper import Counter\n\nCOUNTER = Counter()\nCOUNTER.peek()\n" ; "harmless_method")]
#[test_case("from pkg.helper import Counter\n\nQUIET = Counter().quiet\n" ; "harmless_property")]
#[test_case("from pkg.helper import Counter\n\nCOUNTER = Counter()\nCOUNT = COUNTER.count\n" ; "plain_attribute")]
#[test_case("from pkg.helper import keep\n\n\n@keep\ndef wrapped():\n    pass\n" ; "harmless_decorator")]
#[test_case("from pkg.helper import mark\n\n\n@mark\ndef wrapped():\n    pass\n" ; "marking_decorator")]
#[test_case("from pkg.helper import mark_cast_other\n\n\n@mark_cast_other\ndef wrapped():\n    pass\n" ; "marking_decorator_casting_another_object")]
#[test_case("from pkg.helper import mark_cast_keyword\n\n\n@mark_cast_keyword\ndef wrapped():\n    pass\n" ; "marking_decorator_casting_by_keyword")]
#[test_case("from pkg.compiled import Engine\n\nENGINE = Engine()\n" ; "compiled_class")]
#[test_case("from pkg.helper import kept\n\nkept()\n" ; "partial_of_a_harmless_function")]
#[test_case("from pkg.helper import calls_kept\n\ncalls_kept()\n" ; "body_calling_a_harmless_partial")]
#[test_case("import functools\n\nlocal = functools.partial(len, \"x\")\nlocal()\n" ; "partial_of_an_outside_function")]
#[test_case("from pkg.helper import kept\n\nkept.func(\"x\")\n" ; "partial_attribute")]
#[test_case("from pkg.partials import calls_measuring\n\ncalls_measuring()\n" ; "body_calling_a_partial_of_a_harmless_outside_function")]
#[test_case("from functools import partial\n\nfrom pkg.helper import mutate_module\n\nlocal = partial(mutate_module)\nlocal = len\nlocal()\n" ; "partial_rebound")]
#[test_case("from pkg.compiled import HMAC\n\nDIGEST = HMAC()\n" ; "compiled_class_named_in_capitals")]
#[test_case("from pkg.compiled import Widget\n\nWIDGET = Widget()\n" ; "compiled_capwords_name_the_stub_does_not_define")]
#[test_case("from pkg.helper import mark_positional\n\n\n@mark_positional\ndef wrapped():\n    pass\n" ; "marking_decorator_with_a_positional_only_parameter")]
#[test_case("from pkg.helper import imports_marked\n\nimports_marked()\n" ; "body_importing_a_module_with_a_marking_decorator")]
#[test_case("from pkg.helper import set_module\n\n\n@set_module(\"pkg\")\nclass Wrapped:\n    pass\n" ; "marking_decorator_factory")]
#[test_case("from pkg.helper import set_module_cast\n\n\n@set_module_cast(\"pkg\")\ndef wrapped():\n    pass\n" ; "marking_decorator_factory_returning_a_cast")]
#[test_case("from pkg.helper import Counter\n\n\nclass Mine(Counter):\n    pass\n" ; "base_without_hooks")]
#[test_case("STATE = []\n\n\ndef grow():\n    STATE.append(1)\n\n\ngrow()\n" ; "same_module_call")]
#[test_case("import os\n\nos.getcwd()\n" ; "outside_the_run")]
#[test_case("from pkg.helper import mutate_module\n\nif __name__ == \"__main__\":\n    mutate_module()\n" ; "main_guard")]
#[test_case("from pkg.helper import bare\n\nbare()\n" ; "raise_inside_a_bare_handler")]
#[test_case("from pkg.helper import Abstract\n\n\nclass Mine(Abstract):\n    pass\n" ; "standard_library_metaclass")]
#[test_case("from pkg.helper import Counter\n\n\nclass Mine((Counter,)[0]):\n    pass\n" ; "computed_base")]
#[test_case("import pkg.target as me\n\n\nclass Local:\n    pass\n\n\nOBJ = me.Local()\nOBJ.missing()\n" ; "own_class_through_itself")]
#[test_case("from pkg.helper import Factory\n\nMADE = Factory()\nMADE.go()\n" ; "outside_call_result_method")]
#[test_case("from pkg.helper import Factory\n\n\n@Factory\ndef wrapped():\n    pass\n" ; "outside_call_result_decorator")]
#[test_case("from pkg.helper import final\n\n\n@final\nclass Mine:\n    pass\n" ; "reexported_outside_decorator")]
#[test_case("from pkg.helper import Where\n\nHERE = Where(\"x\")\n" ; "reexported_outside_call")]
#[test_case("from pkg.helper import located\n\nlocated()\n" ; "body_calling_a_reexported_harmless_name")]
#[test_case("from pkg.helper import imports_clean\n\nimports_clean()\n" ; "body_importing_a_clean_module")]
#[test_case("from pkg.helper import imports_outside\n\nimports_outside()\n" ; "body_importing_an_outside_module")]
#[test_case("from pkg.helper import Plain\n\nPLAIN = Plain()\n" ; "dataclass_with_harmless_fields")]
#[test_case("from pkg.helper import Fresh\n\nFRESH = Fresh()\n" ; "dataclass_with_a_fresh_lambda")]
#[test_case("from pkg.helper import relative_outside\n\nrelative_outside()\n" ; "body_with_a_relative_import_outside_the_package")]
#[test_case("from pkg.compat import Where\n\nHERE = Where(\"x\")\n" ; "outside_name_reexported_twice")]
#[test_case("from pkg.compat import Where\n\nHERE = Where.cwd()\n" ; "outside_member_reexported")]
#[test_case("import pkg.target as me\nfrom pkg.helper import keep\n\nLocal = keep(1)\nOBJ = me.Local()\nOBJ.missing()\n" ; "own_value_through_itself")]
#[test_case("from pkg.helper import Counter\n\n\nclass Mine(Counter):\n    @Counter.size.setter\n    def size(self, value):\n        pass\n" ; "setter_of_a_property_read_through_its_class")]
#[test_case("from pkg import helper\n\n\nclass Mine(helper.Counter):\n    @helper.Counter.size.deleter\n    def size(self):\n        pass\n" ; "deleter_of_a_property_read_through_a_module")]
#[test_case("from pkg.helper import mutate_parameter\n\nmutate_parameter([])\n" ; "parameter_mutation_of_a_new_list")]
fn uncertain_lazy_import_leaves(target: &str) {
    assert_eq!(helper_target(target), Vec::<String>::new());
}

#[test_case(
    &[("pkg/a.py", "from pkg.b import g\n\nf = g()\n"), ("pkg/b.py", "from pkg.a import f\n\ng = f()\n")],
    "from pkg.a import f\n\nf()\n",
    "`pkg.a.f` (call, x2, first at `pkg/target.py:3`); `pkg.b.g` (call at `pkg/a.py:3`)"
    ; "values_made_from_each_other"
)]
#[test_case(
    &[
        ("pkg/conf.py", "Base = type(\"Base\", (), {})\n"),
        ("pkg/other.py", "from pkg.conf import Base\n\n\nclass Identifier(Base):\n    pass\n"),
    ],
    BUILD_IDENTIFIER,
    "`pkg.other.Identifier` (call at `pkg/target.py:3`)"
    ; "class_on_a_base_a_variable_holds"
)]
#[test_case(&[("pkg/reg.py", "CACHE = []\n\n\ndef install():\n    def reset():\n        CACHE = []\n        return CACHE\n\n    CACHE.append(1)\n")], INSTALL, "`pkg.reg.install` (call at `pkg/target.py:3`; changes `pkg.reg.CACHE`)" ; "nested_function_binding_the_same_name")]
#[test_case(&[("pkg/reg.py", "HANDLERS = []\n\n\ndef helper():\n    HANDLERS.append(1)\n\n\ndef install():\n    class Local:\n        def helper(self):\n            pass\n\n    helper()\n")], INSTALL, "`pkg.reg.install` (call at `pkg/target.py:3`; changes `pkg.reg.HANDLERS`)" ; "nested_class_method_named_as_a_module_function")]
#[test_case(&[("pkg/reg.py", "HANDLERS = []\n\n\ndef register(fn):\n    HANDLERS.append(fn)\n    return fn\n\n\ndef install():\n    @register\n    def handler():\n        pass\n")], INSTALL, "`pkg.reg.install` (call at `pkg/target.py:3`; changes `pkg.reg.HANDLERS`)" ; "nested_function_decorator")]
#[test_case(&[("pkg/reg.py", "HANDLERS = []\n\n\ndef register(cls):\n    HANDLERS.append(cls)\n    return cls\n\n\ndef install():\n    @register\n    class Local:\n        pass\n")], INSTALL, "`pkg.reg.install` (call at `pkg/target.py:3`; changes `pkg.reg.HANDLERS`)" ; "nested_class_decorator")]
#[test_case(&[("pkg/reg.py", "REGISTRY = []\n\n\nclass Meta(type):\n    def __init__(cls, name, bases, namespace):\n        REGISTRY.append(cls)\n\n\ndef install():\n    class Local(metaclass=Meta):\n        pass\n")], INSTALL, INSTALLED ; "nested_class_metaclass")]
#[test_case(&[("pkg/reg.py", "import json\n\n\ndef install():\n    def load():\n        import pkg.side\n\n    return load\n"), SIDE], INSTALL, "`pkg.reg.install` (call at `pkg/target.py:3`; imports `pkg.side`, whose load changes `os.environ`)" ; "nested_function_import")]
#[test_case(&[("pkg/reg.py", "STATE = 0\n\n\ndef install():\n    def bump():\n        global STATE\n        STATE = 1\n\n    return bump\n")], INSTALL_RUN, "`pkg.reg.install.<locals>.bump` (method at `pkg/target.py:3`; rebinds `pkg.reg.STATE`)" ; "nested_function_global")]
#[test_case(&[("pkg/reg.py", "STATE = 0\n\n\ndef install():\n    global STATE\n    (STATE := 1)\n")], INSTALL, "`pkg.reg.install` (call at `pkg/target.py:3`; rebinds `pkg.reg.STATE`)" ; "global_bound_by_walrus")]
#[test_case(&[("pkg/reg.py", "def handler():\n    return 0\n\n\ndef install():\n    global handler\n\n    def handler():\n        return 1\n")], INSTALL, "`pkg.reg.install` (call at `pkg/target.py:3`; rebinds `pkg.reg.handler`)" ; "global_bound_by_def")]
#[test_case(&[("pkg/reg.py", "class Handler:\n    pass\n\n\ndef install():\n    global Handler\n\n    class Handler:\n        pass\n")], INSTALL, "`pkg.reg.install` (call at `pkg/target.py:3`; rebinds `pkg.reg.Handler`)" ; "global_bound_by_class")]
#[test_case(&[("pkg/reg.py", "json = None\n\n\ndef install():\n    global json\n    import json\n")], INSTALL, "`pkg.reg.install` (call at `pkg/target.py:3`; rebinds `pkg.reg.json`)" ; "global_bound_by_import")]
#[test_case(&[("pkg/reg.py", "dumps = None\n\n\ndef install():\n    global dumps\n    from json import dumps\n")], INSTALL, "`pkg.reg.install` (call at `pkg/target.py:3`; rebinds `pkg.reg.dumps`)" ; "global_bound_by_import_from")]
#[test_case(&[("pkg/reg.py", "ERROR = None\n\n\ndef install():\n    global ERROR\n    try:\n        pass\n    except ValueError as ERROR:\n        pass\n")], INSTALL, "`pkg.reg.install` (call at `pkg/target.py:3`; rebinds `pkg.reg.ERROR`)" ; "global_bound_by_except")]
#[test_case(&[("pkg/reg.py", "ITEM = None\n\n\ndef install():\n    global ITEM\n    for ITEM in ():\n        pass\n")], INSTALL, "`pkg.reg.install` (call at `pkg/target.py:3`; rebinds `pkg.reg.ITEM`)" ; "global_bound_by_for")]
#[test_case(&[("pkg/reg.py", "VALUE = None\n\n\ndef install(value):\n    global VALUE\n    match value:\n        case [*VALUE]:\n            pass\n")], INSTALL, "`pkg.reg.install` (call at `pkg/target.py:3`; rebinds `pkg.reg.VALUE`)" ; "global_bound_by_match_star")]
#[test_case(&[("pkg/reg.py", "VALUE = None\n\n\ndef install(value):\n    global VALUE\n    match value:\n        case int() as VALUE:\n            pass\n")], INSTALL, "`pkg.reg.install` (call at `pkg/target.py:3`; rebinds `pkg.reg.VALUE`)" ; "global_bound_by_match_capture")]
#[test_case(&[("pkg/reg.py", "VALUE = None\n\n\ndef install(value):\n    global VALUE\n    match value:\n        case {**VALUE}:\n            pass\n")], INSTALL, "`pkg.reg.install` (call at `pkg/target.py:3`; rebinds `pkg.reg.VALUE`)" ; "global_bound_by_match_rest")]
#[test_case(&[("pkg/reg.py", "Alias = None\n\n\ndef install():\n    global Alias\n    type Alias = int\n")], INSTALL, "`pkg.reg.install` (call at `pkg/target.py:3`; rebinds `pkg.reg.Alias`)" ; "global_bound_by_type_alias")]
#[test_case(&[("pkg/reg.py", "VALUE = None\n\n\ndef install():\n    global VALUE\n    del VALUE\n")], INSTALL, "`pkg.reg.install` (call at `pkg/target.py:3`; rebinds `pkg.reg.VALUE`)" ; "global_deleted")]
#[test_case(&[("pkg/reg.py", "class Config:\n    pass\n\n\nCONFIG = Config()\n\n\ndef install():\n    holder = [CONFIG]\n    holder[0].debug = True\n")], INSTALL, INSTALLED ; "object_reached_through_a_fresh_one")]
#[test_case(&[("pkg/reg.py", "def install(items):\n    found = sorted(items, key=len)\n    found.append(1)\n")], "from pkg.reg import install\n\ninstall([])\n", INSTALLED ; "sorted_is_not_fresh")]
#[test_case(&[PROPERTY], "from pkg.thing import Thing\n\nthing = Thing()\nthing.value\n", "`pkg.thing.Thing.value` (method, read at `pkg/target.py:4`; changes `pkg.thing.STATE`)" ; "property_read")]
#[test_case(&[("pkg/thing.py", "STATE = []\n\n\nclass Thing:\n    @property\n    def value(self):\n        STATE.append(1)\n        return 1\n\n    @value.setter\n    def value(self, new):\n        pass\n")], "from pkg.thing import Thing\n\nthing = Thing()\nthing.value\n", "`pkg.thing.Thing.value` (method, read at `pkg/target.py:4`; changes `pkg.thing.STATE`)" ; "property_with_a_setter")]
#[test_case(&[("pkg/reg.py", "import sys\n\nSTATE = []\n\nif sys.platform == \"win32\":\n\n    def install():\n        STATE.append(1)\n\nelse:\n\n    def install():\n        pass\n")], INSTALL, "`pkg.reg.install` (call at `pkg/target.py:3`; changes `pkg.reg.STATE`)" ; "function_defined_per_platform")]
#[test_case(&[("pkg/reg.py", "STATE = []\n\n\nclass Base:\n    def __init__(self):\n        self.setup()\n\n    def setup(self):\n        pass\n\n\nclass Sub(Base):\n    def setup(self):\n        STATE.append(1)\n")], "from pkg.reg import Sub\n\nSUB = Sub()\n", "`pkg.reg.Sub` (call at `pkg/target.py:3`; changes `pkg.reg.STATE`)" ; "method_overridden_in_a_subclass")]
#[test_case(&[("pkg/reg.py", "STATE = []\n\n\nclass Base:\n    def __init__(self):\n        self.size\n\n    @property\n    def size(self):\n        return 1\n\n\nclass Sub(Base):\n    @property\n    def size(self):\n        STATE.append(1)\n        return 1\n")], "from pkg.reg import Sub\n\nSUB = Sub()\n", "`pkg.reg.Sub` (call at `pkg/target.py:3`; changes `pkg.reg.STATE`)" ; "property_overridden_in_a_subclass")]
#[test_case(&[("pkg/reg.py", "def install():\n    import pkg.side\n"), SIDE], INSTALL, "`pkg.reg.install` (call at `pkg/target.py:3`; imports `pkg.side`, whose load changes `os.environ`)" ; "imported_module_calling_its_own_function")]
#[test_case(&[("pkg/reg.py", "def install():\n    try:\n        raise SystemExit\n    except Exception:\n        pass\n")], INSTALL, INSTALLED ; "system_exit_past_except_exception")]
#[test_case(&[("pkg/reg.py", "REGISTRY = []\n\n\ndef make_base():\n    class Base:\n        def __init_subclass__(cls):\n            REGISTRY.append(cls)\n\n    return Base\n\n\nBase = make_base()\n")], "from pkg.reg import Base\n\n\nclass Mine(Base):\n    pass\n", "`pkg.reg.Base` (subclass-hook at `pkg/target.py:4`)" ; "base_a_factory_made")]
#[test_case(&[("pkg/reg.py", "def install():\n    with open(\"x\"):\n        pass\n")], INSTALL, "`pkg.reg.install` (call at `pkg/target.py:3`; calls `builtins.open`)" ; "with_statement")]
#[test_case(
    &[("pkg/reg.py", "REGISTRY = []\n\n\ndef listen(target, identifier, fn):\n    REGISTRY.append((target, identifier, fn))\n\n\n\
       def listens_for(target, identifier):\n    def decorate(fn):\n        listen(target, identifier, fn)\n        return fn\n\n    \
       return decorate\n")],
    "from pkg.reg import listens_for\n\n\n@listens_for(\"a\", \"b\")\ndef handler():\n    pass\n",
    "`pkg.reg.listens_for` (decorator at `pkg/target.py:4`; changes `pkg.reg.REGISTRY`)"
    ; "decorator_passing_what_it_decorates_to_a_registering_callee"
)]
#[test_case(
    &[("pkg/keys.py", KEY), ("pkg/reg.py", "from pkg.keys import Key\n\n\n\
       def _key(target, fn):\n    return Key()\n\n\ndef listen(target, fn, *args):\n    _key(target, fn).listen(*args)\n\n\n\
       def listens_for(target, *args):\n    def decorate(fn):\n        listen(target, fn, *args)\n        return fn\n\n    \
       return decorate\n")],
    "from pkg.reg import listens_for\n\n\n@listens_for(\"a\")\ndef handler():\n    pass\n",
    "`pkg.reg.listens_for` (decorator at `pkg/target.py:4`; changes `pkg.keys.REGISTRY`)"
    ; "decorator_registering_through_a_method_of_what_a_function_returns"
)]
#[test_case(&[("pkg/reg.py", &format!("{KEY}def make():\n    return Key()\n\n\ndef install():\n    make().listen()\n"))], INSTALL, "`pkg.reg.install` (call at `pkg/target.py:3`; changes `pkg.reg.REGISTRY`)" ; "method_of_a_built_class_of_the_module")]
#[test_case(&[("pkg/reg.py", &format!("{KEY}class Other:\n    def listen(self):\n        pass\n\n\ndef make(flag):\n    if flag:\n        return Key()\n    return Other()\n\n\ndef install():\n    make(1).listen()\n"))], INSTALL, INSTALLED ; "method_of_one_of_two_built_classes")]
#[test_case(&[("pkg/reg.py", &format!("{KEY}KEY = Key()\n\n\ndef make():\n    return KEY\n\n\ndef install():\n    make().listen()\n"))], INSTALL, INSTALLED ; "method_of_a_returned_variable")]
#[test_case(&[("pkg/reg.py", &format!("{KEY}def build():\n    return Key()\n\n\ndef make():\n    return build()\n\n\ndef install():\n    make().listen()\n"))], INSTALL, INSTALLED ; "method_of_what_a_returned_call_gives")]
#[test_case(&[("pkg/keys.py", &format!("{KEY}def make():\n    return Key()\n")), ("pkg/reg.py", "from pkg.keys import make\n\n\ndef install():\n    make().listen()\n")], INSTALL, INSTALLED ; "method_of_what_an_imported_function_returns")]
#[test_case(&[("pkg/reg.py", &format!("import functools\n\n{KEY}@functools.cache\ndef make():\n    return Key()\n\n\ndef install():\n    make().listen()\n"))], INSTALL, INSTALLED ; "method_of_what_a_decorated_function_returns")]
#[test_case(&[("pkg/reg.py", &format!("{KEY}def make():\n    return Key()\n\n\ndef install(make=make):\n    make().listen()\n"))], INSTALL, INSTALLED ; "method_of_what_a_parameter_returns")]
#[test_case(&[("pkg/reg.py", &format!("{KEY}def make():\n    return Key()\n\n\ndef install():\n    make().append(1)\n"))], INSTALL, INSTALLED ; "changing_method_of_what_a_function_returns")]
#[test_case(&[("pkg/reg.py", &format!("{KEY}def make():\n    raise ValueError\n\n\ndef install():\n    make().listen()\n"))], INSTALL, INSTALLED ; "method_of_what_a_function_without_return_gives")]
#[test_case(&[("pkg/reg.py", "HOLDER = {}\nMADE = HOLDER[\"k\"]\n\n\ndef install():\n    MADE.listen()\n")], INSTALL, INSTALLED ; "method_of_an_element_bound_once")]
#[test_case(
    &[("pkg/reg.py", "LOG = []\n\n\nclass Box:\n    def __eq__(self, other):\n        LOG.append(1)\n        return True\n\n\nBOX = Box()\n")],
    "from pkg.reg import BOX\n\n\ndef same(value):\n    return value == 1\n\n\nX = same(BOX)\n",
    "`pkg.target.same` (call at `pkg/target.py:8`) unproven-function-call"
    ; "own_function_given_another_modules_object"
)]
#[test_case(
    &[("pkg/reg.py", "LOG = []\n\n\nclass Box:\n    def __eq__(self, other):\n        LOG.append(1)\n        return True\n\n\nBOX = Box()\n")],
    "from pkg.reg import BOX\n\n\ndef same(value):\n    return value == 1\n\n\ndef check():\n    return same(BOX)\n\n\nX = check()\n",
    "`pkg.target.same` (call at `pkg/target.py:12`) unproven-function-call"
    ; "own_function_handing_another_modules_object_on"
)]
#[test_case(&[("pkg/reg.py", "MADE = object()\n\n\ndef install():\n    MADE.listen()\n")], INSTALL, INSTALLED ; "method_of_what_a_builtin_made")]
#[test_case(&[("pkg/reg.py", "def install(callback=print):\n    callback()\n")], INSTALL, INSTALLED ; "parameter_called")]
#[test_case(&[("pkg/reg.py", "def config():\n    return 1\n\n\ndef install():\n    config().debug = True\n")], INSTALL, INSTALLED ; "store_on_a_returned_object")]
#[test_case(&[("pkg/reg.py", "def install():\n    class Local(object):\n        pass\n")], INSTALL, INSTALLED ; "nested_class_with_a_base")]
#[test_case(&[("pkg/reg.py", "def install():\n    count = 0\n\n    def bump():\n        nonlocal count\n        count = 1\n\n    return bump\n")], INSTALL_RUN, "`pkg.reg.install.<locals>.bump` (method at `pkg/target.py:3`; rebinds `count`)" ; "nonlocal_write")]
#[test_case(&[("pkg/reg.py", "COUNT = 0\n\n\ndef install():\n    global COUNT\n    COUNT += 1\n")], INSTALL, "`pkg.reg.install` (call at `pkg/target.py:3`; rebinds `pkg.reg.COUNT`)" ; "global_augmented")]
#[test_case(&[("pkg/reg.py", "def install(value=0):\n    assert value\n")], INSTALL, INSTALLED ; "assert_outside_a_handler")]
#[test_case(&[("pkg/reg.py", "STATE = []\n\n\ndef factory():\n    STATE.append(1)\n    return len\n\n\ndef install():\n    @factory()\n    def handler():\n        pass\n")], INSTALL, "`pkg.reg.install` (call at `pkg/target.py:3`; changes `pkg.reg.STATE`)" ; "nested_function_decorator_factory")]
#[test_case(&[("pkg/reg.py", "def make():\n    return len\n\n\nHANDLER = make()\n\n\ndef install():\n    HANDLER()\n")], INSTALL, INSTALLED ; "made_value_called")]
#[test_case(&[("pkg/reg.py", "def install():\n    with open(\"x\") as handle:\n        return handle\n")], INSTALL, "`pkg.reg.install` (call at `pkg/target.py:3`; calls `builtins.open`)" ; "with_statement_binding_a_name")]
#[test_case(&[("pkg/reg.py", "def install(handlers=()):\n    return handlers[0]()\n")], INSTALL, INSTALLED ; "call_of_a_subscript")]
#[test_case(&[("pkg/reg.py", "def install(errors=()):\n    raise errors[0]\n")], INSTALL, INSTALLED ; "raise_of_a_subscript")]
#[test_case(&[("pkg/reg.py", "def mark(function):\n    function.marked = True\n    if function:\n        return\n    return function\n")], "from pkg.reg import mark\n\n\n@mark\ndef wrapped():\n    pass\n", "`pkg.reg.mark` (decorator at `pkg/target.py:4`) unproven-decorator-call" ; "marking_decorator_returning_nothing")]
#[test_case(&[("pkg/reg.py", "STATE = []\n\n\nclass Meta(type):\n    def __call__(cls):\n        STATE.append(cls)\n\n\nclass Metered(metaclass=Meta):\n    pass\n")], "from pkg.reg import Metered\n\nMETERED = Metered()\n", "`pkg.reg.Metered` (call at `pkg/target.py:3`) unproven-function-call" ; "class_with_a_metaclass_called")]
#[test_case(&[("pkg/reg.py", "STATE = []\n\n\nclass Meta(type):\n    def __call__(cls):\n        STATE.append(cls)\n")], "from pkg.reg import Meta\n\n\nclass Metered(metaclass=Meta):\n    pass\n\n\nMETERED = Metered()\n", "`pkg.reg.Meta.__call__` (call at `pkg/target.py:8`; changes `pkg.reg.STATE`)" ; "own_class_with_a_metaclass_called")]
#[test_case(&[("pkg/ctx.py", CTX.1), ("pkg/reg.py", "from pkg.ctx import Ctx\n\n\ndef install():\n    with Ctx():\n        pass\n")], INSTALL, "`pkg.reg.install` (call at `pkg/target.py:3`; changes `pkg.ctx.STATE`)" ; "with_over_a_class_whose_enter_changes_state")]
#[test_case(&[("pkg/reg.py", "class Plain:\n    pass\n\n\ndef install():\n    with Plain():\n        pass\n")], INSTALL, INSTALL_UNKNOWN ; "with_over_a_class_without_enter")]
#[test_case(&[("pkg/reg.py", "import threading\n\nLOCK = threading.Lock()\n\n\ndef install():\n    with LOCK:\n        pass\n")], INSTALL, INSTALLED ; "with_over_a_module_lock")]
#[test_case(&[("pkg/reg.py", "import threading\n\n\ndef install():\n    with threading.Lock():\n        pass\n")], INSTALL, INSTALL_UNKNOWN ; "with_over_a_fresh_lock")]
#[test_case(&[("pkg/reg.py", "import contextlib\n\n\nasync def install():\n    async with contextlib.suppress(ValueError):\n        pass\n")], INSTALL, INSTALLED ; "async_with")]
#[test_case(&[("pkg/reg.py", "import contextlib\n\n\nclass Holder:\n    def manager(self):\n        return contextlib.suppress(ValueError)\n\n    def install(self):\n        with self.manager():\n            pass\n\n\ndef install():\n    Holder().install()\n")], INSTALL, INSTALLED ; "with_over_what_a_method_returns")]
#[test_case(&[CTX], "from pkg.reg import Ctx\n\nwith Ctx():\n    pass\n", "`pkg.reg.Ctx.__enter__` (method at `pkg/target.py:3`; changes `pkg.reg.STATE`)" ; "with_on_a_class_built")]
#[test_case(&[CTX], "from pkg.reg import Ctx\n\nCTX = Ctx()\nwith CTX as ctx:\n    pass\n", "`pkg.reg.Ctx.__enter__` (method at `pkg/target.py:4`; changes `pkg.reg.STATE`)" ; "with_on_a_module_instance")]
#[test_case(&[REGISTRY], "from pkg.reg import Registry\n\nfor item in Registry():\n    pass\n", "`pkg.reg.Registry.__iter__` (method at `pkg/target.py:3`; changes `pkg.reg.STATE`)" ; "for_over_an_instance")]
#[test_case(&[REGISTRY], "from pkg.reg import Registry\n\nITEMS = [item for item in Registry()]\n", "`pkg.reg.Registry.__iter__` (method at `pkg/target.py:3`; changes `pkg.reg.STATE`)" ; "comprehension_over_an_instance")]
#[test_case(&[REGISTRY], "from pkg.reg import Registry\n\nx = Registry()[\"k\"]\n", "`pkg.reg.Registry.__getitem__` (method at `pkg/target.py:3`; changes `pkg.reg.STATE`)" ; "item_read")]
#[test_case(&[REGISTRY], "from pkg.reg import Registry\n\nREGISTRY = Registry()\nREGISTRY[\"k\"] = 1\n", "`pkg.reg.Registry.__setitem__` (method at `pkg/target.py:4`; changes `pkg.reg.STATE`)" ; "item_set")]
#[test_case(&[REGISTRY], "from pkg.reg import Registry\n\nREGISTRY = Registry()\ndel REGISTRY[\"k\"]\n", "`pkg.reg.Registry.__delitem__` (method at `pkg/target.py:4`; changes `pkg.reg.STATE`)" ; "item_deleted")]
#[test_case(&[REGISTRY], "from pkg.reg import Registry\n\nREGISTRY = Registry()\nREGISTRY()\n", "`pkg.reg.Registry.__call__` (method at `pkg/target.py:4`; changes `pkg.reg.STATE`)" ; "instance_called")]
#[test_case(&[("pkg/compiled.pyi", COMPILED)], "from pkg.compiled import Engine\n\nfor item in Engine():\n    pass\n", "`pkg.compiled.Engine.__iter__` (method at `pkg/target.py:3`)" ; "for_over_a_compiled_class")]
#[test_case(&[("pkg/reg.py", "def make():\n    return len\n\n\nHANDLER = make()\n")], "from pkg.reg import HANDLER\n\nHANDLER()()\n", "`pkg.reg.HANDLER` (call at `pkg/target.py:3`)" ; "result_of_a_made_value_called")]
#[test_case(&[STAR], "from pkg.reg import *\n\ninstall()\n", "`pkg.reg.install` (call at `pkg/target.py:3`; changes `pkg.reg.STATE`)" ; "call_through_a_star_import")]
#[test_case(&[STAR], "from pkg.reg import *\n\n\n@install\ndef handler():\n    pass\n", "`pkg.reg.install` (decorator at `pkg/target.py:4`; changes `pkg.reg.STATE`)" ; "decorator_through_a_star_import")]
#[test_case(&[STAR], "from pkg.reg import *\n\nTHING.grow()\n", "`pkg.reg.Thing.grow` (call at `pkg/target.py:3`; changes `pkg.reg.STATE`)" ; "method_of_an_instance_through_a_star_import")]
#[test_case(&[STAR], "from pkg.reg import *\n\nSETTINGS.clear()\n", "`pkg.reg.SETTINGS.clear` (call at `pkg/target.py:3`)" ; "method_of_data_through_a_star_import")]
#[test_case(&[STAR, ("pkg/api.py", "from pkg.reg import *\n")], "from pkg.api import *\n\ninstall()\n", "`pkg.reg.install` (call at `pkg/target.py:3`; changes `pkg.reg.STATE`)" ; "call_through_chained_star_imports")]
#[test_case(&[("pkg/reg.py", "from pkg.api import *\n"), ("pkg/api.py", "from pkg.reg import *\n")], "from pkg.reg import *\n\nmissing()\n", "`pkg.api.missing` (call at `pkg/target.py:3`)" ; "call_through_star_imports_of_each_other")]
#[test_case(&[SHARED_OBJECT, ("pkg/other.py", "from pkg.reg import SHARED\n\n\nclass C:\n    def __init__(self):\n        self = SHARED\n        self.x = 1\n")], BUILD_C, BUILT_C_UNNAMED ; "initializer_receiver_rebound")]
#[test_case(&[SHARED_OBJECT, ("pkg/other.py", "from pkg.reg import SHARED\n\n\nclass C:\n    def __init__(self):\n        def put(self):\n            self.x = 1\n\n        put(SHARED)\n")], BUILD_C, BUILT_C_UNNAMED ; "initializer_nested_function_taking_self")]
#[test_case(&[("pkg/other.py", "class C:\n    def __new__(cls):\n        return SHARED\n\n    def __init__(self):\n        self.x = 1\n\n\nSHARED = object.__new__(C)\n")], BUILD_C, BUILT_C ; "constructor_returning_a_module_object")]
#[test_case(&[("pkg/other.py", "class Registry:\n    pass\n\n\nREG = Registry()\n\n\nclass C:\n    def __init__(self):\n        self.__dict__ = REG.__dict__\n")], BUILD_C, BUILT_C_UNNAMED ; "initializer_sharing_another_objects_dict")]
#[test_case(&[SHARED_OBJECT, ("pkg/other.py", "class C:\n    def __init__(self):\n        self.x = 1\n")], "from pkg.other import C\nfrom pkg.reg import SHARED\n\nC.__init__(SHARED)\n", "`pkg.other.C.__init__` (call at `pkg/target.py:4`; initializes an object it did not build)" ; "initializer_called_on_a_shared_object")]
#[test_case(&[("pkg/other.py", "REG = []\n\n\ndef evil(self):\n    REG.append(1)\n\n\nclass C:\n    def go(self):\n        pass\n\n    go = evil\n")], "from pkg.other import C\n\nC().go()\n", "`pkg.other.C.go` (method at `pkg/target.py:3`) unproven-method-call" ; "method_the_class_body_rebinds")]
#[test_case(&[("pkg/reg.py", "REG = []\n\n\ndef list():\n    return REG\n\n\ndef install():\n    items = list()\n    items.append(1)\n")], INSTALL, INSTALLED ; "builtin_constructor_the_module_rebinds")]
#[test_case(&[("pkg/reg.py", "REG = []\n\n\ndef shared():\n    return REG\n\n\ndef install():\n    list = shared\n    items = list()\n    items.append(1)\n")], INSTALL, INSTALLED ; "builtin_constructor_a_local_rebinds")]
#[test_case(&[("pkg/reg.py", "def install():\n    try:\n        def inner():\n            raise ValueError\n    except ValueError:\n        pass\n    inner()\n")], INSTALL, INSTALLED ; "raise_of_a_function_defined_in_a_try")]
#[test_case(&[("pkg/reg.py", "ITEMS = iter([1])\n\n\ndef install():\n    for item in ITEMS:\n        return item\n")], INSTALL, INSTALLED ; "loop_over_an_iterator_of_the_module")]
#[test_case(&[("pkg/reg.py", "ITEMS = (item for item in [1])\n\n\ndef install():\n    for item in ITEMS:\n        return item\n")], INSTALL, INSTALLED ; "loop_over_a_generator_of_the_module")]
#[test_case(&[("pkg/reg.py", "def make():\n    yield 1\n\n\nITEMS = make()\n\n\ndef install():\n    for item in ITEMS:\n        return item\n")], INSTALL, INSTALLED ; "loop_over_what_a_generator_function_made")]
#[test_case(&[("pkg/compiled.pyi", "ITEMS: list[int]\n"), ("pkg/reg.py", "from pkg.compiled import ITEMS\n\n\ndef install():\n    for item in ITEMS:\n        return item\n")], INSTALL, INSTALLED ; "loop_over_what_a_stub_only_module_holds")]
#[test_case(&[("pkg/data.py", "ITEMS = iter([1])\n"), ("pkg/again.py", "from pkg.data import ITEMS\n"), ("pkg/reg.py", "from pkg.again import ITEMS\n\n\ndef install():\n    return 1 in ITEMS\n")], INSTALL, INSTALLED ; "membership_in_a_re_exported_iterator")]
#[test_case(&[("pkg/other.py", &format!("{SIZED}X = dict(a=E()).get(\"a\")\n"))], "from pkg.other import X\nlen(X)\n", "`pkg.other.X.__len__` (method at `pkg/target.py:2`) unknown-object" ; "dict_get")]
#[test_case(&[("pkg/other.py", &format!("{SIZED}__name__ = E()\nX = dict(a=__name__).get(\"a\")\n"))], "from pkg.other import X\nlen(X)\n", "`pkg.other.X.__len__` (method at `pkg/target.py:2`) unknown-object" ; "rebound_module_attribute")]
#[test_case(&[("pkg/other.py", &format!("{SIZED}X = list([E()]).pop()\n"))], "from pkg.other import X\n1 in X\n", "`pkg.other.X.__contains__` (method at `pkg/target.py:2`) unknown-object" ; "list_pop")]
#[test_case(&[("pkg/other.py", &format!("import types\n{SIZED}X = types.SimpleNamespace(v=E()).v\n"))], "from pkg.other import X\nlen(X)\n", "`pkg.other.X.__len__` (method at `pkg/target.py:2`) unknown-object" ; "namespace_attribute")]
#[test_case(
    &[("pkg/other.py", &format!("{SIZED}X = dict(a=E()).get(\"a\")\n")), ("pkg/helper.py", "from pkg.other import X\ndef run():\n    return len(X)\n")],
    "from pkg.helper import run\nrun()\n",
    "`pkg.helper.run` (call at `pkg/target.py:2`) unproven-function-call"
    ; "dict_get_read_in_a_function"
)]
fn uncertain_lazy_import_reports_through(modules: &[(&str, &str)], target: &str, effects: &str) {
    assert_eq!(modules_target(modules, target), [uncertain_target(effects)]);
}

// Helpers a module's load calls in another module, each changing what it names or running a process call.
const LOAD_HELPERS: (&str, &str) = (
    "pkg/util.py",
    "import functools\nimport os\n\nCOUNT = 0\n\n\nclass Thing:\n    pass\n\n\nclass Base:\n    pass\n\n\n\
     def go_home():\n    os.chdir(\"/\")\n\n\ndef bump():\n    global COUNT\n    COUNT = 1\n\n\n\
     def order():\n    return functools.total_ordering(Thing)\n",
);

// A function's import is worded by what the module's load changes, its own statements or the code they call.
#[test_case("import os\n\nos.environ[\"X\"] = \"1\"\n", ", whose load changes `os.environ`" ; "store")]
#[test_case("import functools\n\nfrom pkg.util import Thing\n\nfunctools.total_ordering(Thing)\n", ", whose load changes `pkg.util.Thing`" ; "mutating_call")]
#[test_case("import sys\n\nsys.modules[\"alias\"] = sys\n", ", whose load changes `sys.modules`" ; "sys_modules")]
#[test_case("from pkg.util import Base\n\n\nclass Mine(Base):\n    pass\n", ", whose load changes `pkg.util.Base`" ; "registered_subclass")]
#[test_case("import os\n\nos.chdir(\"/\")\n", "" ; "process_call")]
#[test_case("from pkg.util import go_home\n\ngo_home()\n", "" ; "process_call_of_a_helper")]
#[test_case("from pkg.util import bump\n\nbump()\n", ", whose load changes `pkg.util.COUNT`" ; "helper_rebinding")]
#[test_case("from pkg.util import order\n\norder()\n", ", whose load changes `pkg.util.Thing`" ; "helper_passing_a_shared_object")]
fn uncertain_lazy_import_words_an_import_by_its_load(side: &str, changes: &str) {
    let modules = [
        ("pkg/reg.py", "def install():\n    import pkg.side\n"),
        ("pkg/side.py", side),
        ("pkg/walker.py", "from pkg.util import Base\n\nKINDS = Base.__subclasses__()\n"),
        LOAD_HELPERS,
    ];
    let effects = format!("`pkg.reg.install` (call at `pkg/target.py:3`; imports `pkg.side`{changes})");
    assert_eq!(modules_target(&modules, INSTALL), [uncertain_target(&effects)]);
}

const SHARED_BUCKET: &str = "REGISTRY = {\"x\": []}\n";

#[test_case(SHARED_BUCKET, "from pkg.other import REGISTRY\nREGISTRY.get(\"x\").append(1)\n", "`pkg.other.REGISTRY.get.append` (method at `pkg/target.py:2`)" ; "dict_get")]
#[test_case(SHARED_BUCKET, "from pkg.other import REGISTRY\nREGISTRY.copy()[\"x\"].append(1)\n", "`pkg.other.REGISTRY.copy()[\"x\"].append` (call at `pkg/target.py:2`) unknown-object" ; "shallow_copy_item")]
#[test_case(SHARED_BUCKET, "from pkg.other import REGISTRY\nfor bucket in REGISTRY.values():\n    bucket.append(1)\n", "`pkg.target.bucket.append` (call at `pkg/target.py:3`) unknown-object" ; "values_loop")]
#[test_case(SHARED_BUCKET, "from pkg.other import REGISTRY\nfor key, bucket in REGISTRY.items():\n    bucket.append(1)\n", "`pkg.target.bucket.append` (call at `pkg/target.py:3`) unknown-object" ; "items_loop")]
#[test_case(SHARED_BUCKET, "from pkg.other import REGISTRY\nclass K:\n    REGISTRY.get(\"x\").append(1)\n", "`pkg.other.REGISTRY.get.append` (method at `pkg/target.py:3`)" ; "dict_get_in_a_class_body")]
#[test_case("ITEMS = [[1]]\n", "from pkg.other import ITEMS\nITEMS.copy()[0].append(2)\n", "`pkg.other.ITEMS.copy()[0].append` (call at `pkg/target.py:2`) unknown-object" ; "nested_list_copy_item")]
#[test_case(
    "REGISTRY = {\"x\": {\"y\": []}}\n",
    "from pkg.other import REGISTRY\nREGISTRY.get(\"x\").get(\"y\").append(1)\n",
    "`pkg.other.REGISTRY.get.get` (method at `pkg/target.py:2`); `pkg.other.REGISTRY.get.get.append` (method at `pkg/target.py:2`)"
    ; "nested_dict_get"
)]
#[test_case(
    "class Cfg:\n    HOOKS = {\"x\": []}\n",
    "from pkg.other import Cfg\nCfg.HOOKS.get(\"x\").append(1)\n",
    "`pkg.other.Cfg.HOOKS.get` (call at `pkg/target.py:2`); `pkg.other.Cfg.HOOKS.get.append` (method at `pkg/target.py:2`)"
    ; "class_attribute_get"
)]
#[test_case(
    "class Holder:\n    DATA = {\"x\": []}\n",
    "from pkg.other import Holder\nHolder.DATA.copy()[\"x\"].append(1)\n",
    "`pkg.other.Holder.DATA.copy` (call at `pkg/target.py:2`); `pkg.other.Holder.DATA.copy()[\"x\"].append` (call at `pkg/target.py:2`) unknown-object"
    ; "class_attribute_copy_item"
)]
#[test_case(
    "import enum\nclass Kind(enum.Enum):\n    A = {\"x\": []}\n",
    "from pkg.other import Kind\nKind.A.value.get(\"x\").append(1)\n",
    "`pkg.other.Kind.A.value.get` (call at `pkg/target.py:2`); `pkg.other.Kind.A.value.get.append` (method at `pkg/target.py:2`)"
    ; "enum_value_get"
)]
#[test_case(
    "REGISTRY = {\"x\": []}\ndef run():\n    REGISTRY.get(\"x\").append(1)\n",
    "from pkg.other import run\nrun()\n",
    "`pkg.other.run` (call at `pkg/target.py:2`; changes `pkg.other.REGISTRY`)"
    ; "dict_get_in_a_function"
)]
#[test_case(
    "REGISTRY = {\"x\": []}\ndef run():\n    for bucket in REGISTRY.values():\n        bucket.append(1)\n",
    "from pkg.other import run\nrun()\n",
    "`pkg.other.run` (call at `pkg/target.py:2`) unproven-function-call"
    ; "values_loop_in_a_function"
)]
#[test_case(
    "class Flags:\n    def __or__(self, other):\n        return self\n\n\nCODES = Flags() | {\"a\"}\n",
    "from pkg.other import CODES\n\nESCAPED = CODES | {\"b\"}\n",
    "`pkg.other.CODES.__or__` (method at `pkg/target.py:3`) unknown-object"
    ; "operator_on_a_project_object"
)]
#[test_case(
    "from collections import UserList\n\n\nclass Identifier(UserList):\n    def append(self, item):\n        pass\n",
    "from pkg.other import Identifier\n\nDEFAULT = Identifier()\n",
    "`pkg.other.Identifier` (call at `pkg/target.py:3`)"
    ; "outside_base_that_may_call_a_method_of_the_run"
)]
#[test_case(
    "from collections import UserList\n\n\nclass Settings(UserList):\n    debug: bool = False\n",
    "from pkg.other import Settings\n\nDEFAULT = Settings()\n",
    "`pkg.other.Settings` (call at `pkg/target.py:3`)"
    ; "outside_base_that_may_build_from_the_fields"
)]
#[test_case(
    "from collections import UserList\n\nLOG = []\n\n\ndef wrap(cls):\n    def build():\n        LOG.append(1)\n        return cls()\n\n    return build\n\n\n@wrap\nclass Identifier(UserList):\n    pass\n",
    "from pkg.other import Identifier\n\nDEFAULT = Identifier()\n",
    "`pkg.other.Identifier` (call at `pkg/target.py:3`; changes `pkg.other.LOG`)"
    ; "decorator_of_the_run_on_a_class_with_an_outside_base"
)]
#[test_case(
    "from collections import UserList\n\nLOG = []\n\n\nclass Registry:\n    def add(self, cls):\n        LOG.append(cls)\n        return cls\n\n\nREGISTRY = Registry()\n\n\n@REGISTRY.add\nclass Identifier(UserList):\n    pass\n",
    "from pkg.other import Identifier\n\nDEFAULT = Identifier()\n",
    "`pkg.other.Identifier` (call at `pkg/target.py:3`)"
    ; "decorator_a_module_object_holds_on_a_class_with_an_outside_base"
)]
#[test_case(
    "from fractions import Fraction\n\n\nclass Part:\n    pass\n\n\ndef build() -> Fraction:\n    return Fraction(Part())\n",
    "from pkg.other import build\n\nNAMES = {build(): \"name\"}\n",
    "`pkg.other.build().__hash__` (method at `pkg/target.py:3`) unknown-object"
    ; "outside_instance_built_from_an_object_of_the_run"
)]
#[test_case(TAGGED, BUILD_IDENTIFIER, "`pkg.other.TAGGER()` (method at `pkg/other.py:15`) unknown-object" ; "class_attribute_its_module_built_at_load")]
#[test_case(
    TAGGED,
    "def build():\n    from pkg.other import Identifier\n\n    return Identifier()\n\n\nDEFAULT = build()\n",
    "`pkg.other.Identifier` (call at `pkg/target.py:7`); `pkg.other.TAGGER()` (method at `pkg/other.py:15`) unknown-object"
    ; "class_attribute_its_module_built_at_load_imported_in_a_function"
)]
fn uncertain_lazy_import_reports_code_of_another_module(other: &str, target: &str, effects: &str) {
    assert_eq!(modules_target(&[("pkg/other.py", other)], target), [uncertain_target(effects)]);
}

#[test_case("REGISTRY = {\"x\": (\"a\", (\"b\",))}\n", "from pkg.other import REGISTRY\nfor name in REGISTRY.get(\"x\"):\n    name.upper()\n" ; "tuples_of_strings")]
#[test_case("NAMES = frozenset({\"a\"})\n", "from pkg.other import NAMES\nfor name in NAMES:\n    name.upper()\n" ; "frozenset_of_strings")]
#[test_case("NAMES = [\"a\", \"b\"]\n", "from pkg.other import NAMES\nNAMES.copy()[0].upper()\n" ; "list_of_strings")]
#[test_case(
    "CODES = frozenset(chr(c) for c in range(32)) | {chr(127)}\n",
    "from pkg.other import CODES\n\nESCAPED = CODES | {'\"', \"\\\\\"}\n"
    ; "operator_on_builtin_containers"
)]
// Code of a class outside the run is judged where it is defined, also when a class of the run that defines no method
// adds only attributes to it, or a function builds an instance of it from builtin values.
#[test_case(
    "from collections import UserList\n\n\nclass Identifier(UserList):\n    pass\n",
    "from pkg.other import Identifier\n\nDEFAULT = Identifier()\n"
    ; "instance_of_a_class_with_an_outside_base"
)]
#[test_case(
    "from collections import UserList\n\n\nclass Base(UserList):\n    size = 1\n\n\nclass Identifier(Base):\n    pass\n",
    "from pkg.other import Identifier\n\nDEFAULT = Identifier()\n"
    ; "instance_of_a_class_with_an_outside_base_through_the_run"
)]
#[test_case(
    "from fractions import Fraction\n\n\ndef build(*parts: int) -> Fraction:\n    return Fraction(sum(parts), denominator=2)\n",
    "from pkg.other import build\n\nNAMES = {build(1, 2): \"name\"}\n"
    ; "form_on_an_outside_instance_a_function_returns"
)]
// The module's own code runs on what the module itself passes it, deferred along with the module.
#[test_case(
    "",
    "import sys\n\n\ndef hook(event, args):\n    if event == \"x\":\n        raise RuntimeError\n\n\n\
     def install():\n    sys.addaudithook(hook)\n\n\ninstall()\n"
    ; "own_callback_handed_to_code_outside_the_run"
)]
#[test_case(
    "",
    "from pathlib import Path\n\n\ndef backs(source, venv):\n    return source.resolve() == venv.resolve()\n\n\n\
     SAME = backs(Path(\"a\"), Path(\"b\"))\n"
    ; "own_function_given_what_the_module_built"
)]
#[test_case(
    "def describe(function):\n    return function.__doc__\n",
    "from pkg.other import describe\n\n\nclass Meta(type):\n    def __new__(mcs, name, bases, namespace):\n        \
     if \"run\" in namespace:\n            namespace[\"doc\"] = describe(namespace[\"run\"])\n        \
     return type.__new__(mcs, name, bases, namespace)\n\n\nclass Thing(metaclass=Meta):\n    def run(self):\n        pass\n"
    ; "own_hook_handing_its_namespace_to_another_module"
)]
#[test_case(
    "from typing import Final\n\n\ndef discover() -> dict[str, str]:\n    return {}\n\n\n\
     ENVIRONMENT: Final[dict[str, str]] = discover()\n\n\n\
     def get_value(name: str) -> str | None:\n    return ENVIRONMENT.get(name)\n",
    "from pkg.other import get_value\n\nHOME = get_value(\"HOME\")\n"
    ; "read_of_a_variable_annotated_as_a_builtin_container"
)]
#[test_case(
    "def make():\n    def wrapped():\n        pass\n\n    wrapped.__doc__ = \"x\"\n    return [wrapped]\n",
    "from pkg.other import make\n\nX = make()\n"
    ; "store_on_a_function_the_body_defines_and_wraps"
)]
#[test_case("X = dict(a=\"b\").get(\"a\")\n", "from pkg.other import X\nlen(X)\n" ; "dict_get_of_a_string")]
#[test_case("X = dict(a=\"b\").get(\"a\")\ndef run():\n    return len(X)\n", "from pkg.other import run\nrun()\n" ; "dict_get_of_a_string_in_a_function")]
fn uncertain_lazy_import_leaves_code_of_another_module(other: &str, target: &str) {
    assert_eq!(modules_target(&[("pkg/other.py", other)], target), Vec::<String>::new());
}

// `E` is of a class defining each dunder a builtin operation runs, each changing `LOG`; `PLAIN` of a class defining
// none, beside builtin values.
const OPERATED: &str = "LOG = []\nNAME = \"x\"\nNAMES = [\"a\"]\nMAPPING = {\"a\": 1}\n\n\nclass F:\n    \
                        def __eq__(self, other):\n        LOG.append(1)\n        return False\n\n    \
                        __hash__ = None\n\n    def __str__(self):\n        LOG.append(1)\n        return \"f\"\n\n    \
                        def __repr__(self):\n        LOG.append(1)\n        return \"f\"\n\n    \
                        def __int__(self):\n        LOG.append(1)\n        return 1\n\n    \
                        def __index__(self):\n        LOG.append(1)\n        return 1\n\n    \
                        def __float__(self):\n        LOG.append(1)\n        return 1.0\n\n    \
                        def keys(self):\n        LOG.append(1)\n        return []\n\n    \
                        def __getitem__(self, key):\n        LOG.append(1)\n        return 1\n\n    \
                        def __copy__(self):\n        LOG.append(1)\n        return self\n\n    \
                        def __deepcopy__(self, memo):\n        LOG.append(1)\n        return self\n\n\n\
                        class G:\n    pass\n\n\nE = F()\nPLAIN = G()\n\n\n\
                        def starts():\n    return NAME.startswith((E,)), NAME.endswith(E, 0)\n";

fn operated(expression: &str) -> Vec<String> {
    let target = format!(
        "import copy\nimport string\nfrom pkg.other import E, MAPPING, NAME, NAMES, PLAIN, starts\nX = {expression}\n"
    );
    modules_target(&[("pkg/other.py", OPERATED)], &target)
}

#[test_case("\"%r\" % E", &["__repr__"] ; "percent_repr")]
#[test_case("\"%d\" % E", &["__int__"] ; "percent_integer")]
#[test_case("\"%x\" % E", &["__index__"] ; "percent_hexadecimal")]
#[test_case("\"%f\" % E", &["__float__"] ; "percent_float")]
#[test_case("\"%-5s\" % E", &["__str__"] ; "percent_with_flags")]
#[test_case("\"%%s %s\" % E", &["__str__"] ; "percent_after_a_literal_percent")]
#[test_case("\"%*d\" % (E, 1)", &["__index__"] ; "percent_star_width")]
#[test_case("\"%(a)s\" % E", &["__getitem__"] ; "percent_keyed")]
#[test_case("E * [0]", &["__index__"] ; "sequence_repeated_on_the_right")]
#[test_case("type(\"\")(E)", &["__str__"] ; "type_of_a_literal_called")]
#[test_case("E in {1}", &["__eq__"] ; "looked_for_in_a_set")]
#[test_case("{**E}", &["__getitem__", "keys"] ; "unpacked_into_a_dict")]
#[test_case("print(E)", &["__str__"] ; "printed")]
#[test_case("copy.deepcopy([(E,)])", &["__deepcopy__"] ; "copied_deep_in_displays")]
#[test_case("string.Template(\"$a\").safe_substitute(E)", &["__getitem__"] ; "template_substituted")]
fn uncertain_lazy_import_reports_a_builtin_operation_dunder(expression: &str, methods: &[&str]) {
    let effects: Vec<String> = methods
        .iter()
        .map(|method| format!("`pkg.other.F.{method}` (method at `pkg/target.py:4`; changes `pkg.other.LOG`)"))
        .collect();
    assert_eq!(operated(expression), [uncertain_target(&effects.join("; "))]);
}

#[test_case("\"%s\" % PLAIN" ; "class_defining_no_such_dunder")]
#[test_case("\"%s-%s\" % (NAME, 1)" ; "builtin_values_formatted")]
#[test_case("NAME * 2" ; "builtin_sequence_repeated")]
#[test_case("NAME in [1, NAME]" ; "builtin_looked_for")]
#[test_case("{**MAPPING}" ; "builtin_mapping_unpacked")]
#[test_case("type([NAME])(NAMES)" ; "type_of_a_display_called")]
#[test_case("len(1)(E)" ; "call_of_what_another_call_returned")]
#[test_case("print(NAME, PLAIN)" ; "printed_without_such_a_dunder")]
#[test_case("copy.copy(NAME)" ; "builtin_value_copied")]
#[test_case("copy.deepcopy({NAME: NAMES})" ; "builtin_values_copied_deep")]
#[test_case("\",\".join(map(str, NAMES))" ; "builtin_elements_mapped")]
#[test_case("\",\".join(map(len, NAMES))" ; "builtin_elements_mapped_by_length")]
#[test_case("string.Template(NAME).substitute(MAPPING)" ; "template_substituted_from_a_builtin_mapping")]
#[test_case("str(NAME).substitute(MAPPING)" ; "substitute_of_another_call")]
#[test_case("NAME.startswith((E,))" ; "prefix_compared_in_c")]
#[test_case("NAME.endswith(PLAIN)" ; "suffix_compared_in_c")]
#[test_case("starts()" ; "prefix_compared_in_c_in_a_function")]
fn uncertain_lazy_import_leaves_a_builtin_operation_without_project_code(expression: &str) {
    assert_eq!(operated(expression), Vec::<String>::new());
}

// `f`, the generator `gen` that made `G`, and the descriptor `Desc` each change `LOG` when they run; `make` returns a
// list.
const INDIRECT: &str = "LOG = []\n\n\ndef f():\n    LOG.append(1)\n\n\ndef gen():\n    LOG.append(1)\n    yield 1\n\n\n\
                        def make():\n    return [1]\n\n\nclass Desc:\n    def __get__(self, obj, owner):\n        \
                        LOG.append(1)\n        return 0\n\n\nG = gen()\nMADE = make()\nNAMES = [1]\n";

fn indirect(statement: &str) -> Vec<String> {
    let target =
        format!("import dataclasses\nimport functools\nfrom pkg.other import Desc, G, MADE, NAMES, f\n{statement}");
    modules_target(&[("pkg/other.py", INDIRECT)], &target)
}

#[test_case("functools.partial(f)()\n", "`pkg.other.f` (call at `pkg/target.py:4`" ; "partial_called_where_made")]
#[test_case("next(G)\n", "`pkg.other.gen` (method at `pkg/target.py:4`" ; "generator_advanced")]
#[test_case("for item in G:\n    pass\n", "`pkg.other.gen` (method at `pkg/target.py:4`" ; "generator_iterated")]
#[test_case(
    "@dataclasses.dataclass\nclass D:\n    x: int = Desc()\n", "`pkg.other.Desc.__get__` (method at `pkg/target.py:6`"
    ; "dataclass_default_read_through_its_descriptor"
)]
fn uncertain_lazy_import_reports_code_a_call_runs_indirectly(statement: &str, runs: &str) {
    let effects = format!("{runs}; changes `pkg.other.LOG`)");
    assert_eq!(indirect(statement), [uncertain_target(&effects)]);
}

#[test_case("functools.partial(print)()\n" ; "partial_of_a_builtin")]
#[test_case("functools.partial()()\n" ; "partial_of_nothing")]
#[test_case("next(MADE)\n" ; "list_a_function_returned_advanced")]
#[test_case("next(NAMES)\n" ; "literal_advanced")]
#[test_case("class D:\n    x: int = Desc()\n" ; "descriptor_on_a_plain_class")]
#[test_case(
    "@dataclasses.dataclass\nclass D:\n    x: list = dataclasses.field(default_factory=list)\n"
    ; "dataclass_default_from_a_library_call"
)]
fn uncertain_lazy_import_leaves_an_indirect_call_of_no_project_code(statement: &str) {
    assert_eq!(indirect(statement), Vec::<String>::new());
}

// `pkg.other` calls its own instance in a class body as it loads, and the target builds that class.
const TAGGED: &str = "from collections import UserList\n\nLOG = []\n\n\nclass Tagger:\n    def __call__(self):\n        \
                      LOG.append(1)\n\n\nTAGGER = Tagger()\n\n\nclass Identifier(UserList):\n    TAG = TAGGER()\n";
const BUILD_IDENTIFIER: &str = "from pkg.other import Identifier\n\nDEFAULT = Identifier()\n";

// The importer loads `pkg.other` itself, which leaves the target's call, building a class outside the run.
#[test]
fn uncertain_lazy_import_leaves_a_class_attribute_the_importer_loads() {
    let files = [
        ("pkg/__init__.py", ""),
        ("pkg/main.py", "import pkg.other\nlazy import pkg.target\n"),
        ("pkg/other.py", TAGGED),
        ("pkg/target.py", BUILD_IDENTIFIER),
    ];
    assert_eq!(uncertain_of("", "SMP319", &files), Vec::<String>::new());
}

const SIZED: &str =
    "class E:\n    def __len__(self):\n        return 0\n\n    def __contains__(self, item):\n        return False\n";

const LOCK_HOOK: &str =
    "`pkg.api.Base.__init_subclass__` (subclass-hook at `pkg/native/win.py:4`; changes `pkg.api.REGISTRY`)";

#[test_case("lazy from .win import Lock\n", "lazy from pkg.native import Lock\n", "pkg/main.py:1:29-1:33" ; "name_bound_lazily")]
#[test_case("lazy from .win import Lock as WinLock\n", "lazy from pkg.native import WinLock\n", "pkg/main.py:1:29-1:36" ; "alias_bound_lazily")]
fn uncertain_lazy_import_reports_what_reading_a_lazy_name_loads(native: &str, main: &str, at: &str) {
    let files =
        [("pkg/__init__.py", ""), HOOKED_BASE, HOOKED_LOCK, ("pkg/native/__init__.py", native), ("pkg/main.py", main)];
    assert_eq!(
        uncertain_of("", "SMP319", &files),
        [
            uncertain(at, "pkg.native.win", LOCK_HOOK),
            uncertain("pkg/native/__init__.py:1:23-1:27", "pkg.native.win", LOCK_HOOK),
        ]
    );
}

fn native_imported(main: &str) -> Vec<String> {
    let native = ("pkg/native/__init__.py", "from .win import Lock\nOTHER = 1\n");
    uncertain_of("", "SMP319", &[("pkg/__init__.py", ""), HOOKED_BASE, HOOKED_LOCK, native, ("pkg/main.py", main)])
}

// A lazy import defers what its module imports eagerly too, unless the importing module's own load loads it anyway.
#[test_case("lazy from pkg.native import OTHER\n", 1 ; "module_the_target_imports")]
#[test_case("lazy from pkg.native import OTHER\nimport pkg.native.win\n", 1 ; "module_the_importer_loads_after")]
#[test_case("if FLAG:\n    import pkg.native.win\nlazy from pkg.native import OTHER\n", 3 ; "module_the_importer_loads_in_a_branch")]
#[test_case("try:\n    import pkg.native.win\nexcept ImportError:\n    pass\nlazy from pkg.native import OTHER\n", 5 ; "module_the_importer_loads_in_a_try")]
#[test_case("if not FLAG:\n    raise ImportError\nimport pkg.native.win\nlazy from pkg.native import OTHER\n", 4 ; "module_the_importer_loads_after_a_raise")]
fn uncertain_lazy_import_reports_what_the_module_imports(main: &str, line: u32) {
    let at = format!("pkg/main.py:{line}:29-{line}:34");
    assert_eq!(native_imported(main), [uncertain(&at, "pkg.native", LOCK_HOOK)]);
}

#[test_case("import pkg.native.win\nlazy from pkg.native import OTHER\n" ; "module_the_importer_loads_eagerly")]
#[test_case("from pkg import native\nimport pkg.native.win\nlazy from pkg.native import OTHER\n" ; "module_the_importer_loads_after_a_from_import")]
fn uncertain_lazy_import_leaves_what_the_importer_loads_first(main: &str) {
    assert_eq!(native_imported(main), Vec::<String>::new());
}

#[test]
fn uncertain_lazy_import_replays_what_reading_a_lazy_name_loads_from_the_cache() {
    let files = [
        ("pyproject.toml", LAZY_PYPROJECT),
        ("pkg/__init__.py", ""),
        HOOKED_BASE,
        HOOKED_LOCK,
        ("pkg/native/__init__.py", "lazy from .win import Lock\n"),
        ("pkg/main.py", "lazy from pkg.native import Lock\n"),
    ];
    let root = common::project(&files);
    let expected = [
        uncertain("pkg/main.py:1:29-1:33", "pkg.native.win", LOCK_HOOK),
        uncertain("pkg/native/__init__.py:1:23-1:27", "pkg.native.win", LOCK_HOOK),
    ];
    assert_eq!(lazy_reports(root.path(), "SMP319", &[]), expected);
    assert_eq!(lazy_reports(root.path(), "SMP319", &[]), expected);
}

#[test]
fn uncertain_lazy_import_reports_what_reading_a_name_loads_through_two_modules() {
    let files = [
        ("pkg/__init__.py", ""),
        HOOKED_BASE,
        HOOKED_LOCK,
        ("pkg/native/__init__.py", "from .win import Lock\n"),
        ("pkg/locks.py", "lazy from pkg.native.win import Lock\n"),
        ("pkg/main.py", "lazy from pkg.locks import Lock\n"),
    ];
    assert_eq!(
        uncertain_of("", "SMP319", &files),
        [
            uncertain("pkg/locks.py:1:33-1:37", "pkg.native.win", LOCK_HOOK),
            uncertain("pkg/main.py:1:28-1:32", "pkg.native.win", LOCK_HOOK),
        ]
    );
}

const HANDLER_REGISTRY: &str =
    "HANDLERS = []\n\n\ndef register(handler):\n    HANDLERS.append(handler)\n    return handler\n";
const PLUGIN_MAIN: &str = "import pkg.registry\nlazy import pkg.plugin\n\n\ndef use():\n    return pkg.plugin\n";

// Each report of `side-effect-lazy-import` and `uncertain-lazy-import` as `code message`, on the lazy import of
// `pkg.plugin` in `pkg.main`, whose sources are `plugin` and `main`, beside `pkg.registry` and `pkg.side`.
fn reports_with(main: &str, plugin: &str) -> Vec<String> {
    let root = common::project(&[
        ("pyproject.toml", LAZY_PYPROJECT),
        ("pkg/__init__.py", ""),
        ("pkg/registry.py", HANDLER_REGISTRY),
        ("pkg/side.py", "import os\n\nos.chdir(\"/\")\n"),
        ("pkg/main.py", main),
        ("pkg/plugin.py", plugin),
    ]);
    lazy_diagnostics(root.path(), "SMP318,SMP319", &[&["--no-cache"][..], &every_tier(root.path())].concat())
        .iter()
        .map(|diagnostic| {
            let message = common::text(&diagnostic["message"]).replace(std::path::MAIN_SEPARATOR, "/");
            format!("{} {message}", common::text(&diagnostic["code"]))
        })
        .collect()
}

fn reports(plugin: &str) -> Vec<String> {
    reports_with(PLUGIN_MAIN, plugin)
}

// The report of what line `line` of `pkg/{file}.py` does, `what`, which the filter entry of its `subject:detector`
// follows.
fn changes_in(file: &str, line: u32, entry: &str, what: &str) -> String {
    deferred("SMP318", "pkg.plugin", &format!("`pkg/{file}.py:{line}` `ignore:{entry}:pkg.plugin`: {what}"))
}

fn changes(line: u32, entry: &str, what: &str) -> String {
    changes_in("plugin", line, entry, what)
}

// The report of the plugin's call at line `line` that reaches `callee`, which runs `pkg.registry.register`.
fn registers(callee: &str, line: u32) -> String {
    let call = format!(
        "`{callee}` (call at `pkg/plugin.py:{line}`; changes `pkg.registry.HANDLERS`) \
         `ignore:{callee}:unsafe-function-call:pkg.plugin`"
    );
    uncertain("SMP319", "pkg.plugin", &call)
}

const CHDIR: &str = "os.chdir:process-call";
const REGISTER_PATH: &str = "pkg.registry.register";

#[test_case(
    "import os\nf = lambda path=os.chdir(\"/\"): path\n",
    &changes(2, CHDIR, "calls `os.chdir`")
    ; "default_changes_state"
)]
#[test_case("from pkg.registry import register\nf = lambda handler=register(1): handler\n", &registers(REGISTER_PATH, 2) ; "default_registers")]
#[test_case(
    "import os\nf = lambda: os.chdir(\"/\")\nf()\n",
    &changes(2, CHDIR, "calls `os.chdir` in `f`, which the call at line 3 runs")
    ; "named_lambda_called"
)]
#[test_case(
    "import os\nf = lambda path: os.chdir(path)\ng = f\ng(\"/\")\n",
    &changes(2, CHDIR, "calls `os.chdir` in `g`, which the call at line 4 runs")
    ; "named_lambda_called_through_another_name"
)]
#[test_case("from pkg.registry import register\nf = lambda: register(1)\nf()\n", &registers(REGISTER_PATH, 2) ; "named_lambda_registers")]
#[test_case(
    "import functools\nfrom pkg.registry import register\nfunctools.reduce(lambda a, b: register(b), [1, 2])\n",
    &registers(REGISTER_PATH, 3)
    ; "lambda_folded_by_reduce"
)]
#[test_case(
    "from pkg.registry import register\n\n\ndef k():\n    register(1)\n\n\nTABLE = {\"a\": k}\nTABLE[\"a\"]()\n",
    &registers(REGISTER_PATH, 9)
    ; "registering_function_called_through_a_container"
)]
fn callable_run_at_load_reported(plugin: &str, expected: &str) {
    assert_eq!(reports(plugin), [expected]);
}

#[test_case("from pkg.registry import register\nf = lambda: register(1)\n" ; "lambda_only_defined")]
#[test_case("import os\nf = lambda: os.chdir(\"/\")\ng = f\n" ; "lambda_bound_again_only")]
#[test_case("import os\nf = lambda: os.chdir(\"/\")\nf = len\nf(\"\")\n" ; "name_rebound_before_the_call")]
#[test_case("import os\nf = lambda path=os.getcwd(): path\n" ; "harmless_default")]
#[test_case("import os\nf = lambda os: os.chdir(\"/\")\nf(None)\n" ; "parameter_hides_the_import")]
#[test_case("import importlib\nNAME = \"pkg.side\"\nimportlib.import_module(NAME)\n" ; "import_module_of_a_variable")]
#[test_case("import importlib\nimportlib.import_module(\".side\")\n" ; "import_module_relative_without_a_package")]
#[test_case("import importlib\nimportlib.import_module(\".side\", \"pkg\")\n" ; "import_module_relative_to_a_literal")]
#[test_case(
    "import importlib\nimportlib.import_module(\"..side\", __package__)\n"
    ; "import_module_relative_past_the_top_package"
)]
#[test_case(
    "import importlib\nPACKAGE = \"pkg\"\nimportlib.import_module(\".side\", PACKAGE)\n"
    ; "import_module_relative_to_a_variable"
)]
#[test_case(
    "import importlib\nimportlib.import_module(\".side\", package)\n"
    ; "import_module_relative_to_an_unbound_name"
)]
#[test_case(
    "import importlib\n__package__ = \"other\"\nimportlib.import_module(\".side\", __package__)\n"
    ; "import_module_relative_to_a_rebound_package"
)]
#[test_case(
    "import importlib\n\n\ndef load():\n    importlib.import_module(\"pkg.side\")\n"
    ; "import_module_in_a_function_never_called"
)]
fn plugin_load_left_alone(plugin: &str) {
    assert_eq!(reports(plugin), Vec::<String>::new());
}

// The plugin's function `k`, which changes the working directory at line 6, and `body` from line 10.
fn passing(body: &str) -> Vec<String> {
    reports(&format!(
        "import functools\nimport os\n\n\ndef k(*items):\n    os.chdir(\"/\")\n    return items[0]\n\n\n{body}\n"
    ))
}

#[test_case("X = sorted([1], key=k)\n", "k", 10 ; "sorted_key")]
#[test_case("X = max([1, 2], key=k)\n", "k", 10 ; "max_key")]
#[test_case("X = min([1, 2], key=k)\n", "k", 10 ; "min_key")]
#[test_case("X = functools.reduce(k, [1, 2])\n", "k", 10 ; "reduce")]
#[test_case("X = list(map(k, [1]))\n", "k", 10 ; "map_listed")]
#[test_case("X = list(filter(k, [1]))\n", "k", 10 ; "filter_listed")]
#[test_case("X = list(iter(k, 1))\n", "k", 10 ; "iter_with_a_sentinel_listed")]
#[test_case("for item in map(k, [1]):\n    pass\n", "k", 10 ; "map_looped_over")]
#[test_case("(first,) = map(k, [1])\n", "k", 10 ; "map_unpacked")]
#[test_case("X = [*map(k, [1])]\n", "k", 10 ; "map_spread")]
#[test_case("functools.partial(k, 1)()\n", "k", 10 ; "partial_called")]
#[test_case("p = functools.partial(k, 1)\np()\n", "p", 11 ; "partial_bound_then_called")]
#[test_case("X = sorted([1], key=lambda item: k(item))\n", "<lambda>", 10 ; "lambda_key")]
#[test_case("TABLE = {\"a\": k}\nTABLE[\"a\"]()\n", "k", 11 ; "dict_item_called")]
#[test_case("[k, len][0]()\n", "k", 10 ; "list_item_called")]
#[test_case("for handler in (k, len):\n    handler()\n", "k", 11 ; "loop_variable_called")]
fn callback_run_at_load_reported(body: &str, through: &str, line: u32) {
    let what = format!("calls `os.chdir` in `{through}`, which the call at line {line} runs");
    assert_eq!(passing(body), [changes(6, CHDIR, &what)]);
}

#[test_case("X = map(k, [1])\n" ; "map_never_iterated")]
#[test_case("X = filter(k, [1])\n" ; "filter_never_iterated")]
#[test_case("X = iter(k, 1)\n" ; "iter_never_iterated")]
#[test_case("X = (item for item in map(k, [1]))\n" ; "map_iterated_by_a_generator")]
#[test_case("X = sorted([1])\n" ; "sorted_without_key")]
#[test_case("X = sorted([1], key=len)\n" ; "builtin_key")]
#[test_case("X = sorted([1], key=lambda item: item)\n" ; "harmless_lambda_key")]
#[test_case("X = functools.reduce(lambda first, second: first + second, [1, 2])\n" ; "harmless_lambda_folded")]
#[test_case("p = functools.partial(k, 1)\n" ; "partial_never_called")]
#[test_case("def make():\n    return []\n\n\nX = list(make())\n" ; "own_function_result_iterated")]
#[test_case("TABLE = {\"a\": k}\n" ; "dict_item_never_called")]
#[test_case("TABLE = {\"a\": len}\nTABLE[\"a\"](\"\")\n" ; "builtin_item_called")]
#[test_case("for handler in (len, str):\n    handler(\"\")\n" ; "builtins_called_in_a_loop")]
fn function_not_run_at_load_left_alone(body: &str) {
    assert_eq!(passing(body), Vec::<String>::new());
}

const KIND: &str = "class Kind:\n    def __new__(cls):\n        os.chdir(\"/\")\n        return object.__new__(cls)\n";
const WATCHED: &str = "class Watched:\n    def __getattr__(self, name):\n        os.chdir(\"/\")\n";
const BOX: &str = "class Box:\n    def __class_getitem__(cls, item):\n        os.chdir(\"/\")\n        return cls\n";
const META: &str = "class Meta(type):\n    @classmethod\n    def __prepare__(mcs, name, bases):\n        os.chdir(\"/\")\n        return {}\n";
const ENTRY: &str =
    "class Entry:\n    def __mro_entries__(self, bases):\n        os.chdir(\"/\")\n        return (object,)\n";

// The plugin's class `class`, from line 4, whose hook changes the working directory, and `body` after it.
fn hooked(class: &str, body: &str) -> Vec<String> {
    reports(&format!("import os\n\n\n{class}\n\n{body}"))
}

#[test_case(KIND, "Kind()\n", 6, "Kind.__new__", 10 ; "new_of_a_class_called")]
#[test_case(WATCHED, "Watched().missing\n", 6, "Watched.__getattr__", 9 ; "getattr_of_a_missing_attribute")]
#[test_case(WATCHED, "WATCHED = Watched()\nWATCHED.missing\n", 6, "Watched.__getattr__", 10 ; "getattr_through_a_name")]
#[test_case(BOX, "X = Box[int]\n", 6, "Box.__class_getitem__", 10 ; "class_getitem_subscripted")]
#[test_case(BOX, "class Item(Box[int]):\n    pass\n", 6, "Box.__class_getitem__", 10 ; "class_getitem_in_a_base")]
#[test_case(META, "class Item(metaclass=Meta):\n    pass\n", 7, "Meta.__prepare__", 11 ; "prepare_of_a_metaclass")]
#[test_case(ENTRY, "class Item(Entry()):\n    pass\n", 6, "Entry.__mro_entries__", 10 ; "mro_entries_of_a_base")]
fn class_hook_run_at_load_reported(class: &str, body: &str, line: u32, through: &str, called: u32) {
    let what = format!("calls `os.chdir` in `{through}`, which the call at line {called} runs");
    assert_eq!(hooked(class, body), [changes(line, CHDIR, &what)]);
}

#[test_case(KIND, "" ; "new_of_a_class_never_called")]
#[test_case("class Watched:\n    name = 1\n\n    def __getattr__(self, name):\n        os.chdir(\"/\")\n", "Watched().name\n" ; "getattr_of_a_class_attribute")]
#[test_case(
    "class Watched:\n    def __init__(self):\n        self.known = 1\n\n    def __getattr__(self, name):\n        os.chdir(\"/\")\n",
    "Watched().known\n"
    ; "getattr_of_an_attribute_set_in_init"
)]
#[test_case(
    "class Watched:\n    def known(self):\n        pass\n\n    def __getattr__(self, name):\n        os.chdir(\"/\")\n",
    "Watched().known\n"
    ; "getattr_of_a_method"
)]
#[test_case(
    "class Watched(Exception):\n    def __getattr__(self, name):\n        os.chdir(\"/\")\n",
    "Watched().missing\n"
    ; "getattr_with_a_base_of_another_module"
)]
#[test_case(WATCHED, "Watched().missing = 1\n" ; "getattr_on_a_store")]
#[test_case(BOX, "X = Box()\n" ; "class_getitem_never_subscripted")]
#[test_case(ENTRY, "class Item(Entry):\n    pass\n" ; "mro_entries_of_a_class_base")]
fn class_hook_not_run_at_load_left_alone(class: &str, body: &str) {
    assert_eq!(hooked(class, body), Vec::<String>::new());
}

#[test_case("import importlib\nimportlib.import_module(\"pkg.side\")\n" ; "import_module")]
#[test_case("from importlib import import_module\nSIDE = import_module(\"pkg.side\")\n" ; "import_module_imported")]
#[test_case("import importlib\nimportlib.import_module(\".side\", __package__)\n" ; "import_module_relative")]
#[test_case("import importlib\nimportlib.import_module(\"..side\", __name__)\n" ; "import_module_relative_to_the_module")]
#[test_case(
    "import importlib\n\n\ndef load():\n    importlib.import_module(\"pkg.side\")\n\n\nload()\n"
    ; "import_module_in_a_function_called"
)]
fn module_imported_by_name_reported(plugin: &str) {
    assert_eq!(reports(plugin), [changes_in("side", 3, CHDIR, "calls `os.chdir`")]);
}

#[test_case("import importlib\nimportlib.import_module(\"pkg.side\")\n" ; "called")]
#[test_case("import importlib\nSIDE = importlib.import_module(\"pkg.side\")\n" ; "bound")]
fn module_imported_by_name_before_the_lazy_import_left_alone(imported: &str) {
    let main = format!("{imported}{PLUGIN_MAIN}");
    assert_eq!(reports_with(&main, "import pkg.side\n"), Vec::<String>::new());
}

#[test]
fn module_imported_by_dunder_import_reported() {
    assert_eq!(
        reports("__import__(\"pkg.side\")\n"),
        [deferred(
            "SMP318",
            "pkg.plugin",
            "`pkg/plugin.py:1` `ignore:builtins.__import__:prohibited-call:pkg.plugin`: calls `builtins.__import__`; \
             `pkg/side.py:3` `ignore:os.chdir:process-call:pkg.plugin`: calls `os.chdir`"
        )]
    );
}

#[test]
fn module_imported_by_dunder_import_with_more_arguments_left_unfollowed() {
    assert_eq!(
        reports("__import__(\"pkg.side\", globals())\n"),
        [changes(1, "builtins.__import__:prohibited-call", "calls `builtins.__import__`")]
    );
}
