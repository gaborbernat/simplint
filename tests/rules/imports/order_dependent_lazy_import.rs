use test_case::test_case;

use super::fixtures::{FENCE, GUARDED_TARGET, IMPL, SHAPES_SUBMODULE};
use super::{LAZY_PYPROJECT, lazy_reports, lazy_rows, order_dependent};
use crate::common;

// The reports of `order-dependent-lazy-import` on `files` beside the package `pkg` with a class in `pkg.dep`.
fn order_reports(settings: &str, files: &[(&str, &str)]) -> Vec<String> {
    let pyproject = format!("{LAZY_PYPROJECT}{settings}");
    let base =
        [("pyproject.toml", pyproject.as_str()), ("pkg/__init__.py", ""), ("pkg/dep.py", "class Base:\n    pass\n")];
    let root = common::project(&[&base[..], files].concat());
    lazy_reports(root.path(), "SMP320", &["--no-cache"])
}

// `pkg/target.py` after `order-dependent-lazy-import` fixes it.
fn order_fixed(target: &str) -> String {
    let root =
        common::project(&[("pyproject.toml", LAZY_PYPROJECT), ("pkg/__init__.py", ""), ("pkg/target.py", target)]);
    common::check(root.path(), &["--fix", "--unsafe-fixes", "--no-cache", "--select", "SMP320"]);
    common::read(root.path(), "pkg/target.py")
}

// `pkg/target.py` with a lazy import of `pkg.dep` a function reads, and `body` from its second line.
fn order_target(settings: &str, body: &str) -> Vec<String> {
    let target = format!("lazy import pkg.dep\n{body}\n\ndef use():\n    return pkg.dep\n");
    order_reports(settings, &[("pkg/target.py", &target)])
}

const ONE: &str = "This import waits for its first use, and the module's own code depends on when that is";
const MODULE: &str =
    "This module's lazy import waits for its first use, and the module's own code depends on when that is";
const BOTH: &str =
    "This module's 2 lazy imports wait for their first use, and the module's own code depends on when that is";
const DEFERRED_ERROR: &str = "This import waits for its first use, and so does the `ImportError` it may raise";

const ANY_CODE: &str = "on code that may read any name";
const ANY_MODULE: &str = "uses `sys.modules` beyond a literal key, so it may see any module";
const ANY_SUBCLASS: &str = "whose subclasses any import may define";
const ANY_HOOK: &str = "which each deferred import calls when it loads";
const ANY_ROOT: &str = "which can move any module out of reach";
const WHOLE: &str = "as a whole, which holds every lazy name";

