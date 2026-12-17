mod common;

use std::fs;
use std::path::Path;

use tempfile::TempDir;
use test_case::test_case;

use common::{CLEAN_MODULE, LAZY_PYPROJECT, PASSED, SECTION, SECTIONED, SINGLE_X, check, project, read, simplint};

#[test]
fn pyproject_configures_rules_and_target() {
    let root = project(&[
        (
            "pyproject.toml",
            r#"
[project]
requires-python = ">=3.14"
dependencies = ["Requests>=2"]
scripts = { tool = "cli:main" }

[tool.ruff]
line-length = 100
extend-exclude = ["generated"]

[tool.simplint]
select = ["SMP0", "SMP301", "SMP401"]
extend-select = ["SMP303"]
ignore = ["SMP001"]
per-file-ignores = { "legacy.py" = ["SMP101"] }
"#,
        ),
        ("cli.py", "def main() -> None:\n    pass\n"),
        (
            "module.py",
            "# --- helpers ---\nfrom __future__ import annotations\ntry:\n    import \
             requests\nexcept ImportError:\n    requests = None\n",
        ),
        ("legacy.py", "x = 1\n"),
        ("generated/output.py", "x = 1\n"),
    ]);
    assert_eq!(
        check(root.path(), &[]).1,
        "cli.py:1:5: SMP401 `main` is imported by other modules; list it in `__all__`\n\
          module.py:2:24: SMP301 [*] Annotations are evaluated lazily from Python 3.14; drop \
          `from __future__ import annotations`\n\
          module.py:3:1: SMP303 Import guard around a required dependency; import it directly and let a broken \
          install fail\n\
         Found 3 errors.\n[*] 1 fixable with `--fix` (2 unsafe fixes available with `--fix --unsafe-fixes`).\n"
    );
}

#[test]
fn pyproject_run_options_apply() {
    let root = project(&[
        (
            "pyproject.toml",
            "[tool.simplint]\nselect = [\"SMP001\"]\nfix = true\nshow-fixes = true\noutput-format = \"concise\"\n",
        ),
        ("module.py", SECTIONED),
    ]);
    assert_eq!(
        simplint(root.path(), &["check"]).1,
        "\nFixed 1 error:\n- module.py:\n    1 × SMP001 (section-comment)\n\nFound 1 error (1 fixed, 0 remaining).\n"
    );
}

#[test]
fn command_line_flags_override_pyproject_run_options() {
    let root = project(&[
        (
            "pyproject.toml",
            "[tool.simplint]\nselect = [\"SMP001\"]\nfix = true\nunsafe-fixes = true\nfix-only = true\n",
        ),
        ("module.py", SECTIONED),
    ]);
    assert_eq!(
        (
            check(root.path(), &["--no-fix-only", "--no-fix", "--no-unsafe-fixes", "--no-show-fixes"]).0,
            read(root.path(), "module.py")
        ),
        (1, SECTIONED.to_owned())
    );
}

#[test]
fn pyproject_unknown_simplint_key_fails() {
    let root = project(&[("pyproject.toml", "[tool.simplint]\nnot-an-option = 1\n"), ("module.py", CLEAN_MODULE)]);
    let (code, _, stderr) = check(root.path(), &[]);
    assert_eq!((code, stderr.contains("unknown field `not-an-option`")), (2, true));
}

#[test_case("[tool.simplint]\nselect = 1\n" ; "wrong_type")]
#[test_case("[project]\nname = 3\n" ; "project_wrong_type")]
#[test_case("[project\n" ; "not_toml")]
#[test_case("[tool.simplint]\ndocstring-style = \"numpy\"\n" ; "unknown_docstring_style")]
fn pyproject_invalid_fails(content: &str) {
    let root = project(&[("pyproject.toml", content), ("module.py", CLEAN_MODULE)]);
    let (code, _, stderr) = check(root.path(), &[]);
    assert_eq!((code, stderr.contains("Failed to parse")), (2, true));
}

#[test]
fn pyproject_extend_per_file_ignores_adds_to_per_file_ignores() {
    let root = project(&[
        (
            "pyproject.toml",
            "[tool.simplint]\nper-file-ignores = { \"other.py\" = [\"SMP001\"] }\nextend-per-file-ignores = \
             { \"module.py\" = [\"SMP101\"] }\n",
        ),
        ("module.py", "x = 1\n"),
        ("other.py", "# --- helpers ---\nx = 1\n"),
    ]);
    assert_eq!(
        check(root.path(), &["--select", "SMP001,SMP101"]),
        (1, format!("other.py:2:1: {SINGLE_X}\nFound 1 error.\n"), String::new())
    );
}

#[test]
fn dependency_guard_maps_import_names_and_skips_markers() {
    let root = project(&[
        ("pyproject.toml", "[project]\ndependencies = [\"PyYAML>=6\", \"tomli>=2; python_version < '3.11'\"]\n"),
        (
            "module.py",
            "try:\n    import yaml\nexcept ImportError:\n    yaml = None\ntry:\n    import \
             tomli\nexcept ImportError:\n    tomli = None\n",
        ),
    ]);
    assert_eq!(
        check(root.path(), &["--select", "SMP303"]).1,
        "module.py:1:1: SMP303 Import guard around a required dependency; import it directly and let a broken install \
         fail\nFound 1 error.\n1 unsafe fix available with `--fix --unsafe-fixes`.\n"
    );
}

#[test]
fn nested_pyproject_configures_its_own_files() {
    let root = project(&[
        ("pyproject.toml", "[tool.simplint]\nselect = [\"SMP101\"]\n"),
        ("sub/pyproject.toml", "[tool.simplint]\nselect = [\"SMP001\"]\n"),
        ("module.py", "x = 1\n"),
        ("sub/module.py", "x = 1\n"),
        ("sub/other.py", "y = 1\n"),
    ]);
    assert_eq!(check(root.path(), &[]).1, format!("module.py:1:1: {SINGLE_X}\nFound 1 error.\n"));
}

#[test]
fn nested_pyproject_without_simplint_table_keeps_the_parent_settings() {
    let root = project(&[
        ("pyproject.toml", "[tool.simplint]\nselect = [\"SMP1\"]\nignore = [\"SMP102\"]\n"),
        ("sub/pyproject.toml", "[project]\nname = \"sub\"\n"),
        ("sub/module.py", "# --- helpers ---\nx = 1\n"),
    ]);
    assert_eq!(
        check(root.path(), &[]).1,
        format!("{}:2:1: {SINGLE_X}\nFound 1 error.\n", common::native("sub/module.py"))
    );
}

#[test]
fn pyproject_without_simplint_table_still_gives_project_metadata() {
    let root = project(&[
        ("pyproject.toml", "[project]\nname = \"root\"\n"),
        ("sub/pyproject.toml", "[project]\nname = \"sub\"\ndependencies = [\"PyYAML\"]\n"),
        ("sub/module.py", "try:\n    import yaml\nexcept ImportError:\n    yaml = None\n"),
    ]);
    assert_eq!(check(root.path(), &["--select", "SMP303"]).0, 1);
}

// A workspace root can configure simplint without describing the project, so each member's own `[project]` and
// `[build-system]` decide whether it is a library, and a member without either inherits the root's.
#[test_case(
    "[project]\nname = \"ws\"\n[tool.simplint]\n", "[build-system]\nrequires = []\n[project]\nname = \"demo\"\n", 0 ;
    "member_library_under_unbuilt_root"
)]
#[test_case(
    "[build-system]\nrequires = []\n[project]\nname = \"ws\"\n[tool.simplint]\n", "[project]\nname = \"demo\"\n", 1 ;
    "member_application_under_built_root"
)]
#[test_case(
    "[build-system]\nrequires = []\n[project]\nname = \"ws\"\n[tool.simplint]\n", "[tool.ruff]\n", 0 ;
    "member_without_project_inherits_root"
)]
fn member_metadata_comes_from_its_own_pyproject(root_pyproject: &str, member_pyproject: &str, exit: i32) {
    let root = project(&[
        ("pyproject.toml", root_pyproject),
        ("sub/pyproject.toml", member_pyproject),
        ("sub/demo/__init__.py", "from ._app import run as run\n"),
        ("sub/demo/_app.py", "def run() -> None:\n    \"\"\"Run.\"\"\"\n"),
    ]);
    assert_eq!(check(root.path(), &["--select", "SMP407"]).0, exit);
}

// An ignore for an opt-in rule the project leaves off suppresses nothing, so it is stale.
#[test]
fn ignore_for_an_unselected_opt_in_rule_is_unused() {
    let root = project(&[("demo/__init__.py", "import os  # simplint: ignore[init-module-content]  # public\n")]);
    let (_, stdout, _) = check(root.path(), &["--no-cache", "--extend-select", "SMP009"]);
    assert_eq!(common::reports(&stdout, "SMP009").len(), 1, "{stdout}");
}

// An opt-in rule runs only when a selector names it, by code or by name; `ALL` and prefixes leave it out.
#[test_case("", &[], false ; "default")]
#[test_case("", &["--select", "ALL"], false ; "all")]
#[test_case("", &["--select", "SMP4"], false ; "prefix")]
#[test_case("", &["--select", "SMP407"], true ; "code")]
#[test_case("", &["--select", "init-module-content"], true ; "name")]
#[test_case("", &["--extend-select", "SMP407"], true ; "extend_select")]
#[test_case("[tool.simplint]\nextend-select = [\"init-module-content\"]\n", &[], true ; "configuration")]
#[test_case("[tool.simplint]\nextend-select = [\"SMP407\"]\nignore = [\"SMP4\"]\n", &[], true ; "named_beats_prefix")]
fn opt_in_rule_runs_only_when_named(pyproject: &str, args: &[&str], reported: bool) {
    let root = project(&[("pyproject.toml", pyproject), ("demo/__init__.py", "import os\n\nSEPARATOR = os.sep\n")]);
    let (_, stdout, _) = check(root.path(), &[&["--no-cache"], args].concat());
    assert_eq!(common::reports(&stdout, "SMP407").is_empty(), !reported, "{stdout}");
}

#[cfg(unix)]
#[test]
fn unreadable_pyproject_fails() {
    let root = project(&[("pyproject.toml", "[project]\n"), ("module.py", CLEAN_MODULE)]);
    common::set_mode(&root.path().join("pyproject.toml"), 0o000);
    let (code, _, stderr) = check(root.path(), &[]);
    assert_eq!((code, stderr.contains("Failed to read")), (2, true));
}

