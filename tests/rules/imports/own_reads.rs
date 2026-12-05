use test_case::test_case;

use super::fixtures::{HOOKED_BASE, HOOKED_LOCK};
use super::{
    LAZY_MAIN, LAZY_PYPROJECT, deferred, deferred_target, every_tier, lazy_diagnostics, modules_target,
    side_effects_of, uncertain, uncertain_of, uncertain_target,
};
use crate::common;

// A module whose load changes `sys.path`, which another module binds lazily as `heavy`.
const HEAVY: (&str, &str) = ("pkg/heavy.py", "import sys\n\nsys.path.append(\"x\")\n");
const HEAVY_EFFECT: &str = "`pkg/heavy.py:3` process-call: calls `sys.path.append`";

#[test_case("lazy import pkg.heavy as heavy\n", "from pkg.helper import heavy\n" ; "from_import_of_an_import_alias")]
#[test_case("lazy from pkg import heavy\n", "from pkg.helper import heavy\n" ; "from_import_of_a_from_import")]
#[test_case("lazy import pkg.heavy as heavy\n", "from pkg import helper\n\nX = helper.heavy\n" ; "attribute_read")]
#[test_case("lazy import pkg.heavy as heavy\n", "import pkg.helper\n\nX = pkg.helper.heavy\n" ; "dotted_read")]
#[test_case("lazy import pkg.heavy\n", "from pkg import helper\n\nX = helper.pkg\n" ; "package_binding")]
#[test_case(
    "lazy import pkg.heavy as heavy\nlazy import pkg.heavy as again\n",
    "from pkg.helper import again, heavy\n"
    ; "two_names_of_one_module"
)]
#[test_case(
    "lazy import pkg.heavy as heavy\n",
    "from pkg import helper\n\n\ndef setup():\n    return helper.heavy\n\n\nsetup()\n"
    ; "read_in_a_function_the_load_calls"
)]
fn side_effect_lazy_import_reports_what_the_load_reads_lazily(helper: &str, target: &str) {
    let files = [("pkg/__init__.py", ""), LAZY_MAIN, ("pkg/helper.py", helper), HEAVY, ("pkg/target.py", target)];
    let found: Vec<String> =
        side_effects_of(&files).into_iter().filter(|report| report.starts_with(&common::native("pkg/main"))).collect();
    assert_eq!(found, [deferred_target(HEAVY_EFFECT)]);
}

#[test]
fn side_effect_lazy_import_reports_what_a_lazily_read_load_reads_in_turn() {
    let files = [
        ("pkg/__init__.py", ""),
        LAZY_MAIN,
        ("pkg/helper.py", "lazy import pkg.middle as middle\n"),
        ("pkg/middle.py", "from pkg.second import heavy\n"),
        ("pkg/second.py", "lazy import pkg.heavy as heavy\n"),
        HEAVY,
        ("pkg/target.py", "from pkg.helper import middle\n"),
    ];
    let found: Vec<String> =
        side_effects_of(&files).into_iter().filter(|report| report.starts_with(&common::native("pkg/main"))).collect();
    assert_eq!(found, [deferred_target(HEAVY_EFFECT)]);
}

#[test_case("from pkg.helper import LIMIT\n" ; "other_name")]
#[test_case("from pkg import helper\n\n\ndef later():\n    return helper.heavy\n" ; "read_in_a_function_nothing_calls")]
fn side_effect_lazy_import_leaves_a_load_that_reads_nothing_lazily(target: &str) {
    let files = [
        ("pkg/__init__.py", ""),
        LAZY_MAIN,
        ("pkg/helper.py", "lazy import pkg.heavy as heavy\n\nLIMIT = 1\n"),
        HEAVY,
        ("pkg/target.py", target),
    ];
    let found: Vec<String> =
        side_effects_of(&files).into_iter().filter(|report| report.starts_with(&common::native("pkg/main"))).collect();
    assert_eq!(found, Vec::<String>::new());
}

