use std::path::Path;

use test_case::test_case;

use super::fixtures::{INSTALL, SIX};
use super::{AT_MAIN, LAZY_MAIN, LAZY_PYPROJECT, deferred, lazy_reports, uncertain, uncertain_of, uncertain_target};
use crate::common;

const PRE_LAZY_PYPROJECT: &str = "[project]\nname = \"x\"\nrequires-python = \">=3.12\"\n";
const EFFECTS: (&str, &str) = ("pkg/target.py", "import os\n\nos.environ[\"X\"] = \"1\"\n\n\nclass Thing:\n    pass\n");
const QUIET_MODULE: (&str, &str) = ("pkg/quiet.py", "VALUE = 1\n");
const QUIET_SUBMODULE: (&str, &str) = ("pkg/sub/quiet.py", "VALUE = 1\n");
const LISTED: &str = "__lazy_modules__ = []\n\nimport json\nimport pkg.quiet as quiet\nimport pkg.target as target\n\n\n\
                      def use():\n    return json, quiet, target\n";
const FROM_IMPORTS: &str = "__lazy_modules__ = []\n\nfrom pkg.quiet import VALUE\nfrom pkg.target import Thing\n\n\ndef use():\n    return VALUE, Thing\n";
const ORDER_DEPENDENT: &str = "__lazy_modules__ = []\n\nimport json\n\nexec(CODE)\n\n\ndef use():\n    return json\n";
const BAN_JSON: &str = "[tool.ruff.lint.flake8-tidy-imports]\nban-lazy = [\"json\"]\n";
const RUNS_TID254: &str = "[tool.ruff.lint]\nselect = [\"TID254\"]\n";

// The modules `missing-lazy-module` proposes for `pkg/main.py`, beside a `.venv` holding `installed`.
fn proposed(settings: &str, main: &str, installed: &[(&str, &str)]) -> Vec<String> {
    let pyproject = format!("{PRE_LAZY_PYPROJECT}{settings}");
    let files =
        [("pyproject.toml", pyproject.as_str()), ("pkg/__init__.py", ""), ("pkg/main.py", main), QUIET_MODULE, EFFECTS];
    let root = common::project(&files);
    common::python_environment(&root.path().join(".venv"), installed);
    modules_proposed(root.path())
}

fn modules_proposed(root: &Path) -> Vec<String> {
    lazy_reports(root, "SMP314", &["--no-cache"])
        .iter()
        .map(|report| report.split('`').nth(1).expect("the module in backticks").to_owned())
        .collect()
}

// Importing `pkg.sub.quiet` loads `pkg` first, so listing it would defer the package's load effects too.
#[test_case("", &["pkg.sub.quiet", "pkg.sub"] ; "quiet_package")]
#[test_case("import os\n\nos.environ[\"X\"] = \"1\"\n", &[] ; "package_with_load_effects")]
fn missing_lazy_module_leaves_a_module_whose_package_has_load_effects(package: &str, expected: &[&str]) {
    let main = "__lazy_modules__ = []\n\nimport pkg.sub.quiet\nfrom pkg.sub import quiet\n\n\ndef use():\n    return \
                pkg.sub.quiet, quiet\n";
    let root = common::project(&[
        ("pyproject.toml", PRE_LAZY_PYPROJECT),
        ("app/__init__.py", ""),
        ("app/main.py", main),
        ("pkg/__init__.py", package),
        ("pkg/sub/__init__.py", ""),
        QUIET_SUBMODULE,
    ]);
    assert_eq!(modules_proposed(root.path()), expected);
}