#[test_case("\n\ndef run(code):\n    exec(code)\n", &format!("line 5 calls `exec` {ANY_CODE}") ; "exec_in_a_function")]
#[test_case("\nexec(\"eval(code)\")\n", &format!("line 3 calls `exec` {ANY_CODE}") ; "exec_of_a_literal_that_runs_code")]
#[test_case("\nRUN = lambda code: exec(code)\n", &format!("line 3 calls `exec` {ANY_CODE}") ; "exec_in_a_lambda")]
#[test_case("\n\ndef run(code):\n    return eval(code)\n", &format!("line 5 calls `eval` {ANY_CODE}") ; "eval_of_a_name")]
#[test_case(
    "\nVALUE = eval(\"exec('X = 1')\")\n",
    &format!("line 3 calls `eval` {ANY_CODE}")
    ; "eval_of_a_literal_that_runs_code"
)]
#[test_case(
    "\n\nclass Holder:\n    def __del__(self):\n        self.hook()\n",
    "line 5 defines `Holder.__del__`, which calls code that may read any name"
    ; "finalizer_calling_an_attribute"
)]
#[test_case(
    "\n\nclass Holder(object):\n    def __del__(self):\n        self.hook()\n",
    "line 5 defines `Holder.__del__`, which calls code that may read any name"
    ; "finalizer_calling_an_attribute_of_an_object"
)]
#[test_case(
    "\n\nclass Base:\n    pass\n\n\nclass Mixin(Base):\n    pass\n\n\nclass Holder(Base, Mixin):\n    def __del__(self):\n        \
     self.hook()\n",
    "line 13 defines `Holder.__del__`, which calls code that may read any name"
    ; "finalizer_calling_an_attribute_no_base_here_defines"
)]
#[test_case(
    "\n\nclass Holder:\n    def __del__(self, hook=print):\n        hook = self.hook\n        hook()\n",
    "line 5 defines `Holder.__del__`, which calls code that may read any name"
    ; "finalizer_calling_a_rebound_parameter"
)]
#[test_case(
    "\n\nclass Holder:\n    def __del__(self, hook):\n        hook()\n",
    "line 5 defines `Holder.__del__`, which calls code that may read any name"
    ; "finalizer_calling_a_parameter_without_default"
)]
#[test_case(
    "\n\nclass Outer:\n    class Inner:\n        def __del__(self):\n            cleanup()\n",
    "line 6 defines `Outer.Inner.__del__`, which calls code that may read any name"
    ; "finalizer_calling_an_unknown_name"
)]
#[test_case(
    "\n\nclass Holder:\n    def __del__(self):\n        Holder()\n",
    "line 5 defines `Holder.__del__`, which calls code that may read any name"
    ; "finalizer_building_an_own_class"
)]
#[test_case(
    "\n\ndef make():\n    class Holder:\n        def __del__(self):\n            cleanup()\n",
    "line 6 defines `Holder.__del__`, which calls code that may read any name"
    ; "finalizer_of_a_class_in_a_function"
)]
#[test_case(
    "\nfor name, _ in ((\"json\", 1),):\n    globals()[name]\n",
    "line 4 reads `globals()` by a computed key, which may be any lazy name"
    ; "globals_keyed_by_a_loop_unpacking_its_items"
)]
#[test_case(
    "\nfor name in (\"json\", NAME):\n    globals()[name]\n",
    "line 4 reads `globals()` by a computed key, which may be any lazy name"
    ; "globals_keyed_by_a_loop_over_a_computed_item"
)]
#[test_case("import sys\n\nMODULES = dict(sys.modules)\n", &format!("line 4 {ANY_MODULE}") ; "sys_modules_passed")]
#[test_case("from sys import modules\n\nmodules.clear()\n", &format!("line 4 {ANY_MODULE}") ; "sys_modules_imported")]
#[test_case(
    "import sys\n\n\ndef find(name):\n    return sys.modules[name]\n",
    &format!("line 6 {ANY_MODULE}")
    ; "sys_modules_computed_key"
)]
#[test_case(
    "import sys\n\n\ndef drop(name):\n    sys.modules.pop(name)\n",
    &format!("line 6 {ANY_MODULE}")
    ; "sys_modules_method_with_a_computed_key"
)]
#[test_case(
    "import sys\n\nNAMES = sys.modules[__name__].__dict__\n",
    &format!("line 4 uses the module's `__dict__` {WHOLE}")
    ; "own_namespace_dict"
)]
#[test_case(
    "import sys\n\nNAMES = vars(sys.modules[__name__])\n",
    &format!("line 4 uses `vars()` on the module {WHOLE}")
    ; "vars_of_the_module"
)]
#[test_case(
    "\n\ndef walk(cls):\n    return cls.__subclasses__()\n",
    &format!("line 5 calls `cls.__subclasses__()`, {ANY_SUBCLASS}")
    ; "subclasses_of_a_parameter"
)]
#[test_case(
    "from json import JSONDecoder\n\nDECODERS = JSONDecoder.__subclasses__()\n",
    &format!("line 4 calls `json.JSONDecoder.__subclasses__()`, {ANY_SUBCLASS}")
    ; "subclasses_of_a_class_outside_the_run"
)]
#[test_case(
    "import json\n\nDECODERS = json.JSONDecoder.__subclasses__()\n",
    &format!("line 4 calls `json.JSONDecoder.__subclasses__()`, {ANY_SUBCLASS}")
    ; "subclasses_of_an_attribute"
)]
#[test_case(
    "import builtins\n\n\ndef install(hook):\n    builtins.__import__ = hook\n",
    &format!("line 6 sets `builtins.__import__`, {ANY_HOOK}")
    ; "import_hook_set"
)]
#[test_case(
    "import builtins\n\n\ndef remove():\n    del builtins.__import__\n",
    &format!("line 6 deletes `builtins.__import__`, {ANY_HOOK}")
    ; "import_hook_deleted"
)]
#[test_case(
    "import builtins\n\n\ndef install(hook):\n    setattr(builtins, \"__import__\", hook)\n",
    &format!("line 6 sets `builtins.__import__`, {ANY_HOOK}")
    ; "import_hook_setattr"
)]
#[test_case(
    "import builtins\n\n\ndef remove():\n    delattr(builtins, \"__import__\")\n",
    &format!("line 6 deletes `builtins.__import__`, {ANY_HOOK}")
    ; "import_hook_delattr"
)]
#[test_case(
    "import os\n\n\ndef jail(path):\n    os.chroot(path)\n",
    &format!("line 6 uses `os.chroot`, {ANY_ROOT}")
    ; "chroot_call"
)]
#[test_case("from os import chroot\n\nENTER = chroot\n", &format!("line 4 uses `os.chroot`, {ANY_ROOT}") ; "chroot_imported")]
#[test_case("import posix\n\nENTER = posix.chroot\n", &format!("line 4 uses `posix.chroot`, {ANY_ROOT}") ; "posix_chroot")]
#[test_case(
    "\n\ndef lookup(name):\n    return globals()[name]\n",
    "line 5 reads `globals()` by a computed key, which may be any lazy name"
    ; "globals_in_a_function"
)]
#[test_case(
    "\nfor name in NAMES:\n    globals()[name]\n",
    "line 4 reads `globals()` by a computed key, which may be any lazy name"
    ; "globals_keyed_by_a_loop_over_a_name"
)]
#[test_case("\nNAMES = locals()\n", &format!("line 3 uses `locals()` {WHOLE}") ; "locals_at_module_level")]
#[test_case("\nNAMES = vars()\n", &format!("line 3 uses `vars()` {WHOLE}") ; "vars_at_module_level")]
#[test_case(
    "\nVALUES = [value for value in globals().values()]\n",
    &format!("line 3 uses `globals()` {WHOLE}")
    ; "globals_values_iterated"
)]
#[test_case(
    "\nfor name, value in globals().items():\n    pass\n",
    &format!("line 3 uses `globals()` {WHOLE}")
    ; "globals_items_iterated"
)]
#[test_case("\nNAMES = {**globals()}\n", &format!("line 3 uses `globals()` {WHOLE}") ; "globals_unpacked_as_a_mapping")]
#[test_case("\nglobals().update(X=1)\n", &format!("line 3 uses `globals()` {WHOLE}") ; "globals_updated")]
#[test_case("\nNAMES = dict(globals())\n", &format!("line 3 uses `globals()` {WHOLE}") ; "globals_passed_on")]
#[test_case(
    "\nexec(A)\nexec(B)\nexec(C)\nexec(D)\nexec(E)\nexec(F)\n",
    &format!(
        "line 3 calls `exec` {ANY_CODE}; line 4 calls `exec` {ANY_CODE}; line 5 calls `exec` {ANY_CODE}; line 6 calls \
         `exec` {ANY_CODE}; line 7 calls `exec` {ANY_CODE} (+1 more)"
    )
    ; "more_than_five"
)]
fn order_dependent_lazy_import_reports(body: &str, entries: &str) {
    assert_eq!(order_target("", body), [order_dependent("pkg/target.py:1:1-1:1", MODULE, "pkg.target", entries)]);
}