// The target reads at load a name its own lazy import binds, which loads that import's module then.
#[test_case("lazy import pkg.heavy as heavy\n\nX = heavy.path\n" ; "attribute_of_an_import_alias")]
#[test_case("lazy import pkg.heavy\n\nX = pkg.heavy\n" ; "dotted_import")]
#[test_case("lazy from pkg import heavy\n\nX = heavy\n" ; "submodule")]
#[test_case("lazy from pkg.helper import value\n\nX = value\n" ; "name_another_module_binds_lazily")]
#[test_case("lazy import pkg.heavy as heavy\n\n\ndef setup():\n    return heavy.path\n\n\nsetup()\n" ; "read_in_a_function_the_load_calls")]
fn side_effect_lazy_import_reports_what_reading_an_own_lazy_name_loads(target: &str) {
    let found: Vec<String> =
        own_reads(target).into_iter().filter(|report| report.starts_with(&common::native("pkg/main"))).collect();
    assert_eq!(found, [deferred_target(HEAVY_EFFECT)]);
}

// `pkg.main` defers `pkg.target`, which reads names of its own lazy imports as the case writes; `pkg.helper` binds
// `value` lazily from `pkg.heavy`.
fn own_reads(target: &str) -> Vec<String> {
    let files = [
        ("pkg/__init__.py", ""),
        LAZY_MAIN,
        ("pkg/helper.py", "lazy from pkg.heavy import value\n"),
        ("pkg/loader.py", "import pkg.heavy\n"),
        HEAVY,
        ("pkg/target.py", target),
    ];
    side_effects_of(&files)
}

// The first statement after the import to run code reads its names before any code runs, which loads the module where
// an eager import would, with only lazy imports and statements that run nothing between.
#[test_case("lazy import pkg.heavy as heavy\n\nX = heavy.path\n" ; "attribute_of_an_import_alias")]
#[test_case("lazy import pkg.heavy\n\nX = pkg.heavy\n" ; "dotted_import")]
#[test_case("lazy from pkg import heavy\n\nX = heavy\n" ; "submodule")]
#[test_case("lazy from pkg.helper import value\n\nX = value\n" ; "name_another_module_binds_lazily")]
#[test_case("lazy import pkg.heavy as heavy\ndef setup():\n    return heavy.path\n\n\nsetup()\n" ; "function_the_load_calls")]
#[test_case("lazy import pkg.heavy as heavy\nX = print(heavy.path)\n" ; "read_as_a_call_argument")]
#[test_case(
    "\"\"\"Doc.\"\"\"\n\nlazy import pkg.heavy as heavy\nlazy import json\n\nLIMIT = 3\npass\n\nif TYPE_CHECKING:\n    \
     pass\n\nX = (heavy.path, heavy)\n"
    ; "after_statements_that_run_nothing"
)]
fn side_effect_lazy_import_leaves_an_own_lazy_import_the_next_statement_reads(target: &str) {
    let found: Vec<String> =
        own_reads(target).into_iter().filter(|report| report.starts_with(&common::native("pkg/target"))).collect();
    assert_eq!(found, Vec::<String>::new());
}

// The read may not happen on every load, or code runs before it that would have seen the module loaded: the import
// still defers the load, past that code or to a later use.
#[test_case("X = 1\n\n\ndef later():\n    return heavy.path\n" ; "read_nowhere_at_load")]
#[test_case("import sys\n\nif sys.platform == \"win32\":\n    X = heavy.path\n" ; "platform_branch")]
#[test_case("FLAG = True\nif FLAG:\n    X = heavy.path\n" ; "flag_branch")]
#[test_case("try:\n    X = heavy.path\nexcept ImportError:\n    X = None\n" ; "try_body")]
#[test_case("for _ in range(1):\n    X = heavy.path\n" ; "loop_body")]
#[test_case("X = heavy.path if len(\"a\") else None\n" ; "conditional_expression")]
#[test_case("VERSION = str(1)\nX = heavy.path\n" ; "code_runs_first")]
#[test_case("import pkg.loader\n\nX = heavy.path\n" ; "eager_import_first")]
fn side_effect_lazy_import_reports_an_own_lazy_import_read_late_or_maybe(rest: &str) {
    let found: Vec<String> = own_reads(&format!("lazy import pkg.heavy as heavy\n{rest}"))
        .into_iter()
        .filter(|report| report.starts_with(&common::native("pkg/target")))
        .collect();
    assert_eq!(found, [deferred("pkg/target.py:1:13-1:22", "pkg.heavy", HEAVY_EFFECT)]);
}