#[test_case(&[] ; "discovered")]
#[test_case(&["--config", "sub/pyproject.toml"] ; "config_file")]
fn unknown_selector_names_its_pyproject(flags: &[&str]) {
    let root =
        project(&[("sub/pyproject.toml", "[tool.simplint]\nselect = [\"SMP999\"]\n"), ("sub/module.py", CLEAN_MODULE)]);
    let (code, stdout, stderr) = check(root.path(), &[flags, &["sub"]].concat());
    assert_eq!((code, stdout.as_str()), (2, ""));
    let path = stderr
        .strip_prefix("simplint failed\n  Cause: Unknown rule selector `SMP999` in `select` from `")
        .and_then(|message| message.strip_suffix("`\n"))
        .expect("the error names the configuration file");
    assert_eq!(common::canonical(Path::new(path)), common::canonical(&root.path().join("sub/pyproject.toml")));
}

#[test]
fn isolated_ignores_configuration() {
    let root = project(&[
        ("pyproject.toml", "[tool.simplint]\nignore = [\"SMP101\"]\n[tool.ruff]\nexclude = [\"module.py\"]\n"),
        ("module.py", "x = 1\n"),
    ]);
    assert_eq!(check(root.path(), &["--isolated", "--select", "SMP101"]).0, 1);
}

#[test]
fn isolated_rejects_a_config_file() {
    let root = project(&[("ruff.toml", "line-length = 100\n"), ("module.py", "x = 1\n")]);
    let (code, _, stderr) = check(root.path(), &["--isolated", "--config", "ruff.toml"]);
    assert_eq!(
        (code, stderr.contains("The argument `--config=ruff.toml` cannot be used with `--isolated`")),
        (2, true)
    );
}

// The explicit ruff.toml overrides the project's selection. Without simplint settings its defaults apply.
#[test_case(
    "pyproject.toml",
    "[tool.simplint]\nselect = [\"SMP101\"]\n",
    "module.py:1:1: SMP101 Single-letter name `x`; use a descriptive name\nFound 1 error.\n" ;
    "pyproject"
)]
#[test_case(
    "ruff.toml",
    "target-version = \"py310\"\n",
    "module.py:1:1: SMP101 Single-letter name `x`; use a descriptive name\nmodule.py:1:1: \
      SMP102 Module-scope variable `x` should be named `X`\nmodule.py:1:1: SMP404 `x` is not in `__all__`; \
      name it `_x`\n\
      module.py:1:1: SMP601 `x` is never reassigned; annotate it `Final`\nFound 4 errors.\n3 unsafe fixes available \
      with `--fix --unsafe-fixes`.\n" ;
    "ruff_toml"
)]
fn config_file_is_used_for_every_file(name: &str, content: &str, stdout: &str) {
    let path = format!("config/{name}");
    let root = project(&[
        (path.as_str(), content),
        ("pyproject.toml", "[tool.simplint]\nselect = [\"SMP001\"]\n"),
        ("module.py", "x = 1\n"),
    ]);
    assert_eq!(check(root.path(), &["--config", &path]), (1, stdout.to_owned(), String::new()));
}

#[test]
fn invalid_config_file_fails() {
    let root = project(&[("pyproject.toml", "[project\n"), ("module.py", CLEAN_MODULE)]);
    let (code, _, stderr) = check(root.path(), &["--config", "pyproject.toml"]);
    assert_eq!((code, stderr.contains("Failed to parse")), (2, true));
}

#[test]
fn invalid_nested_pyproject_under_a_config_file_fails() {
    let root = project(&[
        ("pyproject.toml", "[tool.simplint]\n"),
        ("tests/sub/pyproject.toml", "[project\n"),
        ("tests/sub/test_module.py", CLEAN_MODULE),
    ]);
    let (code, _, stderr) = check(root.path(), &["--config", "pyproject.toml"]);
    assert_eq!((code, stderr.contains("Failed to parse")), (2, true));
}

// A pattern that is valid as a file name may not be once anchored, as resolving `..` cuts the alternation in two.
#[test_case("[a" ; "invalid")]
#[test_case("{a,b/../c}.py" ; "invalid_once_anchored")]
fn per_file_ignore_with_an_invalid_glob_fails(pattern: &str) {
    let configuration = format!("[tool.simplint]\nper-file-ignores = {{ \"{pattern}\" = [\"SMP101\"] }}\n");
    let root = project(&[("pyproject.toml", configuration.as_str()), ("module.py", CLEAN_MODULE)]);
    let (code, _, stderr) = check(root.path(), &[]);
    assert_eq!((code, stderr.contains("error")), (2, true), "{stderr}");
}

// The directory a pattern is anchored at is escaped, so its glob characters match themselves.
#[test]
fn per_file_ignore_under_a_directory_named_as_a_glob_applies() {
    let root = project(&[
        ("we[ird/pyproject.toml", "[tool.simplint]\nper-file-ignores = { \"module.py\" = [\"SMP101\"] }\n"),
        ("we[ird/module.py", "x = 1\n"),
    ]);
    let (code, stdout, _) = common::check_in(root.path(), &root.path().join("we[ird"), &["--select", "SMP101"]);
    assert_eq!((code, stdout), (0, PASSED.to_owned()));
}

#[test]
fn relative_config_anchors_per_file_ignores_at_its_directory() {
    let root = project(&[
        ("sub/pyproject.toml", "[tool.simplint]\nper-file-ignores = { \"pkg/*\" = [\"SMP101\"] }\n"),
        ("sub/pkg/pyproject.toml", "[tool.simplint]\n"),
        ("sub/pkg/module.py", "x = 1\n"),
    ]);
    assert_eq!(
        check(root.path(), &["--config", "sub/pyproject.toml", "--select", "SMP101"]),
        (0, PASSED.to_owned(), String::new())
    );
}

#[test_case(&["--config", "select = ['SMP001']"] ; "after_the_subcommand")]
#[test_case(&["--config", "select = ['SMP001']", "--config", "select = ['SMP101']"] ; "first_override_wins")]
fn inline_config_overrides_simplint_options(flags: &[&str]) {
    let root = project(&[
        ("pyproject.toml", "[tool.simplint]\nselect = [\"SMP101\"]\n"),
        ("module.py", "# --- helpers ---\nx = 1\n"),
    ]);
    let mut args = vec!["check", "--output-format", "concise"];
    args.extend_from_slice(flags);
    assert_eq!(
        simplint(root.path(), &args).1,
        format!("module.py:1:1: {SECTION}\nFound 1 error.\n[*] 1 fixable with `--fix`.\n")
    );
}

#[test]
fn inline_config_goes_before_the_subcommand() {
    let root = project(&[("module.py", "# --- helpers ---\nx = 1\n")]);
    assert_eq!(
        simplint(root.path(), &["--config", "select = ['SMP001']", "check", "--output-format", "concise"]),
        (1, format!("module.py:1:1: {SECTION}\nFound 1 error.\n[*] 1 fixable with `--fix`.\n"), String::new())
    );
}

#[test]
fn inline_config_splits_simplint_and_ruff_keys() {
    let root = project(&[
        ("pyproject.toml", "[project]\nrequires-python = \">=3.14\"\n"),
        ("module.py", "from __future__ import annotations\nx = 1\n"),
    ]);
    assert_eq!(
        check(root.path(), &["--config", "select = ['SMP301']\ntarget-version = 'py313'"]),
        (0, PASSED.to_owned(), String::new())
    );
}

#[test_case(&[("pyproject.toml", "[tool.simplint.naming]\nkeep-names = [\"app_name\"]\n")], &[] ; "pyproject")]
#[test_case(&[], &["--config", "naming.keep-names = ['app_name']"] ; "inline")]
#[test_case(
    &[("pyproject.toml", "[tool.simplint.naming]\nkeep-names = [\"other\"]\n")],
    &["--config", "naming = { keep-names = ['app_name'] }\nline-length = 100"] ;
    "inline_beats_pyproject"
)]
fn keep_names_spare_module_variables(files: &[(&str, &str)], flags: &[&str]) {
    let root = project(&[files, &[("module.py", "app_name = \"shop\"\nlimit = 3\n")]].concat());
    assert_eq!(
        check(root.path(), &[&["--select", "SMP102"], flags].concat()).1,
        "module.py:2:1: SMP102 Module-scope variable `limit` should be named `LIMIT`\nFound 1 error.\n\
         1 unsafe fix available with `--fix --unsafe-fixes`.\n"
    );
}

#[test_case("[tool.simplint.imports]\nmodule-attributes = [\"pkg.findings\"]\n", &[] ; "pyproject")]
#[test_case("", &["--config", "imports.module-attributes = ['pkg.findings']"] ; "inline")]
fn module_attributes_leave_listed_modules_alone(pyproject: &str, flags: &[&str]) {
    let root = project(&[
        ("pyproject.toml", pyproject),
        ("pkg/__init__.py", "# A package.\n"),
        ("pkg/findings.py", "class DbWriter:\n    pass\n"),
        ("pkg/consumer.py", "from . import findings\n\nwriter = findings.DbWriter()\n"),
    ]);
    assert_eq!(check(root.path(), &[&["--select", "SMP304"], flags].concat()), (0, PASSED.to_owned(), String::new()));
}

#[test_case("[tool.simplint.imports]\nmodule-attribute-scope = [\"stdlib\"]\n", &[] ; "pyproject")]
#[test_case("", &["--config", "imports.module-attribute-scope = ['json']"] ; "inline_module")]
fn module_attribute_scope_reaches_outside_modules(pyproject: &str, flags: &[&str]) {
    let root = project(&[
        ("pyproject.toml", pyproject),
        (
            "consumer.py",
            "import json

TEXT = json.dumps([])
",
        ),
    ]);
    assert!(
        check(root.path(), &[&["--select", "SMP304"], flags].concat()).1.contains("SMP304 Import `dumps` from `json`")
    );
}

