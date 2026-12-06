use std::fs;
use std::path::Path;

use test_case::test_case;

use crate::common;

const PROJECT: &str = "[project]\nname = \"x\"\nversion = \"0\"\n";
const HOOK: &str = "repos:\n  - repo: https://github.com/henryiii/flake8-lazy\n    hooks:\n      - id: flake8-lazy\n";

fn sibling_package(prefix: &str) -> Vec<(String, &'static str)> {
    [
        ("package/__init__.py", ""),
        ("package/sub/__init__.py", ""),
        ("package/sub/sibling.py", common::CLEAN_MODULE),
        ("package/sub/module.py", "from package.sub import sibling\n"),
    ]
    .map(|(name, content)| (format!("{prefix}{name}"), content))
    .into()
}

fn sibling_import_reported(root: &Path) -> bool {
    common::check(root, &["--select", "absolute-sibling-import"]).1.contains("SMP302")
}

// Switching to a relative import can invalidate a flake8-lazy declaration.
#[test_case("[tool.flake8-lazy]\n", None, false ; "pyproject_table")]
#[test_case("", Some((".pre-commit-config.yaml", HOOK)), false ; "pre_commit_hook")]
#[test_case("", Some((".pre-commit-config.yml", HOOK)), false ; "pre_commit_hook_yml")]
#[test_case(
    "", Some(("prek.toml", "[[repos]]\nrepo = \"x\"\nhooks = [{ id = \"flake8-lazy\" }]\n")), false
    ; "prek_hook"
)]
#[test_case(
    "",
    Some((
        "prek.toml",
        "[[repos]]\nrepo = \"a\"\n[[repos]]\nrepo = \"b\"\nhooks = \"none\"\n[[repos]]\nrepo = \"c\"\n\
        hooks = [{ id = \"flake8-lazy\" }]\n",
    )),
    false
    ; "prek_hook_after_repos_without_hooks"
)]
#[test_case(
    "",
    Some((".pre-commit-config.yaml", "repos:\n  - repo: x\n    hooks:\n      - id: 'flake8-lazy'  # lazy imports\n")),
    false
    ; "pre_commit_hook_trailing_comment"
)]
#[test_case(
    "",
    Some((".pre-commit-config.yaml", "repos:\n  - repo: x\n    hooks:\n      - id: flake8-lazy\t# lazy imports\n")),
    false
    ; "pre_commit_hook_tab_comment"
)]
#[test_case(
    "",
    Some((".pre-commit-config.yaml", "repos:\n  - repo: x\n    hooks:\n      - id: flake8\n        \
        additional_dependencies: [flake8-lazy]\n")),
    true
    ; "additional_dependency_reports"
)]
#[test_case(
    "",
    Some((".pre-commit-config.yaml", "repos:\n  - repo: x\n    hooks:\n      # - id: flake8-lazy\n      - id: other\
        \n")),
    true
    ; "commented_hook_reports"
)]
#[test_case("", None, true ; "unconfigured_reports")]
fn absolute_sibling_import_follows_flake8_lazy(pyproject: &str, hook: Option<(&str, &str)>, reported: bool) {
    let mut files = sibling_package("");
    files.push(("pyproject.toml".to_owned(), pyproject));
    files.extend(hook.map(|(name, text)| (name.to_owned(), text)));
    assert_eq!(sibling_import_reported(common::project(&files).path()), reported);
}

// A repository's pre-commit hook can apply to a project below the repository root.
#[test]
fn absolute_sibling_import_finds_hook_above_the_project() {
    let mut files = sibling_package("monorepo/pkg/");
    files.push(("monorepo/pkg/pyproject.toml".to_owned(), PROJECT));
    files.push(("monorepo/.pre-commit-config.yaml".to_owned(), HOOK));
    files.push(("monorepo/.git/HEAD".to_owned(), "ref: refs/heads/main\n"));
    assert!(!sibling_import_reported(common::project(&files).path().join("monorepo").as_path()));
}

#[test]
fn absolute_sibling_import_stops_at_the_repository_root() {
    let mut files = sibling_package("outer/repo/");
    files.push(("outer/.pre-commit-config.yaml".to_owned(), HOOK));
    files.push(("outer/repo/pyproject.toml".to_owned(), PROJECT));
    files.push(("outer/repo/.git/HEAD".to_owned(), "ref: refs/heads/main\n"));
    assert!(sibling_import_reported(common::project(&files).path().join("outer/repo").as_path()));
}

#[test]
fn absolute_sibling_import_reads_parent_hooks_only_inside_a_repository() {
    let mut files = sibling_package("home/repo/");
    files.push(("home/.pre-commit-config.yaml".to_owned(), "repos: []\n"));
    let config = format!("{PROJECT}\n[tool.ruff]\nrespect-gitignore = false\n[tool.simplint]\n");
    files.push(("home/repo/pyproject.toml".to_owned(), &config));
    let root = common::project(&files);
    let project = root.path().join("home/repo");
    assert!(sibling_import_reported(&project));
    fs::write(root.path().join("home/.pre-commit-config.yaml"), HOOK).expect("enable the parent hook");
    let in_repository = root.path().ancestors().any(|dir| dir.join(".git").exists());
    assert_eq!(sibling_import_reported(&project), !in_repository);
}

// The workspace settings can enable flake8-lazy outside the member's own `pyproject.toml`.
#[test]
fn absolute_sibling_import_finds_table_in_settings_pyproject() {
    let mut files = sibling_package("workspace/member/");
    files.push(("workspace/member/pyproject.toml".to_owned(), PROJECT));
    files.push((
        "workspace/pyproject.toml".to_owned(),
        "[tool.simplint]\n[tool.flake8-lazy.standalone]\napply = \"list\"\n",
    ));
    assert!(!sibling_import_reported(common::project(&files).path().join("workspace").as_path()));
}

#[test]
fn absolute_sibling_import_nested_project_sees_outer_hook() {
    let mut files = sibling_package("");
    files.push(("pyproject.toml".to_owned(), PROJECT));
    files.push((".pre-commit-config.yaml".to_owned(), HOOK));
    files.extend(sibling_package("tests/fixture/"));
    files.push(("tests/fixture/pyproject.toml".to_owned(), PROJECT));
    assert!(!sibling_import_reported(common::project(&files).path()));
}

#[test]
fn absolute_sibling_import_nested_project_without_pyproject_sees_outer_hook() {
    let mut files = sibling_package("");
    files.push(("pyproject.toml".to_owned(), PROJECT));
    files.push((".pre-commit-config.yaml".to_owned(), HOOK));
    files.extend(sibling_package("tests/proj/"));
    files.push(("tests/proj/conf.py".to_owned(), ""));
    assert!(!sibling_import_reported(common::project(&files).path()));
}