// A package defers a submodule, then binds a name from another before reading the submodule's: the other module's load
// runs first, where an eager import would have loaded the submodule before it.
#[test]
fn side_effect_lazy_import_reports_an_own_lazy_import_read_after_another_load() {
    let files = [
        (
            "pkg/__init__.py",
            "lazy from pkg.version import version\nlazy from pkg.heavy import fcntl\n\n__version__ = version\nHAS_FCNTL = fcntl\n",
        ),
        ("pkg/version.py", "version = \"1\"\n"),
        ("pkg/heavy.py", "import sys\n\nsys.path.append(\"x\")\nfcntl = True\n"),
    ];
    assert_eq!(side_effects_of(&files), [deferred("pkg/__init__.py:2:28-2:33", "pkg.heavy", HEAVY_EFFECT)]);
}

#[test_case("lazy import pkg.heavy as heavy\n\nX: heavy.T = 1\n" ; "annotation")]
#[test_case("lazy import pkg.heavy as heavy\n\n\ndef later():\n    return heavy.path\n" ; "function_nothing_calls")]
#[test_case("lazy import pkg.heavy as heavy\n\nheavy = None\nX = heavy\n" ; "rebound_name")]
#[test_case("from typing import TYPE_CHECKING\n\nif TYPE_CHECKING:\n    import pkg.heavy\n" ; "type_checking_import")]
fn side_effect_lazy_import_leaves_an_own_lazy_name_the_load_does_not_read(target: &str) {
    let files = [("pkg/__init__.py", ""), LAZY_MAIN, HEAVY, ("pkg/target.py", target)];
    let found: Vec<String> =
        side_effects_of(&files).into_iter().filter(|report| report.starts_with(&common::native("pkg/main"))).collect();
    assert_eq!(found, Vec::<String>::new());
}

// `pkg/core.py` reads `pkg.plotting`, which `pkg/__init__.py` binds lazily from itself: the package has loaded before
// `pkg.core` runs, so its own change is no part of the deferred load.
#[test_case("lazy from pkg import plotting\n" ; "absolute")]
#[test_case("lazy from . import plotting\n" ; "relative")]
fn side_effect_lazy_import_leaves_a_package_that_binds_its_submodule_lazily(binding: &str) {
    let init = format!("import sys\n{binding}\nsys.path.append(\"x\")\n");
    let files = [
        ("pkg/__init__.py", init.as_str()),
        ("pkg/core.py", "lazy import pkg.plotting\n\n\nclass Frame:\n    plot = pkg.plotting.Accessor\n"),
        ("pkg/plotting.py", "Accessor = object\n"),
        ("pkg/user.py", "lazy from pkg.core import Frame\n\n\ndef build():\n    return Frame()\n"),
    ];
    assert_eq!(side_effects_of(&files), Vec::<String>::new());
}

// `pkg.base` loads `pkg.heavy` by reading `helper.value`, after its own `lazy from .heavy` stands, and reading `Thing`
// from it loads `pkg.heavy` again.
const SIBLINGS: [(&str, &str); 3] = [
    ("pkg/__init__.py", "lazy from .base import Thing\n"),
    ("pkg/base.py", "lazy from . import helper\nlazy from .heavy import Thing\n\nVALUE = helper.value\n"),
    ("pkg/helper.py", "lazy from .heavy import value\n"),
];

#[test]
fn side_effect_lazy_import_lists_an_effect_once_per_import_line() {
    let files =
        [&SIBLINGS[..], &[("pkg/heavy.py", "import sys\n\nsys.path.append(\"x\")\nThing = object\nvalue = 1\n")]]
            .concat();
    assert_eq!(
        side_effects_of(&files),
        [
            deferred("pkg/__init__.py:1:24-1:29", "pkg.base", HEAVY_EFFECT),
            deferred("pkg/base.py:2:25-2:30", "pkg.heavy", HEAVY_EFFECT),
            deferred("pkg/helper.py:1:25-1:30", "pkg.heavy", HEAVY_EFFECT),
        ]
    );
}

