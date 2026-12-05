use itertools::Itertools;
use test_case::test_case;

use super::fixtures::{
    FENCE, GUARDED_TARGET, HELPER, IMPL, INSTALL, REGISTRATION, SELECTOR_LIB, SHAPES_SUBMODULE, SUBCLASS, TIERED,
    item_entries, tiered,
};
use super::{
    AT_MAIN, EVERY_TIER, LAZY_MAIN, LAZY_PYPROJECT, deferred, deferred_target, every_tier, printed_lazy_reports,
    side_effects, uncertain, uncertain_of, uncertain_target,
};
use crate::common;

// A module-level `assert` mostly checks what holds wherever the module loads, so it reports once `assertion` is on.
fn assert_reports(entry: &str) -> Vec<String> {
    let pyproject = format!("{LAZY_PYPROJECT}\n[tool.simplint.imports]\nfilter-lazy-effects = [{entry}]\n");
    let root = common::project(&[
        ("pyproject.toml", pyproject.as_str()),
        ("pkg/__init__.py", ""),
        LAZY_MAIN,
        ("pkg/target.py", "assert __doc__\n"),
    ]);
    side_effects(root.path(), &["--no-cache"])
}

#[test]
fn side_effect_lazy_import_reports_an_assert_once_turned_on() {
    let item = "`pkg/target.py:1` assertion: asserts a test that may fail, which nothing catches";
    assert_eq!(assert_reports("\"error::assertion\""), [deferred_target(item)]);
}

#[test]
fn side_effect_lazy_import_leaves_an_assert_by_default() {
    assert_eq!(assert_reports(""), Vec::<String>::new());
}

#[test_case(
    "",
    &[("pkg/main.py", "import pkg.plugin\n"), ("pkg/plugin.py", "import atexit\n\natexit.register(print)\n")]
    ; "no_lazy_imports"
)]
#[test_case(
    "",
    &[
        ("pkg/main.py", "lazy import pkg.cli\n"),
        ("pkg/cli.py", "import atexit\n\nif __name__ == \"__main__\":\n    atexit.register(print)\n"),
    ]
    ; "main_block"
)]
#[test_case(
    "[tool.simplint.imports]\nfilter-lazy-effects = [\"ignore:::pkg.*\"]\n",
    &[("pkg/main.py", "lazy import pkg.plugin\n"), ("pkg/plugin.py", "import atexit\n\natexit.register(print)\n")]
    ; "allowed_modules"
)]
fn side_effect_lazy_import_effects_fixture_reports_nothing(settings: &str, files: &[(&str, &str)]) {
    let pyproject = format!("{LAZY_PYPROJECT}\n{settings}");
    let root = common::project(&[&[("pyproject.toml", pyproject.as_str()), ("pkg/__init__.py", "")], files].concat());
    assert_eq!(side_effects(root.path(), &["--no-cache"]), Vec::<String>::new());
}

#[test_case(
    "[tool.simplint.imports]\nfilter-lazy-effects = [\"ignore:::pkg.p*\"]\n", "lazy import pkg.plugin\n"
    ; "glob_prefix"
)]
#[test_case(
    "[tool.simplint.imports]\nfilter-lazy-effects = [\"ignore::module-write\", \"ignore::process-call\"]\n",
    "lazy import pkg.plugin\n"
    ; "every_family_ignored"
)]
#[test_case(
    "[tool.simplint.imports]\nfilter-lazy-effects = [\"ignore::SMP318:pkg.plugin\"]\n", "lazy import pkg.plugin\n"
    ; "printed_entry"
)]
fn side_effect_lazy_import_settings_leave(settings: &str, main: &str) {
    let pyproject = format!("{LAZY_PYPROJECT}\n{settings}");
    let root = common::project(&[
        ("pyproject.toml", pyproject.as_str()),
        ("pkg/__init__.py", ""),
        ("pkg/main.py", main),
        ("pkg/plugin.py", "import atexit\nimport os\n\natexit.register(print)\nos.environ[\"K\"] = \"v\"\n"),
    ]);
    assert_eq!(side_effects(root.path(), &["--no-cache"]), Vec::<String>::new());
}

#[test_case("filter-lazy-effects = [\"ignore:::pkg.P*\"]", "`pkg/plugin.py:4` process-call: calls `atexit.register`; `pkg/plugin.py:5` imported-module-assignment: sets `os.environ[...]`" ; "glob_case_sensitive")]
#[test_case("filter-lazy-effects = [\"ignore:::pkg\"]", "`pkg/plugin.py:4` process-call: calls `atexit.register`; `pkg/plugin.py:5` imported-module-assignment: sets `os.environ[...]`" ; "glob_whole_name")]
#[test_case("filter-lazy-effects = [\"ignore::module-write\"]", "`pkg/plugin.py:4` process-call: calls `atexit.register`" ; "family_ignored")]
#[test_case("filter-lazy-effects = [\"ignore::SMP319:pkg.plugin\"]", "`pkg/plugin.py:4` process-call: calls `atexit.register`; `pkg/plugin.py:5` imported-module-assignment: sets `os.environ[...]`" ; "other_rule")]
#[test_case("filter-lazy-effects = [\"ignore::SMP318\", \"error:atexit.*\"]", "`pkg/plugin.py:4` process-call: calls `atexit.register`" ; "last_match_wins")]
fn side_effect_lazy_import_settings_keep(setting: &str, effects: &str) {
    let pyproject = format!("{LAZY_PYPROJECT}\n[tool.simplint.imports]\n{setting}\n");
    let root = common::project(&[
        ("pyproject.toml", pyproject.as_str()),
        ("pkg/__init__.py", ""),
        ("pkg/main.py", "lazy import pkg.plugin\n"),
        ("pkg/plugin.py", "import atexit\nimport os\n\natexit.register(print)\nos.environ[\"K\"] = \"v\"\n"),
    ]);
    assert_eq!(side_effects(root.path(), &["--no-cache"]), [deferred(AT_MAIN, "pkg.plugin", effects)]);
}

const ENVIRON_WRITE: &[(&str, &str)] = &[("pkg/target.py", "import os\n\nos.environ[\"K\"] = \"v\"\n")];
const TOTAL_ORDERING: &[(&str, &str)] =
    &[("pkg/target.py", "import functools\n\nfrom pkg.lib import Ordered\n\nfunctools.total_ordering(Ordered)\n")];