#[test_case("", LISTED, &["json", "pkg.quiet"] ; "module_with_load_effects_left_out")]
#[test_case(
    "[tool.simplint.imports]\nrequire-lazy-modules = true\n",
    "import json\nimport pkg.quiet as quiet\nimport pkg.target as target\n\n\ndef use():\n    return json, quiet, target\n",
    &["json", "pkg.quiet"] ;
    "first_list_required_in_a_run_without_lazy_imports"
)]
#[test_case("[tool.simplint.imports]\nfilter-lazy-effects = [\"ignore:::pkg.target\"]\n", LISTED, &["json", "pkg.quiet", "pkg.target"] ; "allowed_module_proposed")]
#[test_case("[tool.simplint.imports]\nfilter-lazy-effects = [\"ignore::module-write\"]\n", LISTED, &["json", "pkg.quiet", "pkg.target"] ; "ignored_family_proposed")]
#[test_case("[tool.simplint.imports]\nfilter-lazy-effects = [\"ignore::SMP318:pkg.target\"]\n", LISTED, &["json", "pkg.quiet", "pkg.target"] ; "printed_entry_proposed")]
#[test_case("[tool.simplint.imports]\nfilter-lazy-effects = [\"ignore::process-call\"]\n", LISTED, &["json", "pkg.quiet"] ; "other_effect_ignored_left_out")]
#[test_case("[tool.simplint.imports]\nfilter-lazy-effects = [\"ignore::module-write\", \"error:os.*\"]\n", LISTED, &["json", "pkg.quiet"] ; "effect_brought_back_left_out")]
#[test_case("", ORDER_DEPENDENT, &[] ; "order_dependent_left_out")]
#[test_case("[tool.simplint.imports]\nfilter-lazy-effects = [\"ignore::SMP320:pkg.main\"]\n", ORDER_DEPENDENT, &["json"] ; "order_dependence_ignored_proposed")]
#[test_case(BAN_JSON, LISTED, &["pkg.quiet"] ; "banned_module_left_out")]
#[test_case(&format!("{RUNS_TID254}{BAN_JSON}"), LISTED, &["pkg.quiet"] ; "banned_module_left_out_with_tid254")]
#[test_case("[tool.ruff.lint.flake8-tidy-imports]\nban-lazy = [\"pkg\"]\n", LISTED, &["json"] ; "banned_package_covers_its_modules")]
#[test_case("[tool.ruff.lint.flake8-tidy-imports]\nban-lazy = { include = \"all\", exclude = [\"json\"] }\n", LISTED, &["json"] ; "banned_all_but_excluded")]
#[test_case(
    "",
    "__lazy_modules__ = []\n\nfrom pkg import quiet\n\n\ndef use():\n    return quiet\n",
    &["pkg"] ;
    "package_holding_the_importer_proposed"
)]
#[test_case(
    "",
    "__lazy_modules__ = []\n\nfrom . import quiet, target\n\n\ndef use():\n    return quiet, target\n",
    &[] ;
    "relative_import_with_load_effects_left_out"
)]
#[test_case(
    "",
    "__lazy_modules__ = []\n\nfrom .quiet import VALUE\n\n\ndef use():\n    return VALUE\n",
    &["pkg.quiet"] ;
    "relative_import_proposed"
)]
#[test_case(
    "[tool.ruff.lint.flake8-tidy-imports]\nban-lazy = { include = \"all\", exclude = [\"pkg.quiet\"] }\n",
    FROM_IMPORTS,
    &["pkg.quiet"] ;
    "all_but_the_module_of_a_from_import"
)]
#[test_case(
    "[tool.ruff.lint.flake8-tidy-imports]\nban-lazy = { include = \"all\", exclude = [\"json\"] }\n",
    FROM_IMPORTS,
    &[] ;
    "all_bans_the_module_of_a_from_import"
)]
#[test_case(
    "[tool.ruff.lint.flake8-tidy-imports]\nban-lazy = [\"pkg.quiet.VALUE\"]\n",
    FROM_IMPORTS,
    &[] ;
    "banned_member"
)]
fn missing_lazy_module_leaves_eager_modules(settings: &str, main: &str, expected: &[&str]) {
    assert_eq!(proposed(settings, main, &[]), expected);
}

// `uncertain-lazy-import` reports code not proven harmless, not a load effect, so the module may still be listed, and
// selecting that rule changes nothing.
#[test_case("SMP314" ; "uncertain_lazy_import_off")]
#[test_case("SMP314,SMP319" ; "uncertain_lazy_import_on")]
fn missing_lazy_module_proposes_a_module_running_unproven_code(codes: &str) {
    let main = "__lazy_modules__ = []\n\nimport pkg.caller as caller\n\n\ndef use():\n    return caller\n";
    let files = [
        ("pyproject.toml", PRE_LAZY_PYPROJECT),
        ("pkg/__init__.py", ""),
        ("pkg/main.py", main),
        ("pkg/caller.py", INSTALL),
        ("pkg/reg.py", "STATE = []\n\n\ndef install():\n    STATE.append(1)\n"),
    ];
    let root = common::project(&files);
    assert_eq!(
        lazy_reports(root.path(), codes, &["--no-cache"]),
        [common::native(
            "pkg/main.py:3:8-3:28 `pkg.caller` is first used after the module loads; list it in `__lazy_modules__` to \
             load it then"
        )]
    );
}