#[test]
fn uncertain_lazy_import_lists_a_call_once_per_import_line() {
    let heavy = "from pkg.api import hook\n\nhook()\nThing = object\nvalue = 1\n";
    let api = "LOG = []\n\n\ndef hook():\n    LOG.append(1)\n";
    let files = [&SIBLINGS[..], &[("pkg/heavy.py", heavy), ("pkg/api.py", api)]].concat();
    let hook = "`pkg.api.hook` (call at `pkg/heavy.py:3`; changes `pkg.api.LOG`)";
    assert_eq!(
        uncertain_of("", "SMP319", &files),
        [
            uncertain("pkg/__init__.py:1:24-1:29", "pkg.base", hook),
            uncertain("pkg/base.py:2:25-2:30", "pkg.heavy", hook),
            uncertain("pkg/helper.py:1:25-1:30", "pkg.heavy", hook),
        ]
    );
}

#[test]
fn uncertain_lazy_import_reports_a_call_of_what_the_load_reads_lazily_at_its_file() {
    let modules = [
        ("pkg/helper.py", "lazy import pkg.heavy as heavy\n"),
        ("pkg/heavy.py", "from pkg import other\n\nother.run()\n"),
        ("pkg/other.py", "LOG = []\n\n\ndef run():\n    LOG.append(1)\n"),
    ];
    let found: Vec<String> = modules_target(&modules, "from pkg.helper import heavy\n")
        .into_iter()
        .filter(|report| report.starts_with(&common::native("pkg/main")))
        .collect();
    let calls = "`pkg.other.run` (call at `pkg/heavy.py:3`; changes `pkg.other.LOG`)";
    assert_eq!(found, [uncertain_target(calls)]);
}

#[test_case("lazy from .win import Lock\nOTHER = 1\n", "lazy from pkg.native import OTHER\n" ; "other_name_than_the_lazy_one")]
#[test_case("lazy from .win import Lock\n", "lazy import pkg.native\n" ; "plain_import_of_the_module")]
#[test_case("lazy from json import dumps\n", "lazy from pkg.native import dumps\n" ; "name_bound_lazily_from_the_standard_library")]
fn uncertain_lazy_import_leaves_a_read_that_loads_nothing_more(native: &str, main: &str) {
    let files =
        [("pkg/__init__.py", ""), HOOKED_BASE, HOOKED_LOCK, ("pkg/native/__init__.py", native), ("pkg/main.py", main)];
    let reports = uncertain_of("", "SMP319", &files);
    let main = common::native("pkg/main.py");
    assert!(reports.iter().all(|report| !report.starts_with(&main)), "{reports:?}");
}

// What the module importing the lazy one calls and subclasses, each logging what it runs to `LOG`.
const OTHER: &str = "LOG = []\n\n\ndef mark(value):\n    LOG.append(value)\n    return value\n\n\n\
                     def mark_deco(function):\n    LOG.append(\"mark_deco\")\n    return function\n\n\n\
                     def mark_factory(value):\n    LOG.append(value)\n    return mark_deco\n\n\nclass Mixin:\n    \
                     pass\n\n\ndef make_base():\n    LOG.append(\"make_base\")\n    return Mixin\n\n\n\
                     class LogMeta(type):\n    @classmethod\n    def __prepare__(mcs, name, bases, **kwargs):\n        \
                     LOG.append(\"prepare\")\n        return {}\n";

// The lazily imported module, whose load logs to `LOG`.
const EFF: &str = "from pkg import other\nother.LOG.append(\"eff\")\nX = 1\n\n\ndef deco(function):\n    \
                   other.LOG.append(\"deco\")\n    return function\n\n\nclass Base:\n    def __enter__(self):\n        \
                   return self\n\n    def __exit__(self, *args):\n        return None\n";

const SIDE_LOGGING: &str = "from pkg import other\nother.LOG.append(\"side\")\nS = 2\n";