const IMPORT_OVERRIDE: &[(&str, &str)] = &[("pkg/target.py", "import builtins\n\nbuiltins.__import__ = None\n")];
const SYS_MODULES: &[(&str, &str)] = &[("pkg/target.py", "import sys\n\nsys.modules[\"alias\"] = sys\n")];
const NAMED_WALK: &[(&str, &str)] = &[("pkg/target.py", "from pkg.lib import Ordered\n\nOrdered.__subclasses__()\n")];
const UNNAMED_WALK: &[(&str, &str)] = &[("pkg/target.py", "from pkg.lib import make\n\nmake().__subclasses__()\n")];
const ATEXIT: &[(&str, &str)] = &[("pkg/target.py", "import atexit\n\natexit.register(print)\n")];
const BASIC_CONFIG: &[(&str, &str)] = &[("pkg/target.py", "import logging\n\nlogging.basicConfig()\n")];
const LOGGER_LEVEL: &[(&str, &str)] = &[("pkg/target.py", "import logging\n\nlogging.getLogger(\"x\").setLevel(10)\n")];
const LOGGER_PROPAGATION: &[(&str, &str)] =
    &[("pkg/target.py", "import logging\n\nlog = logging.getLogger(\"x\")\nlog.propagate = False\n")];
const STUB_ONLY: &[(&str, &str)] = &[("pkg/target.py", ""), ("pkg/target.pyi", "HIDDEN: int\n")];
const ATEXIT_AND_SIGNAL: &[(&str, &str)] = &[(
    "pkg/target.py",
    "import atexit\nimport signal\n\natexit.register(print)\nsignal.signal(signal.SIGINT, print)\n",
)];

fn side_effects_selected(setting: &str, target: &[(&str, &str)]) -> Vec<String> {
    let pyproject = format!("{LAZY_PYPROJECT}\n[tool.simplint.imports]\n{setting}\n");
    let files = [("pyproject.toml", pyproject.as_str()), ("pkg/__init__.py", ""), LAZY_MAIN];
    let root = common::project(&[&files[..], &[SELECTOR_LIB], target].concat());
    side_effects(root.path(), &["--no-cache"])
}

#[test_case(ENVIRON_WRITE, "ignore::module-write" ; "module_write_family")]
#[test_case(ENVIRON_WRITE, "ignore::imported-module-assignment" ; "imported_module_assignment")]
#[test_case(ENVIRON_WRITE, "ignore:os.environ:imported-module-assignment" ; "item_write_by_its_container")]
#[test_case(ENVIRON_WRITE, "ignore:os.environ:module-write" ; "subject_glob_with_a_family")]
#[test_case(TOTAL_ORDERING, "ignore::module-write" ; "module_write_family_of_a_mutator")]
#[test_case(TOTAL_ORDERING, "ignore::imported-var-argument" ; "imported_var_argument")]
#[test_case(TOTAL_ORDERING, "ignore:pkg.lib.*:imported-var-argument" ; "imported_var_argument_glob")]
#[test_case(IMPORT_OVERRIDE, "ignore::import-hook" ; "import_hook_family")]
#[test_case(IMPORT_OVERRIDE, "ignore::builtins-import-override" ; "builtins_import_override")]
#[test_case(SYS_MODULES, "ignore::sys-modules" ; "sys_modules_family")]
#[test_case(SYS_MODULES, "ignore::sys-modules-access" ; "sys_modules_access")]
#[test_case(NAMED_WALK, "ignore::subclasses" ; "subclasses_family")]
#[test_case(NAMED_WALK, "ignore::subclasses-access" ; "subclasses_access")]
#[test_case(NAMED_WALK, "ignore:*Ordered:subclasses-access" ; "subclasses_access_glob")]
#[test_case(UNNAMED_WALK, "ignore::subclasses-access" ; "subclasses_access_unnamed")]
#[test_case(REGISTRATION, "ignore::subclasses" ; "subclasses_family_of_a_registration")]
#[test_case(REGISTRATION, "ignore::subclass-registration" ; "subclass_registration")]
#[test_case(REGISTRATION, "ignore:pkg.lib.Base:subclass-registration" ; "subclass_registration_glob")]
#[test_case(ATEXIT, "ignore::process-state" ; "process_state_family")]
#[test_case(ATEXIT, "ignore::process-call" ; "process_call")]
#[test_case(ATEXIT, "ignore:atexit.register:process-call" ; "process_call_glob")]
#[test_case(ATEXIT, "ignore:atexit.register" ; "subject_glob_alone")]
#[test_case(ATEXIT, "ignore::SMP318" ; "rule_code")]
#[test_case(ATEXIT, "ignore::side-effect-lazy-import:pkg.target" ; "rule_name_and_module")]
#[test_case(ATEXIT, "ignore" ; "action_alone")]
#[test_case(BASIC_CONFIG, "ignore:logging.*:process-call" ; "process_call_glob_crosses_into_the_module")]
#[test_case(LOGGER_LEVEL, "ignore::process-state" ; "process_state_family_of_a_logger")]
#[test_case(LOGGER_LEVEL, "ignore::logger-change" ; "logger_change_call")]
#[test_case(LOGGER_LEVEL, "ignore:logging.Logger.setLevel:logger-change" ; "logger_change_call_glob")]
#[test_case(LOGGER_PROPAGATION, "ignore::logger-change" ; "logger_change_write")]
#[test_case(LOGGER_PROPAGATION, "ignore:logging.Logger.propagate:logger-change" ; "logger_change_write_glob")]
#[test_case(STUB_ONLY, "ignore::stub-only-names" ; "stub_only_names_family")]
#[test_case(STUB_ONLY, "ignore::names-only-in-stub" ; "names_only_in_stub")]
fn side_effect_lazy_import_selector_ignores(target: &[(&str, &str)], entry: &str) {
    let reported = side_effects_selected("", target).len();
    let ignored = side_effects_selected(&format!("filter-lazy-effects = [\"{entry}\"]"), target);
    assert_eq!((reported, ignored), (1, Vec::<String>::new()));
}