#[test]
fn module_attribute_scope_without_project_skips_project_modules() {
    let root = project(&[
        ("pyproject.toml", "[tool.simplint.imports]\nmodule-attribute-scope = [\"third-party\"]\n"),
        ("pkg/__init__.py", "# A package.\n"),
        ("pkg/findings.py", "class DbWriter:\n    pass\n"),
        ("pkg/consumer.py", "from . import findings\n\nwriter = findings.DbWriter()\n"),
    ]);
    assert_eq!(check(root.path(), &["--select", "SMP304"]), (0, PASSED.to_owned(), String::new()));
}

#[test]
fn module_attributes_report_unlisted_modules() {
    let root = project(&[
        ("pkg/__init__.py", "# A package.\n"),
        ("pkg/findings.py", "class DbWriter:\n    pass\n"),
        ("pkg/consumer.py", "from . import findings\n\nwriter = findings.DbWriter()\n"),
    ]);
    assert!(check(root.path(), &["--select", "SMP304"]).1.contains("SMP304 Import `DbWriter` from `.findings`"));
}

#[test]
fn module_attributes_ignore_modules_outside_the_run() {
    let root = project(&[
        ("pyproject.toml", "[tool.ruff]\nextend-exclude = [\"excluded\"]\n"),
        ("excluded/__init__.py", "# Excluded.\n"),
        ("excluded/mod.py", "class Writer:\n    pass\n"),
        ("pkg/__init__.py", "# A package.\n"),
        ("pkg/consumer.py", "from excluded import mod\n\nwriter = mod.Writer()\n"),
    ]);
    assert_eq!(check(root.path(), &["--select", "SMP304"]), (0, PASSED.to_owned(), String::new()));
}

#[test_case(&[], &["--config", "max-paragraph-words = 4"], LONG_PARAGRAPH ; "limit_inline")]
#[test_case(
    &[("pyproject.toml", "[tool.simplint]\nmax-paragraph-words = 4\n")],
    &[],
    LONG_PARAGRAPH
    ; "limit_in_pyproject"
)]
#[test_case(&[], &[], PASSED ; "default_limit")]
fn paragraph_word_limit_decides_long_paragraphs(files: &[(&str, &str)], flags: &[&str], expected: &str) {
    let root = project(&[files, &[("module.py", "# One two three four five.\nVALUE = 1\n")]].concat());
    assert_eq!(check(root.path(), &[&["--select", "SMP002"], flags].concat()).1, expected);
}

const LONG_PARAGRAPH: &str =
    "module.py:1:1: SMP002 Paragraph exceeds 4 words; split it at a change of topic\nFound 1 error.\n";

#[test_case(
    &[],
    &[],
    "module.py:6:5: SMP505 `_parse_header` is called only from `load`, and inlining keeps `load` short; inline it\n\
     Found 1 error.\n" ;
    "defaults"
)]
#[test_case(
    &[("pyproject.toml", "[tool.simplint.logic]\nmax-helper-statements = 2\n")],
    &[],
    PASSED
    ; "helper_limit_in_pyproject"
)]
#[test_case(&[], &["--config", "logic.max-caller-statements = 3"], PASSED ; "caller_limit_inline")]
fn logic_limits_decide_single_caller_helpers(files: &[(&str, &str)], flags: &[&str], expected: &str) {
    let source = r#"def load(text):
    header = _parse_header(text)
    return {"header": header}


def _parse_header(text):
    first = text.splitlines()[0]
    return first.strip()
"#;
    let root = project(&[files, &[("module.py", source)]].concat());
    assert_eq!(check(root.path(), &[&["--select", "SMP505"], flags].concat()).1, expected);
}

#[test_case("", COMPLEX_HELPER, true ; "default_reports")]
#[test_case(
    "[tool.ruff.lint]\nselect = [\"C901\"]\n\n[tool.ruff.lint.mccabe]\nmax-complexity = 10\n",
    COMPLEX_HELPER,
    false ;
    "complexity_limit_crossed"
)]
#[test_case(
    "[tool.ruff.lint]\nselect = [\"C901\"]\n\n[tool.ruff.lint.mccabe]\nmax-complexity = 11\n",
    COMPLEX_HELPER,
    true ;
    "complexity_limit_at_the_count"
)]
#[test_case(
    "[tool.ruff.lint]\nselect = [\"PLR0912\"]\n\n[tool.ruff.lint.pylint]\nmax-branches = 12\n",
    COMPLEX_HELPER,
    false ;
    "branches_limit_crossed"
)]
#[test_case(
    "[tool.ruff.lint]\nselect = [\"PLR0912\"]\n\n[tool.ruff.lint.pylint]\nmax-branches = 13\n",
    COMPLEX_HELPER,
    true ;
    "branches_limit_at_the_count"
)]
#[test_case(
    "[tool.ruff.lint]\nselect = [\"PLR0912\"]\n\n[tool.ruff.lint.pylint]\nmax-branches = 4\n",
    ELIF_CALL,
    false ;
    "elif_branches_limit_crossed"
)]
#[test_case(
    "[tool.ruff.lint]\nselect = [\"PLR0912\"]\n\n[tool.ruff.lint.pylint]\nmax-branches = 5\n",
    ELIF_CALL,
    true ;
    "elif_branches_limit_at_the_count"
)]
#[test_case(
    "[tool.ruff.lint]\nselect = [\"PLR0915\"]\n\n[tool.ruff.lint.pylint]\nmax-statements = 31\n",
    COMPLEX_HELPER,
    false ;
    "statements_limit_crossed"
)]
#[test_case(
    "[tool.ruff.lint]\nselect = [\"PLR0915\"]\n\n[tool.ruff.lint.pylint]\nmax-statements = 32\n",
    COMPLEX_HELPER,
    true ;
    "statements_limit_at_the_count"
)]
#[test_case(
    "[tool.ruff.lint]\nselect = [\"PLR0915\"]\n\n[tool.ruff.lint.pylint]\nmax-statements = 5\n",
    TRY_HELPER,
    false ;
    "try_returns_statements_limit_crossed"
)]
#[test_case(
    "[tool.ruff.lint]\nselect = [\"PLR0915\"]\n\n[tool.ruff.lint.pylint]\nmax-statements = 6\n",
    TRY_HELPER,
    true ;
    "try_returns_statements_at_the_count"
)]
#[test_case(
    "[tool.ruff.lint]\nselect = [\"PLR0915\"]\n\n[tool.ruff.lint.pylint]\nmax-statements = 6\n",
    ELIF_CALL,
    false ;
    "elif_statements_limit_crossed"
)]
#[test_case(
    "[tool.ruff.lint]\nselect = [\"PLR0915\"]\n\n[tool.ruff.lint.pylint]\nmax-statements = 7\n",
    ELIF_CALL,
    true ;
    "elif_statements_at_the_count"
)]
#[test_case(
    "[tool.ruff.lint]\nselect = [\"C901\"]\n\n[tool.ruff.lint.mccabe]\nmax-complexity = 1\n",
    TERNARY_CALL,
    false ;
    "ternary_operand_complexity_skipped"
)]
#[test_case(
    "[tool.ruff.lint]\nselect = [\"PLR0911\"]\n\n[tool.ruff.lint.pylint]\nmax-returns = 1\n",
    TERNARY_CALL,
    false ;
    "ternary_operand_returns_skipped"
)]
#[test_case("", TERNARY_CALL, true ; "ternary_operand_default_reports")]
#[test_case(
    "[tool.ruff.lint]\nselect = [\"C901\"]\n\n[tool.ruff.lint.mccabe]\nmax-complexity = 1\n",
    AND_CALL,
    false ;
    "later_boolean_operand_skipped"
)]
#[test_case(
    "[tool.ruff.lint]\nselect = [\"PLR0912\"]\n\n[tool.ruff.lint.pylint]\nmax-branches = 2\n",
    ELIF_ONE_RETURN,
    false ;
    "elif_single_return_branches_limit_crossed"
)]
#[test_case(
    "[tool.ruff.lint]\nselect = [\"PLR0912\"]\n\n[tool.ruff.lint.pylint]\nmax-branches = 3\n",
    ELIF_ONE_RETURN,
    true ;
    "elif_single_return_branches_at_the_count"
)]
#[test_case(
    "[tool.ruff.lint]\nselect = [\"PLR0912\"]\n\n[tool.ruff.lint.pylint]\nmax-branches = 2\n",
    ELIF_WITH_RETURN,
    false ;
    "elif_with_return_branches_limit_crossed"
)]
#[test_case(
    "[tool.ruff.lint]\nselect = [\"PLR0912\"]\n\n[tool.ruff.lint.pylint]\nmax-branches = 3\n",
    ELIF_WITH_RETURN,
    true ;
    "elif_with_return_branches_at_the_count"
)]
#[test_case(
    "[tool.ruff.lint]\nselect = [\"C901\"]\n\n[tool.ruff.lint.mccabe]\nmax-complexity = 1\n",
    TERNARY_LONE_RETURN,
    true ;
    "ternary_lone_return_complexity_reported"
)]
#[test_case("", ASSIGNED_RETURNS, true ; "returns_default_reports")]
#[test_case(
    "[tool.ruff.lint]\nselect = [\"PLR0911\"]\n\n[tool.ruff.lint.pylint]\nmax-returns = 2\n",
    ASSIGNED_RETURNS,
    true ;
    "assigned_call_returns_at_the_count"
)]
#[test_case(
    "[tool.ruff.lint]\nselect = [\"PLR0911\"]\n\n[tool.ruff.lint.pylint]\nmax-returns = 2\n",
    RETURNED_CALL,
    false ;
    "returned_call_limit_crossed"
)]
#[test_case(
    "[tool.ruff.lint]\nselect = [\"PLR0911\"]\n\n[tool.ruff.lint.pylint]\nmax-returns = 3\n",
    RETURNED_CALL,
    true ;
    "returned_call_limit_at_the_count"
)]
fn ruff_limits_decide_single_caller_helpers(pyproject: &str, source: &str, reported: bool) {
    let root = project(&[("pyproject.toml", pyproject), ("module.py", source)]);
    assert_eq!(check(root.path(), &["--select", "SMP505"]).1.contains("SMP505"), reported);
}

const COMPLEX_HELPER: &str = r##"def load(text):
    header = _parse_header(text)
    return {"header": header}