// `pkg.target`'s first two lines; the lazy import's report starts at `2:26`.
const HEAD: &str = "from pkg.other import mark, mark_deco, mark_factory, make_base, Mixin, LogMeta\n\
                    lazy from pkg.eff import X, deco, Base\n";

// `main.py` defers `pkg.target`, whose load loads `pkg.eff` whenever its own lazy import does not defer it.
const MAIN: &str = "main.py:1:13 SMP318 pkg.target";
const MAIN_UNPROVEN: &str = "main.py:1:13 SMP319 pkg.target";
const OWN: &str = "pkg/target.py:2:26 SMP318 pkg.eff";

// Each report of the two rules as `file:row:column code module`, on `pkg.target` beside `pkg.eff` and the `files`.
fn reports(eff: &str, files: &[(&str, &str)]) -> Vec<String> {
    let shared = [
        ("pyproject.toml", LAZY_PYPROJECT),
        ("pkg/__init__.py", ""),
        ("main.py", "lazy import pkg.target\n"),
        ("pkg/other.py", OTHER),
        ("pkg/side.py", SIDE_LOGGING),
        ("pkg/eff.py", eff),
    ];
    let root = common::project(&[&shared[..], files].concat());
    let diagnostics =
        lazy_diagnostics(root.path(), "SMP318,SMP319", &[&["--no-cache"][..], &every_tier(root.path())].concat());
    let root = common::canonical(root.path());
    let mut found: Vec<String> = diagnostics
        .iter()
        .map(|diagnostic| {
            let file = std::path::Path::new(common::text(&diagnostic["filename"])).strip_prefix(&root);
            let file = file.expect("a project file").display().to_string();
            let module = common::text(&diagnostic["message"]).split('`').nth(1).expect("a module").to_owned();
            let (row, column) = (&diagnostic["location"]["row"], &diagnostic["location"]["column"]);
            format!("{file}:{row}:{column} {} {module}", common::text(&diagnostic["code"]))
        })
        .collect();
    found.sort();
    found
}