#[test_case("" ; "plain")]
#[test_case("\nVALUE = eval(\"1 + 1\")\n" ; "eval_of_a_literal")]
#[test_case("\nVALUE = eval()\n" ; "eval_without_arguments")]
#[test_case("\nVALUE = eval(\"X = 1\")\n" ; "eval_of_a_literal_statement")]
#[test_case("\nexec(\"X = 1\")\n" ; "exec_of_a_literal_reading_no_deferred_name")]
#[test_case("\nexec(\"X = (\")\n" ; "exec_of_a_literal_that_does_not_parse")]
#[test_case("\n\nclass Outer:\n    class Inner:\n        def __del__(self):\n            pass\n" ; "finalizer_reading_nothing")]
#[test_case("import sys\n\nJSON = sys.modules[\"json\"]\n" ; "sys_modules_read_of_another_module")]
#[test_case("import sys\n\n\ndef drop():\n    sys.modules.pop(\"json\")\n" ; "sys_modules_pop_of_another_module")]
#[test_case("import sys\n\nsys.modules[\"alias\"] = sys\n" ; "sys_modules_store_of_another_module")]
#[test_case("import sys\n\ndel sys.modules[\"json\"]\n" ; "sys_modules_delete_of_another_module")]
#[test_case("import sys\n\nME = sys.modules.get(__name__)\n" ; "sys_modules_get_of_the_own_entry")]
#[test_case("from pkg.dep import Base\n\nPLUGINS = Base.__subclasses__()\n" ; "subclasses_of_a_class_no_module_extends")]
#[test_case("\n\ndef names():\n    return locals()\n" ; "locals_in_a_function")]
#[test_case("\n\nclass Names:\n    NAMES = locals()\n" ; "locals_in_a_class_body")]
#[test_case("\nglobals()\n" ; "globals_dropped")]
#[test_case("\nNAME = globals()[\"__name__\"]\n" ; "globals_keyed_by_another_name")]
#[test_case("\nglobals()[\"X\"] = 1\n" ; "globals_stored_by_another_name")]
#[test_case("\nHAS = \"pkg\" not in globals()\n" ; "globals_probed_for_a_deferred_name")]
#[test_case("\nNAMES = [name for name in globals()]\n" ; "globals_keys_in_a_comprehension")]
#[test_case("\nfor name in globals():\n    pass\n" ; "globals_keys_in_a_loop")]
#[test_case("\nNAMES = sorted({*globals(), \"extra\"})\n" ; "globals_keys_unpacked")]
#[test_case("\nNAMES = set(globals()) | set(globals().keys())\n" ; "globals_keys_as_a_set")]
#[test_case("\nCOUNT = len(vars())\n" ; "vars_counted")]
#[test_case("\nEMPTY = frozenset()\nNAMES = globals().keys()\n" ; "key_builtin_without_an_argument")]
#[test_case("\nX = globals().setdefault(\"X\", 1)\n" ; "globals_setdefault_of_another_name")]
#[test_case("\nNAMES = vars(object)\n" ; "vars_of_an_object")]
#[test_case("import sys\n\nPACKAGE = sys.modules[\"pkg\"]\n" ; "sys_modules_own_package")]
#[test_case("import sys\n\nME = sys.modules[\"pkg.target\"]\n" ; "sys_modules_own_module")]
#[test_case(
    "import sys\n\nLOADED = sys.modules[\"__main__\"], sys.modules[\"builtins\"], sys.modules[\"sys\"]\n"
    ; "sys_modules_interpreter_modules"
)]
#[test_case(
    "import sys\n\ntry:\n    JSON = sys.modules[\"json\"]\nexcept (KeyError, TypeError):\n    JSON = None\n"
    ; "sys_modules_read_catching_key_error"
)]
#[test_case("import sys\n\nif \"json\" in sys.modules:\n    JSON = sys.modules[\"json\"]\n" ; "sys_modules_key_probed")]
#[test_case("import sys\n\nME = sys.modules[__name__]\n" ; "sys_modules_own_entry")]
#[test_case("import sys\n\nMODULES = sys.modules\n" ; "sys_modules_bare_read")]
#[test_case("\n\ndef __del__():\n    pass\n" ; "module_level_finalizer")]
#[test_case("\n\nclass Holder:\n    __del__ = print\n" ; "finalizer_bound_by_assignment")]
#[test_case("\nWALK = object.__subclasses__\n" ; "subclasses_not_called")]
#[test_case("\n\ndef chroot(path):\n    return path\n\n\nchroot(\"/\")\n" ; "own_chroot")]
#[test_case("\n\ndef exec(code):\n    return code\n\n\nexec(\"x\")\n" ; "own_exec")]
#[test_case("import builtins\n\nHOOK = builtins.__import__\n" ; "import_hook_read")]
#[test_case("import builtins\n\nsetattr(builtins, \"open\", print)\n" ; "other_builtin_set")]
#[test_case("lazy import json\n" ; "unread_import")]
fn order_dependent_lazy_import_leaves(body: &str) {
    assert_eq!(order_target("", body), Vec::<String>::new());
}

#[test]
fn order_dependent_lazy_import_leaves_an_eager_import() {
    let reports = order_reports("", &[("pkg/target.py", "import pkg.dep\n\nexec(\"x\")\n")]);
    assert_eq!(reports, Vec::<String>::new());
}

#[test]
fn order_dependent_lazy_import_reports_once_per_detector_on_the_first_import() {
    let target = "lazy import json\nlazy import csv\n\nexec(A)\nNAMES = locals()\nexec(B)\n\n\ndef use():\n    \
                  return json, csv\n";
    let at = "pkg/target.py:1:1-1:1";
    assert_eq!(
        order_reports("", &[("pkg/target.py", target)]),
        [
            order_dependent(
                at,
                BOTH,
                "pkg.target",
                &format!("line 4 calls `exec` {ANY_CODE}; line 6 calls `exec` {ANY_CODE}")
            ),
            order_dependent(at, BOTH, "pkg.target", &format!("line 5 uses `locals()` {WHOLE}"))
        ]
    );
}

// A report for the whole module starts at line 1, so a `# noqa` on the import line, where the report once landed, leaves
// it, while one on line 1 or a file-level directive silences it.
#[test_case("\"\"\"Runner.\"\"\"\n\nlazy import json  # noqa\n", &["pkg/target.py:1:1-1:1"] ; "noqa_on_the_import_line")]
#[test_case("\"\"\"Runner.\"\"\"  # noqa: SMP320 runs plugins\n\nlazy import json\n", &[] ; "noqa_on_line_one")]
#[test_case("# ruff: noqa: SMP320\n\nlazy import json\n", &[] ; "file_level_noqa")]
#[test_case("# ruff: file-ignore[SMP320]\n\nlazy import json\n", &[] ; "file_level_ignore")]
fn order_dependent_lazy_import_reports_the_whole_module_at_its_start(head: &str, at: &[&str]) {
    let target = format!("{head}\nexec(A)\n\n\ndef use():\n    return json\n");
    let expected: Vec<String> = at
        .iter()
        .map(|at| order_dependent(at, MODULE, "pkg.target", &format!("line 5 calls `exec` {ANY_CODE}")))
        .collect();
    assert_eq!(order_reports("", &[("pkg/target.py", &target)]), expected);
}

#[test]
fn order_dependent_lazy_import_fix_removes_every_lazy_keyword() {
    let target = "lazy import json\nlazy import csv\n\nexec(A)\n\n\ndef use():\n    return json, csv\n";
    assert_eq!(order_fixed(target), "import json\nimport csv\n\nexec(A)\n\n\ndef use():\n    return json, csv\n");
}

#[test]
fn order_dependent_lazy_import_reports_an_import_lazy_modules_lists() {
    let target = "__lazy_modules__ = [\"json\"]\n\nimport json\n\n\ndef dump(code):\n    exec(code)\n    return json\n";
    let reports = order_reports("", &[("pkg/target.py", target)]);
    let entries = format!("line 7 calls `exec` {ANY_CODE}");
    assert_eq!(reports, [order_dependent("pkg/target.py:1:1-1:1", MODULE, "pkg.target", &entries)]);
}

// The reports on `pkg/target.py` with lazy imports of `json` and `csv`, both read, and `body` from its third line.
fn order_pair(body: &str) -> Vec<String> {
    let target = format!("lazy import json\nlazy import csv\n{body}\n\ndef use():\n    return json, csv\n");
    order_reports("", &[("pkg/target.py", &target)])
}