#[test_case(ENVIRON_WRITE, "ignore:os.environ.*:imported-module-assignment", "`pkg/target.py:3` imported-module-assignment: sets `os.environ[...]`" ; "item_write_glob_needs_the_dot")]
#[test_case(ENVIRON_WRITE, "ignore::imported-var-argument", "`pkg/target.py:3` imported-module-assignment: sets `os.environ[...]`" ; "sibling_detector")]
#[test_case(UNNAMED_WALK, "ignore:*:subclasses-access", "`pkg/target.py:3` subclasses-access: calls `__subclasses__()`" ; "glob_needs_a_subject")]
#[test_case(SYS_MODULES, "ignore:*", "`pkg/target.py:3` sys-modules-access: uses `sys.modules`" ; "glob_skips_a_detector_without_a_subject")]
#[test_case(ATEXIT, "ignore:Atexit.*:process-call", "`pkg/target.py:3` process-call: calls `atexit.register`" ; "glob_case_sensitive")]
#[test_case(ATEXIT, "ignore::logger-change", "`pkg/target.py:3` process-call: calls `atexit.register`" ; "logger_change_leaves_a_process_call")]
#[test_case(ATEXIT, "ignore:::pkg.other", "`pkg/target.py:3` process-call: calls `atexit.register`" ; "other_module")]
#[test_case(ATEXIT, "ignore::unsafe", "`pkg/target.py:3` process-call: calls `atexit.register`" ; "tier_of_another_rule")]
#[test_case(LOGGER_LEVEL, "ignore::process-call", "`pkg/target.py:3` logger-change: calls `logging.Logger.setLevel`" ; "process_call_leaves_a_logger_call")]
#[test_case(LOGGER_PROPAGATION, "ignore::module-write", "`pkg/target.py:4` logger-change: sets `logging.Logger.propagate`" ; "module_write_leaves_a_logger_write")]
#[test_case(ATEXIT_AND_SIGNAL, "ignore:atexit.register:process-call", "`pkg/target.py:5` process-call: calls `signal.signal`" ; "glob_keeps_a_sibling_call")]
fn side_effect_lazy_import_selector_keeps(target: &[(&str, &str)], entry: &str, effects: &str) {
    assert_eq!(
        side_effects_selected(&format!("filter-lazy-effects = [\"{entry}\"]"), target),
        [deferred_target(effects)]
    );
}

#[test]
fn side_effect_lazy_import_reports_only_what_a_later_entry_brings_back() {
    let setting = "filter-lazy-effects = [\"ignore::process-call\", \"error:signal.signal:process-call\"]";
    assert_eq!(
        side_effects_selected(setting, ATEXIT_AND_SIGNAL),
        [deferred_target("`pkg/target.py:5` process-call: calls `signal.signal`")]
    );
}

// Each invalid entry's message is checked where the setting is parsed; this checks the run stops on one.
#[test]
fn side_effect_lazy_import_rejects_the_configuration() {
    let pyproject =
        format!("{LAZY_PYPROJECT}\n[tool.simplint.imports]\nfilter-lazy-effects = [\"ignore::module-writes\"]\n");
    let root = common::project(&[("pyproject.toml", pyproject.as_str()), ("mod.py", "VALUE = 1\n")]);
    let (code, _, stderr) = common::check(root.path(), &["--select", "SMP318"]);
    assert_eq!((code, stderr.contains("unknown kind `module-writes`")), (2, true), "{stderr}");
}

#[test]
fn side_effect_lazy_import_allows_a_package_by_its_own_name() {
    let pyproject =
        format!("{LAZY_PYPROJECT}\n[tool.simplint.imports]\nfilter-lazy-effects = [\"ignore:::pkg.plugins\"]\n");
    let root = common::project(&[
        ("pyproject.toml", pyproject.as_str()),
        ("pkg/__init__.py", ""),
        ("pkg/main.py", "lazy import pkg.plugins.loader\n"),
        ("pkg/plugins/__init__.py", "import atexit\n\natexit.register(print)\n"),
        ("pkg/plugins/loader.py", "import random\n\nrandom.seed(1)\n"),
    ]);
    assert_eq!(
        side_effects(root.path(), &["--no-cache"]),
        [deferred(
            "pkg/main.py:1:13-1:31",
            "pkg.plugins.loader",
            "`pkg/plugins/loader.py:3` process-call: calls `random.seed`"
        )]
    );
}

const EVERY_FAMILY: &str = "from pkg.helper import Counter, Hooked, mutate_module\n\nmutate_module()\n\n\n\
@mutate_module\ndef wrapped():\n    pass\n\n\nclass Mine(Hooked):\n    pass\n\n\nCounter().bump()\n";

#[test_case("filter-lazy-effects = [\"ignore:::pkg.t*\"]" ; "allowed")]
#[test_case(
    "filter-lazy-effects = [\"ignore::call\", \"ignore::decorator\", \"ignore::subclass-hook\", \"ignore::method\"]"
    ; "every_family_ignored"
)]
#[test_case("filter-lazy-effects = [\"ignore::unsafe\"]" ; "tier_ignored")]
#[test_case("filter-lazy-effects = [\"ignore::uncertain-lazy-import\"]" ; "rule_ignored")]
#[test_case("filter-lazy-effects = [\"ignore::SMP319:pkg.target\"]" ; "printed_entry")]
fn uncertain_lazy_import_settings_leave(setting: &str) {
    let settings = format!("[tool.simplint.imports]\n{setting}\n");
    let files = [("pkg/__init__.py", ""), LAZY_MAIN, ("pkg/helper.py", HELPER), ("pkg/target.py", EVERY_FAMILY)];
    assert_eq!(uncertain_of(&settings, "SMP319", &files), Vec::<String>::new());
}