// The module's own read comes before any code that could tell whether `pkg.eff` has loaded, so the lazy import defers
// nothing the module could observe; `main.py` still defers what `pkg.target`'s load loads.
#[test_case("Y = X + 1\n", &[MAIN] ; "operator_after_the_read")]
#[test_case("@deco\ndef f():\n    pass\n", &[MAIN, MAIN_UNPROVEN] ; "decorator")]
#[test_case("@mark_deco\n@deco\ndef f():\n    pass\n", &[MAIN, MAIN_UNPROVEN] ; "decorator_name_before_the_read")]
#[test_case("class C:\n    y = X\n", &[MAIN] ; "class_body")]
#[test_case("class C:\n    \"\"\"Doc.\"\"\"\n\n    y = X\n", &[MAIN] ; "class_body_after_its_docstring")]
#[test_case("@mark_deco\nclass C:\n    y = X\n", &[MAIN, MAIN_UNPROVEN] ; "decorated_class_body")]
#[test_case("class C(Base):\n    pass\n", &[MAIN] ; "class_base")]
#[test_case("class C(Mixin, Base):\n    pass\n", &[MAIN] ; "second_class_base")]
#[test_case("def f(y=X):\n    return y\n", &[MAIN] ; "default")]
#[test_case("def f(a=X, *, k=mark(\"k\")):\n    return a\n", &[MAIN, MAIN_UNPROVEN] ; "default_before_a_call")]
#[test_case("@deco\ndef f(a=mark(\"a\")):\n    pass\n", &[MAIN, MAIN_UNPROVEN] ; "decorator_before_a_default_call")]
#[test_case("isinstance(1, Base)\n", &[MAIN] ; "builtin_call_argument")]
#[test_case("def g():\n    return X\n\n\ng()\n", &[MAIN] ; "own_function_called")]
#[test_case("Y = 0\nY += X\n", &[MAIN] ; "augmented_assignment")]
#[test_case("Y = f\"{X}\"\n", &[MAIN] ; "formatted_string")]
#[test_case("Y = (lambda: 1, X)\n", &[MAIN] ; "after_a_lambda")]
#[test_case("Y = lambda y=X: y\n", &[MAIN] ; "lambda_default")]
#[test_case("D = {}\nD[mark(\"k\")] = X\n", &[MAIN, MAIN_UNPROVEN] ; "item_assignment")]
#[test_case("Y = {\"k\": X}\n", &[MAIN] ; "dict_value")]
#[test_case("Y = (1, 2)[X]\n", &[MAIN] ; "item_index")]
#[test_case("Y = X.real\n", &[MAIN] ; "attribute")]
#[test_case("Y = 1 < X\n", &[MAIN] ; "compared")]
#[test_case("Y = X or 1\n", &[MAIN] ; "boolean_operand")]
#[test_case("Y = 1 if X else 2\n", &[MAIN] ; "conditional_test")]
#[test_case("Y: int = X\n", &[MAIN] ; "annotated_assignment")]
#[test_case("while X > 5:\n    pass\n", &[MAIN] ; "while_test")]
#[test_case("if X:\n    mark(\"then\")\n", &[MAIN, MAIN_UNPROVEN] ; "if_test")]
#[test_case("for _ in (X,):\n    pass\n", &[MAIN] ; "loop_iterable")]
#[test_case("with Base():\n    pass\n", &[MAIN] ; "context_manager")]
#[test_case("Z = 3\nY = X\n", &[MAIN] ; "after_a_literal_binding")]
#[test_case("def h():\n    pass\n\n\nY = X\n", &[MAIN] ; "after_a_plain_function")]
// Code runs before the read, the read may not run, or no read runs at all: the lazy import changes when `pkg.eff`'s
// load runs relative to the module's own code.
#[test_case("@mark_factory(\"m\")\n@deco\ndef f():\n    pass\n", &[MAIN, MAIN_UNPROVEN, OWN] ; "decorator_call_first")]
#[test_case("class C:\n    z = mark(\"c\")\n    y = X\n", &[MAIN, MAIN_UNPROVEN, OWN] ; "class_body_call_first")]
#[test_case("class C:\n    z = 1\n    y = X\n", &[MAIN, OWN] ; "class_body_binding_first")]
#[test_case("class C(make_base(), Base):\n    pass\n", &[MAIN, MAIN_UNPROVEN, OWN] ; "class_base_call_first")]
#[test_case("class C(metaclass=LogMeta):\n    y = X\n", &[MAIN, MAIN_UNPROVEN, OWN] ; "metaclass_before_the_body")]
#[test_case("class C(Mixin):\n    y = X\n", &[MAIN, OWN] ; "class_body_under_a_base")]
#[test_case("def f(a=mark(\"d\"), y=X):\n    return y\n", &[MAIN, MAIN_UNPROVEN, OWN] ; "default_call_first")]
#[test_case("def f(a=mark(\"a\"), *, k=X):\n    return k\n", &[MAIN, MAIN_UNPROVEN, OWN] ; "keyword_default_call_first")]
#[test_case("Y = tuple((mark(\"p\"), X))\n", &[MAIN, MAIN_UNPROVEN, OWN] ; "argument_call_first")]
#[test_case("Y = dict(**{}, y=X)\n", &[MAIN, OWN] ; "unpacked_argument_first")]
#[test_case("Y = {**{}, \"y\": X}\n", &[MAIN, OWN] ; "unpacked_dict_first")]
#[test_case("Y = {mark(\"k\"): X}\n", &[MAIN, MAIN_UNPROVEN, OWN] ; "dict_key_call_first")]
#[test_case("Y = mark(\"c\") == X\n", &[MAIN, MAIN_UNPROVEN, OWN] ; "compared_call_first")]
#[test_case("Y = (mark.__name__, X)\n", &[MAIN, OWN] ; "attribute_first")]
#[test_case("Y = [mark(i) for i in (1,)] + [X]\n", &[MAIN, MAIN_UNPROVEN, OWN] ; "comprehension_first")]
#[test_case("Y = ((lambda: 1)(), X)\n", &[MAIN, OWN] ; "lambda_called_first")]
#[test_case("Y = globals()[\"X\"]\n", &[OWN] ; "namespace_read")]
#[test_case("def g():\n    mark(\"g\")\n    return X\n\n\ng()\n", &[MAIN, MAIN_UNPROVEN, OWN] ; "own_function_call_first")]
#[test_case("def g(value):\n    return X\n\n\ng(mark(\"a\"))\n", &[MAIN, MAIN_UNPROVEN, OWN] ; "own_function_argument_call")]
#[test_case("def g(X):\n    return X\n\n\ng(1)\n", &[OWN] ; "own_function_parameter")]
#[test_case("def g():\n    return X\n", &[OWN] ; "function_never_called")]
#[test_case("def g():\n    class C(Base):\n        pass\n", &[OWN] ; "class_in_a_function_never_called")]
#[test_case("FLAG = False\nif FLAG:\n    Y = X\n", &[MAIN, OWN] ; "branch_not_taken")]
#[test_case("FLAG = 1\nY = FLAG or X\n", &[MAIN, OWN] ; "short_circuit")]
#[test_case("mark(\"between\")\nY = X\n", &[MAIN, MAIN_UNPROVEN, OWN] ; "call_statement_first")]
#[test_case("import pkg.side\nY = X\n", &[MAIN, OWN] ; "effectful_import_first")]
#[test_case("import json\nY = X\n", &[MAIN, OWN] ; "import_first")]
#[test_case("import pkg.other\nY = (pkg.other.LOG, X)\n", &[MAIN, OWN] ; "attribute_of_an_eager_module_first")]
#[test_case("X = 5\nY = X\n", &[OWN] ; "rebound_before_the_read")]
#[test_case("Y: X = 1\nmark(\"after\")\n", &[MAIN_UNPROVEN, OWN] ; "annotation_only")]
#[test_case("type T = X\nmark(\"after\")\n", &[MAIN_UNPROVEN, OWN] ; "type_alias_value")]
#[test_case("assert X\n", &[MAIN, OWN] ; "assertion")]
#[test_case("try:\n    Y = X\nexcept ImportError:\n    Y = None\n", &[MAIN, OWN] ; "try_body")]
fn own_read_or_code_first(body: &str, expected: &[&str]) {
    assert_eq!(reports(EFF, &[("pkg/target.py", &format!("{HEAD}{body}"))]), common::natives(expected));
}