#[test_case("\nJSON = globals()[\"json\"]\n", "line 4 reads this name through `globals()`" ; "globals_keyed")]
#[test_case("\nJSON = globals().get(\"json\")\n", "line 4 reads this name through `globals()`" ; "globals_get")]
#[test_case("\nglobals()[\"json\"] = None\n", "line 4 reads this name through `globals()`" ; "globals_stored")]
#[test_case("\nJSON = locals()[\"json\"]\n", "line 4 reads this name through `locals()`" ; "locals_keyed")]
#[test_case(
    "\nfor name in (\"json\", \"os\"):\n    globals()[name]\n",
    "line 5 reads this name through `globals()`"
    ; "globals_keyed_by_a_loop_over_literals"
)]
#[test_case(
    "\nFOUND = [globals().get(name) for name in [\"json\"]]\n",
    "line 4 reads this name through `globals()`"
    ; "globals_keyed_in_a_comprehension_over_literals"
)]
#[test_case(
    "\nFOUND = {name: globals()[name] for name in {\"json\"}}\n",
    "line 4 reads this name through `globals()`"
    ; "globals_keyed_in_a_dict_comprehension_over_literals"
)]
#[test_case(
    "\nFOUND = {globals()[name] for name in [\"json\"]}\n",
    "line 4 reads this name through `globals()`"
    ; "globals_keyed_in_a_set_comprehension_over_literals"
)]
#[test_case(
    "\nFOUND = next(globals()[name] for name in [\"json\"])\n",
    "line 4 reads this name through `globals()`"
    ; "globals_keyed_in_a_generator_over_literals"
)]
#[test_case(
    "import sys\n\nJSON = vars(sys.modules[__name__])[\"json\"]\n",
    "line 5 reads this name through `vars()` on the module"
    ; "vars_of_the_module_keyed"
)]
#[test_case("import sys\n\nJSON = sys.modules[\"json\"]\n", "line 5 reads `json` from `sys.modules`" ; "sys_modules_read")]
#[test_case("import sys\n\nJSON = sys.modules.get(\"json\")\n", "line 5 reads `json` from `sys.modules`" ; "sys_modules_get")]
#[test_case(
    "import sys\n\nLOADED = \"json\" in sys.modules\n",
    "line 5 tests for `json` in `sys.modules`"
    ; "sys_modules_probe"
)]
#[test_case(
    "import sys\n\n\ndef drop():\n    sys.modules.pop(\"json\")\n",
    "line 7 changes the `json` entry of `sys.modules`"
    ; "sys_modules_pop_in_a_function"
)]
#[test_case("import sys\n\ndel sys.modules[\"json\"]\n", "line 5 changes the `json` entry of `sys.modules`" ; "sys_modules_delete")]
#[test_case("import sys\n\nsys.modules[\"json\"] = sys\n", "line 5 changes the `json` entry of `sys.modules`" ; "sys_modules_store")]
#[test_case(
    "import sys\n\ntry:\n    JSON = sys.modules[\"json\"]\nexcept LookupError:\n    JSON = None\n",
    "line 6 reads `json` from `sys.modules`"
    ; "sys_modules_read_another_handler_catches"
)]
#[test_case(
    "import sys\n\ntry:\n    JSON = sys.modules[\"json\"]\nexcept:\n    JSON = None\n",
    "line 6 reads `json` from `sys.modules`"
    ; "sys_modules_read_a_bare_handler_catches"
)]
#[test_case(
    "\n\nclass Holder:\n    def __del__(self):\n        print(json)\n",
    "line 6 defines `Holder.__del__`, which reads this name"
    ; "finalizer_reading_the_name"
)]
#[test_case(
    "\n\nclass Holder:\n    def __del__(self):\n        self.close()\n\n    def close(self):\n        return json\n",
    "line 6 defines `Holder.__del__`, which reads this name"
    ; "finalizer_calling_a_method"
)]
#[test_case(
    "\n\ndef close():\n    close()\n    return json\n\n\nclass Holder:\n    def __del__(self):\n        close()\n        close()\n",
    "line 11 defines `Holder.__del__`, which reads this name"
    ; "finalizer_calling_an_own_function"
)]
#[test_case(
    "\n\ndef _release():\n    return json\n\n\nclass Holder:\n    def __del__(self, _release=_release):\n        _release()\n",
    "line 10 defines `Holder.__del__`, which reads this name"
    ; "finalizer_calling_an_own_function_by_its_default"
)]
#[test_case(
    "\n\nclass Base:\n    def close(self):\n        return json\n\n\nclass Holder(Base):\n    def __del__(self):\n        \
     self.close()\n",
    "line 11 defines `Holder.__del__`, which reads this name"
    ; "finalizer_calling_a_method_of_a_base_here"
)]
#[test_case("\nexec(\"print(json)\")\n", "line 4 calls `exec` on code that reads this name" ; "exec_of_a_literal")]
#[test_case("\nVALUE = eval(\"json.dumps(1)\")\n", "line 4 calls `eval` on code that reads this name" ; "eval_of_a_literal")]
fn order_dependent_lazy_import_reports_the_import_concerned(body: &str, entry: &str) {
    assert_eq!(order_pair(body), [order_dependent("pkg/target.py:1:1-1:17", ONE, "pkg.target", entry)]);
}

#[test_case("\nNAME = globals()[\"__name__\"]\n" ; "globals_keyed_by_another_name")]
#[test_case("\nfor name in (\"os\",):\n    globals()[name]\n" ; "globals_keyed_by_a_loop_over_other_names")]
#[test_case("import sys\n\nDECODER = sys.modules[\"json.decoder\"]\n" ; "sys_modules_read_of_a_submodule")]
#[test_case(
    "\n\nclass Holder:\n    def __del__(self, json=None):\n        print(json)\n"
    ; "finalizer_reading_its_parameter"
)]
#[test_case(
    "import os\n\n\nclass Holder:\n    def __del__(self):\n        self.file.close()\n        os.remove(self.path)\n        super().__del__()\n"
    ; "finalizer_calling_other_modules"
)]
#[test_case(
    "import contextlib\nimport os\nimport sys\n\n\nclass Lock:\n    def __del__(\n        self, _getpid=os.getpid, \
     _is_finalizing=sys.is_finalizing, _suppress=contextlib.suppress\n    ):\n        if _getpid() and not \
     _is_finalizing():\n            with _suppress(Exception):\n                self.release()\n\n    def release(self):\n        \
     pass\n"
    ; "finalizer_calling_defaults_bound_at_definition"
)]
#[test_case(
    "\n\nclass Holder:\n    def __del__(self, _dumps=json.dumps):\n        _dumps(1)\n"
    ; "finalizer_calling_a_default_the_import_binds"
)]
#[test_case(
    "from io import FileIO\n\n\nclass Namespace(FileIO):\n    def __del__(self):\n        self.close()\n"
    ; "finalizer_calling_a_method_the_standard_library_defines"
)]
#[test_case(
    "from pkg.base import Base\n\n\nclass Holder(Base):\n    def __del__(self):\n        self.close()\n"
    ; "finalizer_calling_a_method_another_module_defines"
)]
#[test_case(
    "from ._shutdown import defer\n\n\nclass Holder:\n    def __del__(self):\n        defer(self)\n"
    ; "finalizer_calling_a_relative_import"
)]
fn order_dependent_lazy_import_leaves_the_imports_not_concerned(body: &str) {
    assert_eq!(order_pair(body), Vec::<String>::new());
}