#[test_case("ignore::call", "`pkg.helper.mutate_module` (decorator at `pkg/target.py:6`; changes `pkg.helper.STATE`); `pkg.helper.Hooked.__init_subclass__` (subclass-hook at `pkg/target.py:11`; changes `pkg.helper.STATE`); `pkg.helper.Counter.bump` (method at `pkg/target.py:15`; changes `pkg.helper.STATE`)" ; "call")]
#[test_case("ignore::decorator", "`pkg.helper.mutate_module` (call at `pkg/target.py:3`; changes `pkg.helper.STATE`); `pkg.helper.Hooked.__init_subclass__` (subclass-hook at `pkg/target.py:11`; changes `pkg.helper.STATE`); `pkg.helper.Counter.bump` (method at `pkg/target.py:15`; changes `pkg.helper.STATE`)" ; "decorator")]
#[test_case("ignore::subclass-hook", "`pkg.helper.mutate_module` (call at `pkg/target.py:3`; changes `pkg.helper.STATE`); `pkg.helper.mutate_module` (decorator at `pkg/target.py:6`; changes `pkg.helper.STATE`); `pkg.helper.Counter.bump` (method at `pkg/target.py:15`; changes `pkg.helper.STATE`)" ; "subclass_hook")]
#[test_case("ignore::method", "`pkg.helper.mutate_module` (call at `pkg/target.py:3`; changes `pkg.helper.STATE`); `pkg.helper.mutate_module` (decorator at `pkg/target.py:6`; changes `pkg.helper.STATE`); `pkg.helper.Hooked.__init_subclass__` (subclass-hook at `pkg/target.py:11`; changes `pkg.helper.STATE`)" ; "method")]
#[test_case("ignore::unsafe-function-call", "`pkg.helper.mutate_module` (decorator at `pkg/target.py:6`; changes `pkg.helper.STATE`); `pkg.helper.Hooked.__init_subclass__` (subclass-hook at `pkg/target.py:11`; changes `pkg.helper.STATE`); `pkg.helper.Counter.bump` (method at `pkg/target.py:15`; changes `pkg.helper.STATE`)" ; "unsafe_function_call")]
#[test_case("ignore:pkg.helper.*:unsafe-decorator-call", "`pkg.helper.mutate_module` (call at `pkg/target.py:3`; changes `pkg.helper.STATE`); `pkg.helper.Hooked.__init_subclass__` (subclass-hook at `pkg/target.py:11`; changes `pkg.helper.STATE`); `pkg.helper.Counter.bump` (method at `pkg/target.py:15`; changes `pkg.helper.STATE`)" ; "unsafe_decorator_call_glob")]
#[test_case("ignore:pkg.helper.Hooked.*:init-subclass", "`pkg.helper.mutate_module` (call at `pkg/target.py:3`; changes `pkg.helper.STATE`); `pkg.helper.mutate_module` (decorator at `pkg/target.py:6`; changes `pkg.helper.STATE`); `pkg.helper.Counter.bump` (method at `pkg/target.py:15`; changes `pkg.helper.STATE`)" ; "init_subclass_glob")]
#[test_case("ignore:pkg.helper.Counter.bump:unsafe-method-call", "`pkg.helper.mutate_module` (call at `pkg/target.py:3`; changes `pkg.helper.STATE`); `pkg.helper.mutate_module` (decorator at `pkg/target.py:6`; changes `pkg.helper.STATE`); `pkg.helper.Hooked.__init_subclass__` (subclass-hook at `pkg/target.py:11`; changes `pkg.helper.STATE`)" ; "unsafe_method_call_glob")]
#[test_case("ignore:pkg.other.*:unsafe-function-call", "`pkg.helper.mutate_module` (call at `pkg/target.py:3`; changes `pkg.helper.STATE`); `pkg.helper.mutate_module` (decorator at `pkg/target.py:6`; changes `pkg.helper.STATE`); `pkg.helper.Hooked.__init_subclass__` (subclass-hook at `pkg/target.py:11`; changes `pkg.helper.STATE`); `pkg.helper.Counter.bump` (method at `pkg/target.py:15`; changes `pkg.helper.STATE`)" ; "glob_miss")]
#[test_case("ignore::unknown-function-call", "`pkg.helper.mutate_module` (call at `pkg/target.py:3`; changes `pkg.helper.STATE`); `pkg.helper.mutate_module` (decorator at `pkg/target.py:6`; changes `pkg.helper.STATE`); `pkg.helper.Hooked.__init_subclass__` (subclass-hook at `pkg/target.py:11`; changes `pkg.helper.STATE`); `pkg.helper.Counter.bump` (method at `pkg/target.py:15`; changes `pkg.helper.STATE`)" ; "sibling_detector")]
#[test_case("ignore::SMP318", "`pkg.helper.mutate_module` (call at `pkg/target.py:3`; changes `pkg.helper.STATE`); `pkg.helper.mutate_module` (decorator at `pkg/target.py:6`; changes `pkg.helper.STATE`); `pkg.helper.Hooked.__init_subclass__` (subclass-hook at `pkg/target.py:11`; changes `pkg.helper.STATE`); `pkg.helper.Counter.bump` (method at `pkg/target.py:15`; changes `pkg.helper.STATE`)" ; "other_rule")]
#[test_case("error::unproven", "`pkg.helper.mutate_module` (call at `pkg/target.py:3`; changes `pkg.helper.STATE`); `pkg.helper.mutate_module` (decorator at `pkg/target.py:6`; changes `pkg.helper.STATE`); `pkg.helper.Hooked.__init_subclass__` (subclass-hook at `pkg/target.py:11`; changes `pkg.helper.STATE`); `pkg.helper.Counter.bump` (method at `pkg/target.py:15`; changes `pkg.helper.STATE`)" ; "other_tier_on")]
fn uncertain_lazy_import_ignores_a_selector(entry: &str, effects: &str) {
    let settings = format!("[tool.simplint.imports]\nfilter-lazy-effects = [\"{entry}\"]\n");
    let files = [("pkg/__init__.py", ""), LAZY_MAIN, ("pkg/helper.py", HELPER), ("pkg/target.py", EVERY_FAMILY)];
    assert_eq!(uncertain_of(&settings, "SMP319", &files), [uncertain_target(effects)]);
}

// The message names five callees, each once; verbose output lists every line.
#[test]
fn uncertain_lazy_import_lists_every_line_when_verbose() {
    let callees = ["mutate_parameter", "mutate_module", "write_global", "raises", "recursive", "unresolved"];
    let target =
        format!("from pkg.helper import {}\n\n{}()\nmutate_module()\n", callees.join(", "), callees.join("()\n"));
    let root = common::project(&[
        ("pyproject.toml", LAZY_PYPROJECT),
        ("pkg/__init__.py", ""),
        LAZY_MAIN,
        ("pkg/helper.py", HELPER),
        ("pkg/target.py", &target),
    ]);
    let check = ["check", "--no-cache", "--select", "SMP319", "-v"];
    let (_, stdout, stderr) = common::simplint(root.path(), &[&check[..], &every_tier(root.path())].concat());
    let every: Vec<String> = callees
        .iter()
        .chain(["mutate_module"].iter())
        .zip(3..)
        .map(|(callee, line)| format!("`{}:{line}` call: calls `pkg.helper.{callee}`", common::native("pkg/target.py")))
        .collect();
    let every = every.join("; ");
    assert_eq!(
        (
            stdout.contains(&common::native(
                "`pkg.helper.mutate_module` (call, x2, first at `pkg/target.py:4`; changes `pkg.helper.STATE`)"
            )),
            stdout.contains("(+1 more)"),
            stderr.contains(&format!("SMP319 `pkg.target` while it loads: {every}"))
        ),
        (true, true, true),
        "{stdout}{stderr}"
    );
}