#[test_case("", &[] ; "environment_found")]
#[test_case("[tool.simplint.imports]\npython = false\n", &["six"] ; "environment_off")]
fn missing_lazy_module_leaves_installed_module_with_load_effects(settings: &str, expected: &[&str]) {
    let main = "__lazy_modules__ = []\n\nimport six\n\n\ndef use():\n    return six\n";
    assert_eq!(proposed(settings, main, &[("six.py", SIX)]), expected);
}

// `pkg/main.py` after `up-type-checking-lazy-import` fixes it, and whether the rule still reports it.
fn type_checking_fixed(settings: &str, main: &str) -> (String, bool) {
    let pyproject = format!("{LAZY_PYPROJECT}{settings}");
    let files =
        [("pyproject.toml", pyproject.as_str()), ("pkg/__init__.py", ""), ("pkg/main.py", main), QUIET_MODULE, EFFECTS];
    let root = common::project(&files);
    let (_, stdout, _) = common::check(root.path(), &["--fix", "--unsafe-fixes", "--no-cache", "--select", "SMP306"]);
    (common::read(root.path(), "pkg/main.py"), stdout.contains("SMP306"))
}

const GUARD: &str = "from typing import TYPE_CHECKING\n\nif TYPE_CHECKING:\n";

#[test_case("", "import pkg.target" ; "module_with_load_effects")]
#[test_case("", "from . import target" ; "relative_module_with_load_effects")]
#[test_case("", "from pkg.target import Thing" ; "name_from_a_module_with_load_effects")]
#[test_case("[tool.ruff.lint.flake8-tidy-imports]\nban-lazy = [\"pkg.quiet\"]\n", "import pkg.quiet" ; "banned_module")]
#[test_case("[tool.ruff.lint.flake8-tidy-imports]\nban-lazy = \"all\"\n", "import pkg.quiet" ; "all_banned")]
fn up_type_checking_lazy_import_withholds_the_fix(settings: &str, import: &str) {
    let source = format!("{GUARD}    {import}\n");
    assert_eq!(type_checking_fixed(settings, &source), (source, true));
}

// A module with a lazy import asks nothing of a run of this rule alone, yet that import still tells what reading the
// name it binds loads: `pkg.user` takes the name from `pkg.binder`, which loads the module it binds the name from.
#[test_case("lazy from pkg.target import Thing\n", "from pkg.binder import Thing\n", false ; "load_effects_behind")]
#[test_case("lazy from pkg.quiet import VALUE\n", "from pkg.binder import VALUE\n", true ; "quiet_behind")]
fn up_type_checking_lazy_import_reads_what_a_lazily_bound_name_loads(binder: &str, user: &str, fixed: bool) {
    let main = format!("{GUARD}    import pkg.user\n");
    let root = common::project(&[
        ("pyproject.toml", LAZY_PYPROJECT),
        ("pkg/__init__.py", ""),
        ("pkg/main.py", &main),
        ("pkg/binder.py", binder),
        ("pkg/user.py", user),
        QUIET_MODULE,
        EFFECTS,
    ]);
    let (_, stdout, _) = common::check(root.path(), &["--fix", "--unsafe-fixes", "--no-cache", "--select", "SMP306"]);
    let expected = if fixed { ("\nlazy import pkg.user\n".to_owned(), false) } else { (main, true) };
    assert_eq!((common::read(root.path(), "pkg/main.py"), stdout.contains("SMP306")), expected);
}

// A cached run of one lazy import rule leaves facts that answer only what that rule asks; a later run of a rule that
// asks of other files collects them again and reports as an uncached run does.
#[test_case("SMP306", "SMP318" ; "guarded_then_deferred")]
#[test_case("SMP318", "SMP306" ; "deferred_then_guarded")]
fn later_run_of_another_lazy_import_rule_reports_as_an_uncached_run(first: &str, second: &str) {
    let guarded = format!("{GUARD}    import pkg.target\n");
    let root = common::project(&[
        ("pyproject.toml", LAZY_PYPROJECT),
        ("pkg/__init__.py", ""),
        ("pkg/main.py", "lazy import pkg.target\n\n\ndef use():\n    return pkg.target\n"),
        ("pkg/guarded.py", &guarded),
        EFFECTS,
    ]);
    let uncached = common::check(root.path(), &["--no-cache", "--select", second]);
    common::check(root.path(), &["--select", first]);
    let cached = common::check(root.path(), &["--select", second]);
    assert_eq!((uncached.1.contains(second), cached), (true, uncached));
}