#[test]
fn absolute_sibling_import_without_pyproject_reads_hook_at_run_root() {
    let mut files = sibling_package("");
    files.push((".pre-commit-config.yaml".to_owned(), HOOK));
    assert!(!sibling_import_reported(common::project(&files).path()));
}

#[test]
fn isolated_run_does_not_read_hook_configurations() {
    let mut files = sibling_package("");
    files.push(("pyproject.toml".to_owned(), PROJECT));
    files.push(("prek.toml".to_owned(), "[[repos]]\nrepo = \"x\"\nhooks = [{ id = \"flake8-lazy\" }]\n"));
    let root = common::project(&files);
    let isolated = common::check(root.path(), &["--isolated", "--select", "absolute-sibling-import"]).1;
    assert_eq!((isolated.contains("SMP302"), sibling_import_reported(root.path())), (true, false));
}

#[test_case("SMP101", (0, false) ; "rule_off_does_not_read_it")]
#[test_case("absolute-sibling-import", (1, true) ; "rule_on_reads_it")]
fn unparsable_hook_configuration_counts_as_no_hook(select: &str, expected: (i32, bool)) {
    let mut files = sibling_package("");
    files.push(("prek.toml".to_owned(), "[[repos]\n"));
    let root = common::project(&files);
    let (status, _, stderr) = common::check(root.path(), &["--select", select]);
    assert_eq!((status, stderr.contains("Failed to parse")), expected);
}

#[cfg(unix)]
#[test_case("SMP101", (0, false) ; "rule_off_does_not_read_it")]
#[test_case("absolute-sibling-import", (1, true) ; "rule_on_reads_it")]
fn unreadable_hook_configuration_counts_as_no_hook(select: &str, expected: (i32, bool)) {
    let mut files = sibling_package("");
    files.push((".pre-commit-config.yaml".to_owned(), HOOK));
    let root = common::project(&files);
    common::set_mode(&root.path().join(".pre-commit-config.yaml"), 0o000);
    let (status, _, stderr) = common::check(root.path(), &["--select", select]);
    assert_eq!((status, stderr.contains("Failed to read")), expected);
}

// The hook ID is ASCII even when unrelated text in the file is not UTF-8.
#[test]
fn latin1_hook_configuration_still_counts() {
    let mut files = sibling_package("");
    files.push(("pyproject.toml".to_owned(), PROJECT));
    let root = common::project(&files);
    fs::write(
        root.path().join(".pre-commit-config.yaml"),
        b"repos:\n  - repo: x # \xe9\xe9\n    hooks:\n      - id: flake8-lazy\n",
    )
    .expect("write hook configuration");
    assert!(!sibling_import_reported(root.path()));
}

// A `from` import would retain the old value after the function reassigns the module global.
#[test]
fn module_attribute_import_keeps_names_a_function_rebinds_through_global() {
    let root = common::project(&[
        ("pkg/__init__.py", ""),
        ("pkg/config.py", "_run = True\n\n\ndef set_run(run: bool) -> None:\n    global _run\n    _run = run\n"),
        ("pkg/setters.py", "from . import config\n\n\ndef check() -> bool:\n    return config._run\n"),
    ]);
    let stdout = common::check(root.path(), &["--unsafe-fixes", "--select", "SMP304"]).1;
    assert_eq!((stdout.contains("SMP304 Import `_run`"), stdout.contains("SMP304 [*]")), (true, false), "{stdout}");
}

#[test_case("numpy_api = __import__(\"numpy_api\")" ; "dunder_import")]
#[test_case("import numpy_api" ; "plain_import")]
fn module_attribute_import_reports_a_module_read_through_an_import_of_its_name(import: &str) {
    let root = common::project(&[
        ("pkg/__init__.py", ""),
        ("pkg/numpy_api.py", "TABLE = {\"a\": 1}\n"),
        ("pkg/gen.py", "from . import numpy_api\n\n\ndef table() -> dict:\n    return numpy_api.TABLE\n"),
        ("pkg/verify.py", &format!("def check() -> object:\n    {import}\n    return numpy_api.full_api\n")),
    ]);
    let stdout = common::check(root.path(), &["--select", "SMP304", "pkg"]).1;
    assert_eq!(
        stdout,
        common::native(
            "pkg/gen.py:5:12: SMP304 Import `TABLE` from `.numpy_api` instead of reaching it through the module\
             \nFound 1 error.\n1 unsafe fix available with `--fix --unsafe-fixes`.\n"
        )
    );
}

#[test]
fn module_attribute_import_reports_each_same_named_module_read_through_an_import() {
    let root = common::project(&[
        ("pkg/__init__.py", ""),
        ("pkg/numpy_api.py", "TABLE = {\"a\": 1}\n"),
        ("pkg/gen.py", "from . import numpy_api\n\n\ndef table() -> dict:\n    return numpy_api.TABLE\n"),
        ("tools/__init__.py", ""),
        ("tools/numpy_api.py", "TABLE = {\"a\": 1}\n"),
        ("tools/gen.py", "from . import numpy_api\n\n\ndef table() -> dict:\n    return numpy_api.TABLE\n"),
        (
            "tools/verify.py",
            "def check() -> object:\n    numpy_api = __import__(\"numpy_api\")\n    return numpy_api.full_api\n",
        ),
    ]);
    let stdout = common::check(root.path(), &["--select", "SMP304"]).1;
    assert_eq!(
        (
            stdout.contains(&common::native("pkg/gen.py:5:12: SMP304 Import `TABLE`")),
            stdout.contains(&common::native("tools/gen.py:5:12: SMP304 Import `TABLE`"))
        ),
        (true, true),
        "{stdout}"
    );
}

#[test]
fn module_attribute_import_fixes_after_first_report_is_suppressed() {
    let root = common::project(&[
        ("pkg/__init__.py", ""),
        ("pkg/mod.py", "def alpha() -> int:\n    return 1\n\n\ndef beta() -> int:\n    return 2\n"),
        ("pkg/use.py", "from . import mod\n\nprint(mod.alpha())  # noqa: SMP304\nprint(mod.beta())\n"),
    ]);
    common::fix_unsafe(root.path(), "SMP304");
    assert_eq!(
        common::read(root.path(), "pkg/use.py"),
        "from .mod import alpha, beta\n\nprint(alpha())  # noqa: SMP304\nprint(beta())\n"
    );
}