def _parse_header(text):
    try:
        for line in text.splitlines():
            if line.startswith("#"):
                continue
            elif line:
                break
        else:
            line = ""
        while len(line) > 1:
            line = line[1:]
        else:
            line = line.strip()
        with open(line) as handle:
            line = handle.read()
        match line:
            case "a" | "b":
                value = 1
            case str() if line:
                value = 2
            case _:
                value = 3
        class Marker:
            pass
        def marker():
            return 1
    except OSError:
        value = 4
    except ValueError:
        value = 5
    else:
        value = 6
    finally:
        value = 7
    return value
"##;
const ASSIGNED_RETURNS: &str = r#"def load(text):
    if not text:
        return ""
    header = _parse_header(text)
    return header


def _parse_header(text):
    if text:
        return text.strip()
    return ""
"#;
const RETURNED_CALL: &str = r#"def load(text):
    if not text:
        return ""
    return _parse_header(text)


def _parse_header(text):
    if text:
        return text.strip()
    return ""
"#;
const ELIF_CALL: &str = r#"def load(text):
    if text is None:
        return ""
    elif _parse_header(text):
        return "set"
    return "unset"


def _parse_header(text):
    if text:
        return text.strip()
    return ""
"#;
const TERNARY_CALL: &str = r"def load(text, a, b):
    return a if b else _parse_header(text)


def _parse_header(text):
    assert text
    return text.strip()
";
const AND_CALL: &str = r"def load(text, a):
    return a and _parse_header(text)


def _parse_header(text):
    assert text
    return text.strip()
";
const ELIF_WITH_RETURN: &str = r#"def load(text):
    if text is None:
        return ""
    elif _parse_header(text):
        return "set"
    return "unset"


def _parse_header(text):
    with open(text) as handle:
        return handle.read()
"#;
const TERNARY_LONE_RETURN: &str = r"def load(text, a, b):
    return a if b else _parse_header(text)


def _parse_header(text):
    return text.strip()
";
const ELIF_ONE_RETURN: &str = r#"def load(text):
    if text is None:
        return ""
    elif _parse_header(text):
        return "set"
    return "unset"


def _parse_header(text):
    assert text
    return text.strip()
"#;
const TRY_HELPER: &str = r#"def load(text):
    header = _parse_header(text)
    return {"header": header}


def _parse_header(text):
    try:
        return text.strip()
    except ValueError:
        return ""
"#;

#[test]
fn inline_config_reports_simplint_table_errors() {
    let root = project(&[("module.py", "x = 1\n")]);
    let (code, _, stderr) = check(root.path(), &["--config", "naming.keep-names = 1"]);
    assert_eq!((code, stderr.contains("tip: invalid type: integer `1`, expected a sequence")), (2, true));
}

#[test]
fn inline_config_reports_ruff_errors() {
    let root = project(&[("module.py", "x = 1\n")]);
    let (code, _, stderr) = check(root.path(), &["--config", "line-length = 'x'"]);
    assert_eq!(
        (code, stderr.contains("Could not parse the supplied argument as a `ruff.toml` configuration option")),
        (2, true)
    );
}

#[test]
fn ruff_excludes_apply() {
    let root = project(&[
        ("pyproject.toml", "[tool.ruff]\nextend-exclude = [\"generated\"]\n"),
        ("generated/output.py", "x = 1\n"),
        (".gitignore", "ignored.py\n"),
        ("ignored.py", "x = 1\n"),
        ("module.py", CLEAN_MODULE),
    ]);
    fs::create_dir(root.path().join(".git")).expect("git directory");
    assert_eq!(check(root.path(), &["--select", "SMP101"]).0, 0);
}

#[test]
fn ruff_lint_exclude_applies() {
    let root =
        project(&[("pyproject.toml", "[tool.ruff.lint]\nexclude = [\"module.py\"]\n"), ("module.py", "x = 1\n")]);
    assert_eq!(check(root.path(), &["--select", "SMP101"]).0, 0);
}

// `ruff check` already warns about its own configuration, so simplint repeating it on every run is noise; a warning
// about simplint's own work still shows.
#[test_case("module.py", "" ; "ruff_configuration")]
#[test_case("notes.txt", "warning: No Python files found under the given path(s)\n" ; "simplint_warning")]
fn ruff_configuration_warnings_stay_with_ruff(file: &str, stderr: &str) {
    let root = project(&[
        ("pyproject.toml", "[tool.ruff]\nextend-select = [\"E\"]\n\n[tool.ruff.lint]\nignore = [\"ANN101\"]\n"),
        (file, CLEAN_MODULE),
    ]);
    assert_eq!(check(root.path(), &["--select", "SMP101"]).2, stderr);
}

// pytest imports a test module whose directory lacks `__init__.py` as a top-level module, where a relative import
// fails, even when Ruff's `namespace-packages` names the directory.
#[test_case(&[], 0 ; "namespace_package_directory")]
#[test_case(&[("tests/unit/__init__.py", "")], 1 ; "regular_package_directory")]
fn absolute_sibling_import_needs_an_init_module(files: &[(&str, &str)], code: i32) {
    let root = project(
        &[
            files,
            &[
                ("pyproject.toml", "[tool.ruff]\nnamespace-packages = [\"tests\"]\n"),
                ("tests/unit/support.py", CLEAN_MODULE),
                ("tests/unit/test_module.py", "from tests.unit.support import VALUE\n\nassert VALUE\n"),
            ],
        ]
        .concat(),
    );
    assert_eq!(check(root.path(), &["--select", "SMP302"]).0, code);
}

// Without a `pyproject.toml` the settings root is the directory the run starts from, so a module under a `test` or
// `tests` package counts as test code, whatever directory of the package it sits in.
#[test_case("test_module.py", true ; "test_prefix")]
#[test_case("test/support/__init__.py", true ; "support_package")]
#[test_case("test/test_import/data/module.py", true ; "data_under_test_package")]
#[test_case("tests/helpers.py", true ; "tests_package")]
#[test_case("support/module.py", false ; "not_a_test_module")]
fn test_module_without_pyproject(name: &str, reported: bool) {
    let root = project(&[(name, "\"\"\"Support module.\"\"\"\n")]);
    let (code, stdout, _) = check(root.path(), &["--select", "SMP902"]);
    assert_eq!((code, stdout.contains("SMP902")), (i32::from(reported), reported));
}

#[test_case(
    &[("pyproject.toml", "[project]\nrequires-python = \">=3.14\"\n")],
    &[],
    LAZY_ANNOTATIONS
    ; "requires_python"
)]
#[test_case(
    &[("pyproject.toml", "[project]\nrequires-python = \"~=3.14\"\n")],
    &[],
    LAZY_ANNOTATIONS
    ; "requires_python_compatible"
)]
#[test_case(
    &[("pyproject.toml", "[project]\nrequires-python = \"==3.14.*\"\n")],
    &[],
    LAZY_ANNOTATIONS
    ; "requires_python_wildcard"
)]
#[test_case(
    &[("pyproject.toml", "[project]\nrequires-python = \">=3.14\"\n")], &["--target-version", "py313"], PASSED ;
    "flag_wins"
)]
#[test_case(
    &[("pyproject.toml", "[project]\nrequires-python = \">=3.14\"\n")],
    &["--config", "target-version = 'py313'"],
    PASSED
    ; "inline_config_wins"
)]
#[test_case(
    &[(
        "pyproject.toml",
        "[project]\nrequires-python = \">=3.14\"\n[tool.ruff]\ntarget-version = \"py312\"\n"
    )],
    &[],
    PASSED
    ; "pyproject_ruff_target_version_wins"
)]
#[test_case(
    &[("pyproject.toml", "[project]\nrequires-python = \">=3.14\"\n"), (".ruff.toml", "target-version = \"py313\"\n")],
    &[],
    PASSED ;
    "dot_ruff_toml_wins"
)]
#[test_case(
    &[("pyproject.toml", "[project]\nrequires-python = \">=3.14\"\n"), ("ruff.toml", "target-version = \"py313\"\n")],
    &[],
    PASSED ;
    "ruff_toml_wins"
)]
#[test_case(
    &[(".config/ruff/ruff.toml", "target-version = \"py312\"\n")], &[], PASSED ;
    "user_configuration_without_a_project_configuration"
)]
#[test_case(
    &[
        (".config/ruff/ruff.toml", "target-version = \"py312\"\n"),
        ("pyproject.toml", "[project]\nrequires-python = \">=3.14\"\n"),
    ],
    &[],
    LAZY_ANNOTATIONS ;
    "requires_python_beats_the_user_configuration"
)]
#[test_case(
    &[
        (
            "pyproject.toml",
            "[tool.ruff]\ntarget-version = \"py314\"\nper-file-target-version = \
             { \"legacy.py\" = \"py310\" }\n"
        ),
        ("legacy.py", "from __future__ import annotations\n"),
    ],
    &[],
    LAZY_ANNOTATIONS ;
    "per_file_target_version"
)]
#[test_case(&[("setup.py", "setup(python_requires=\">=3.14\")\n")], &[], LAZY_ANNOTATIONS ; "setup_py")]
#[test_case(&[("setup.py", "setup(python_requires = '>=3')\n")], &[], PASSED ; "setup_py_below_the_oldest_known")]
#[test_case(&[("setup.py", "setup(python_requires=\">=3.x\")\n")], &[], PASSED ; "setup_py_unparsable")]
#[test_case(&[("setup.py", "setup(python_requires=\">=x.1\")\n")], &[], PASSED ; "setup_py_unparsable_major")]
#[test_case(&[("setup.py", "# python_requires comes from setup.cfg\nsetup()\n")], &[], PASSED ; "setup_py_mention_only")]
#[test_case(&[("setup.py", "setup(python_requires=MINIMUM)\n")], &[], PASSED ; "setup_py_not_a_literal")]
#[test_case(&[("setup.py", "setup(python_requires=\">=3.14")], &[], PASSED ; "setup_py_unterminated")]
#[test_case(
    &[("setup.cfg", "[metadata]\nname = demo\n[options]\npackages = demo\npython_requires = >=3.14, !=3.14.1\n")],
    &[],
    LAZY_ANNOTATIONS ;
    "setup_cfg"
)]
#[test_case(
    &[("setup.cfg", "[options]\npackages = demo\n"), ("setup.py", "setup(python_requires=\">=3.14\")\n")],
    &[],
    LAZY_ANNOTATIONS ;
    "setup_cfg_without_python_requires"
)]
#[test_case(
    &[("pyproject.toml", "[tool.poetry.dependencies]\npython = \"^3.14 || >=3.15\"\n")],
    &[],
    LAZY_ANNOTATIONS ;
    "poetry_python"
)]
#[test_case(
    &[("pyproject.toml", "[tool.poetry.dependencies]\npython = \"3.14\"\n")], &[], LAZY_ANNOTATIONS ;
    "poetry_exact_python"
)]
#[test_case(
    &[("pyproject.toml", "[project]\nrequires-python = \">=3.13\"\n"), ("setup.cfg", "[options]\npython_requires = >=3.14\n")],
    &[],
    PASSED ;
    "requires_python_beats_setup_cfg"
)]
fn target_version_resolution(files: &[(&str, &str)], flags: &[&str], stdout: &str) {
    let root = project(&[files, &[("module.py", "from __future__ import annotations\n")]].concat());
    assert_eq!(check(root.path(), &[&["--select", "SMP301"], flags].concat()).1, stdout);
}