// Only the first of the pending lazy imports loads where an eager one would; reading a later one first swaps their
// loads, and so does reading a name a later import binds again.
#[test_case("Y = (X, S)\n", &[MAIN, "pkg/target.py:3:27 SMP318 pkg.side"] ; "in_order")]
#[test_case("Y = (S, X)\n", &[MAIN, OWN, "pkg/target.py:3:27 SMP318 pkg.side"] ; "reversed")]
#[test_case("Y = S\n", &[MAIN, OWN, "pkg/target.py:3:27 SMP318 pkg.side"] ; "second_alone")]
fn two_pending_imports(body: &str, expected: &[&str]) {
    let target = format!("{HEAD}lazy from pkg.side import S\n{body}");
    assert_eq!(reports(EFF, &[("pkg/target.py", &target)]), common::natives(expected));
}

#[test]
fn name_bound_again_by_a_later_import() {
    let target = format!("{HEAD}lazy from pkg.side import S as X\nY = X\n");
    let expected = [MAIN, OWN, "pkg/target.py:3:27 SMP318 pkg.side"];
    assert_eq!(reports(EFF, &[("pkg/target.py", &target)]), common::natives(&expected));
}

// `pkg.eff` imports `pkg.target` back, so its load sees what `pkg.target` bound before the read, where an eager import
// would have run it before any binding.
#[test_case("Z = 3\nY = X\n", &[MAIN, "pkg/target.py:1:26 SMP318 pkg.eff"] ; "literal_binding_between")]
#[test_case("def h():\n    pass\n\n\nY = X\n", &[MAIN, "pkg/target.py:1:26 SMP318 pkg.eff"] ; "function_between")]
#[test_case("Y = X\nZ = 3\n", &[MAIN] ; "read_next")]
fn import_cycle(body: &str, expected: &[&str]) {
    let eff = "import sys\nfrom pkg import other\nimport pkg.target\nother.LOG.append(getattr(sys.modules[\"pkg.target\"], \
               \"Z\", None))\nX = 1\n";
    let target = format!("lazy from pkg.eff import X\n{body}");
    assert_eq!(reports(eff, &[("pkg/target.py", &target)]), common::natives(expected));
}