// Importing `VALUE` directly would read it before `a` finishes initializing. An import under `TYPE_CHECKING` cannot
// create that runtime cycle here.
#[test_case(
    "from . import a\n\n\ndef helper() -> int:\n    return a.VALUE\n", false
    ; "runtime_back_import"
)]
#[test_case(
    "from typing import TYPE_CHECKING\n\nif TYPE_CHECKING:\n    from . import a\n\n\ndef helper() -> int:\n    return a.VALUE\n",
    true
    ; "type_checking_back_import"
)]
fn module_attribute_import_withholds_the_fix_in_an_import_cycle(partner: &str, fixable: bool) {
    let root = common::project(&[
        ("pkg/__init__.py", ""),
        ("pkg/a.py", "from . import b\n\nVALUE = 1\n\n\ndef run() -> int:\n    return b.helper()\n"),
        ("pkg/b.py", partner),
    ]);
    let stdout = common::check(root.path(), &["--select", "SMP304"]).1;
    assert_eq!((stdout.matches("SMP304 Import").count(), stdout.contains("unsafe fix")), (2, fixable), "{stdout}");
}

#[test]
fn module_attribute_import_fix_leaves_shadowed_reads_alone() {
    let root = common::project(&[
        ("pkg/__init__.py", ""),
        ("pkg/findings.py", "class DbWriter:\n    pass\n"),
        (
            "pkg/consumer.py",
            "from . import findings\n\n\ndef write(findings: object) -> object:\n    return findings.DbWriter()\n\n\n\
             writer = findings.DbWriter()\n",
        ),
    ]);
    common::fix_unsafe(root.path(), "SMP304");
    assert_eq!(
        common::read(root.path(), "pkg/consumer.py"),
        "from .findings import DbWriter\n\n\ndef write(findings: object) -> object:\n    return findings.DbWriter()\
         \n\n\nwriter = DbWriter()\n"
    );
}

#[test]
fn module_attribute_import_leaves_aliased_top_level_package_reads_alone() {
    let root = common::project(&[
        ("pkg/__init__.py", "NAT = object()\n"),
        ("pkg/core/__init__.py", "def helper() -> int:\n    return 1\n"),
        ("pkg/core/common.py", "def helper() -> int:\n    return 1\n"),
        ("aliased_top.py", "import pkg as pd\n\n\ndef check() -> object:\n    return pd.NAT\n"),
        ("same_name.py", "import pkg as pkg\n\n\ndef check() -> object:\n    return pkg.NAT\n"),
        ("aliased_submodule.py", "import pkg.core.common as com\n\n\ndef check() -> int:\n    return com.helper()\n"),
        ("aliased_package.py", "import pkg.core as core\n\n\ndef check() -> int:\n    return core.helper()\n"),
    ]);
    let stdout = common::check(root.path(), &["--select", "SMP304"]).1;
    let missing: Vec<&str> = [
        "same_name.py:5:12: SMP304 Import `NAT`",
        "aliased_submodule.py:5:12: SMP304 Import `helper`",
        "aliased_package.py:5:12: SMP304 Import `helper`",
    ]
    .into_iter()
    .filter(|location| !stdout.contains(&common::native(location)))
    .collect();
    assert_eq!((stdout.contains("aliased_top.py"), missing), (false, Vec::<&str>::new()), "{stdout}");
}

#[test_case("" ; "ruff_unselected")]
#[test_case("\"PLC2701\"" ; "ruff_selected")]
fn module_attribute_import_reports_private_module_attributes(ruff_select: &str) {
    let root = common::project(&[
        ("pyproject.toml", &format!("[tool.ruff]\nlint.preview = true\nlint.select = [{ruff_select}]\n")),
        ("pkg/__init__.py", ""),
        (
            "pkg/main.py",
            "class _Limit:\n    pass\n\n\ndef _compute_max_logs(raw: str) -> int:\n    return int(raw)\n\n\ndef run() \
                -> int:\n    return 0\n",
        ),
        (
            "pkg/commands.py",
            "from . import main\n\n\ndef limit(raw: str) -> int:\n    return main._compute_max_logs(raw)\n",
        ),
        (
            "pkg/cli.py",
            "from pkg import main\n\n\ndef limit(raw: str) -> int:\n    return main._compute_max_logs(raw)\n",
        ),
        (
            "tests/test_main.py",
            "from pkg import main\n\n\ndef test_max_logs() -> None:\n    assert main._compute_max_logs(\"3\") == 3\
                \n    assert main.run() == 0\n",
        ),
        ("tests/test_types.py", "from pkg import main\n\n\ndef check(limit: main._Limit) -> None:\n    return None\n"),
        (
            "tests/test_mixed.py",
            "from pkg import main\n\n\ndef check(limit: main._Limit) -> bool:\n    return isinstance(limit, \
                main._Limit)\n",
        ),
    ]);
    let stdout = common::check(root.path(), &["--select", "SMP304"]).1;
    for location in [
        "pkg/cli.py:5:12:",
        "pkg/commands.py:5:12:",
        "tests/test_main.py:5:12:",
        "tests/test_main.py:6:12:",
        "tests/test_mixed.py:4:18:",
        "tests/test_mixed.py:5:30:",
        "tests/test_types.py:4:18:",
    ] {
        assert!(stdout.contains(&common::native(location)), "{stdout}");
    }
}

#[test_case("" ; "ruff_unselected")]
#[test_case("\"PLC2701\"" ; "ruff_selected")]
fn module_attribute_import_reports_public_names_of_private_modules(ruff_select: &str) {
    let root = common::project(&[
        ("pyproject.toml", &format!("[tool.ruff]\nlint.preview = true\nlint.select = [{ruff_select}]\n")),
        ("pkg/__init__.py", ""),
        ("pkg/_store.py", "class Store:\n    pass\n"),
        (
            "tests/test_store.py",
            "import pkg._store as store\n\n\ndef test_store() -> None:\n    assert store.Store()\n",
        ),
    ]);
    let stdout = common::check(root.path(), &["--select", "SMP304"]).1;
    assert!(stdout.contains(&common::native("tests/test_store.py:5:12:")), "{stdout}");
}

