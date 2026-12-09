Flags a module's own lazy import when code of the module, in any scope, depends on when that import loads.

## Why is this bad?

A lazy import ([PEP 810](https://peps.python.org/pep-0810/)) runs on the first use of a name it binds. Until then the
module is missing from [`sys.modules`](https://docs.python.org/3/library/sys.html#sys.modules), the classes it defines
from their base's `__subclasses__()`, and its submodule from the package's names; the namespace holds a placeholder in
place of the value. Code that reads any of these gets a different answer than with an eager import, and a finalizer can
run the import as late as interpreter shutdown, when it may fail.

## Example

```toml config
[project]
name = "demo"
requires-python = ">=3.15"
```

```python context file=app/__init__.py
```

```python context file=app/base.py
class Plugin:
    pass
```

```python context file=app/csv.py
from app.base import Plugin


class Csv(Plugin):
    pass
```

```python report file=app/registry.py
from app.base import Plugin

lazy import app.csv


def plugins():
    return Plugin.__subclasses__()


def default():
    return app.csv.Csv
```

Import it eagerly, so the classes exist before the walk:

```python ok file=app/registry.py
from app.base import Plugin

import app.csv


def plugins():
    return Plugin.__subclasses__()


def default():
    return app.csv.Csv
```

A report on one import gives each line that concerns it and the entry that accepts it alone:

```text
app/registry.py:3:1: SMP320 This import waits for its first use, and the module's own code depends on when that is: line 7 calls `app.base.Plugin.__subclasses__()`, which misses the subclasses this import defines `ignore:app.base.Plugin:subclasses-access:app.registry`; accept all with `ignore::SMP320:app.registry`
```

Code that may reach any deferred import, as `lazy import json` then
[`exec(source)`](https://docs.python.org/3/builtins/functions.html#exec), gives one report per module:

```text
app/runner.py:1:1: SMP320 This module's lazy import waits for its first use, and the module's own code depends on when that is: line 2 calls `exec` on code that may read any name `ignore::exec-call:app.runner`; accept all with `ignore::SMP320:app.runner`
```

## Configuration

- [`filter-lazy-effects`](https://simplint.readthedocs.io/en/latest/configuration/rule-settings.html#filter-lazy-effects):
  `action:subject:kind:module` entries that report or drop reports by detector, family, subject glob, or module glob:
  the importing module, or the module the report names for `deferred-import-error` and the three submodule detectors.

```toml
[tool.simplint.imports]
filter-lazy-effects = [
  "ignore::import-order",
  "ignore::SMP320:tests.*",
]
```

To keep one import lazy, add `# noqa: SMP320` to it; a whole-module report takes it on line 1 or a file-level directive.

## What it does

It checks each import the module defers, by `lazy` or through `__lazy_modules__`, against the module's whole code,
function and class bodies included, for the
[detectors](https://simplint.readthedocs.io/en/latest/explanation/how-it-works.html#lazy-effect-detectors) of SMP320.
The namespace counts by any spelling: `globals` by any name, the current frame's `f_globals`, a module function's
`__globals__`. So does `__subclasses__` called through `getattr` or a name bound to it.

When the code shows which imports it concerns, each of those is reported on its own line: the names a literal key of
[`globals()`](https://docs.python.org/3/builtins/functions.html#globals) reads, the module a literal key of
`sys.modules` names, the names a `__del__` reads through the module's functions, its class's methods and its parameters'
defaults, the modules defining a subclass of a class whose `__subclasses__()` it calls, and the names a literal `exec`
reads. The fix then removes `lazy` from those alone.

Code that may reach any deferred import is reported once per detector, at line 1, column 1, with each line it occurs on
and why: `globals()` passed on or read by a computed key, `exec` of a computed string, a finalizer calling code simplint
cannot follow, `__subclasses__()` on a class the run does not define, an import hook, or
[`os.chroot`](https://docs.python.org/3/library/os.html#os.chroot). The fix removes `lazy` from all of them.

An import inside a `try` that catches [`ImportError`](https://docs.python.org/3/builtins/exceptions.html#ImportError)
expects its module may be missing. A lazy import raises at the first use of a name instead, outside that `try`.
`deferred-import-error` reports a lazy import of an outside module that a file of the run imports inside such a `try`,
and each lazy import of an outside module in a project module that another file imports inside such a `try`. The report
names the guard.

The fix is unsafe, as the module then loads where the import stands. An import `__lazy_modules__` defers is reported
without a fix, since its entry may cover others. [`missing-lazy-module`](SMP314.html) and
[`up-type-checking-lazy-import`](SMP306.html) leave a reported import eager.

### Exceptions

- **A namespace dropped or read only for its keys**, as `set(globals())` or `"name" in globals()`, since a lazy import
  binds its name at once.
- **A literal key of `sys.modules` naming the module**, one of its packages, `__main__`, `builtins` or `sys`; a read of
  one inside a `try` that catches [`KeyError`](https://docs.python.org/3/builtins/exceptions.html#KeyError), or of a key
  the module tests with `in`, whose test is reported instead; and the module's own entry, `sys.modules[__name__]`,
  though reading its `__dict__` is reported.

### Limits

Code that patches `sys.modules` or a module's attributes before the first use, as a test does, makes the import see the
patched state: a second copy of a module popped from `sys.modules`, or a monkeypatched function that stays bound once
the patch is undone. No detector reports these. A `__lazy_modules__` that is not one literal, as one built from
expressions or extended by `+=` or `append`, is not read.

## Other tools

- Ruff's [F401](https://docs.astral.sh/ruff/rules/unused-import/) reports a lazy import the module never reads, which
  then never loads; [`side-effect-lazy-import`](SMP318.html) reports the load effects that never run. When Ruff selects
  [TID254](https://docs.astral.sh/ruff/rules/lazy-import-mismatch/), that rule reports the modules `ban-lazy` names
  instead.