// `pkg.helper` holds the lazy import and another module reads its name after code of its own, which the helper's file
// cannot see.
#[test_case(
    "from pkg import helper\nfrom pkg.other import mark\nmark(\"b\")\nY = helper.X\n",
    &[MAIN, MAIN_UNPROVEN, HELPER_REPORT]
    ; "read_through_the_module"
)]
#[test_case(
    "from pkg.helper import run\nfrom pkg.other import mark\nmark(\"b\")\nrun()\n", &[MAIN_UNPROVEN, HELPER_REPORT]
    ; "read_by_its_function"
)]
fn read_from_another_module(target: &str, expected: &[&str]) {
    let helper = "lazy from pkg.eff import X\n\n\ndef run():\n    return X\n";
    assert_eq!(reports(EFF, &[("pkg/helper.py", helper), ("pkg/target.py", target)]), common::natives(expected));
}

const HELPER_REPORT: &str = "pkg/helper.py:1:26 SMP318 pkg.eff";

// `lazy import pkg.eff` binds `pkg` to a load of `pkg` alone; only reading `eff` through it loads `pkg.eff`, even when
// an eager import has loaded `pkg` before.
#[test_case("lazy import pkg.eff\nY = pkg.eff.X\n", &[MAIN] ; "submodule_attribute")]
#[test_case("lazy import pkg.eff\nY = pkg.eff\n", &[MAIN] ; "submodule")]
#[test_case("lazy import pkg.eff\nY = 1 + pkg.eff.X\n", &[MAIN] ; "right_operand")]
#[test_case("lazy import pkg.eff\nY = pkg.eff.__dict__[\"X\"].real\n", &[MAIN, MAIN_UNPROVEN] ; "attribute_of_an_item_of_the_submodule")]
#[test_case("lazy import pkg.eff\nY = pkg\n", &[DOTTED] ; "package")]
#[test_case("lazy import pkg.eff\nY = pkg.side\n", &[DOTTED] ; "other_submodule")]
#[test_case("import pkg\nlazy import pkg.eff\nY = pkg.eff.X\n", &[MAIN] ; "submodule_after_the_package")]
#[test_case("import pkg\nlazy import pkg.eff\nY = pkg\n", &[DOTTED_SECOND] ; "package_after_the_package")]
#[test_case(
    "import pkg.other\nlazy import pkg.eff\nprint(pkg.other.LOG)\n", &[DOTTED_SECOND] ; "other_submodule_loaded_before"
)]
fn dotted_import_read(target: &str, expected: &[&str]) {
    assert_eq!(reports(EFF, &[("pkg/target.py", target)]), common::natives(expected));
}

const DOTTED: &str = "pkg/target.py:1:13 SMP318 pkg.eff";
const DOTTED_SECOND: &str = "pkg/target.py:2:13 SMP318 pkg.eff";

// Reading `pkg.sub` loads `pkg.sub` but not `pkg.sub.deep`.
#[test_case("Y = pkg.sub.deep.X\n", &[MAIN] ; "deepest")]
#[test_case("Y = pkg.sub\n", &["pkg/target.py:1:13 SMP318 pkg.sub.deep"] ; "middle")]
fn deeper_dotted_import_read(body: &str, expected: &[&str]) {
    let files = [
        ("pkg/sub/__init__.py", ""),
        ("pkg/sub/deep.py", EFF),
        ("pkg/target.py", &format!("lazy import pkg.sub.deep\n{body}")),
    ];
    assert_eq!(reports("", &files), common::natives(expected));
}

// An alias or a from-import binds the submodule itself, whose first read loads it.
#[test_case("lazy import pkg.eff as eff\nY = eff\n" ; "alias")]
#[test_case("lazy from pkg import eff\nY = eff\n" ; "from_import")]
fn submodule_bound_whole(target: &str) {
    assert_eq!(reports(EFF, &[("pkg/target.py", target)]), [MAIN]);
}