// A callee two lines run is named once, so verbose output lists the lines, worded by family.
#[test]
fn uncertain_lazy_import_words_every_family_when_verbose() {
    let target = "from pkg.helper import Counter, Hooked, register\n\n\n@register\ndef first():\n    pass\n\n\n\
                  @register\ndef second():\n    pass\n\n\nclass Mine(Hooked):\n    pass\n\n\nCOUNTER = Counter()\n\
                  SIZE = COUNTER.size\n";
    let root = common::project(&[
        ("pyproject.toml", LAZY_PYPROJECT),
        ("pkg/__init__.py", ""),
        LAZY_MAIN,
        ("pkg/helper.py", HELPER),
        ("pkg/target.py", target),
    ]);
    let (_, stdout, stderr) = common::simplint(root.path(), &["check", "--no-cache", "--select", "SMP319", "-v"]);
    let every = "`pkg/target.py:4` decorator: decorates with `pkg.helper.register`; `pkg/target.py:9` decorator: \
                 decorates with `pkg.helper.register`; `pkg/target.py:14` subclass-hook: defining a subclass runs \
                 `pkg.helper.Hooked.__init_subclass__`; `pkg/target.py:19` method: reads `pkg.helper.Counter.size`";
    let expected = format!("SMP319 `pkg.target` while it loads: {}", common::native(every));
    assert!(stderr.contains(&expected), "{stdout}{stderr}");
}

#[test_case(&[], &[] ; "default")]
#[test_case(&["--select", "ALL"], &[] ; "all")]
#[test_case(
    &["--extend-select", "uncertain-lazy-import"],
    &[uncertain(
        "pkg/main.py:1:13: SMP319",
        "pkg.caller",
        "`pkg.reg.install` (call at `pkg/caller.py:3`; changes `pkg.reg.STATE`) \
         `ignore:pkg.reg.install:unsafe-function-call:pkg.caller`"
    )] ;
    "named"
)]
fn uncertain_lazy_import_is_opt_in(args: &[&str], expected: &[String]) {
    let root = common::project(&[
        ("pyproject.toml", LAZY_PYPROJECT),
        ("pkg/__init__.py", ""),
        ("pkg/main.py", "lazy import pkg.caller\n"),
        ("pkg/caller.py", INSTALL),
        ("pkg/reg.py", "STATE = []\n\n\ndef install():\n    STATE.append(1)\n"),
    ]);
    let (_, stdout, _) = common::check(root.path(), &[&["--no-cache"], args].concat());
    let expected: Vec<String> = expected.iter().map(|line| common::native(line)).collect();
    assert_eq!(common::reports(&stdout, "SMP319"), expected, "{stdout}");
}

// Subclassing `Plugin` runs its hook and lets `pkg.loader` find the subclass: SMP318 reports the line, so SMP319 does
// not repeat it, but reports it when SMP318 is off.
#[test_case("SMP318,SMP319", false ; "both_selected")]
#[test_case("SMP319", true ; "alone")]
fn uncertain_lazy_import_leaves_a_line_side_effect_lazy_import_reports(codes: &str, repeated: bool) {
    let files = [
        ("pkg/__init__.py", ""),
        LAZY_MAIN,
        ("pkg/loader.py", "from pkg.registry import Plugin\n\n\ndef load():\n    return Plugin.__subclasses__()\n"),
        (
            "pkg/registry.py",
            "SEEN = []\n\n\nclass Plugin:\n    def __init_subclass__(cls):\n        SEEN.append(cls)\n",
        ),
        ("pkg/target.py", SUBCLASS),
    ];
    let reports = uncertain_of("", codes, &files);
    let hook =
        "`pkg.registry.Plugin.__init_subclass__` (subclass-hook at `pkg/target.py:4`; changes `pkg.registry.SEEN`)";
    assert_eq!(reports.iter().filter(|report| report.contains(hook)).count(), usize::from(repeated), "{reports:?}");
}

// Each item a report lists prints the entry that accepts it: pasted into the setting, that entry drops its item and no
// other, and the report stays while it lists any other.
#[test]
fn every_listed_entry_accepts_exactly_its_item() {
    let main = "import os\n\nlazy import pkg.hooks\nlazy import pkg.handlers\n\nexec(CODE)\n\n\ndef jail():\n    \
                os.chroot(\"/\")\n\n\ndef use():\n    return pkg.hooks, pkg.handlers\n";
    let hooks = "import atexit\nimport logging\nimport os\nimport sys\n\natexit.register(print)\n\
                 logging.getLogger(\"x\").setLevel(10)\nos.environ[\"X\"] = \"1\"\nsys.path.insert(0, \"x\")\n";
    let files = [
        ("pkg/__init__.py", ""),
        ("pkg/main.py", main),
        ("pkg/hooks.py", hooks),
        ("pkg/handlers.py", "from pkg.reg import ITEMS, install\n\ninstall()\nITEMS.copy()[0].append(2)\n"),
        ("pkg/reg.py", "ITEMS = [[1]]\nSTATE = []\n\n\ndef install():\n    STATE.append(1)\n"),
    ];
    let listed = |entry: &str| -> Vec<Vec<String>> {
        let pyproject =
            format!("{LAZY_PYPROJECT}\n[tool.simplint.imports]\nfilter-lazy-effects = [{EVERY_TIER}, {entry}]\n");
        let root = common::project(&[&[("pyproject.toml", pyproject.as_str())], &files[..]].concat());
        let reports = printed_lazy_reports(root.path(), "SMP318,SMP319,SMP320", &["--no-cache"]);
        reports.iter().map(|report| item_entries(report)).collect()
    };
    let all = listed("");
    let accepted: Vec<(&str, Vec<Vec<String>>)> =
        all.iter().flatten().map(|entry| (entry.as_str(), listed(&format!("\"{entry}\"")))).collect();
    let expected: Vec<(&str, Vec<Vec<String>>)> = all
        .iter()
        .flatten()
        .map(|entry| {
            let left = all.iter().map(|items| items.iter().filter(|item| *item != entry).cloned().collect::<Vec<_>>());
            (entry.as_str(), left.filter(|items| !items.is_empty()).collect())
        })
        .collect();
    let printed = vec![
        vec!["ignore::exec-call:pkg.main"],
        vec!["ignore::chroot-call:pkg.main"],
        vec![
            "ignore:atexit.register:process-call:pkg.hooks",
            "ignore:logging.Logger.setLevel:logger-change:pkg.hooks",
            "ignore:os.environ:imported-module-assignment:pkg.hooks",
            "ignore:sys.path.insert:process-call:pkg.hooks",
        ],
        vec![
            "ignore:pkg.reg.install:unsafe-function-call:pkg.handlers",
            "ignore:pkg.reg.ITEMS.copy()[[]0[]].append:unknown-object:pkg.handlers",
        ],
    ];
    let shown: Vec<Vec<&str>> = all.iter().map(|items| items.iter().map(String::as_str).collect()).collect();
    assert_eq!((shown, accepted), (printed, expected));
}