#[test]
fn order_dependent_lazy_import_reports_a_detector_once_when_it_concerns_every_import() {
    let body = "\nJSON = globals()[\"json\"]\nNAMES = globals()\n";
    let entries = format!("line 5 uses `globals()` {WHOLE}");
    assert_eq!(order_pair(body), [order_dependent("pkg/target.py:1:1-1:1", BOTH, "pkg.target", &entries)]);
}

#[test]
fn order_dependent_lazy_import_fix_removes_the_lazy_keyword_of_the_import_concerned() {
    let target =
        "lazy import json\nlazy import csv\n\nJSON = globals()[\"json\"]\n\n\ndef use():\n    return json, csv\n";
    let fixed = "import json\nlazy import csv\n\nJSON = globals()[\"json\"]\n\n\ndef use():\n    return json, csv\n";
    assert_eq!(order_fixed(target), fixed);
}

const PLUGIN: (&str, &str) = ("pkg/plugin.py", "from pkg.dep import Base\n\n\nclass Plugin(Base):\n    pass\n");
const LOCAL_PLUGIN: (&str, &str) =
    ("pkg/plugin.py", "from pkg.target import Base\n\n\nclass Plugin(Base):\n    pass\n");

#[test_case(
    &[PLUGIN, ("pkg/target.py", "from pkg.dep import Base\nlazy import pkg.plugin\nlazy import json\n\nPLUGINS = Base.__subclasses__()\n\n\ndef use():\n    return pkg.plugin, json\n")],
    &["pkg/target.py:2:1-2:23", "line 5 calls `pkg.dep.Base.__subclasses__()`"]
    ; "imported_class"
)]
#[test_case(
    &[LOCAL_PLUGIN, ("pkg/target.py", "lazy import pkg.plugin\nlazy import json\n\n\nclass Base:\n    pass\n\n\nPLUGINS = Base.__subclasses__()\n\n\ndef use():\n    return pkg.plugin, json\n")],
    &["pkg/target.py:1:1-1:23", "line 9 calls `pkg.target.Base.__subclasses__()`"]
    ; "own_class"
)]
#[test_case(
    &[LOCAL_PLUGIN, ("pkg/target.py", "lazy import pkg.plugin\nlazy import json\n\n\nclass Base:\n    @classmethod\n    def plugins(cls):\n        return cls.__subclasses__()\n\n\ndef use():\n    return pkg.plugin, json\n")],
    &["pkg/target.py:1:1-1:23", "line 8 calls `pkg.target.Base.__subclasses__()`"]
    ; "receiver_of_a_class_method"
)]
fn order_dependent_lazy_import_reports_the_import_defining_a_subclass(files: &[(&str, &str)], expected: &[&str; 2]) {
    let entry = format!("{}, which misses the subclasses this import defines", expected[1]);
    assert_eq!(order_reports("", files), [order_dependent(expected[0], ONE, "pkg.target", &entry)]);
}

const ORDER_EXEC: &str = "\n\ndef run(code):\n    exec(code)\n";
const ORDER_LOCALS: &str = "\nNAMES = locals()\n";
const ORDER_SUBCLASSES: &str = "from json import JSONDecoder\n\nDECODERS = JSONDecoder.__subclasses__()\n";
const ORDER_FINALIZER: &str =
    "\n\nclass Outer:\n    class Inner:\n        def __del__(self):\n            print(pkg)\n";

#[test_case(ORDER_EXEC, "ignore::hidden-code" ; "hidden_code_family")]
#[test_case(ORDER_EXEC, "ignore::exec-call" ; "exec_call")]
#[test_case(ORDER_EXEC, "ignore::SMP320:pkg.target" ; "printed_entry")]
#[test_case(ORDER_EXEC, "ignore::order-dependent-lazy-import" ; "rule_name")]
#[test_case(ORDER_EXEC, "ignore:::pkg.*" ; "importing_module")]
#[test_case(ORDER_LOCALS, "ignore::import-order" ; "import_order_family")]
#[test_case(ORDER_LOCALS, "ignore::namespace-dict-access" ; "namespace_dict_access")]
#[test_case(ORDER_SUBCLASSES, "ignore:json.*:subclasses-access" ; "subclasses_access_glob")]
#[test_case(ORDER_FINALIZER, "ignore:pkg.target.Outer.*:custom-finalizer" ; "custom_finalizer_glob")]
fn order_dependent_lazy_import_selector_ignores(body: &str, entry: &str) {
    let settings = format!("[tool.simplint.imports]\nfilter-lazy-effects = [\"{entry}\"]\n");
    assert_eq!((order_target("", body).len(), order_target(&settings, body)), (1, Vec::<String>::new()));
}

// The module glob of an importing-module hazard matches the module whose code depends on the load, not the import.
#[test_case("ignore:::pkg.dep" ; "imported_module")]
#[test_case("ignore::SMP318:pkg.target" ; "other_rule")]
#[test_case("ignore::process-call" ; "other_detector")]
fn order_dependent_lazy_import_keeps_what_an_entry_does_not_match(entry: &str) {
    let settings = format!("[tool.simplint.imports]\nfilter-lazy-effects = [\"{entry}\"]\n");
    let entries = format!("line 5 calls `exec` {ANY_CODE}");
    let expected = order_dependent("pkg/target.py:1:1-1:1", MODULE, "pkg.target", &entries);
    assert_eq!(order_target(&settings, ORDER_EXEC), [expected]);
}

#[test]
fn order_dependent_lazy_import_reports_a_lazy_import_a_guarded_module_holds() {
    let test = "\"\"\"Without the optional dependency.\"\"\"\ntry:\n    import pkg.plugin\nexcept ImportError:\n    pkg = None\n";
    let plugin = "lazy import thirdparty\nlazy import json\nlazy import pkg.dep\n\n\ndef run():\n    return thirdparty, \
                  json, pkg.dep\n";
    let reports = order_reports("", &[("tests/test_no_dep.py", test), ("pkg/plugin/__init__.py", plugin)]);
    let expected = order_dependent(
        "pkg/plugin/__init__.py:1:1-1:23",
        DEFERRED_ERROR,
        "thirdparty",
        "`tests/test_no_dep.py:3` imports `pkg.plugin` expecting `ImportError`; this lazy import no longer raises \
         there",
    );
    assert_eq!(reports, [expected]);
}