const LAZY_ANNOTATIONS: &str = "module.py:1:24: SMP301 [*] Annotations are evaluated lazily from Python 3.14; drop \
                                 `from __future__ import annotations`\nFound 1 error.\n[*] 1 fixable with `--fix`.\n";

#[test]
fn show_settings_describes_the_first_file() {
    let root = project(&[
        (
            "pyproject.toml",
            r#"[project]
requires-python = ">=3.12"
dependencies = ["requests"]
scripts = { tool = "cli:main" }
[dependency-groups]
dev = ["pytest-mock>=3"]
[tool.simplint]
select = ["SMP001"]
per-file-ignores = { "!b.py" = ["SMP001"] }
extend-safe-fixes = ["SMP001"]
project-kind = "library"
api-packages = ["src/app"]
docstring-style = "rst"
[tool.simplint.naming]
keep-names = ["app_name"]
[tool.simplint.imports]
module-attributes = ["app.settings"]
[tool.simplint.logic]
max-tuple-elements = 3
max-cognitive-complexity = 15
"#,
        ),
        ("b.py", ""),
        ("a.py", ""),
    ]);
    let (code, stdout, _) = check(root.path(), &["--show-settings", "--unfixable", "ALL"]);
    let path = |name: &str| common::quoted(&root.path().join(name));
    let (file, pyproject) = (path("a.py"), path("pyproject.toml"));
    // The directories print quoted as they display, the files with escaped backslashes.
    let cache_dir = format!("\"{}\"", root.path().join(".ruff_cache").join("simplint").display());
    let project_root = format!("\"{}\"", root.path().display());
    let ignored = common::quoted(Path::new(&format!("!{}", root.path().join("b.py").display())));
    assert_eq!(
        (code, stdout),
        (
            0,
            format!(
                "Resolved settings for: {file}\nSettings path: {pyproject}\n\n# General Settings\n\
                 cache_dir = {cache_dir}\nfix = false\nfix_only = false\noutput_format = concise\n\
                 show_fixes = false\nunsafe_fixes = hint\n\n# Linter Settings\nlinter.project_root = {project_root}\n\
                 linter.target_version = 3.12\nlinter.rules.enabled = [\n\tsection-comment (SMP001),\n]\n\
                 linter.rules.should_fix = []\nlinter.per_file_ignores = \
                 [\n\t{ignored} = [\"section-comment (SMP001)\"],\n]\n\
                 linter.safety_table.forced_safe = \
                 [\n\tsection-comment (SMP001),\n]\nlinter.safety_table.forced_unsafe = \
                 []\n\
                 linter.dependencies = [\n\t\"requests\",\n]\nlinter.declared_dependencies = \
                 [\n\t\"pytest_mock\",\n\t\"requests\",\n]\nlinter.entry_points = [\n\t\"cli:main\",\n]\n\
                 linter.max_paragraph_words = 100\nlinter.naming.keep_names = \
                 [\n\t\"app_name\",\n]\nlinter.naming.meaningless_names = \
                 [\n\t\"foo\",\n\t\"baz\",\n\t\"qux\",\n\t\"quux\",\n]\nlinter.naming.catch_all_modules = \
                 [\n\t\"utils\",\n\t\"util\",\n\t\"utilities\",\n\t\"helpers\",\n\t\"helper\",\n\
                 \t\"common\",\n\t\"misc\",\n]\nlinter.imports.module_attributes = \
                 [\n\t\"app.settings\",\n]\nlinter.imports.module_attribute_scope = [\n\t\"project\",\n]\n\
                 linter.imports.require_lazy_modules = false\nlinter.imports.filter_lazy_effects = []\n\
                 linter.imports.python = discover\n\
                 linter.imports.python_environment = none\n\
                 linter.logic.max_helper_statements = 3\nlinter.logic.max_caller_statements = \
                 20\nlinter.logic.max_tuple_elements = \
                 3\n\
                 linter.logic.max_cognitive_complexity = \
                 15\nlinter.logic.min_duplicate_statements = 6\n\
                 linter.logic.max_expression_complexity = 8\n\
                 linter.classes.max_instance_attributes = 12\nlinter.project_kind = \
                 library\n\
                 linter.api_packages = [\n\t\"app\",\n]\n\
                 linter.docstring_style = rst\n"
            )
        )
    );
}

#[test]
fn show_settings_without_a_pyproject_has_no_settings_path() {
    let root = project(&[("module.py", "")]);
    let (code, stdout, _) = check(root.path(), &["--show-settings"]);
    let file = common::quoted(&root.path().join("module.py"));
    assert_eq!(
        (code, stdout.lines().take(3).collect::<Vec<_>>()),
        (0, vec![format!("Resolved settings for: {file}").as_str(), "", "# General Settings"])
    );
}

#[test]
fn show_settings_without_files_fails() {
    let root = project(&[("notes.txt", "")]);
    let (code, _, stderr) = check(root.path(), &["--show-settings"]);
    assert_eq!((code, stderr.contains("No files found under the given path")), (2, true));
}

// A nested configuration Ruff cannot load fails both listings; one only simplint reads fails only the settings.
#[test_case("[tool.ruff]\nextend = \"missing.toml\"\n", "--show-settings", "missing.toml" ; "settings_ruff")]
#[test_case("[tool.ruff]\nextend = \"missing.toml\"\n", "--show-files", "missing.toml" ; "files_ruff")]
#[test_case("[tool.simplint]\nselect = 1\n", "--show-settings", "tool.simplint.select" ; "settings_simplint")]
fn showing_fails_on_a_broken_nested_configuration(configuration: &str, flag: &str, cause: &str) {
    let root = project(&[("sub/pyproject.toml", configuration), ("sub/module.py", "VALUE = 1\n")]);
    let (code, _, stderr) = check(root.path(), &[flag, "sub/module.py"]);
    assert_eq!((code, stderr.contains(cause)), (2, true), "{stderr}");
}

#[test_case("[build-system]\nrequires = []\n", &[], "library" ; "build_system")]
#[test_case("build-system = \"setuptools\"\n", &[], "library" ; "build_system_not_a_table")]
#[test_case("", &[("setup.py", "")], "library" ; "setup_py")]
#[test_case("", &[("setup.cfg", "")], "library" ; "setup_cfg")]
#[test_case("[project]\nname = \"tool\"\n", &[], "application" ; "nothing_installs_it")]
#[test_case(
    "[build-system]\nrequires = []\n[tool.uv]\npackage = false\n",
    &[],
    "application"
    ; "uv_installs_no_package"
)]
#[test_case(
    "[build-system]\nrequires = []\n[tool.maturin]\nbindings = \"bin\"\n",
    &[],
    "application"
    ; "maturin_binary"
)]
#[test_case("[tool.simplint]\nproject-kind = \"library\"\n", &[], "library" ; "set_to_library")]
#[test_case(
    "[build-system]\nrequires = []\n[tool.simplint]\nproject-kind = \"application\"\n",
    &[],
    "application"
    ; "set_to_application"
)]
fn project_kind_follows_how_the_project_installs(pyproject: &str, files: &[(&str, &str)], kind: &str) {
    let root = project(&[&[("pyproject.toml", pyproject), ("module.py", "")], files].concat());
    let stdout = check(root.path(), &["--show-settings"]).1;
    assert_eq!(shown_setting(&stdout, "linter.project_kind", "\n"), format!("linter.project_kind = {kind}"));
}

// Only a dotted attr reference names a module. File references, non-string values and undotted names do not.
#[test]
fn setuptools_tables_name_entry_points_by_dotted_attribute() {
    let pyproject = "[tool.setuptools.dynamic]\nversion = { attr = \"pkg.__version__\" }\nreadme = { file = \
                     [\"README.md\"] }\nlicense = { attr = 1 }\ndescription = { attr = \"nodot\" }\n\
                     [tool.setuptools.cmdclass]\nbuild_py = \"pkg.build.Command\"\nsdist = \"nodot\"\n";
    let root = project(&[("pyproject.toml", pyproject), ("module.py", "")]);
    let stdout = check(root.path(), &["--show-settings"]).1;
    let mut shown: Vec<&str> = shown_setting(&stdout, "linter.entry_points", "]\n").lines().skip(1).collect();
    shown.sort_unstable();
    assert_eq!(shown, ["\t\"pkg.build:Command\",", "\t\"pkg:__version__\","]);
}

#[test_case(&[], &["side-effect-lazy-import (SMP318)", "order-dependent-lazy-import (SMP320)"] ; "default")]
#[test_case(
    &["--extend-select", "SMP319"],
    &["side-effect-lazy-import (SMP318)", "uncertain-lazy-import (SMP319)", "order-dependent-lazy-import (SMP320)"] ;
    "named"
)]
fn show_settings_enables_uncertain_lazy_import_only_when_named(args: &[&str], enabled: &[&str]) {
    let root = project(&[("module.py", "")]);
    let stdout = check(root.path(), &[&["--show-settings"], args].concat()).1;
    let lazy: Vec<&str> = shown_setting(&stdout, "linter.rules.enabled", "]\n")
        .lines()
        .filter_map(|line| line.strip_prefix('\t')?.strip_suffix(','))
        .filter(|rule| ["(SMP318)", "(SMP319)", "(SMP320)"].iter().any(|code| rule.ends_with(code)))
        .collect();
    assert_eq!(lazy, enabled);
}