#[test]
fn module_attribute_import_reports_private_names_in_typing_contexts() {
    let root = common::project(&[
        (
            "pyproject.toml",
            "[project]\nrequires-python = \">=3.14\"\n\n[tool.ruff]\nlint.preview = true\nlint.select = [\"PLC2701\"]\n\
             lint.flake8-type-checking.runtime-evaluated-base-classes = [\"pydantic.BaseModel\"]\n",
        ),
        ("pkg/__init__.py", ""),
        ("pkg/main.py", "class _Limit:\n    pass\n\n\ndef _f() -> int:\n    return 1\n"),
        ("pkg/sub/__init__.py", ""),
        ("pkg/sub/use.py", "from pkg import main\n\n\ndef go() -> int:\n    return main._f()\n"),
        (
            "tests/test_a.py",
            "from typing import TYPE_CHECKING\n\nfrom pkg import main\n\nif TYPE_CHECKING:\n    Alias = main._Limit\n",
        ),
        ("tests/test_b.py", "from pkg import main\n\n\ndef ident[T: main._Limit](value: T) -> T:\n    return value\n"),
        (
            "tests/test_c.py",
            "from pydantic import BaseModel\n\nfrom pkg import main\n\n\nclass Model(BaseModel):\n    limit: \
                main._Limit\n",
        ),
        ("tests/test_d.py", "from pkg import main\n\n\ndef check(limit: main._Limit) -> None:\n    return None\n"),
        ("tests/test_e.py", "from pkg import main\n\ntype Alias = main._Limit\n"),
    ]);
    let stdout = common::check(root.path(), &["--select", "SMP304"]).1;
    for location in [
        "pkg/sub/use.py:5:12:",
        "tests/test_a.py:6:13:",
        "tests/test_b.py:4:14:",
        "tests/test_c.py:7:12:",
        "tests/test_d.py:4:18:",
        "tests/test_e.py:3:14:",
    ] {
        assert!(stdout.contains(&common::native(location)), "{stdout}");
    }
}

const RUNTIME_SETTINGS: &str = "lint.flake8-type-checking.runtime-evaluated-decorators = { \"fastapi.FastAPI.get\" = \
    \"required\", \"fastapi.FastAPI.post\" = \"ambiguous\" }\n\
    lint.flake8-type-checking.runtime-evaluated-base-classes = { \"pydantic.BaseModel\" = \"ambiguous\" }\n";

#[test_case("" ; "unconfigured")]
#[test_case(RUNTIME_SETTINGS ; "configured")]
fn module_attribute_import_reports_private_names_with_runtime_evaluation_settings(settings: &str) {
    let root = common::project(&[
        (
            "pyproject.toml",
            &format!(
                "[project]\nrequires-python = \">=3.14\"\n\n[tool.ruff]\nlint.preview = true\nlint.select = \
                    [\"PLC2701\"]\n{settings}"
            ),
        ),
        ("pkg/__init__.py", ""),
        ("pkg/main.py", "class _Limit:\n    pass\n"),
        (
            "tests/test_routes.py",
            "from fastapi import FastAPI\n\nfrom pkg import main\n\napp = FastAPI()\n\n\n@app.get(\"/\")\ndef \
                route(limit: main._Limit) -> None:\n    return None\n\n\n@app.post(\"/\")\ndef create(limit: \
                main._Limit) -> None:\n    return None\n",
        ),
        (
            "tests/test_models.py",
            "from pydantic import BaseModel\n\nfrom pkg import main\n\n\nclass Model(BaseModel):\n    limit: \
                main._Limit\n",
        ),
        (
            "tests/test_unlisted.py",
            "from fastapi import FastAPI\n\nfrom pkg import main\n\napp = FastAPI()\n\n\n@app.put(\"/\")\ndef \
                replace(limit: main._Limit) -> None:\n    return None\n",
        ),
        ("tests/test_other.py", "from pkg import main\n\n\nclass Other(Exception):\n    limit: main._Limit\n"),
    ]);
    let stdout = common::check(root.path(), &["--select", "SMP304"]).1;
    let missing: Vec<&str> = [
        "tests/test_routes.py:9:18:",
        "tests/test_routes.py:14:19:",
        "tests/test_models.py:7:12:",
        "tests/test_unlisted.py:9:20:",
        "tests/test_other.py:5:12:",
    ]
    .into_iter()
    .filter(|location| !stdout.contains(&common::native(location)))
    .collect();
    assert_eq!(missing, Vec::<&str>::new(), "{stdout}");
}

// Removing a backport import can break a consumer that imports the name from this module. A004 can also report that
// binding when the import shadows a builtin.
#[test_case(
    "from exceptiongroup import ExceptionGroup\n", "from pkg.compat import ExceptionGroup\n", false, false
    ; "imported_by_another_module"
)]
#[test_case(
    "from exceptiongroup import ExceptionGroup\n__all__ = [\"ExceptionGroup\"]\n", "", false, false
    ; "listed_in_all"
)]
#[test_case(
    "from exceptiongroup import ExceptionGroup\n", "from pkg.other import ExceptionGroup\n", true, true
    ; "imported_from_another_module"
)]
#[test_case("from exceptiongroup import ExceptionGroup\n", "from pkg import compat\n", true, true ; "module_imported")]
#[test_case(
    "from exceptiongroup import ExceptionGroup as group\n", "from pkg.compat import ExceptionGroup\n", true, false
    ; "aliased_name"
)]
#[test_case(
    "from exceptiongroup import ExceptionGroup, BaseExceptionGroup as BEG\n", "", true, false
    ; "aliased_with_builtin"
)]
fn backport_import_follows_builtin_import_shadowing(compat: &str, consumer: &str, reported: bool, removed: bool) {
    let root = common::project(&[
        ("pyproject.toml", "[project]\nname = \"x\"\nversion = \"0\"\nrequires-python = \">=3.11\"\n"),
        ("pkg/__init__.py", ""),
        ("pkg/compat.py", compat),
        ("pkg/other.py", "ExceptionGroup = object()\n"),
        ("pkg/run.py", consumer),
    ]);
    let stdout = common::check(root.path(), &["--select", "SMP305", "pkg"]).1;
    common::fix_unsafe(root.path(), "SMP305");
    assert_eq!(
        (
            stdout.contains(&common::native("pkg/compat.py:1:1: SMP305")),
            !common::read(root.path(), "pkg/compat.py").contains("from exceptiongroup"),
        ),
        (reported, removed),
        "{stdout}"
    );
}

#[test]
fn backport_import_keeps_report_for_a_builtin_the_ignorelist_allows() {
    let root = common::project(&[
        (
            "pyproject.toml",
            "[project]\nname = \"x\"\nversion = \"0\"\nrequires-python = \">=3.11\"\n\n[tool.ruff.lint.flake8-builtins]\
                \nignorelist = [\"ExceptionGroup\"]\n",
        ),
        ("pkg/__init__.py", ""),
        ("pkg/compat.py", "from exceptiongroup import ExceptionGroup\n"),
        ("pkg/run.py", "from pkg.compat import ExceptionGroup\n"),
    ]);
    let stdout = common::check(root.path(), &["--select", "SMP305", "pkg"]).1;
    assert!(stdout.contains(&common::native("pkg/compat.py:1:1: SMP305")), "{stdout}");
}