#[test_case("try:\n    import numpy\nexcept ImportError:\n    numpy = None\n", 2 ; "import_error")]
#[test_case("try:\n    import numpy\nexcept ModuleNotFoundError:\n    numpy = None\n", 2 ; "module_not_found_error")]
#[test_case("try:\n    import numpy\nexcept:\n    numpy = None\n", 2 ; "bare_handler")]
#[test_case("try:\n    import numpy\nexcept Exception:\n    numpy = None\n", 2 ; "exception")]
#[test_case("try:\n    import numpy\nexcept (ValueError, ImportError):\n    numpy = None\n", 2 ; "tuple")]
#[test_case("import builtins\n\ntry:\n    import numpy\nexcept builtins.ImportError:\n    pass\n", 4 ; "dotted_class")]
#[test_case("try:\n    from numpy import linalg\nexcept ImportError:\n    linalg = None\n", 2 ; "from_import")]
#[test_case("import contextlib\n\nwith contextlib.suppress(ImportError):\n    import numpy\n", 4 ; "suppress")]
#[test_case("from contextlib import suppress\n\nwith suppress(ModuleNotFoundError):\n    import numpy\n", 4 ; "suppress_imported")]
#[test_case("class Compat:\n    try:\n        import numpy\n    except ImportError:\n        pass\n", 3 ; "class_body")]
#[test_case(
    "try:\n    import numpy\nexcept ImportError:\n    pass\nelse:\n    import os\nfinally:\n    import sys\n",
    2
    ; "try_with_else_and_finally"
)]
fn order_dependent_lazy_import_reports_a_lazy_import_of_a_guarded_module(compat: &str, line: usize) {
    let entries = format!(
        "`pkg/compat.py:{line}` imports `numpy` expecting `ImportError`; this lazy import raises it at first use \
         instead"
    );
    let expected = order_dependent("pkg/target.py:1:1-1:25", DEFERRED_ERROR, "numpy.linalg", &entries);
    assert_eq!(order_reports("", &[("pkg/compat.py", compat), GUARDED_TARGET]), [expected]);
}

#[test_case("try:\n    import numpy\nexcept ValueError:\n    pass\n" ; "other_class")]
#[test_case("try:\n    import numpy\nexcept (ValueError, KeyError):\n    pass\n" ; "tuple_of_other_classes")]
#[test_case("try:\n    import numpy\nexcept errors():\n    pass\n" ; "computed_class")]
#[test_case("try:\n    pass\nexcept ImportError:\n    import numpy\n" ; "import_in_the_handler")]
#[test_case("try:\n    def load():\n        import numpy\nexcept ImportError:\n    pass\n" ; "import_in_a_function")]
#[test_case("try:\n    from .... import numpy\nexcept ImportError:\n    pass\n" ; "relative_import_past_the_top")]
#[test_case("from contextlib import suppress\n\nwith suppress(KeyError):\n    import numpy\n" ; "suppress_of_another_class")]
#[test_case("import other\n\nwith other.suppress(ImportError):\n    import numpy\n" ; "suppress_of_another_module")]
#[test_case("with open(\"x\"):\n    import numpy\n" ; "other_context_manager")]
#[test_case("with factory()(ImportError):\n    import numpy\n" ; "computed_context_manager")]
#[test_case("with LOCK:\n    import numpy\n" ; "context_manager_not_called")]
#[test_case("try:\n    import json\nexcept ImportError:\n    pass\n" ; "standard_library_module")]
fn order_dependent_lazy_import_leaves_an_import_no_guard_covers(compat: &str) {
    assert_eq!(order_reports("", &[("pkg/compat.py", compat), GUARDED_TARGET]), Vec::<String>::new());
}

#[test]
fn order_dependent_lazy_import_leaves_a_guarded_module_of_the_project() {
    let compat = ("pkg/compat.py", "try:\n    import pkg.extra\nexcept ImportError:\n    pass\n");
    let target = ("pkg/target.py", "lazy import pkg.extra.sub\n\n\ndef use():\n    return pkg\n");
    let files = [compat, ("pkg/extra/__init__.py", ""), ("pkg/extra/sub.py", ""), target];
    assert_eq!(order_reports("", &files), Vec::<String>::new());
}

#[test_case(
    "lazy import numpy\n\n\ndef load():\n    try:\n        import numpy\n    except ImportError:\n        pass\n",
    6
    ; "guard_in_a_function"
)]
#[test_case("lazy import numpy\ntry:\n    import numpy\nexcept ImportError:\n    pass\n", 3 ; "guard_after_the_import")]
fn order_dependent_lazy_import_weighs_a_guard_of_its_own_file(target: &str, guard: usize) {
    let entries = format!(
        "`pkg/target.py:{guard}` imports `numpy` expecting `ImportError`; this lazy import raises it at first use instead"
    );
    assert_eq!(
        order_reports("", &[("pkg/target.py", target)]),
        [order_dependent("pkg/target.py:1:1-1:18", DEFERRED_ERROR, "numpy", &entries)]
    );
}

#[test_case("try:\n    import numpy\nexcept ImportError:\n    pass\nlazy import numpy\n" ; "guard_before_the_import")]
#[test_case(
    "try:\n    import numpy\nexcept ImportError:\n    pass\nlazy import numpy.linalg\n"
    ; "guard_of_the_package_before_the_import"
)]
fn order_dependent_lazy_import_leaves_a_guard_before_it_in_its_own_file(target: &str) {
    assert_eq!(order_reports("", &[("pkg/target.py", target)]), Vec::<String>::new());
}

#[test_case("\r" ; "carriage_returns")]
#[test_case("\r\n" ; "carriage_return_line_feeds")]
fn order_dependent_lazy_import_counts_guard_lines_at_any_line_ending(line_ending: &str) {
    let target =
        "lazy import numpy\ntry:\n    import numpy\nexcept ImportError:\n    pass\n".replace('\n', line_ending);
    let entries = "`pkg/target.py:3` imports `numpy` expecting `ImportError`; this lazy import raises it at first use \
                   instead";
    assert_eq!(
        order_reports("", &[("pkg/target.py", &target)]),
        [order_dependent("pkg/target.py:1:1-1:18", DEFERRED_ERROR, "numpy", entries)]
    );
}

#[test_case("ignore::deferred-import-error" ; "detector")]
#[test_case("ignore::raises" ; "family")]
#[test_case("ignore:numpy.*:deferred-import-error" ; "glob")]
#[test_case("ignore:::numpy.*" ; "imported_module")]
#[test_case("ignore::SMP320:numpy.linalg" ; "printed_entry")]
fn order_dependent_lazy_import_selector_ignores_a_deferred_import_error(entry: &str) {
    let settings = format!("[tool.simplint.imports]\nfilter-lazy-effects = [\"{entry}\"]\n");
    let files = [("pkg/compat.py", "try:\n    import numpy\nexcept ImportError:\n    pass\n"), GUARDED_TARGET];
    assert_eq!((order_reports("", &files).len(), order_reports(&settings, &files)), (1, Vec::<String>::new()));
}

#[test]
fn order_dependent_lazy_import_reports_a_deferred_import_error_alike_from_the_cache() {
    let root = common::project(&[
        ("pyproject.toml", LAZY_PYPROJECT),
        ("pkg/__init__.py", ""),
        ("pkg/compat.py", "try:\n    import numpy\nexcept ImportError:\n    pass\n"),
        GUARDED_TARGET,
    ]);
    let run = || lazy_reports(root.path(), "SMP320", &[]);
    let cold = run();
    assert_eq!((cold.len(), run()), (1, cold));
}