// What `--show-settings` prints for one setting, from its name up to the next setting.
fn shown_setting<'s>(stdout: &'s str, setting: &str, next: &str) -> &'s str {
    let start = stdout.find(setting).expect("the setting is shown");
    &stdout[start..stdout[start..].find(next).map_or(stdout.len(), |end| start + end)]
}

#[test_case(
    "[tool.hatch.build.targets.wheel]\npackages = [\"src/hatched\"]\n", &[], "[\n\t\"hatched\",\n]" ;
    "hatch_packages"
)]
#[test_case("[tool.uv.build-backend]\nmodule-name = \"built\"\n", &[], "[\n\t\"built\",\n]" ; "uv_module_name")]
#[test_case(
    "[tool.uv.build-backend]\nmodule-name = \"acme.widgets\"\n", &[], "[\n\t\"acme.widgets\",\n]" ;
    "uv_namespace_module_name"
)]
#[test_case("[tool.maturin]\nmodule-name = \"native._core\"\n", &[], "[\n\t\"native\",\n]" ; "maturin_module_name")]
#[test_case(
    "[tool.setuptools]\npackages = 3\n", &[("src/typed/py.typed", ""), ("src/plain/__init__.py", "")],
    "[\n\t\"typed\",\n]" ; "py_typed_marker"
)]
#[test_case(
    "[project]\nname = \"named-package\"\n",
    &[("named_package/__init__.py", "")],
    "[\n\t\"named_package\",\n]"
    ; "project_name"
)]
#[test_case("[project]\nname = \"absent\"\n", &[], "every module outside docs and tests" ; "fallback")]
#[test_case("[tool.simplint]\napi-packages = [\"chosen.sub\"]\n", &[], "[\n\t\"chosen.sub\",\n]" ; "configured")]
fn api_packages_come_from_the_build_configuration(pyproject: &str, files: &[(&str, &str)], packages: &str) {
    let root = project(&[&[("pyproject.toml", pyproject), ("module.py", "")], files].concat());
    let stdout = check(root.path(), &["--show-settings"]).1;
    assert_eq!(
        shown_setting(&stdout, "linter.api_packages", "\nlinter.docstring_style"),
        format!("linter.api_packages = {packages}")
    );
}

// These options exist only in simplint. Forwarding them to Ruff would make an inline override fail to parse.
#[test]
fn inline_config_sets_options_ruff_does_not_know() {
    let root = project(&[("module.py", "")]);
    let stdout = check(
        root.path(),
        &[
            "--show-settings",
            "--config",
            "project-kind = \"library\"",
            "--config",
            "api-packages = [\"module\"]",
            "--config",
            "docstring-style = \"rst\"",
        ],
    )
    .1;
    assert_eq!(
        shown_setting(&stdout, "linter.project_kind", "\nlinter.docstring_style = rst\n"),
        "linter.project_kind = library\nlinter.api_packages = [\n\t\"module\",\n]"
    );
}

#[test]
fn show_settings_lists_the_lazy_effect_filter_as_written() {
    let pyproject = "[tool.simplint.imports]\n\
                     filter-lazy-effects = [\"ignore:::app.*\", \"ignore:atexit.register:process-call\", \
                     \"error::unproven\"]\n";
    let root = project(&[("pyproject.toml", pyproject), ("module.py", "")]);
    let stdout = check(root.path(), &["--show-settings"]).1;
    assert_eq!(
        shown_setting(&stdout, "linter.imports.filter_lazy_effects", "\nlinter.logic"),
        "linter.imports.filter_lazy_effects = \
         [\n\t\"ignore:::app.*\",\n\t\"ignore:atexit.register:process-call\",\n\t\"error::unproven\",\n]\n\
         linter.imports.python = discover\nlinter.imports.python_environment = none"
    );
}

// Ruff quotes the text of an `extend`ed file it cannot load; one outside the project is named without it.
#[test]
fn extend_outside_the_project_is_named_without_its_text() {
    let root = project(&[
        ("repo/pyproject.toml", "[tool.ruff]\nextend = \"../outside/notes.txt\"\n"),
        ("repo/module.py", CLEAN_MODULE),
        ("outside/notes.txt", "API_TOKEN = \"hunter2\"\n"),
    ]);
    let (code, _, stderr) = check(&root.path().join("repo"), &["--select", "SMP101"]);
    assert_eq!((code, stderr.contains("hunter2"), stderr.contains("is not valid configuration")), (2, false, true));
}

// Redact the external configuration even when Ruff discovers the extend in a nested directory.
#[test]
fn nested_extend_outside_the_project_is_named_without_its_text() {
    let root = project(&[
        ("pyproject.toml", "[tool.ruff]\n"),
        ("nested/pyproject.toml", "[tool.ruff]\nextend = \"../../outside/notes.txt\"\n"),
        ("nested/module.py", CLEAN_MODULE),
        ("outside/notes.txt", "API_TOKEN = \"hunter2\"\n"),
    ]);
    let (code, _, stderr) = check(root.path(), &["--select", "SMP101"]);
    assert_eq!((code, stderr.contains("hunter2"), stderr.contains("is not valid configuration")), (2, false, true));
}

// A link inside the project does not make a file outside it part of the run.
#[cfg(unix)]
#[test]
fn extend_through_a_link_outside_the_project_is_named_without_its_text() {
    let root = project(&[
        ("repo/pyproject.toml", "[tool.ruff]\nextend = \"link/notes.txt\"\n"),
        ("repo/module.py", CLEAN_MODULE),
        ("outside/notes.txt", "API_TOKEN = \"hunter2\"\n"),
    ]);
    std::os::unix::fs::symlink(root.path().join("outside"), root.path().join("repo/link")).expect("symlink");
    let (code, _, stderr) = check(&root.path().join("repo"), &["--select", "SMP101"]);
    assert_eq!((code, stderr.contains("hunter2"), stderr.contains("is not valid configuration")), (2, false, true));
}

// An `extend`ed file inside the project is part of the run, so Ruff's report of it stays.
#[test]
fn extend_inside_the_project_keeps_ruffs_report() {
    let root = project(&[
        ("pyproject.toml", "[tool.ruff]\nextend = \"extra.toml\"\n"),
        ("extra.toml", "API_TOKEN = \"hunter2\"\n"),
        ("module.py", CLEAN_MODULE),
    ]);
    let (code, _, stderr) = check(root.path(), &["--select", "SMP101"]);
    assert_eq!((code, stderr.contains("Failed to load extended configuration")), (2, true));
}

// `--isolated` reads no `pyproject.toml`, so an invalid one beside a nested test project does not fail the run.
#[test]
fn isolated_run_reads_no_nested_pyproject() {
    let root = project(&[
        ("tests/roots/test-a/conf.py", ""),
        ("tests/roots/test-a/pyproject.toml", "this is = = not toml\n"),
        ("tests/roots/test-a/mod.py", "X = 1\n"),
    ]);
    let (code, stdout, _) = check(root.path(), &["--isolated", "--select", "SMP101"]);
    assert_eq!((code, stdout.contains("SMP101")), (1, true));
}

// A conflict in this configuration would prevent release builds from collecting a training profile.
#[test]
fn pgo_training_config_has_no_ruff_conflict() {
    let root = project(&[("pgo.toml", include_str!("../tasks/pgo.toml")), ("module.py", "x = 1\n")]);
    let (code, _, stderr) = check(root.path(), &["--config", "pgo.toml"]);
    assert_eq!((code, stderr), (1, String::new()));
}

// The environment `--show-settings` says `side-effect-lazy-import` reads, the exit code and the error.
fn shown_environment(root: &Path, args: &[&str], variables: &[(&str, &str)]) -> (i32, String, String) {
    let (code, stdout, stderr) =
        common::simplint_with(root, &[&["check", "--show-settings"], args].concat(), "", variables);
    let shown = stdout.lines().find_map(|line| line.strip_prefix("linter.imports.python_environment = "));
    (code, shown.unwrap_or_default().to_owned(), stderr)
}

fn found_at(environment: &Path, origin: &str) -> (i32, String, String) {
    (0, format!("\"{}\" ({origin})", common::canonical(environment).display()), String::new())
}

fn python_setting(value: &str) -> String {
    format!("[tool.simplint.imports]\npython = {value}\n")
}

#[test]
fn configured_environment_directory_is_read() {
    let root = project(&[("pyproject.toml", python_setting("\"env\"").as_str()), ("module.py", "")]);
    let environment = common::python_environment(&root.path().join("env"), &[]);
    assert_eq!(shown_environment(root.path(), &[], &[]), found_at(&environment, "`environment.python` setting"));
}

#[test]
fn configured_interpreter_names_its_environment() {
    let setting = python_setting(&format!("\"{}\"", common::interpreter_in("env")));
    let root = project(&[("pyproject.toml", setting.as_str()), ("module.py", "")]);
    let environment = common::python_environment(&root.path().join("env"), &[]);
    assert_eq!(shown_environment(root.path(), &[], &[]), found_at(&environment, "`environment.python` setting"));
}

#[test]
fn python_flag_overrides_the_setting() {
    let root = project(&[("pyproject.toml", python_setting("\"missing\"").as_str()), ("module.py", "")]);
    let environment = common::python_environment(&root.path().join("env"), &[]);
    assert_eq!(
        shown_environment(root.path(), &["--python", "env"], &[]),
        found_at(&environment, "`--python` argument")
    );
}

#[test_case("[tool.simplint]\n" ; "without_a_ty_table")]
#[test_case("[tool]\nty = 1\n" ; "ty_not_a_table")]
fn local_venv_is_found(pyproject: &str) {
    let root = project(&[("pyproject.toml", pyproject), ("module.py", "")]);
    let environment = common::python_environment(&root.path().join(".venv"), &[]);
    assert_eq!(shown_environment(root.path(), &[], &[]), found_at(&environment, "local virtual environment"));
}

#[test]
fn virtual_env_variable_wins_over_local_venv() {
    let root = project(&[("pyproject.toml", "[tool.simplint]\n"), ("module.py", "")]);
    common::python_environment(&root.path().join(".venv"), &[]);
    let environment = common::python_environment(&root.path().join("active"), &[]);
    let variable = environment.display().to_string();
    assert_eq!(
        shown_environment(root.path(), &[], &[("VIRTUAL_ENV", &variable)]),
        found_at(&environment, "`VIRTUAL_ENV` environment variable")
    );
}