// Dropping `__lazy_modules__` changes an import's timing if the fix leaves a formerly lazy import eager. Imports in the
// body and handlers of a `try` are already eager.
#[test_case("import json\n\nif FLAG:\n    import json as nested\n", false ; "nested_in_if")]
#[test_case("import json\n\nif FLAG:\n    pass\nelse:\n    import json as fallback\n", false ; "nested_in_else")]
#[test_case("import json\n\nwith LOCK:\n    from json import dumps\n", false ; "nested_in_with")]
#[test_case("import json\n\nfor _ in range(1):\n    import json as loop\n", false ; "nested_in_for")]
#[test_case("import json\n\nwhile FLAG:\n    from json import dumps\n", false ; "nested_in_while")]
#[test_case("import json\n\nmatch FLAG:\n    case 1:\n        import json as matched\n", false ; "nested_in_match")]
#[test_case(
    "import json\n\ntry:\n    pass\nexcept ImportError:\n    pass\nelse:\n    import json as fallback\n", false
    ; "try_else"
)]
#[test_case("import json\n\ntry:\n    pass\nfinally:\n    import json as cleanup\n", false ; "try_finally")]
#[test_case(
    "import json\n\ntry:\n    pass\nexcept ImportError:\n    pass\nelse:\n    import json as fallback\nfinally:\n    \
        pass\n",
    true
    ; "try_else_with_finally"
)]
#[test_case(
    "import json\n\ntry:\n    if FLAG:\n        import json as guarded\nexcept ImportError:\n    pass\n", true
    ; "try_body"
)]
#[test_case("import json\n\ntry:\n    pass\nexcept ImportError:\n    import json as fallback\n", true ; "try_handler")]
#[test_case("import json\n\nfrom . import helper\n", true ; "relative_import_without_a_package")]
#[test_case("import json, os\nimport json as backend\n", false ; "mixed_and_standalone")]
#[test_case("import json\n\ndef load():\n    import json as local\n    return local\n", true ; "function_body")]
fn lazy_modules_list_keeps_list_for_an_import_the_fix_leaves_eager(body: &str, fixable: bool) {
    let root = common::project(&[
        ("pyproject.toml", "[project]\nname = \"x\"\nversion = \"0\"\nrequires-python = \">=3.15\"\n"),
        ("consumer.py", &format!("__lazy_modules__ = [\"json\"]\n\n{body}")),
    ]);
    common::fix_unsafe(root.path(), "SMP307");
    assert_eq!(common::read(root.path(), "consumer.py").contains("__lazy_modules__"), !fixable);
}

// The module before `import` determines the match. In package `pkg`, `from . import helper` matches `pkg` and `from
// .helper import VALUE` matches `pkg.helper`.
#[test_case("pkg.helper", "import pkg.helper", "from . import helper\n", false ; "relative_name_of_listed_submodule")]
#[test_case(
    "pkg.helper", "import pkg.helper", "from .helper import VALUE\n", true
    ; "relative_module_of_listed_module"
)]
#[test_case("pkg.helper", "import pkg.helper", "from . import other\n", false ; "relative_import_of_another_module")]
#[test_case("pkg", "import pkg", "from . import helper\n", true ; "relative_name_under_listed_package")]
#[test_case(
    "{__spec__.parent}.helper", "import pkg.helper", "from .helper import VALUE\n", true
    ; "spec_parent_entry"
)]
fn lazy_modules_list_matches_a_relative_import_by_its_module(listed: &str, import: &str, relative: &str, held: bool) {
    let root = common::project(&[
        ("pyproject.toml", "[project]\nname = \"x\"\nversion = \"0\"\nrequires-python = \">=3.15\"\n"),
        ("pkg/__init__.py", ""),
        ("pkg/helper.py", common::CLEAN_MODULE),
        ("pkg/other.py", "VALUE = 2\n"),
        (
            "pkg/consumer.py",
            &format!(
                "__lazy_modules__ = [{}\"{listed}\"]\n\n{import}\n{relative}\nprint(pkg.helper.VALUE)\n",
                if listed.starts_with('{') { "f" } else { "" }
            ),
        ),
    ]);
    common::fix_unsafe(root.path(), "SMP307");
    let fixed = common::read(root.path(), "pkg/consumer.py");
    assert_eq!((fixed.contains("__lazy_modules__"), fixed.contains(&format!("lazy {relative}"))), (false, held));
}

#[test_case("from pkg import config\n", true ; "uncommented_import")]
#[test_case("from pkg import (  # keep: settings live here\n    config,\n)\n", false ; "comment_in_import")]
#[test_case("from pkg import config  # keep: settings live here\n", true ; "trailing_comment_survives")]
fn module_attribute_import_keeps_an_import_with_a_comment(import: &str, fixable: bool) {
    let root = common::project(&[
        ("pkg/__init__.py", ""),
        ("pkg/config.py", "LIMIT = 1\n"),
        ("pkg/use.py", &format!("{import}\n\ndef limit() -> int:\n    return config.LIMIT\n")),
    ]);
    let stdout = common::check(root.path(), &["--no-cache", "--select", "SMP304", "pkg"]).1;
    common::fix_unsafe(root.path(), "SMP304");
    assert_eq!(
        (
            stdout.contains(&common::native("pkg/use.py:")),
            common::read(root.path(), "pkg/use.py").contains("config.LIMIT")
        ),
        (true, !fixable),
        "{stdout}"
    );
}

#[test_case("try:\n    import json\nexcept ImportError:\n    json = None\n", true ; "uncommented_guard")]
#[test_case("try:\n    import json  # keep\nexcept ImportError:\n    json = None\n", false ; "comment_in_body")]
#[test_case(
    "try:\n    import json\nexcept ImportError:  # pragma: no cover\n    json = None\n", false
    ; "comment_in_handler"
)]
fn dependency_import_guard_keeps_a_guard_with_a_comment(guard: &str, fixable: bool) {
    let root = common::project(&[("mod.py", guard)]);
    let stdout = common::check(root.path(), &["--no-cache", "--select", "SMP303", "mod.py"]).1;
    common::fix_unsafe(root.path(), "SMP303");
    assert_eq!(
        (stdout.contains("mod.py:1:1: SMP303"), common::read(root.path(), "mod.py").contains("except ImportError")),
        (true, !fixable),
        "{stdout}"
    );
}