#[test_case(
    &[("lib/__init__.py", "lazy from . import shapes as shapelib\nfrom .shapes import shapes\n\n\ndef use():\n    return shapelib\n"), SHAPES_SUBMODULE],
    &["lib/__init__.py:1:1-1:38", "line 2 binds `shapes`, which this import then gets in place of the submodule", "lib.shapes"]
    ; "submodule_shadowed_by_a_later_import"
)]
#[test_case(
    &[("lib/__init__.py", "lazy from .fence import fence, make_rule\n\n\ndef use():\n    return fence, make_rule\n"), FENCE],
    &["lib/__init__.py:1:1-1:41", "binds `fence`, which loading `lib.fence` replaces with the module", "lib.fence"]
    ; "name_of_its_own_submodule"
)]
#[test_case(
    &[("lib/__init__.py", "lazy from lib.fence import make_rule as fence\n\n\ndef use():\n    return fence\n"), FENCE],
    &["lib/__init__.py:1:1-1:46", "binds `fence`, which loading `lib.fence` replaces with the module", "lib.fence"]
    ; "alias_named_as_its_submodule"
)]
#[test_case(
    &[("lib/__init__.py", "lazy from lib import shapes as shapelib\n\nshapes = None\n\n\ndef use():\n    return shapelib\n"), SHAPES_SUBMODULE],
    &["lib/__init__.py:1:1-1:40", "line 3 binds `shapes`, which this import then gets in place of the submodule", "lib.shapes"]
    ; "submodule_shadowed_by_a_later_assignment"
)]
#[test_case(
    &[("lib/__init__.py", "lazy from ._impl import run\n\ndel _impl\n"), IMPL],
    &["lib/__init__.py:1:1-1:28", "line 3 deletes `_impl`, which only loading `lib._impl` binds", "lib._impl"]
    ; "implicit_submodule_deleted"
)]
#[test_case(
    &[("lib/__init__.py", "lazy from ._impl import run\n\nNAME = _impl.__name__\n"), IMPL],
    &["lib/__init__.py:1:1-1:28", "line 3 reads `_impl`, which only loading `lib._impl` binds", "lib._impl"]
    ; "implicit_submodule_read"
)]
#[test_case(
    &[("lib/__init__.py", "lazy import lib._impl\n\ndel _impl\n"), IMPL],
    &["lib/__init__.py:1:1-1:22", "line 3 deletes `_impl`, which only loading `lib._impl` binds", "lib._impl"]
    ; "implicit_submodule_of_a_plain_import"
)]
fn order_dependent_lazy_import_reports_in_a_package(files: &[(&str, &str)], expected: &[&str; 3]) {
    assert_eq!(order_reports("", files), [order_dependent(expected[0], ONE, expected[2], expected[1])]);
}

// A package-structure hazard blames the submodule the import names, not the package whose code binds the name.
#[test_case("ignore:::lib._impl", &[] ; "submodule")]
#[test_case("ignore:::lib", &["line 3 deletes `_impl`, which only loading `lib._impl` binds"] ; "package")]
fn order_dependent_lazy_import_filters_a_package_hazard_by_its_submodule(entry: &str, entries: &[&str]) {
    let settings = format!("[tool.simplint.imports]\nfilter-lazy-effects = [\"{entry}\"]\n");
    let files = [("lib/__init__.py", "lazy from ._impl import run\n\ndel _impl\n"), IMPL];
    let expected: Vec<String> =
        entries.iter().map(|entries| order_dependent("lib/__init__.py:1:1-1:28", ONE, "lib._impl", entries)).collect();
    assert_eq!(order_reports(&settings, &files), expected);
}

#[test_case(
    &[("lib/__init__.py", "shapes = None\nlazy from . import shapes as shapelib\n\n\ndef use():\n    return shapelib\n"), SHAPES_SUBMODULE]
    ; "submodule_name_bound_before"
)]
#[test_case(&[("lib/__init__.py", "from ._impl import other\nlazy from ._impl import run\n\ndel _impl\n"), IMPL] ; "submodule_loaded_eagerly")]
#[test_case(&[("lib/__init__.py", "from . import _impl\nlazy from ._impl import run\n\ndel _impl\n"), IMPL] ; "submodule_bound_explicitly")]
#[test_case(&[("lib/__init__.py", ""), ("lib/mod.py", "lazy from ._impl import run\n\ndel _impl\n"), IMPL] ; "outside_the_package_init")]
#[test_case(&[("lib/__init__.py", "lazy from ._impl import run\n\n\ndef go():\n    return run()\n"), IMPL] ; "submodule_name_unused")]
#[test_case(&[("lib/__init__.py", "lazy from .fence import fence as fence_rule\n\n\ndef use():\n    return fence_rule\n"), FENCE] ; "submodule_name_aliased_away")]
#[test_case(&[("lib/__init__.py", "lazy from .rules.fence import fence\n\n\ndef use():\n    return fence\n"), ("lib/rules/__init__.py", ""), ("lib/rules/fence.py", "def fence():\n    pass\n")] ; "name_of_a_nested_submodule")]
#[test_case(&[("lib/__init__.py", "from .fence import fence\n\n\ndef use():\n    return fence\n"), FENCE] ; "eager_import_of_its_own_submodule")]
#[test_case(&[("lib/__init__.py", ""), ("lib/mod.py", "lazy from .fence import fence\n\n\ndef use():\n    return fence\n"), FENCE] ; "outside_the_package_init_of_its_own_submodule")]
fn order_dependent_lazy_import_leaves_in_a_package(files: &[(&str, &str)]) {
    assert_eq!(order_reports("", files), Vec::<String>::new());
}

// Each report of `order-dependent-lazy-import` as `row message`, on `files` beside the package `pkg`.
fn reports(files: &[(&str, &str)]) -> Vec<String> {
    let root = common::project(&[&[("pyproject.toml", LAZY_PYPROJECT), ("pkg/__init__.py", "")], files].concat());
    lazy_rows(root.path(), "SMP320", &["--no-cache"])
}

// The reports on `pkg/target.py` with lazy imports of `json` and `csv`, both read, and `body` from its third line.
fn pair(body: &str) -> Vec<String> {
    let target = format!("lazy import json\nlazy import csv\n{body}\n\ndef use():\n    return json, csv\n");
    reports(&[("pkg/target.py", &target)])
}

// A report on the first import of `pkg.target` for `entry`, which the filter entry of its `subject:detector` follows.
fn reported(lead: &str, entry: &str, kind: &str) -> String {
    order_dependent("1", lead, "pkg.target", &format!("{entry} `ignore:{kind}:pkg.target`"))
}

const THROUGH: &str = "line 4 reads this name through";