type DetectorFixture = (&'static str, bool, &'static [(&'static str, &'static str)]);

const LAZY_TARGET: (&str, &str) = ("pkg/main.py", "lazy import pkg.target\n\n\ndef use():\n    return pkg.target\n");
const ATEXIT_TARGET: (&str, &str) = ATEXIT[0];

// A project for each detector the lazy-import rules produce, and whether the report it makes names a subject; each also
// registers an `atexit` handler, so every run lists another item to keep.
const DETECTOR_FIXTURES: &[DetectorFixture] = &[
    (
        "builtins-import-override",
        false,
        &[
            LAZY_TARGET,
            (
                "pkg/target.py",
                "import atexit\nimport builtins\n\natexit.register(print)\nbuiltins.__import__ = print\n",
            ),
        ],
    ),
    (
        "logger-change",
        true,
        &[
            LAZY_TARGET,
            (
                "pkg/target.py",
                "import atexit\nimport logging\n\natexit.register(print)\nlogging.getLogger(\"x\").setLevel(10)\n",
            ),
        ],
    ),
    (
        "prohibited-call",
        true,
        &[LAZY_TARGET, ("pkg/target.py", "import atexit\n\natexit.register(print)\nANSWER = input()\n")],
    ),
    ("exec-call", false, &[LAZY_TARGET, ("pkg/target.py", "import atexit\n\natexit.register(print)\nexec(__doc__)\n")]),
    (
        "custom-finalizer",
        true,
        &[
            LAZY_TARGET,
            (
                "pkg/target.py",
                "import atexit\n\natexit.register(print)\n\n\nclass Handle:\n    def __del__(self):\n        pass\n\n\n\
                 HANDLE = Handle()\n",
            ),
        ],
    ),
    (
        "chroot-call",
        false,
        &[LAZY_TARGET, ("pkg/target.py", "import atexit\nimport os\n\natexit.register(print)\nos.chroot(\"/\")\n")],
    ),
    (
        "shared-random",
        true,
        &[LAZY_TARGET, ("pkg/target.py", "import atexit\nimport random\n\natexit.register(print)\nrandom.random()\n")],
    ),
    (
        "imported-module-assignment",
        true,
        &[
            LAZY_TARGET,
            ("pkg/target.py", "import atexit\nimport os\n\natexit.register(print)\nos.environ[\"X\"] = \"1\"\n"),
        ],
    ),
    (
        "imported-var-argument",
        true,
        &[
            LAZY_TARGET,
            ("pkg/lib.py", "class Ordered:\n    def __lt__(self, other):\n        return True\n"),
            (
                "pkg/target.py",
                "import atexit\nimport functools\n\nfrom pkg.lib import Ordered\n\natexit.register(print)\n\
                 functools.total_ordering(Ordered)\n",
            ),
        ],
    ),
    (
        "sys-modules-access",
        false,
        &[
            LAZY_TARGET,
            ("pkg/target.py", "import atexit\nimport sys\n\natexit.register(print)\nsys.modules[\"other\"] = sys\n"),
        ],
    ),
    (
        "subclasses-access",
        true,
        &[
            LAZY_TARGET,
            (
                "pkg/target.py",
                "import atexit\n\natexit.register(print)\n\n\nclass Base:\n    pass\n\n\n\
                 KNOWN = Base.__subclasses__()\n",
            ),
        ],
    ),
    (
        "subclasses-access",
        false,
        &[
            LAZY_TARGET,
            ("pkg/target.py", "import atexit\n\natexit.register(print)\nKNOWN = [].__class__.__subclasses__()\n"),
        ],
    ),
    (
        "subclass-registration",
        true,
        &[
            LAZY_TARGET,
            ("pkg/registry.py", "class Plugin:\n    pass\n"),
            ("pkg/loader.py", "from pkg.registry import Plugin\n\n\ndef load():\n    return Plugin.__subclasses__()\n"),
            (
                "pkg/target.py",
                "import atexit\n\nfrom pkg.registry import Plugin\n\natexit.register(print)\n\n\n\
                 class Mine(Plugin):\n    pass\n",
            ),
        ],
    ),
    (
        "process-call",
        true,
        &[
            LAZY_TARGET,
            ("pkg/target.py", "import atexit\nimport sys\n\natexit.register(print)\nsys.path.insert(0, \"x\")\n"),
        ],
    ),
    (
        "names-only-in-stub",
        false,
        &[
            LAZY_TARGET,
            ("pkg/target.py", "import atexit\n\natexit.register(print)\nglobals().update(make=lambda: 1)\n"),
            ("pkg/target.pyi", "def make() -> int: ...\n"),
        ],
    ),
    (
        "unhandled-exception",
        true,
        &[LAZY_TARGET, ("pkg/target.py", "import atexit\n\natexit.register(print)\nraise ValueError(\"x\")\n")],
    ),
    (
        "unhandled-exception",
        false,
        &[LAZY_TARGET, ("pkg/target.py", "import atexit\n\natexit.register(print)\nraise\n")],
    ),
    (
        "assertion",
        false,
        &[LAZY_TARGET, ("pkg/target.py", "import atexit\n\natexit.register(print)\nassert __doc__\n")],
    ),
    (
        "unsafe-function-call",
        true,
        &[
            LAZY_TARGET,
            ("pkg/helper.py", HELPER),
            (
                "pkg/target.py",
                "import atexit\n\nfrom pkg.helper import mutate_module\n\natexit.register(print)\nmutate_module()\n",
            ),
        ],
    ),
    (
        "unknown-object",
        true,
        &[
            LAZY_TARGET,
            ("pkg/reg.py", "ITEMS = [[1]]\n"),
            (
                "pkg/target.py",
                "import atexit\n\nfrom pkg.reg import ITEMS\n\natexit.register(print)\nITEMS.copy()[0].append(2)\n",
            ),
        ],
    ),
    ("unproven-function-call", true, &[LAZY_TARGET, TIERED, tiered!("recursive(2)")]),
    ("unknown-function-call", true, &[LAZY_TARGET, TIERED, tiered!("unread()")]),
    ("unproven-decorator-call", true, &[LAZY_TARGET, TIERED, tiered!("\n\n@looping\ndef wrapped():\n    pass")]),
    ("unknown-decorator-call", true, &[LAZY_TARGET, TIERED, tiered!("\n\n@reading\ndef wrapped():\n    pass")]),
    ("metaclass", true, &[LAZY_TARGET, TIERED, tiered!("\n\nclass Mine(metaclass=Meta):\n    pass")]),
    ("unproven-subclass-hook", true, &[LAZY_TARGET, TIERED, tiered!("\n\nclass Mine(Looping):\n    pass")]),
    ("unknown-base", true, &[LAZY_TARGET, TIERED, tiered!("\n\nclass Mine(Reading):\n    pass")]),
    ("unproven-method-call", true, &[LAZY_TARGET, TIERED, tiered!("COUNTER = Counter()\nCOUNTER.loop()")]),
    ("unknown-method-call", true, &[LAZY_TARGET, TIERED, tiered!("COUNTER = Counter()\nCOUNTER.temp()")]),
    ("attribute-read", true, &[LAZY_TARGET, TIERED, tiered!("WHERE = Counter().where")]),
    (
        "module-getattr",
        true,
        &[
            LAZY_TARGET,
            ("pkg/dynamic.py", "import tempfile\n\n\ndef __getattr__(name):\n    return tempfile.gettempdir()\n"),
            ("pkg/target.py", "import atexit\n\nimport pkg.dynamic\n\natexit.register(print)\nX = pkg.dynamic.thing\n"),
        ],
    ),
    (
        "unsafe-decorator-call",
        true,
        &[
            LAZY_TARGET,
            ("pkg/helper.py", HELPER),
            (
                "pkg/target.py",
                "import atexit\n\nfrom pkg.helper import mutate_module\n\natexit.register(print)\n\n\n\
                 @mutate_module\ndef wrapped():\n    pass\n",
            ),
        ],
    ),
    (
        "init-subclass",
        true,
        &[
            LAZY_TARGET,
            ("pkg/helper.py", HELPER),
            (
                "pkg/target.py",
                "import atexit\n\nfrom pkg.helper import Hooked\n\natexit.register(print)\n\n\n\
                 class Mine(Hooked):\n    pass\n",
            ),
        ],
    ),
    (
        "unsafe-method-call",
        true,
        &[
            LAZY_TARGET,
            ("pkg/helper.py", HELPER),
            (
                "pkg/target.py",
                "import atexit\n\nfrom pkg.helper import Counter\n\natexit.register(print)\nCounter().bump()\n",
            ),
        ],
    ),
    (
        "exec-call",
        false,
        &[
            ATEXIT_TARGET,
            ("pkg/main.py", "lazy import pkg.target\n\nexec(CODE)\n\n\ndef use():\n    return pkg.target\n"),
        ],
    ),
    (
        "namespace-dict-access",
        false,
        &[
            ATEXIT_TARGET,
            ("pkg/main.py", "lazy import pkg.target\n\nglobals().update(X=1)\n\n\ndef use():\n    return pkg.target\n"),
        ],
    ),
    (
        "sys-modules-access",
        false,
        &[
            ATEXIT_TARGET,
            (
                "pkg/main.py",
                "import sys\n\nlazy import pkg.target\n\nMODULES = dict(sys.modules)\n\n\n\
                 def use():\n    return pkg.target\n",
            ),
        ],
    ),
    (
        "subclasses-access",
        true,
        &[
            ATEXIT_TARGET,
            (
                "pkg/main.py",
                "from somelib import Base\n\nlazy import pkg.target\n\nPLUGINS = Base.__subclasses__()\n\n\n\
                 def use():\n    return pkg.target\n",
            ),
        ],
    ),
    (
        "subclasses-access",
        false,
        &[
            ATEXIT_TARGET,
            (
                "pkg/main.py",
                "lazy import pkg.target\n\nPLUGINS = [].__class__.__subclasses__()\n\n\n\
                 def use():\n    return pkg.target\n",
            ),
        ],
    ),
    (
        "custom-finalizer",
        true,
        &[
            ATEXIT_TARGET,
            (
                "pkg/main.py",
                "lazy import pkg.target\n\n\nclass Holder:\n    def __del__(self):\n        cleanup()\n\n\n\
                 def use():\n    return pkg.target\n",
            ),
        ],
    ),
    (
        "chroot-call",
        false,
        &[
            ATEXIT_TARGET,
            (
                "pkg/main.py",
                "import os\n\nlazy import pkg.target\n\nENTER = os.chroot\n\n\ndef use():\n    return pkg.target\n",
            ),
        ],
    ),
    (
        "builtins-import-override",
        false,
        &[
            ATEXIT_TARGET,
            (
                "pkg/main.py",
                "import builtins\n\nlazy import pkg.target\n\nbuiltins.__import__ = print\n\n\n\
                 def use():\n    return pkg.target\n",
            ),
        ],
    ),
    (
        "shadowed-submodule",
        true,
        &[
            (
                "lib/__init__.py",
                "lazy from lib import shapes as shapelib\n\nshapes = None\n\n\ndef use():\n    return shapelib\n",
            ),
            SHAPES_SUBMODULE,
        ],
    ),
    (
        "implicit-submodule",
        true,
        &[("lib/__init__.py", "lazy from ._impl import run\n\nNAME = _impl.__name__\n"), IMPL],
    ),
    (
        "submodule-name-collision",
        true,
        &[
            (
                "lib/__init__.py",
                "lazy from .fence import fence, make_rule\n\n\ndef use():\n    return fence, make_rule\n",
            ),
            FENCE,
        ],
    ),
    (
        "deferred-import-error",
        true,
        &[
            ("pkg/compat.py", "try:\n    import numpy\nexcept ImportError:\n    pass\n"),
            GUARDED_TARGET,
            ("pkg/main.py", "lazy import pkg.hooks\n\n\ndef use():\n    return pkg.hooks\n"),
            ("pkg/hooks.py", ATEXIT_TARGET.1),
        ],
    ),
];