// A missing platform module or optional C accelerator can justify an import guard. A leading underscore alone is
// insufficient.
#[test_case("asyncio.unix_events", "asyncio", 0 ; "asyncio_unix_events")]
#[test_case("multiprocessing.popen_forkserver", "multiprocessing", 0 ; "multiprocessing_popen_forkserver")]
#[test_case("_pickle", "_pickle", 0 ; "accelerator_pickle")]
#[test_case("_json", "_json", 0 ; "accelerator_json")]
#[test_case("json", "json", 1 ; "ordinary_module")]
#[test_case("_thread", "_thread", 1 ; "private_thread")]
#[test_case("_collections_abc", "_collections_abc", 1 ; "private_collections_abc")]
#[test_case("_io", "_io", 1 ; "private_io")]
#[test_case("_weakref", "_weakref", 1 ; "private_weakref")]
#[test_case("concurrent.futures._base", "concurrent", 1 ; "private_submodule_base")]
#[test_case("importlib._bootstrap", "importlib", 1 ; "private_submodule_bootstrap")]
fn dependency_import_guard_ignores_platform_and_accelerator_modules(module: &str, name: &str, reports: usize) {
    let root =
        common::project(&[("mod.py", &format!("try:\n    import {module}\nexcept ImportError:\n    {name} = None\n"))]);
    common::assert_report_count(root.path(), "SMP303", reports);
}

#[test_case("import json\n\nTEXT = json.dumps([])\n", true ; "attribute")]
#[test_case("import json\nimport json\n\nTEXT = json.dumps([])\n", false ; "bound_twice")]
#[test_case("import json\n\nTEXT = json.dumps([])\nprint(json)\n", false ; "used_as_value")]
#[test_case("import json\n\nTEXT = json.__name__\n", false ; "dunder")]
fn module_attribute_import_outside_modules(source: &str, reported: bool) {
    let root = common::project(&[
        ("pyproject.toml", "[tool.simplint.imports]\nmodule-attribute-scope = [\"stdlib\"]\n"),
        ("consumer.py", source),
    ]);
    let stdout = common::check(root.path(), &["--no-cache", "--select", "SMP304"]).1;
    assert_eq!(stdout.contains("Import `"), reported, "{stdout}");
}

#[test_case(
    "module-attribute-scope = [\"stdlib\"]\n", "from . import helpers\nimport json\n\nTEXT = json.dumps(helpers.VALUE)\n", true
    ; "beside_a_run_module"
)]
#[test_case(
    "module-attribute-scope = [\"stdlib\"]\nmodule-attributes = [\"json\"]\n", "import json\n\nTEXT = json.dumps([])\n",
    false ; "kept_on_the_module"
)]
#[test_case(
    "module-attribute-scope = [\"os\"]\n", "import os.path as osp\n\nTEXT = osp.join(\"a\")\n", true
    ; "submodule_of_listed_module"
)]
fn module_attribute_import_scope(settings: &str, source: &str, reported: bool) {
    let root = common::project(&[
        ("pyproject.toml", &format!("[tool.simplint.imports]\n{settings}")),
        ("pkg/__init__.py", ""),
        ("pkg/consumer.py", source),
        ("pkg/helpers.py", "VALUE = []\n"),
    ]);
    let stdout = common::check(root.path(), &["--no-cache", "--select", "SMP304"]).1;
    assert_eq!(stdout.contains("Import `dumps`") || stdout.contains("Import `join`"), reported, "{stdout}");
}

// An import required to load the package must be available to its users. Tests, deferred imports and environment guards
// can have different requirements.
#[test_case("dependencies = [\"requests\", \"google-auth\"]\n", &["yaml", "attrs", "click"] ; "listed")]
#[test_case(
    "dependencies = [\"requests\", \"google-auth\", \"pyyaml\", \"attrs\", \"click\"]\n", &[]
    ; "declared"
)]
#[test_case(
    "dependencies = [\"requests\", \"google-auth\", \"attrs\", \"click\"]\noptional-dependencies.yaml = \
     [\"PyYAML\"]\n", &[]
    ; "extra"
)]
#[test_case("dynamic = [\"dependencies\"]\n", &[] ; "dynamic")]
fn undeclared_dependency_reports_imports_no_requirement_installs(project: &str, reported: &[&str]) {
    let core = "import sys\nfrom typing import TYPE_CHECKING\n\nimport requests\nimport yaml\nfrom google.auth import \
                default\n\nfrom pkg import helpers\n\ntry:\n    import rich\nexcept ImportError:\n    import \
                colorama\n\nif TYPE_CHECKING:\n    import numpy\nelse:\n    import attrs\n\nif \
                sys.version_info < (3, 11):\n    import tomli\n\nif sys.flags.optimize:\n    import click\n\n\ndef \
                plot() -> None:\n    import matplotlib\n";
    let root = common::project(&[
        ("pyproject.toml", format!("[project]\nname = \"pkg\"\n{project}").as_str()),
        ("pkg/__init__.py", "from pkg import core\n"),
        ("pkg/core.py", core),
        ("pkg/helpers.py", ""),
        ("pkg/pytest_plugin.py", "import pytest\n"),
        ("tests/__init__.py", ""),
        ("tests/test_core.py", "import pytest\n"),
    ]);
    let (_, stdout, _) = common::check(root.path(), &["--no-cache", "--select", "undeclared-dependency"]);
    let found: Vec<&str> =
        common::reports(&stdout, "SMP312").into_iter().filter_map(|line| line.split('`').nth(1)).collect();
    assert_eq!(found, reported, "{stdout}");
}

#[test]
fn undeclared_dependency_reports_imports_other_guards_leave() {
    let core = "import config\nimport os\n\ntry:\n    import rich\nexcept AttributeError:\n    pass\n\nif config.DEBUG:\n    \
                import click\n\nif os.name == \"nt\":\n    import colorama\n";
    let root = common::project(&[
        ("pyproject.toml", "[project]\nname = \"pkg\"\ndependencies = []\n"),
        ("pkg/__init__.py", "from pkg import core\n"),
        ("pkg/core.py", core),
        ("config.py", "DEBUG = False\n"),
    ]);
    let (_, stdout, _) = common::check(root.path(), &["--no-cache", "--select", "undeclared-dependency"]);
    let found: Vec<&str> =
        common::reports(&stdout, "SMP312").into_iter().filter_map(|line| line.split('`').nth(1)).collect();
    assert_eq!(found, ["rich", "click"], "{stdout}");
}