#[test_case("", "pkg.quiet" ; "plain")]
#[test_case("[tool.simplint.imports]\nfilter-lazy-effects = [\"ignore:::pkg.target\"]\n", "pkg.target" ; "allowed")]
#[test_case(
    "[tool.simplint.imports]\nfilter-lazy-effects = [\"ignore:os.environ:module-write\"]\n", "pkg.target"
    ; "every_effect_ignored"
)]
fn up_type_checking_lazy_import_fixes_a_module_that_may_wait(settings: &str, module: &str) {
    let fixed = type_checking_fixed(settings, &format!("{GUARD}    import {module}\n"));
    assert_eq!(fixed, (format!("\nlazy import {module}\n"), false));
}

// Code not proven harmless is no load effect, so the fix applies either way; `uncertain-lazy-import`, when selected,
// then reports the import the fix made lazy.
#[test_case("SMP306", &[] ; "uncertain_lazy_import_off")]
#[test_case(
    "SMP306,SMP319",
    &[uncertain(
        "pkg/main.py:2:13-2:23",
        "pkg.caller",
        "`pkg.reg.install` (call at `pkg/caller.py:3`; changes `pkg.reg.STATE`)"
    )] ;
    "uncertain_lazy_import_on"
)]
fn up_type_checking_lazy_import_fixes_a_module_running_unproven_code(codes: &str, expected: &[String]) {
    let root = common::project(&[
        ("pyproject.toml", LAZY_PYPROJECT),
        ("pkg/__init__.py", ""),
        ("pkg/main.py", &format!("{GUARD}    import pkg.caller\n")),
        ("pkg/caller.py", INSTALL),
        ("pkg/reg.py", "STATE = []\n\n\ndef install():\n    STATE.append(1)\n"),
    ]);
    let reports = lazy_reports(root.path(), codes, &["--fix", "--unsafe-fixes", "--no-cache"]);
    assert_eq!(
        (common::read(root.path(), "pkg/main.py"), reports),
        ("\nlazy import pkg.caller\n".to_owned(), expected.to_vec())
    );
}

// The facts that find a guarded module's load effects read the guard as the rule does, in a run with no lazy import.
#[test_case("from typing import TYPE_CHECKING as TC\n\nif TC:\n" ; "aliased_constant")]
#[test_case("import typing as t\n\nif t.TYPE_CHECKING:\n" ; "aliased_module")]
#[test_case("import typing_extensions\n\nif typing_extensions.TYPE_CHECKING:\n" ; "typing_extensions_module")]
#[test_case("from typing_extensions import TYPE_CHECKING\n\nif TYPE_CHECKING:\n" ; "typing_extensions_constant")]
fn up_type_checking_lazy_import_reads_every_spelling_of_the_guard(guard: &str) {
    let effects = format!("{guard}    import pkg.target\n");
    // A use of the import keeps Ruff's F401 from removing it once it is lazy, and the guard's import goes with it.
    let use_quiet = "\n\ndef use(value: pkg.quiet.VALUE) -> None:\n    print(value)\n";
    let quiet = format!("{guard}    import pkg.quiet\n{use_quiet}");
    let fixed = format!("\nlazy import pkg.quiet\n{use_quiet}");
    assert_eq!(
        (type_checking_fixed("", &effects), type_checking_fixed("", &quiet)),
        ((effects.clone(), true), (fixed, false))
    );
}

const BAN_PKG: &str = "[tool.ruff.lint.flake8-tidy-imports]\nban-lazy = [\"pkg\"]\n";
const ALL_BUT_TARGET: &str =
    "[tool.ruff.lint.flake8-tidy-imports]\nban-lazy = { include = \"all\", exclude = [\"pkg.target\"] }\n";
const ALL_BUT_PKG: &str =
    "[tool.ruff.lint.flake8-tidy-imports]\nban-lazy = { include = \"all\", exclude = [\"pkg\"] }\n";

const ALL_BUT_JSON: &str =
    "[tool.ruff.lint.flake8-tidy-imports]\nban-lazy = { include = \"all\", exclude = [\"json\"] }\n";

fn banned_effects(settings: &str, main: &str) -> Vec<String> {
    uncertain_of(settings, "SMP318", &[("pkg/__init__.py", ""), ("pkg/main.py", main), EFFECTS])
}