#[test_case(&python_setting("false"), &[] ; "setting_off")]
#[test_case("[tool.simplint]\nselect = [\"SMP101\"]\n", &[] ; "rule_not_selected")]
#[test_case("[tool.simplint]\n", &["--isolated"] ; "isolated")]
fn no_environment_is_read(pyproject: &str, args: &[&str]) {
    let root = project(&[("pyproject.toml", pyproject), ("module.py", "")]);
    common::python_environment(&root.path().join(".venv"), &[]);
    assert_eq!(shown_environment(root.path(), args, &[]), (0, "none".to_owned(), String::new()));
}

#[test]
fn isolated_run_reads_the_named_environment() {
    let root = project(&[("module.py", "")]);
    let environment = common::python_environment(&root.path().join("env"), &[]);
    assert_eq!(
        shown_environment(root.path(), &["--isolated", "--python", "env"], &[]),
        found_at(&environment, "`--python` argument")
    );
}

#[test_case(&[("module.py", "")] ; "nothing_to_find")]
#[test_case(&[("module.py", ""), (".venv/lib/placeholder", "")] ; "broken_local_venv")]
fn missing_environment_is_no_error(files: &[(&str, &str)]) {
    let root = project(&[&[("pyproject.toml", "[tool.simplint]\n")], files].concat());
    assert_eq!(shown_environment(root.path(), &[], &[]), (0, "none".to_owned(), String::new()));
}

// A `.venv` that names an interpreter but holds no packages is a real environment gone wrong, unlike a stray folder.
#[test]
fn local_venv_without_packages_warns() {
    let root = project(&[("module.py", ""), (".venv/pyvenv.cfg", "home = /usr/bin\nversion = 3.15.0\n")]);
    let (code, shown, stderr) = shown_environment(root.path(), &[], &[]);
    let warning = format!("warning: Invalid local virtual environment `{}`", root.path().join(".venv").display());
    assert_eq!((code, shown.as_str(), stderr.contains(&warning)), (0, "none", true), "{stderr}");
}

// The last place ty looks: an interpreter on `PATH`, here the only one the test's `PATH` holds.
#[test]
fn interpreter_on_path_is_found() {
    let root = project(&[("module.py", "")]);
    let environment = common::python_environment(&root.path().join("on-path"), &[]);
    let interpreter = environment.join(common::interpreter_in(""));
    #[cfg(unix)]
    common::set_mode(&interpreter, 0o755);
    let directory = interpreter.parent().expect("the interpreter sits in a directory").display().to_string();
    assert_eq!(
        shown_environment(root.path(), &[], &[("PATH", &directory)]),
        found_at(&environment, "Python binary discovered in $PATH")
    );
}

#[test]
fn broken_virtual_env_variable_warns() {
    let root = project(&[("module.py", "")]);
    let missing = root.path().join("gone").display().to_string();
    let (code, shown, stderr) = shown_environment(root.path(), &[], &[("VIRTUAL_ENV", &missing)]);
    let warning = format!("warning: Invalid `VIRTUAL_ENV` environment variable `{missing}`");
    assert_eq!((code, shown.as_str(), stderr.contains(&warning)), (0, "none", true), "{stderr}");
}

// A conda environment `CONDA_PREFIX` selects, with an interpreter but no `site-packages`.
#[test]
fn broken_conda_prefix_warns() {
    let root = project(&[("module.py", ""), (&common::interpreter_in("conda"), "")]);
    let prefix = root.path().join("conda").display().to_string();
    let variables = [("CONDA_PREFIX", prefix.as_str()), ("CONDA_DEFAULT_ENV", "conda")];
    let (code, shown, stderr) = shown_environment(root.path(), &[], &variables);
    let warning = format!("warning: Invalid `CONDA_PREFIX` environment variable `{prefix}`");
    assert_eq!((code, shown.as_str(), stderr.contains(&warning)), (0, "none", true), "{stderr}");
}

const LAZY_PLUGIN: [(&str, &str); 3] = [
    ("pyproject.toml", "[project]\nname = \"demo\"\nrequires-python = \">=3.15\"\n"),
    ("app/__init__.py", ""),
    ("app/plugin.py", "import os\n\nos.environ[\"APP_PLUGIN\"] = \"1\"\n"),
];

// Standard input reads the project modules its lazy imports reach from the disk, as a run of its file does. A run of
// one file indexes again once it finds the modules its lazy imports reach, and warns about the environment once.
#[test_case(&[], "" ; "files")]
#[test_case(&["app/main.py"], "" ; "named_file")]
#[test_case(&["--stdin-filename", "app/main.py", "-"], "lazy import app.plugin\n" ; "standard_input")]
fn broken_virtual_env_variable_warns_and_reports_project_modules(args: &[&str], stdin: &str) {
    let root = project(&[&LAZY_PLUGIN[..], &[("app/main.py", "lazy import app.plugin\n")]].concat());
    let missing = root.path().join("gone").display().to_string();
    let args = [&["check", "--no-cache", "--select", "SMP318"], args].concat();
    let (code, stdout, stderr) = common::simplint_with(root.path(), &args, stdin, &[("VIRTUAL_ENV", &missing)]);
    assert_eq!(
        (code, stdout.contains("SMP318 `app.plugin`"), stderr.matches("warning: Invalid `VIRTUAL_ENV`").count()),
        (1, true, 1),
        "{stdout}{stderr}"
    );
}

#[test_case(&[], &[] ; "configured_files")]
#[test_case(&[], &["--stdin-filename", "app/main.py", "-"] ; "configured_standard_input")]
#[test_case(&["--python", "missing"], &[] ; "flag_files")]
#[test_case(&["--python", "missing"], &["--stdin-filename", "app/main.py", "-"] ; "flag_standard_input")]
fn named_environment_that_is_missing_fails_the_check(flag: &[&str], input: &[&str]) {
    let pyproject = format!("{}{}", LAZY_PLUGIN[0].1, python_setting("\"missing\""));
    let root = project(&[("pyproject.toml", pyproject.as_str()), ("app/main.py", "lazy import app.plugin\n")]);
    let args = [&["check", "--no-cache", "--select", "SMP318"], flag, input].concat();
    let (code, _, stderr) = common::simplint_with(root.path(), &args, "lazy import app.plugin\n", &[]);
    let reason = "does not point to a Python executable or a directory on disk";
    assert_eq!((code, stderr.contains(reason)), (2, true), "{stderr}");
}

// `missing-lazy-module` may write the first `__lazy_modules__` when the settings require one, so the environment is
// looked up even before a lazy import exists; from Python 3.15 the rule leaves the list to the `lazy` keyword.
#[test_case(&[], "3.14", true ; "files")]
#[test_case(&["--stdin-filename", "app/main.py", "-"], "3.14", true ; "standard_input")]
#[test_case(&[], "3.15", false ; "lazy_keyword")]
fn named_environment_is_read_when_lazy_modules_are_required(input: &[&str], python: &str, read: bool) {
    let required = "[tool.simplint.imports]\nrequire-lazy-modules = true\npython = \"missing\"\n";
    let pyproject = format!("[project]\nname = \"demo\"\nrequires-python = \">={python}\"\n{required}");
    let root = project(&[("pyproject.toml", pyproject.as_str()), ("app/main.py", "import app.plugin\n")]);
    let args = [&["check", "--no-cache", "--select", "SMP314,SMP318"], input].concat();
    let (code, _, stderr) = common::simplint_with(root.path(), &args, "import app.plugin\n", &[]);
    let reason = "does not point to a Python executable or a directory on disk";
    assert_eq!((code, stderr.contains(reason)), (if read { 2 } else { 0 }, read), "{stderr}");
}

// Without a lazy import in the run, the rule has nothing to defer, so no environment is looked up.
#[test_case(&[] ; "files")]
#[test_case(&["--stdin-filename", "app/main.py", "-"] ; "standard_input")]
fn named_environment_is_not_read_without_a_lazy_import(input: &[&str]) {
    let pyproject = format!("{}{}", LAZY_PLUGIN[0].1, python_setting("\"missing\""));
    let root = project(&[("pyproject.toml", pyproject.as_str()), ("app/main.py", "import app.plugin\n")]);
    let args = [&["check", "--no-cache", "--select", "SMP318"], input].concat();
    let (code, _, stderr) = common::simplint_with(root.path(), &args, "import app.plugin\n", &[]);
    assert_eq!((code, stderr), (0, String::new()));
}

#[test_case("\"plain\"", "Python installation" ; "directory_without_site_packages")]
#[test_case("\"missing\"", "does not point to a Python executable or a directory on disk" ; "missing_path")]
fn configured_path_that_is_no_environment_fails(value: &str, reason: &str) {
    let root = project(&[("pyproject.toml", python_setting(value).as_str()), ("module.py", ""), ("plain/x", "")]);
    let (code, _, stderr) = shown_environment(root.path(), &[], &[]);
    let pyproject = root.path().join("pyproject.toml");
    let context = format!("Invalid `imports.python` in {}", pyproject.display());
    assert_eq!((code, stderr.contains(&context), stderr.contains(reason)), (2, true, true), "{stderr}");
}

const TY_PYPROJECT: &str = "[tool.ty.environment]\npython = \"from-pyproject\"\n";
const TY_TOML: &str = "[environment]\npython = \"from-ty-toml\"\n";

#[test_case(&[("pyproject.toml", TY_PYPROJECT)], "from-pyproject" ; "pyproject_only")]
#[test_case(&[("ty.toml", TY_TOML)], "from-ty-toml" ; "ty_toml_only")]
#[test_case(&[("pyproject.toml", TY_PYPROJECT), ("ty.toml", TY_TOML)], "from-ty-toml" ; "ty_toml_wins_over_pyproject")]
#[test_case(&[("ty.toml", "[environment]\npython = \"envs/nested\"\n")], "envs/nested" ; "relative_path")]
fn ty_environment_python_is_read(files: &[(&str, &str)], environment: &str) {
    let root = project(&[files, &[("module.py", "")]].concat());
    let environment = common::python_environment(&root.path().join(environment), &[]);
    assert_eq!(shown_environment(root.path(), &[], &[]), found_at(&environment, "`environment.python` setting"));
}