#[test]
fn undeclared_dependency_judges_each_module_of_an_import() {
    let root = common::project(&[
        ("pyproject.toml", "[project]\nname = \"pkg\"\ndependencies = []\n"),
        ("pkg/__init__.py", "import vendored, yaml\n"),
        ("vendored.py", ""),
    ]);
    let (_, stdout, _) = common::check(root.path(), &["--no-cache", "--select", "undeclared-dependency"]);
    let found: Vec<&str> =
        common::reports(&stdout, "SMP312").into_iter().filter_map(|line| line.split('`').nth(1)).collect();
    assert_eq!(found, ["yaml"], "{stdout}");
}

// Test fixtures can list unused requirements deliberately.
#[test]
fn unused_dependency_leaves_a_test_fixture_project_alone() {
    let root = common::project(&[
        ("pyproject.toml", "[project]\nname = \"app\"\ndependencies = [\"requests\"]\n"),
        ("src/app/__init__.py", ""),
        ("tests/fixture/pyproject.toml", "[project]\nname = \"fixture-pkg\"\ndependencies = [\"typing-extensions\"]\n"),
        ("tests/fixture/src/fixture_pkg/__init__.py", ""),
    ]);
    let (_, stdout, _) = common::check(root.path(), &["--no-cache", "--select", "unused-dependency"]);
    let found: Vec<&str> =
        common::reports(&stdout, "SMP313").into_iter().filter_map(|line| line.split('`').nth(1)).collect();
    assert_eq!(found, ["requests"], "{stdout}");
}

// A deferred production import can still require the dependency. A marker can limit installation to another
// environment.
#[test_case("dependencies = [\"requests\", \"google-auth\", \"tomli; python_version < '3.11'\"]\n", &[] ; "used")]
#[test_case("dependencies = [\"requests\", \"google-auth\", \"pytest-mock\"]\n", &["pytest-mock"] ; "test_only")]
#[test_case("dependencies = [\"requests\"]\ndynamic = [\"dependencies\"]\n", &[] ; "dynamic")]
#[test_case("dependencies = [\"requests\", \"PKG\"]\n", &[] ; "own_name_spelled_otherwise")]
fn unused_dependency_reports_requirements_nothing_imports(project: &str, reported: &[&str]) {
    let root = common::project(&[
        ("pyproject.toml", format!("[project]\nname = \"pkg\"\n{project}").as_str()),
        ("pkg/__init__.py", "import requests\n"),
        ("pkg/core.py", "def load() -> None:\n    from google import auth\n\n    print(auth)\n"),
        ("tests/__init__.py", ""),
        ("tests/test_core.py", "import pytest_mock\n"),
    ]);
    let (_, stdout, _) = common::check(root.path(), &["--no-cache", "--select", "unused-dependency"]);
    let lines = common::reports(&stdout, "SMP313");
    let found: Vec<&str> = lines.iter().filter_map(|line| line.split('`').nth(1)).collect();
    let location = common::native("pkg/__init__.py:1:1:");
    assert_eq!((found, lines.iter().all(|line| line.starts_with(&location))), (reported.to_vec(), true), "{stdout}");
}

const TWO_DEPENDENCIES: &str = "[project]\nname = \"pkg\"\ndependencies = [\"node-semver\", \"some-dist\"]\n";
const TOP_LEVEL: &str = "some_dist-1.0.dist-info/top_level.txt";
const RECORDED: &str = "some_dist-1.0.dist-info/RECORD";
const RECORD: &str = "elsewhere/__init__.py,sha256=x,1\n__pycache__/single.cpython-314.pyc,,\nsingle.py,,\n\
                      native.cpython-314-x86_64-linux-gnu.so,,\nhook.pth,,\nLICENSE,,\n\
                      some_dist-1.0.dist-info/METADATA,,\n../../bin/tool,,\n";

// The requirements `unused-dependency` reports for the project at `root`, with the environment `variables` set.
fn unused_requirements(root: &Path, variables: &[(&str, &str)]) -> Vec<String> {
    let args = ["check", "--output-format", "concise", "--no-cache", "--select", "unused-dependency"];
    let (_, stdout, _) = common::simplint_with(root, &args, "", variables);
    let reports = common::reports(&stdout, "SMP313");
    reports.iter().filter_map(|line| line.split('`').nth(1)).map(str::to_owned).collect()
}

// A distribution can install modules under a name its own does not tell; the project's environment records them in
// its `site-packages`.
#[test_case(&[], "import elsewhere\n", &["node-semver", "some-dist"] ; "environment_without_the_distribution")]
#[test_case(&[(TOP_LEVEL, "Elsewhere\n")], "import elsewhere\n", &["node-semver"] ; "top_level_txt")]
#[test_case(
    &[(RECORDED, RECORD), ("elsewhere/__init__.py", "")], "import elsewhere\n", &["node-semver"] ; "record_package"
)]
#[test_case(&[(RECORDED, RECORD)], "import single\n", &["node-semver"] ; "record_module")]
#[test_case(&[(RECORDED, RECORD)], "import native\n", &["node-semver"] ; "record_extension")]
#[test_case(
    &[(RECORDED, RECORD)], "import tool\nimport hook\nimport __pycache__\n", &["node-semver", "some-dist"]
    ; "record_metadata_scripts_and_path_files"
)]
fn unused_dependency_reads_the_modules_a_distribution_installs(
    installed: &[(&str, &str)],
    source: &str,
    reported: &[&str],
) {
    let root = common::project(&[("pyproject.toml", TWO_DEPENDENCIES), ("pkg/__init__.py", source)]);
    common::python_environment(&root.path().join(".venv"), installed);
    assert_eq!(unused_requirements(root.path(), &[]), reported);
}

// Without an environment only a distribution's own name tells what it installs; a `.venv` folder without
// `pyvenv.cfg` is no environment, and a configured path that names none neither fails the rule nor falls back.
#[test_case("", &[], "import nodesemver\n", &["some-dist"] ; "name_without_its_separator")]
#[test_case("", &[], "import elsewhere\n", &["node-semver", "some-dist"] ; "no_environment")]
#[test_case(
    "", &[(".venv/lib/python3.14/site-packages/some_dist-1.0.dist-info/top_level.txt", "Elsewhere\n")],
    "import elsewhere\n", &["node-semver", "some-dist"] ; "folder_without_pyvenv_cfg"
)]
#[test_case(
    "\n[tool.simplint.imports]\npython = \"missing\"\n", &[], "import elsewhere\n", &["node-semver", "some-dist"]
    ; "configured_environment_missing"
)]
fn unused_dependency_without_an_environment(setting: &str, files: &[(&str, &str)], source: &str, reported: &[&str]) {
    let pyproject = format!("{TWO_DEPENDENCIES}{setting}");
    let root =
        common::project(&[&[("pyproject.toml", pyproject.as_str()), ("pkg/__init__.py", source)][..], files].concat());
    assert_eq!(unused_requirements(root.path(), &[]), reported);
}

