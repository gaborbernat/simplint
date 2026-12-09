Flags a lazy import of a module whose load runs code of other project modules that simplint cannot prove harmless.

## Why is this bad?

A lazy import ([PEP 810](https://peps.python.org/pep-0810/)) runs the module on the first use of a name it binds, not
where the import stands. Code of other modules that the module calls, decorates with, or runs through a base's
`__init_subclass__` or metaclass while it loads runs at that first use too, or never, as does such code in the modules
it imports eagerly. On Python 3.15 and later, a registry it fills stays empty until then.

The rule reports what it cannot prove, not what it proves harmful, so expect reports on code that is fine.

## Example

```toml config
[project]
name = "demo"
requires-python = ">=3.15"
```

```python context file=app/__init__.py
```

```python context file=app/registry.py
HANDLERS = []


def register(handler):
    HANDLERS.append(handler)
    return handler
```

```python context file=app/handlers.py
from app.registry import register


@register
def on_start():
    pass
```

```python report file=app/main.py
lazy import app.handlers
```

Import it eagerly, so the handler registers where the import stands:

```python ok file=app/main.py
import app.handlers
```

Each item in the report names the code that runs, how the module runs it, where, what it changes, and the entry that
accepts it alone:

```text
app/main.py:1:13: SMP319 `app.handlers` runs code of other project modules not proven harmless while it loads, which this lazy import defers to its first use: `app.registry.register` (decorator at `app/handlers.py:4`; changes `app.registry.HANDLERS`) `ignore:app.registry.register:unsafe-decorator-call:app.handlers`; accept all with `ignore::SMP319:app.handlers`
```

## Configuration

- [`filter-lazy-effects`](https://simplint.readthedocs.io/en/latest/configuration/rule-settings.html#filter-lazy-effects):
  `action:subject:kind:module` entries that report or drop code by tier, family, detector, a glob on the callee, or a
  glob on the lazily imported module.

```toml
[tool.simplint.imports]
filter-lazy-effects = [
  "ignore:app.registry.*:unsafe-decorator-call",
  "ignore::init-subclass",
  "ignore::SMP319:app.handlers",
]
```

To keep one import lazy on purpose, add `# noqa: SMP319` to it.

## What it does

### Active on

The rule is opt-in: enable it with `extend-select = ["SMP319"]`.

It checks the lazy imports of project modules that [`side-effect-lazy-import`](SMP318.html) checks, for code of another
project module that the deferred module's load runs, also through its own functions and
[`functools.partial`](https://docs.python.org/3/library/functools.html#functools.partial) objects.

Each item falls in a [tier](https://simplint.readthedocs.io/en/latest/explanation/how-it-works.html#lazy-import-tiers)
by what the walk found in the code it names: `unsafe` code makes a change that outlives the call, as
`HANDLERS.append(handler)`, and reports by default; `unproven` code was read without proof of harm and `unknown` code
could not be read, and `"error::unproven"` or `"error::unknown"` in `filter-lazy-effects` reports them. Fix the callee
or accept it.

[Detectors](https://simplint.readthedocs.io/en/latest/explanation/how-it-works.html#lazy-effect-detectors) lists each
detector with its family and tier, and
[Which code is harmless](https://simplint.readthedocs.io/en/latest/explanation/how-it-works.html#which-code-is-harmless)
lists what the rule trusts. The method detectors cover these forms, on a module-level instance of a project class or the
call that builds one, as `with Ctx():`:

| Form                                                                                                                                                                                                                                                                                                            | Method                                                                                                                                                         |
| --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `with`                                                                                                                                                                                                                                                                                                          | `__enter__`, `__exit__`                                                                                                                                        |
| `for`, a comprehension, unpacking, `*`, and builtins that iterate, as `all`, `any`, `list`, `sorted`, `set`                                                                                                                                                                                                     | `__iter__`, else `__getitem__`                                                                                                                                 |
| `dict(x)`, [`collections.OrderedDict(x)`](https://docs.python.org/3/library/collections.html#collections.OrderedDict)                                                                                                                                                                                           | `keys` and `__getitem__`, else `__iter__`                                                                                                                      |
| `in`                                                                                                                                                                                                                                                                                                            | `__contains__`, else `__iter__`                                                                                                                                |
| an item read, store or delete                                                                                                                                                                                                                                                                                   | `__getitem__`, `__setitem__`, `__delitem__`, and the key's `__hash__` or `__index__`                                                                           |
| a call                                                                                                                                                                                                                                                                                                          | `__call__`                                                                                                                                                     |
| a binary operator or comparison                                                                                                                                                                                                                                                                                 | the left operand's method, then the right's reflected one; `+=` tries `__iadd__` first                                                                         |
| `-x`, `+x`, `~x`, a truth test                                                                                                                                                                                                                                                                                  | `__neg__`, `__pos__`, `__invert__`, `__bool__` else `__len__`                                                                                                  |
| builtins that convert, as `abs`, `hash`, `int`, `len`, `repr`, `reversed`, `str`, [`os.fspath`](https://docs.python.org/3/library/os.html#os.fspath), and an f-string                                                                                                                                           | the matching method, with Python's fallbacks, as `format` to `__str__` to `__repr__`                                                                           |
| an attribute read                                                                                                                                                                                                                                                                                               | a property's getter, a descriptor's `__get__`, `__getattribute__`, else `__getattr__`                                                                          |
| an initializer's store on its instance, as `self.a = v` or [`setattr(self, "a", v)`](https://docs.python.org/3/builtins/functions.html#setattr)                                                                                                                                                                 | `__setattr__`, skipped by [`object.__setattr__`](https://docs.python.org/3/reference/datamodel.html#object.__setattr__), then a property's setter or `__set__` |
| an argument of [`os.path.join`](https://docs.python.org/3/library/os.path.html#os.path.join), [`re.compile`](https://docs.python.org/3/library/re.html#re.compile), [`json.loads`](https://docs.python.org/3/library/json.html#json.loads) and other Python code, of `"a".find`, or of an `ExitStack`'s methods | any method of its class                                                                                                                                        |

The report lists each callee once per detector, with how many lines run it and the first of them, up to five callees;
`-v` logs every line. When [`side-effect-lazy-import`](SMP318.html) runs, a line it reports is not reported again.

### Exceptions

- **Code of the module itself**, deferred along with it; what it calls in other modules is judged.
- **Installed packages and the standard library**, and modules that resolve nowhere.
- **A package that holds the importing file**, which has loaded before the file runs.
- **A module the imported module's packages load, or an eager import above the lazy one loads**, which loads before it
  runs. Only an import directly in the module's body counts, not one in a block or below a statement that can raise.
- **A lazy import whose name is read before any code runs**, as `X = heavy.path + 1`, `@heavy.register`,
  `class C(heavy.Base)` or `def f(x=heavy.y)` right after `lazy import heavy`, which loads it where an eager import
  would. A read in a `try` or `assert`, after a call or other code, of a later lazy import before an earlier one, or
  after a binding when the module imports this one back keeps the report. For `lazy import a.b`, only a read reaching
  `a.b` counts: reading `a` or `a.other` loads `a` alone.
- **A module Ruff's [`ban-lazy`](https://docs.astral.sh/ruff/settings/#lint_flake8-tidy-imports_ban-lazy) names**, when
  Ruff selects TID254, which then reports the import.

### Limits

- Annotations of builtin types are trusted, even when a subclass or a shadowing name says otherwise.
- `dict(pairs)` does not count the `__hash__` of the keys the pairs hold, and a `TypeAlias` that names project classes
  does not count their metaclass's `__hash__`.
- A star import from a compiled module without a stub may supply any name, so reads beside it report nothing.
- Ruff's `per-file-ignores` are not read: a file whose ignores silence TID254 gets no report from either tool.

## Other tools

- **[Ruff](https://github.com/astral-sh/ruff):** [TID254](https://docs.astral.sh/ruff/rules/lazy-import-mismatch/)
  reports lazy imports of the modules a project lists in `ban-lazy`; it does not infer which modules run code.