#[test_case(
    "import sys\nJSON = sys._getframe().f_globals[\"json\"]\n",
    &format!("{THROUGH} `sys._getframe().f_globals`")
    ; "frame_globals"
)]
#[test_case(
    "import sys\nJSON = sys._getframe(0).f_globals[\"json\"]\n",
    &format!("{THROUGH} `sys._getframe(0).f_globals`")
    ; "frame_globals_at_depth_zero"
)]
#[test_case(
    "import inspect\nJSON = inspect.currentframe().f_globals.get(\"json\")\n",
    &format!("{THROUGH} `inspect.currentframe().f_globals`")
    ; "current_frame_globals"
)]
#[test_case(
    "def f():\n    pass\nJSON = f.__globals__[\"json\"]\n",
    "line 5 reads this name through `f.__globals__`"
    ; "own_function_globals"
)]
#[test_case("read = globals\nJSON = read()[\"json\"]\n", &format!("{THROUGH} `globals()`") ; "globals_bound_to_a_name")]
#[test_case(
    "from builtins import globals as read\nJSON = read()[\"json\"]\n",
    &format!("{THROUGH} `globals()`")
    ; "globals_imported_as"
)]
#[test_case(
    "import builtins\nJSON = builtins.globals()[\"json\"]\n",
    &format!("{THROUGH} `globals()`")
    ; "globals_of_builtins"
)]
fn namespace_spelling_reported_on_the_import_it_reads(body: &str, entry: &str) {
    assert_eq!(pair(body), [reported(ONE, entry, ":namespace-dict-access")]);
}

#[test_case(
    "import sys\nNAMES = dict(sys._getframe().f_globals)\n",
    &format!("line 4 uses `sys._getframe().f_globals` {WHOLE}")
    ; "frame_globals_passed_on"
)]
#[test_case(
    "read = globals\nNAMES = dict(read())\n",
    &format!("line 4 uses `globals()` {WHOLE}")
    ; "globals_alias_passed_on"
)]
fn namespace_spelling_reported_for_the_module(body: &str, entry: &str) {
    assert_eq!(pair(body), [reported(BOTH, entry, ":namespace-dict-access")]);
}

#[test_case("import sys\nCALLER = sys._getframe(1).f_globals[\"json\"]\n" ; "caller_frame_globals")]
#[test_case(
    "import sys\nDEPTH = 0\nFRAME = sys._getframe(DEPTH).f_globals[\"json\"]\n"
    ; "frame_globals_at_a_named_depth"
)]
#[test_case("import sys\nFRAME = sys._getframe(depth=0).f_globals[\"json\"]\n" ; "frame_globals_by_keyword")]
#[test_case("import sys\nHAS = \"json\" in sys._getframe().f_globals\n" ; "frame_globals_probed")]
#[test_case("FRAME = None\nJSON = FRAME.f_globals[\"json\"]\n" ; "globals_of_an_unknown_frame")]
#[test_case("import os\nJSON = os.getcwd().f_globals[\"json\"]\n" ; "globals_of_another_call")]
#[test_case("def f(other):\n    return other.__globals__[\"json\"]\n" ; "globals_of_a_parameter")]
#[test_case("import os\nJSON = os.path.join.__globals__[\"json\"]\n" ; "globals_of_another_modules_function")]
#[test_case("read = dict\nJSON = read()[\"json\"]\n" ; "other_builtin_bound_to_a_name")]
fn namespace_spelling_left_alone(body: &str) {
    assert_eq!(pair(body), Vec::<String>::new());
}

// The reports on `pkg/target.py` with a lazy import of `pkg.plugin`, which subclasses `pkg.dep.Base`, and `body` from
// its third line.
fn walking(body: &str) -> Vec<String> {
    let target =
        format!("from pkg.dep import Base\nlazy import pkg.plugin\n{body}\n\ndef use():\n    return pkg.plugin\n");
    reports(&[
        ("pkg/dep.py", "class Base:\n    pass\n"),
        ("pkg/plugin.py", "from pkg.dep import Base\n\n\nclass Plugin(Base):\n    pass\n"),
        ("pkg/target.py", &target),
    ])
}

// Each lands on the import of the module that defines the subclass.
#[test_case("walk = Base.__subclasses__\nPLUGINS = walk()\n", 4 ; "bound_method_called")]
#[test_case("PLUGINS = getattr(Base, \"__subclasses__\")()\n", 3 ; "getattr_called")]
#[test_case("PLUGINS = getattr(Base, \"__subclasses__\", list)()\n", 3 ; "getattr_with_a_default_called")]
#[test_case("walk = getattr(Base, \"__subclasses__\")\nPLUGINS = walk()\n", 4 ; "getattr_bound_then_called")]
#[test_case("def run():\n    return walk()\n\n\nwalk = Base.__subclasses__\n", 4 ; "called_above_its_binding")]
fn subclasses_reached_indirectly_reported(body: &str, line: usize) {
    assert_eq!(walking(body), [walked(line)]);
}

// The report on the lazy import of `pkg.plugin` for the walk of `Base`'s subclasses at `line`.
fn walked(line: usize) -> String {
    let entries = format!(
        "line {line} calls `pkg.dep.Base.__subclasses__()`, which misses the subclasses this import defines \
         `ignore:pkg.dep.Base:subclasses-access:pkg.target`"
    );
    order_dependent("2", ONE, "pkg.target", &entries)
}

// A stub beside the module that defines the walked class leaves its source the module's file, and a package beside a
// module of the same name is what Python imports, so the subclasses walked are those of the package's class.
#[test_case("pkg/dep.pyi", "class Base: ...\n" ; "stub_beside_its_source")]
#[test_case("pkg/dep/__init__.py", "class Base:\n    pass\n" ; "package_beside_a_namesake_module")]
fn subclasses_of_a_class_beside_another_file_of_its_module_reported(path: &str, source: &str) {
    let target = "from pkg.dep import Base\nlazy import pkg.plugin\nPLUGINS = Base.__subclasses__()\n\n\ndef use():\n    \
                  return pkg.plugin\n";
    assert_eq!(
        reports(&[
            ("pkg/dep.py", "class Base:\n    pass\n"),
            (path, source),
            ("pkg/plugin.py", "from pkg.dep import Base\n\n\nclass Plugin(Base):\n    pass\n"),
            ("pkg/target.py", target),
        ]),
        [walked(3)]
    );
}

#[test_case("walk = Base.__subclasses__\n" ; "bound_method_not_called")]
#[test_case("WALK = getattr(Base, \"__subclasses__\")\n" ; "getattr_not_called")]
#[test_case("ORDER = getattr(Base, \"mro\")()\n" ; "getattr_of_another_method_called")]
#[test_case("NAME = \"mro\"\nORDER = getattr(Base, NAME)()\n" ; "getattr_of_a_computed_name_called")]
#[test_case("walk = Base.mro\nORDER = walk()\n" ; "another_bound_method_called")]
#[test_case("from pkg.dep import Base as getattr\nPLUGINS = getattr(Base, \"__subclasses__\")()\n" ; "imported_getattr_called")]
fn subclasses_reached_indirectly_left_alone(body: &str) {
    assert_eq!(walking(body), Vec::<String>::new());
}