#[test_case(&python_setting("\"own\""), &[], "own", "`environment.python` setting" ; "simplint_setting_wins")]
#[test_case("", &["--python", "own"], "own", "`--python` argument" ; "flag_wins")]
fn ty_environment_python_yields_to(pyproject: &str, args: &[&str], environment: &str, origin: &str) {
    let root = project(&[
        ("pyproject.toml", pyproject),
        ("ty.toml", "[environment]\npython = \"missing\"\n"),
        ("module.py", ""),
    ]);
    let environment = common::python_environment(&root.path().join(environment), &[]);
    assert_eq!(shown_environment(root.path(), args, &[]), found_at(&environment, origin));
}

// The environment ty's setting names is the one whose installed modules the lazy-import rules read.
#[test]
fn ty_environment_python_provides_installed_modules() {
    let pyproject = format!("{}\n{TY_PYPROJECT}", LAZY_PLUGIN[0].1);
    let root = project(&[("pyproject.toml", pyproject.as_str()), ("app/main.py", "lazy import six\n")]);
    let installed = [("six.py", "import os\n\nos.environ[\"SIX\"] = \"1\"\n")];
    common::python_environment(&root.path().join("from-pyproject"), &installed);
    let (code, stdout, stderr) = common::simplint_with(root.path(), &["check", "--select", "SMP318"], "", &[]);
    assert_eq!((code, stdout.contains("SMP318 `six`")), (1, true), "{stdout}{stderr}");
}

#[test]
fn python_setting_off_ignores_ty() {
    let root =
        project(&[("pyproject.toml", python_setting("false").as_str()), ("ty.toml", TY_TOML), ("module.py", "")]);
    common::python_environment(&root.path().join("from-ty-toml"), &[]);
    assert_eq!(shown_environment(root.path(), &[], &[]), (0, "none".to_owned(), String::new()));
}

#[test_case("[environment]\nroot = [\"src\"]\n" ; "key_absent")]
#[test_case("[src]\nroot = [\"src\"]\n" ; "table_absent")]
#[test_case("environment = 1\n" ; "table_of_another_type")]
fn ty_config_without_the_key_discovers(ty_toml: &str) {
    let root = project(&[("ty.toml", ty_toml), ("module.py", "")]);
    let environment = common::python_environment(&root.path().join(".venv"), &[]);
    assert_eq!(shown_environment(root.path(), &[], &[]), found_at(&environment, "local virtual environment"));
}

#[test_case("ty.toml", "[environment\n", "Failed to parse" ; "malformed_ty_toml")]
#[test_case("ty.toml", "[environment]\npython = 3\n", "`environment.python` in" ; "ty_toml_wrong_type")]
#[test_case(
    "pyproject.toml",
    "[tool.ty.environment]\npython = false\n",
    "`tool.ty.environment.python` in"
    ; "pyproject_wrong_type"
)]
fn ty_environment_python_errors_name_the_file(name: &str, content: &str, error: &str) {
    let root = project(&[(name, content), ("module.py", "")]);
    let (code, _, stderr) = shown_environment(root.path(), &[], &[]);
    let named = format!("{error} {}", root.path().join(name).display());
    assert_eq!((code, stderr.contains(&named)), (2, true), "{stderr}");
}

// ty's configuration matters only where the environment is looked up, so one simplint cannot use fails no other run.
#[test_case("[environment\n", "SMP001", "lazy import json\n" ; "malformed_without_the_rule")]
#[test_case("[environment]\npython = 3\n", "SMP318", "import json\n" ; "wrong_type_without_a_lazy_import")]
#[test_case("[environment]\npython = \"missing-venv\"\n", "SMP001", "lazy import json\n" ; "missing_without_the_rule")]
fn ty_config_is_not_read_where_no_environment_is(ty_toml: &str, select: &str, source: &str) {
    let root = ty_config_project(ty_toml, source);
    let (status, _, stderr) = check(root.path(), &["--no-cache", "--select", select]);
    assert_eq!((status, stderr.as_str()), (0, ""));
}

#[test]
fn malformed_ty_config_fails_the_run_where_the_environment_is_read() {
    let root = ty_config_project("[environment\n", "lazy import json\n");
    let (status, _, stderr) = check(root.path(), &["--no-cache", "--select", "SMP318"]);
    let named = format!("Failed to parse {}", root.path().join("ty.toml").display());
    assert_eq!((status, stderr.contains(&named)), (2, true), "{stderr}");
}

// ty's setting often names an environment a tool such as tox creates later, so a run that borrows it warns.
#[test_case("", Some(TY_TOML), "environment.python", "ty.toml" ; "ty_toml")]
#[test_case(TY_PYPROJECT, None, "tool.ty.environment.python", "pyproject.toml" ; "pyproject")]
fn missing_ty_environment_warns_and_reports_project_modules(
    ty_pyproject: &str,
    ty_toml: Option<&str>,
    key: &str,
    file: &str,
) {
    let pyproject = format!("{}{ty_pyproject}", LAZY_PLUGIN[0].1);
    let main = [("pyproject.toml", pyproject.as_str()), ("app/main.py", "lazy import app.plugin\n")];
    let root = project(&[&LAZY_PLUGIN[1..], &main, ty_toml.map(|content| ("ty.toml", content)).as_slice()].concat());
    let (code, stdout, stderr) = check(root.path(), &["--no-cache", "--select", "SMP318"]);
    let warning = format!("warning: Invalid `{key}` in {}", root.path().join(file).display());
    assert_eq!(
        (code, stdout.contains("SMP318 `app.plugin`"), stderr.matches(&warning).count()),
        (1, true, 1),
        "{stdout}{stderr}"
    );
}

fn ty_config_project(ty_toml: &str, source: &str) -> TempDir {
    project(&[("pyproject.toml", LAZY_PYPROJECT), ("ty.toml", ty_toml), ("module.py", source)])
}

#[test_case(&[], "from-ty-toml", "ty's `environment.python` in `{ty_toml}`" ; "ty_config")]
#[test_case(&["--python", "flagged"], "flagged", "`--python`" ; "flag")]
fn show_settings_names_where_python_comes_from(args: &[&str], environment: &str, from: &str) {
    let root = project(&[("ty.toml", TY_TOML), ("module.py", "")]);
    common::python_environment(&root.path().join(environment), &[]);
    let stdout = check(root.path(), &[&["--show-settings"], args].concat()).1;
    let from = from.replace("{ty_toml}", &root.path().join("ty.toml").display().to_string());
    let expected = format!("linter.imports.python = \"{}\" (from {from})", root.path().join(environment).display());
    assert_eq!(shown_setting(&stdout, "linter.imports.python = ", "\n"), expected);
}

#[test]
fn python_setting_rejects_true() {
    let root = project(&[("pyproject.toml", python_setting("true").as_str()), ("module.py", "")]);
    let (code, _, stderr) = shown_environment(root.path(), &[], &[]);
    assert_eq!(
        (code, stderr.contains("expected a path to a Python environment or interpreter, or `false`")),
        (2, true),
        "{stderr}"
    );
}

#[test]
fn show_settings_lists_the_python_setting() {
    let root = project(&[("pyproject.toml", python_setting("\"env\"").as_str()), ("module.py", "")]);
    common::python_environment(&root.path().join("env"), &[]);
    let stdout = check(root.path(), &["--show-settings"]).1;
    assert_eq!(
        shown_setting(&stdout, "linter.imports.python = ", "\n"),
        format!(
            "linter.imports.python = \"{}\" (from `imports.python` in `{}`)",
            root.path().join("env").display(),
            root.path().join("pyproject.toml").display()
        )
    );
}

#[cfg(unix)]
#[test]
fn python_flag_must_be_utf8() {
    use std::os::unix::ffi::OsStrExt;

    let root = project(&[("module.py", "")]);
    let output = common::command(root.path())
        .args(["check", "--show-settings", "--python"])
        .arg(std::ffi::OsStr::from_bytes(b"env\xff"))
        .output()
        .expect("runs");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!((output.status.code(), stderr.contains("is not a UTF-8 path")), (Some(2), true), "{stderr}");
}

#[cfg(unix)]
fn not_utf8(name: &[u8]) -> &Path {
    use std::os::unix::ffi::OsStrExt;

    Path::new(std::ffi::OsStr::from_bytes(name))
}

// ty takes UTF-8 paths only: a project directory it cannot name has no `.venv` to find, while a setting written there
// or a working directory it cannot name fails as a configured path does.
#[cfg(unix)]
#[test_case("[tool.simplint]\n", from_root, 0, "none", "" ; "discovered")]
#[test_case("[tool.simplint.imports]\npython = \"env\"\n", from_root, 2, "", "is not a UTF-8 path" ; "configured")]
#[test_case("[tool.simplint]\n", from_inside, 2, "", "is not a UTF-8 path" ; "working_directory")]
fn environment_of_a_project_whose_directory_is_not_utf8(
    pyproject: &str,
    placed: fn(&Path, &Path) -> (std::path::PathBuf, std::path::PathBuf),
    code: i32,
    shown_as: &str,
    error: &str,
) {
    let directory = not_utf8(b"pr\xffoject");
    let root = project(&[(directory.join("pyproject.toml"), pyproject), (directory.join("module.py"), "")]);
    common::python_environment(&root.path().join(directory).join(".venv"), &[]);
    let (cwd, target) = placed(root.path(), directory);
    let output = common::command(root.path())
        .current_dir(cwd)
        .args(["check", "--show-settings"])
        .arg(target)
        .output()
        .expect("runs");
    let (stdout, stderr) = (String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
    let shown = stdout.lines().find_map(|line| line.strip_prefix("linter.imports.python_environment = "));
    assert_eq!(
        (output.status.code(), shown.unwrap_or_default(), stderr.contains(error)),
        (Some(code), shown_as, true),
        "{stderr}"
    );
}

#[cfg(unix)]
fn from_root(root: &Path, directory: &Path) -> (std::path::PathBuf, std::path::PathBuf) {
    (root.to_path_buf(), directory.to_path_buf())
}

#[cfg(unix)]
fn from_inside(root: &Path, directory: &Path) -> (std::path::PathBuf, std::path::PathBuf) {
    (root.join(directory), std::path::PathBuf::from("."))
}