// A detector added without a fixture fails here.
#[test]
fn every_detector_has_a_fixture() {
    let pyproject =
        format!("{LAZY_PYPROJECT}\n[tool.simplint.imports]\nfilter-lazy-effects = [\"ignore::no-such-kind\"]\n");
    let root = common::project(&[("pyproject.toml", pyproject.as_str())]);
    let stderr = common::check(root.path(), &["--no-cache"]).2;
    let listed = stderr.split_once("or a detector (").expect("the detectors the error lists").1;
    let mut every: Vec<&str> = listed[..listed.find(')').expect("the end of the list")].split(", ").collect();
    every.sort_unstable();
    let mut covered: Vec<&str> = DETECTOR_FIXTURES.iter().map(|(detector, _, _)| *detector).unique().collect();
    covered.sort_unstable();
    assert_eq!(covered, every);
}

// Every entry a report prints, pasted into the setting, drops exactly what it names: an item's entry that item, and the
// entry that accepts a whole report the items of its rule and module, so the report goes once it lists none.
#[test]
fn every_printed_entry_drops_exactly_what_it_names() {
    let runs: Vec<_> = std::thread::scope(|scope| {
        let handles: Vec<_> = DETECTOR_FIXTURES
            .iter()
            .map(|(detector, subject, files)| scope.spawn(move || detector_fixture_run(detector, *subject, files)))
            .collect();
        handles.into_iter().map(|handle| handle.join().expect("the fixture runs")).collect()
    });
    let (actual, expected): (Vec<_>, Vec<_>) = runs.into_iter().unzip();
    assert_eq!(actual, expected);
}