#[test_case(&format!("{RUNS_TID254}{BAN_PKG}"), "lazy import pkg.target\n" ; "banned_package_with_tid254")]
#[test_case(&format!("{RUNS_TID254}{ALL_BUT_JSON}"), "lazy import pkg.target\n" ; "all_banned")]
#[test_case(
    &format!("{RUNS_TID254}[tool.ruff.lint.flake8-tidy-imports]\nban-lazy = [\"pkg.target.Thing\"]\n"),
    "lazy from pkg.target import Thing\n"
    ; "banned_member"
)]
#[test_case(&format!("{RUNS_TID254}{ALL_BUT_JSON}"), "lazy from pkg.target import Thing\n" ; "all_bans_the_module_of_a_from_import")]
// A file that silences TID254 chose to, as a `noqa` does, so Ruff still owns the case there.
#[test_case(
    &format!("{RUNS_TID254}[tool.ruff.lint.per-file-ignores]\n\"pkg/main.py\" = [\"TID254\"]\n{BAN_PKG}"),
    "lazy import pkg.target\n"
    ; "tid254_ignored_for_the_file"
)]
fn side_effect_lazy_import_leaves_what_tid254_reports(settings: &str, main: &str) {
    assert_eq!(banned_effects(settings, main), Vec::<String>::new());
}

// Where `side-effect-lazy-import` reports `EFFECTS` on a `from` import of a member, when TID254 leaves it.
const AT_MEMBER: &str = "pkg/main.py:1:29-1:34";

#[test_case(BAN_PKG, "lazy import pkg.target\n", AT_MAIN ; "banned_package_without_tid254")]
#[test_case(&format!("{RUNS_TID254}{ALL_BUT_TARGET}"), "lazy import pkg.target\n", AT_MAIN ; "excluded_from_the_ban")]
#[test_case(
    &format!("{RUNS_TID254}[tool.ruff.lint.flake8-tidy-imports]\nban-lazy = [\"pkg.target.Other\"]\n"),
    "lazy from pkg.target import Thing\n",
    AT_MEMBER
    ; "other_member_banned"
)]
#[test_case(&format!("{RUNS_TID254}[tool.ruff.lint.flake8-tidy-imports]\nban-lazy = [\"pk\"]\n"), "lazy import pkg.target\n", AT_MAIN ; "prefix_that_is_no_package")]
#[test_case(&format!("{RUNS_TID254}{ALL_BUT_TARGET}"), "lazy from pkg.target import Thing\n", AT_MEMBER ; "all_skips_the_members_of_an_excluded_module")]
#[test_case(&format!("{RUNS_TID254}{ALL_BUT_PKG}"), "lazy from pkg.target import Thing\n", AT_MEMBER ; "all_skips_the_members_of_an_excluded_package")]
#[test_case(&format!("{RUNS_TID254}{ALL_BUT_PKG}"), "lazy from pkg import target\n", "pkg/main.py:1:22-1:28" ; "all_skips_a_submodule_member")]
fn side_effect_lazy_import_reports_what_tid254_leaves(settings: &str, main: &str, at: &str) {
    let effect = "`pkg/target.py:3` imported-module-assignment: sets `os.environ[...]`";
    assert_eq!(banned_effects(settings, main), [deferred(at, "pkg.target", effect)]);
}

fn banned_install(selected: &str) -> Vec<String> {
    let files = [
        ("pkg/__init__.py", ""),
        LAZY_MAIN,
        ("pkg/reg.py", "STATE = []\n\n\ndef install():\n    STATE.append(1)\n"),
        ("pkg/target.py", INSTALL),
    ];
    uncertain_of(&format!("{selected}{BAN_PKG}"), "SMP319", &files)
}

#[test]
fn uncertain_lazy_import_leaves_what_tid254_reports() {
    assert_eq!(banned_install(RUNS_TID254), Vec::<String>::new());
}

#[test]
fn uncertain_lazy_import_reports_a_banned_import_without_tid254() {
    let install = "`pkg.reg.install` (call at `pkg/target.py:3`; changes `pkg.reg.STATE`)";
    assert_eq!(banned_install(""), [uncertain_target(install)]);
}

#[test]
fn up_type_checking_lazy_import_withholds_the_fix_from_order_dependent_code() {
    let source = format!("{GUARD}    import pkg.quiet\n\n\ndef run(code):\n    exec(code)\n");
    assert_eq!(type_checking_fixed("", &source), (source, true));
}

#[test]
fn missing_lazy_module_leaves_a_module_order_dependent_code_needs() {
    let main = "__lazy_modules__ = []\n\nimport json\n\n\ndef use(code):\n    exec(code)\n    return json\n";
    assert_eq!(proposed("", main, &[]), Vec::<String>::new());
}
