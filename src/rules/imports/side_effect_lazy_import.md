Flags a lazy import of a module that changes shared state while it loads.

## Why is this bad?

A lazy import ([PEP 810](https://peps.python.org/pep-0810/)) runs the module on the first use of a name it binds, not
where the import stands. A module that registers an `atexit` handler or writes another module's attribute while it loads
then does so at that first use, or never. Code that relied on the change breaks, and only on Python 3.15 and later. The
modules it imports eagerly load with it, so their changes move too.

## Example

```toml config
[project]
name = "demo"
requires-python = ">=3.15"
```

```python context file=app/__init__.py
```

```python context file=app/plugin.py
import os

os.environ["APP_PLUGIN"] = "1"
```

```python report file=app/main.py
lazy import app.plugin
```

Import it eagerly, so the change happens where the import stands:

```python ok file=app/main.py
import app.plugin
```

Each effect gives where it happens and the entry that accepts it alone; the last entry accepts the whole report:

```text
app/main.py:1:13: SMP318 `app.plugin` changes shared state while it loads, which this lazy import defers to its first use: `app/plugin.py:3` `ignore:os.environ:imported-module-assignment:app.plugin`: sets `os.environ[...]`; accept all with `ignore::SMP318:app.plugin`
```

## Configuration

- [`filter-lazy-effects`](https://simplint.readthedocs.io/en/latest/configuration/rule-settings.html#filter-lazy-effects):
  `action:subject:kind:module` entries that report or drop effects by detector, family, subject glob, or glob on the
  lazily imported module.
- [`python`](https://simplint.readthedocs.io/en/latest/configuration/rule-settings.html#python): the environment
  installed packages are read from, or `false` to read none.

```toml
[tool.simplint.imports]
filter-lazy-effects = [
  "ignore::SMP318:app.plugin",
  "ignore:atexit.*:process-call",
  "ignore::logger-change",
]
python = ".venv"
```

To keep one import lazy on purpose, add `# noqa: SMP318` to it.

## What it does

### Active on

- **A `lazy` import, or one
  [`__lazy_modules__`](https://docs.python.org/3.15/reference/simple_stmts.html#compatibility-via-lazy-modules)
  defers**, of a project module or an installed one.
- **Each package that holds the module**, since importing `app.plugins.loader` also runs `app/plugins/__init__.py`.
- **The module a lazy import binds a name from**: reading `name` after `from app.plugins import name`, or reading
  `app.plugins.name`, loads `app.plugins`, whether the read is in the importing file, in the module's load, or behind
  one of the module's own lazy imports.
- **The module's own functions and methods its load calls**: an effect inside one ends with
  `` in `setup`, which the call at line 8 runs ``. Code of other project modules is left to the opt-in
  [`uncertain-lazy-import`](SMP319.html).

The report lists up to five effects; `-v` logs all of them.
[Detectors](https://simplint.readthedocs.io/en/latest/explanation/how-it-works.html#lazy-effect-detectors) lists what
each detector reports, with its family and subject. The process-wide functions `process-call` reports:

| Module     | Functions                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                         |
| ---------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `os`       | `chdir`, `putenv`, `umask`, and the methods of [`os.environ`](https://docs.python.org/3/library/os.html#os.environ) that change it                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                |
| `sys`      | `set_int_max_str_digits`, `setprofile`, `setrecursionlimit`, `settrace`, and the list methods of [`sys.path`](https://docs.python.org/3/library/sys.html#sys.path), [`sys.meta_path`](https://docs.python.org/3/library/sys.html#sys.meta_path), [`sys.path_hooks`](https://docs.python.org/3/library/sys.html#sys.path_hooks)                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                    |
| `warnings` | `filterwarnings`, `simplefilter`, `resetwarnings`, and the list methods of `warnings.filters`                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                     |
| `logging`  | `addLevelName`, `basicConfig`, `captureWarnings`, `config.dictConfig`, `config.fileConfig`, `disable`, `setLoggerClass`                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                           |
| `gc`       | `disable`, `enable`, `freeze`, `set_debug`, `set_threshold`                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                       |
| others     | [`atexit.register`](https://docs.python.org/3/library/atexit.html#atexit.register), [`codecs.register`](https://docs.python.org/3/library/codecs.html#codecs.register), [`codecs.register_error`](https://docs.python.org/3/library/codecs.html#codecs.register_error), `concurrent.futures.ProcessPoolExecutor.submit`, `concurrent.futures.ThreadPoolExecutor.submit`, [`copyreg.pickle`](https://docs.python.org/3/library/copyreg.html#copyreg.pickle), [`decimal.setcontext`](https://docs.python.org/3/library/decimal.html#decimal.setcontext), `dotenv.load_dotenv`, [`faulthandler.enable`](https://docs.python.org/3/library/faulthandler.html#faulthandler.enable), [`gettext.install`](https://docs.python.org/3/library/gettext.html#gettext.install), [`locale.setlocale`](https://docs.python.org/3/library/locale.html#locale.setlocale), [`mimetypes.add_type`](https://docs.python.org/3/library/mimetypes.html#mimetypes.add_type), [`multiprocessing.set_start_method`](https://docs.python.org/3/library/multiprocessing.html#multiprocessing.set_start_method), [`random.seed`](https://docs.python.org/3/library/random.html#random.seed), [`signal.signal`](https://docs.python.org/3/library/signal.html#signal.signal), [`site.addsitedir`](https://docs.python.org/3/library/site.html#site.addsitedir), [`socket.setdefaulttimeout`](https://docs.python.org/3/library/socket.html#socket.setdefaulttimeout), [`weakref.finalize`](https://docs.python.org/3/library/weakref.html#weakref.finalize), and `start` on a [`threading.Thread`](https://docs.python.org/3/library/threading.html#threading.Thread) or [`threading.Timer`](https://docs.python.org/3/library/threading.html#threading.Timer), or on a subclass of either the module defines |

### Exceptions

- **Code that runs later or never**: lambda bodies, functions no load-time statement calls, `if TYPE_CHECKING:`,
  `if __name__ == "__main__":`, `if False:`, a
  [`sys.version_info`](https://docs.python.org/3/library/sys.html#sys.version_info) branch only Pythons older than 3.15
  take, and the part of a generator expression bound to a module-level name past its first iterable, until a read of the
  name.
- **`warnings` filter changes inside `with warnings.catch_warnings():`**, which restores them.
- **`addHandler(logging.NullHandler())`**, which only silences a library's own logger, not the root logger.
- **The module's own [`sys.modules`](https://docs.python.org/3/library/sys.html#sys.modules) entry**,
  `sys.modules[__name__]`.
- **`weakref.finalize` on an object the call made**: a local of the function, `self` in `__init__`, or the function a
  decorator is handed. One on a module-level object, an imported name or a parameter is reported.
- **`getattr`, `setattr` or `delattr` on the module's own object**: a class it defines, an instance of one, or `self`;
  and **a `getattr` on a module or a standard library or builtin object**, which only reads.
- **A `raise` in an `if` clause reached only through tests of the platform or the Python version**, as
  `if sys.platform == "win32":` and its `else`, which refuse an unsupported one. **A `raise` in a branch, loop or
  `except` of a function the load calls**, which mostly checks what the call passes.
- **An `assert`**, unless the `assertion` detector is turned on, as `filter-lazy-effects = ["error::assertion"]`; an
  `assert` of the platform or the Python version even then.
- **A package that holds the importing file**, which has loaded before the file runs.
- **A module the imported module's packages load, or an eager import above the lazy one loads**, which loads before it
  runs. Only an import directly in the module's body counts, not one in a block or below a statement that can raise.
- **A lazy import whose name is read before any code runs**, as `X = heavy.path + 1`, `@heavy.register`,
  `class C(heavy.Base)` or `def f(x=heavy.y)` right after `lazy import heavy`, which loads it where an eager import
  would. A read in a `try` or `assert`, after a call or other code, of a later lazy import before an earlier one, or
  after a binding when the module imports this one back keeps the report. For `lazy import a.b`, only a read reaching
  `a.b` counts: reading `a` or `a.other` loads `a` alone.
- **Imports that stay eager**: in a `try` body, a function or a class, or above `__lazy_modules__`.
- **A lazy import inside any clause of a `try` statement**, which Python 3.15 rejects.
- **A module Ruff's [`ban-lazy`](https://docs.astral.sh/ruff/settings/#lint_flake8-tidy-imports_ban-lazy) names**, when
  Ruff selects TID254, which then reports the import.

### Limits

- Installed packages: only the module and its packages' `__init__.py` are read, from the
  [environment simplint finds](https://simplint.readthedocs.io/en/latest/explanation/how-it-works.html#installed-packages),
  not the modules they import. `subclass-registration` and `names-only-in-stub` need the whole run, so installed modules
  report neither.
- The standard library, a compiled module without `.py` source, and an editable install that loads through an import
  hook are not read.
- A branch behind a module flag, as `if DEBUG:`, counts even when the module sets `DEBUG = False`.
- Ruff's `per-file-ignores` are not read: a file whose ignores silence TID254 gets no report from either tool.

[`order-dependent-lazy-import`](SMP320.html) checks the other direction: the module's own lazy imports.

## Other tools

- **[Ruff](https://github.com/astral-sh/ruff):** [TID254](https://docs.astral.sh/ruff/rules/lazy-import-mismatch/)
  reports lazy imports of the modules a project lists in `ban-lazy`; it does not infer which modules have effects.