type Pasted = Vec<(String, Vec<Vec<String>>)>;

// What the fixture's run lists, and each entry it prints with what is left once that entry is pasted, against what
// should be: the detector listed with or without a subject, and only what the entry names gone.
fn detector_fixture_run(
    detector: &str,
    subject: bool,
    files: &[(&str, &str)],
) -> ((String, bool, Pasted), (String, bool, Pasted)) {
    let all = listed_reports(files, "");
    let printed = all.iter().any(|(_, _, items)| {
        items.iter().any(|item| {
            let fields: Vec<&str> = item.split(':').collect();
            fields[2] == detector && fields[1].is_empty() != subject
        })
    });
    let pasted: Vec<&String> = all.iter().flat_map(|(_, wholes, items)| items.iter().chain(wholes)).unique().collect();
    let accepted: Pasted = pasted
        .iter()
        .map(|entry| ((*entry).clone(), items_left(&listed_reports(files, &format!("\"{entry}\"")), |_, _| false)))
        .collect();
    let left: Pasted = pasted
        .iter()
        .map(|entry| {
            let fields: Vec<&str> = entry.split(':').collect();
            let gone = |rule: &str, item: &str| match fields[2] {
                code if code.starts_with("SMP") => rule == code && item.split(':').nth(3) == Some(fields[3]),
                _ => item == entry.as_str(),
            };
            ((*entry).clone(), items_left(&all, gone))
        })
        .collect();
    let row = format!("{detector}, subject {subject}");
    ((row.clone(), printed, accepted), (row, true, left))
}

// The items of each report that `gone` leaves, less the reports it leaves none.
fn items_left(reports: &[(String, Vec<String>, Vec<String>)], gone: impl Fn(&str, &str) -> bool) -> Vec<Vec<String>> {
    reports
        .iter()
        .map(|(rule, _, items)| items.iter().filter(|item| !gone(rule, item)).cloned().collect::<Vec<_>>())
        .filter(|items| !items.is_empty())
        .collect()
}

// Each report's rule, the entries that accept all of it and those of the items it lists, with `entry` in the setting.
fn listed_reports(files: &[(&str, &str)], entry: &str) -> Vec<(String, Vec<String>, Vec<String>)> {
    let pyproject =
        format!("{LAZY_PYPROJECT}\n[tool.simplint.imports]\nfilter-lazy-effects = [{EVERY_TIER}, {entry}]\n");
    let base = [("pyproject.toml", pyproject.as_str()), ("pkg/__init__.py", "")];
    let root = common::project(&[&base[..], files].concat());
    printed_lazy_reports(root.path(), "SMP318,SMP319,SMP320", &["--no-cache"])
        .iter()
        .map(|report| {
            let wholes = report.split_once("; accept all with ").expect("the entries that accept the report").1;
            let wholes: Vec<String> = wholes.split(", ").map(|whole| whole.trim_matches('`').to_owned()).collect();
            let rule = wholes[0].split(':').nth(2).expect("the rule of the entry").to_owned();
            (rule, wholes, item_entries(report))
        })
        .collect()
}

// Each report prints the entry that accepts it: pasted into the setting, that entry drops its report and no other.
#[test]
fn every_printed_entry_accepts_exactly_its_report() {
    let main = "lazy import pkg.hooks\nlazy import pkg.handlers\n\nexec(CODE)\n\n\ndef use():\n    return pkg.hooks, \
                pkg.handlers\n";
    let files = [
        ("pkg/__init__.py", ""),
        ("pkg/main.py", main),
        ("pkg/hooks.py", "import atexit\n\natexit.register(print)\n"),
        ("pkg/handlers.py", "from pkg.reg import install\n\ninstall()\n"),
        ("pkg/reg.py", "STATE = []\n\n\ndef install():\n    STATE.append(1)\n"),
        ("pkg/compat.py", "try:\n    import numpy\nexcept ImportError:\n    pass\n"),
        GUARDED_TARGET,
    ];
    let reports = |entry: &str| {
        let settings = format!("[tool.simplint.imports]\nfilter-lazy-effects = [{entry}]\n");
        uncertain_of(&settings, "SMP318,SMP319,SMP320", &files)
    };
    let all = reports("");
    let printed: Vec<(usize, &str)> = all
        .iter()
        .enumerate()
        .flat_map(|(at, report)| {
            let accept = report.split_once("; accept all with ").expect("an entry to accept the report").1;
            accept.split(", ").map(move |entry| (at, entry.trim_matches('`')))
        })
        .collect();
    let accepted: Vec<(&str, Vec<String>)> =
        printed.iter().map(|(_, entry)| (*entry, reports(&format!("\"{entry}\"")))).collect();
    let expected: Vec<(&str, Vec<String>)> = printed
        .iter()
        .map(|(at, entry)| {
            let others = all.iter().enumerate().filter(|(other, _)| other != at).map(|(_, report)| report.clone());
            (*entry, others.collect())
        })
        .collect();
    assert_eq!((all.len(), printed.len(), accepted), (4, 4, expected));
}