// An activated environment wins over the project's `.venv`, and `imports.python` over both; only the chosen one
// installs `some-dist`.
#[test_case("", &[(TOP_LEVEL, "elsewhere\n")], &[] ; "active_environment")]
#[test_case(
    "\n[tool.simplint.imports]\npython = \"configured\"\n", &[], &[(TOP_LEVEL, "elsewhere\n")]
    ; "configured_environment"
)]
fn unused_dependency_reads_the_chosen_environment(setting: &str, active: &[(&str, &str)], configured: &[(&str, &str)]) {
    let pyproject = format!("[project]\nname = \"pkg\"\ndependencies = [\"some-dist\"]\n{setting}");
    let root = common::project(&[("pyproject.toml", pyproject.as_str()), ("pkg/__init__.py", "import elsewhere\n")]);
    common::python_environment(&root.path().join(".venv"), &[]);
    common::python_environment(&root.path().join("configured"), configured);
    let variable = common::python_environment(&root.path().join("active"), active).display().to_string();
    assert_eq!(unused_requirements(root.path(), &[("VIRTUAL_ENV", &variable)]), Vec::<String>::new());
}

#[test_case(
    "\"\"\"Doc.\"\"\"\n\nfrom __future__ import annotations\n\nimport json\n\n\ndef dump() -> str:\n    return json.dumps(1)\n",
    "\"\"\"Doc.\"\"\"\n\nfrom __future__ import annotations\n\n__lazy_modules__ = [\"json\"]\n\nimport json\n\n\ndef dump() -> str:\n    return json.dumps(1)\n"
    ; "below_docstring_and_future"
)]
#[test_case(
    "import json\n\nprint(json.dumps(1))\n", "import json\n\nprint(json.dumps(1))\n"
    ; "used_while_loading"
)]
#[test_case("from __future__ import annotations\n", "from __future__ import annotations\n" ; "future_only")]
#[test_case(
    "\"\"\"Doc.\"\"\"\n\nimport json\n\n\ndef dump() -> str:\n    return json.dumps(1)  # not in __lazy_modules__\n",
    "\"\"\"Doc.\"\"\"\n\n__lazy_modules__ = [\"json\"]\n\nimport json\n\n\ndef dump() -> str:\n    return json.dumps(1)  # not in __lazy_modules__\n"
    ; "name_only_in_a_comment"
)]
#[test_case(
    "from __future__ import annotations; import json\n\n\ndef dump() -> str:\n    return json.dumps(1)\n",
    "from __future__ import annotations; import json\n\n\ndef dump() -> str:\n    return json.dumps(1)\n"
    ; "future_shares_the_line"
)]
fn require_lazy_modules_writes_a_new_list(source: &str, expected: &str) {
    let root = common::project(&[
        (
            "pyproject.toml",
            "[project]\nname = \"x\"\nrequires-python = \">=3.10\"\n\n[tool.simplint.imports]\nrequire-lazy-modules = true\n",
        ),
        ("mod.py", source),
    ]);
    common::fix_unsafe(root.path(), "SMP314");
    assert_eq!(common::read(root.path(), "mod.py"), expected);
}

#[test_case("[f\"{__spec__.parent}.x\"]", 1 ; "spec_parent")]
#[test_case("[f\"{__spec__.parent.rsplit('.', 1)[0]}.x\"]", 1 ; "spec_parent_rsplit")]
#[test_case("[f\"{(__spec__.parent or '').rsplit('.', 1)[0]}.x\"]", 1 ; "guarded_spec_parent_rsplit")]
#[test_case("[f\"{__spec__.parent}.x\" \".y\"]", 0 ; "concatenated")]
#[test_case("[f\"a{__spec__.parent}\"]", 0 ; "text_before_parent")]
#[test_case("[f\"{__spec__.parent}x\"]", 0 ; "no_dot_after_parent")]
#[test_case("[f\"{__spec__.parent!r}.x\"]", 0 ; "conversion")]
#[test_case("[f\"{name}.x\"]", 0 ; "other_name")]
#[test_case("[f\"{__spec__.parent[0]}.x\"]", 0 ; "subscript_of_attribute")]
#[test_case("[f\"{split('.', 1)[0]}.x\"]", 0 ; "call_of_name")]
#[test_case("[f\"{__spec__.parent.rsplit('.')[0]}.x\"]", 0 ; "rsplit_without_count")]
#[test_case("[f\"{__spec__.parent.split('.', 1)[0]}.x\"]", 0 ; "split")]
#[test_case("[f\"{(__spec__.parent or 'x').rsplit('.', 1)[0]}.x\"]", 0 ; "guard_with_text")]
#[test_case("[\"json\"]\nother = __lazy_modules__", 0 ; "read_again")]
#[test_case("other = [\"json\"]", 0 ; "chained_assignment")]
fn lazy_modules_entry_spellings(value: &str, reports: usize) {
    let root = common::project(&[
        ("pkg/__init__.py", ""),
        ("pkg/sub/__init__.py", ""),
        ("pkg/sub/mod.py", &format!("__lazy_modules__ = {value}\n")),
    ]);
    common::assert_report_count(root.path(), "SMP316", reports);
}

#[test]
fn missing_lazy_module_reports_an_unresolved_relative_import() {
    let root = common::project(&[(
        "mod.py",
        "__lazy_modules__ = []\n\nfrom .helper import VALUE\n\n\ndef value() -> int:\n    return VALUE\n",
    )]);
    let (_, stdout, _) = common::check(root.path(), &["--select", "SMP314"]);
    assert_eq!(common::reports(&stdout, "SMP314").len(), 1, "{stdout}");
    assert!(stdout.contains("`.helper` is first used after the module loads"), "{stdout}");
}

#[test_case("nt" ; "windows")]
#[test_case("posix" ; "unix")]
fn platform_specific_modules_can_stay_lazy(module: &str) {
    let source = format!("lazy import {module}\n");
    let root = common::project(&[("platforms.py", &source)]);
    let (code, _, _) = common::check(root.path(), &["--fix", "--select", "SMP316", "--target-version", "py315"]);
    assert_eq!((code, common::read(root.path(), "platforms.py")), (0, source));
}
