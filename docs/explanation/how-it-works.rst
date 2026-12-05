How simplint works
##################

Some rules need information from other files. A module's exports, for example, can depend on what its callers import.

.. _cross-file-rules:

Cross-file rules
================

Rules marked **🔗 Cross-file** on their pages and ✓ in the rules table can change their findings or fixes in response
to edits elsewhere. Before linting, simplint collects the information the selected rules need. This can include imports
and attribute assignments in Python files, entry points in ``pyproject.toml`` and import lines in ``.pth`` files.

.. mermaid::

    flowchart LR
        files["Every Python file in the run"] --> index["Project index:<br/>imported names, assigned attributes,<br/>base classes"]
        entry["pyproject.toml entry points"] --> index
        pth[".pth import lines"] --> index
        index --> lint["Each file is linted"]
        lint --> fix["Rules check which names<br/>other files use"]
        classDef blue fill:#9cc0e3,stroke:#1f4f7d,color:#062d59
        classDef yellow fill:#f2d27a,stroke:#6b5410,color:#062d59
        classDef green fill:#93cfa9,stroke:#1d5e3a,color:#0b2e1a
        classDef teal fill:#8ccbc3,stroke:#145c55,color:#072b28
        classDef orange fill:#f0b48c,stroke:#8a3d12,color:#3d1606
        class files,entry,pth blue
        class index yellow
        class lint teal
        class fix green

What the index records
----------------------

A name counts as used when another file reaches it through:

- ``from module import name``
- ``module.attr`` access
- dotted strings such as ``mocker.patch("pkg.mod.NAME")`` from
  `pytest-mock <https://pytest-mock.readthedocs.io/en/latest/>`__
- the `entry points <https://packaging.python.org/en/latest/specifications/entry-points/>`__ in ``pyproject.toml``
- the hooks of the build backend that ``build-backend`` names in ``[build-system]``, which a build frontend calls by
  name
- the ``coverage_init`` of each plugin module that ``[tool.coverage.run] plugins`` lists, which coverage calls by name;
  the module is found in the project's directory or in a ``pythonpath`` (pytest) or ``extra-paths`` (ty) directory
- the ``import`` lines of a ``.pth`` file in those directories, which the interpreter runs at startup, and the
  attributes of the modules they import that the lines read
- the names a ``.pyi`` stub declares

The index also records every attribute name any file assigns and every base class name.

A class or alias that the annotations, bases or bounds of an exported name refer to is public too, though no file
imports it. Such names count through the same places of every class and alias they reach, so ``__all__`` may list them,
and :doc:`unused-export </rules/SMP402>` leaves them alone.

:doc:`missing-from-all </rules/SMP401>` uses this information to find public names missing from ``__all__``.

.. warning::

    The index covers only the files in the run, so check the **whole project, tests included**, before trusting these
    rules.

    The load-time rules below are the exception: the run also reads, without linting, each project module the lazy
    imports of the linted files reach, excluded ones included. A file then gets the same reports alone as in the whole
    tree, with two exceptions. ``deferred-import-error`` of :doc:`order-dependent-lazy-import </rules/SMP320>` needs the
    file that guards the import, which may be any file. ``subclass-registration`` needs the file that calls
    ``__subclasses__()``, so a run on the subclassing module's importer alone does not report it.

How module names resolve
------------------------

Each module name resolves to a file with ty's module resolver, the one behind
`ruff analyze graph <https://docs.astral.sh/ruff/settings/#analyze>`__. It searches:

- `Ruff <https://docs.astral.sh/ruff/>`__'s `src <https://docs.astral.sh/ruff/settings/#src>`__ directories
- the directory above each package
- like pytest, the directories above an importing file, so ``tests/helpers.py`` imported as ``tests.helpers`` counts
  even without a ``tests/__init__.py``

Star imports
------------

A ``from module import *`` hands the importer every name ``__all__`` of ``module`` lists, or without an ``__all__``
every public name. The index counts each of those as used, and fixes leave them alone.

A name another module takes from a package whose ``__init__.py`` star-imports a submodule counts in that submodule,
through any chain of such re-exports.

The star-imported module may not resolve to a file, as one found only on a ``sys.path`` entry a ``conftest.py`` adds.
It may then be any file of the run Python could import under its last name, ``name.py`` or ``name/__init__.py``, so the
public names of each such file count as used. A module no file of the run is named after is outside the run.

Load-time analysis
==================

A lazy import moves what a module does while it loads to the first use of a name it binds.
:doc:`side-effect-lazy-import </rules/SMP318>` reports a deferred module that changes shared state while it loads, and
the opt-in :doc:`uncertain-lazy-import </rules/SMP319>` one that runs code of other project modules not proven harmless.
Only a run that selects ``uncertain-lazy-import`` follows calls into the function bodies of other modules.

:doc:`order-dependent-lazy-import </rules/SMP320>` reports a module whose own code depends on when its lazy imports
load. :doc:`missing-lazy-module </rules/SMP314>` and :doc:`up-type-checking-lazy-import </rules/SMP306>` never defer
an import that ``side-effect-lazy-import`` or ``order-dependent-lazy-import`` would report, whether or not those rules
are selected, or a module Ruff's ``ban-lazy`` names, whether or not Ruff selects TID254. Code only
``uncertain-lazy-import`` reports does not stop them, so with that rule selected it reports the import they defer.

.. _lazy-import-gate:

The gate
--------

The analysis runs only when a linted file may defer an import: its source names ``__lazy_modules__``, or holds
``lazy`` followed by ``import`` or ``from``. A file whose settings let ``missing-lazy-module`` add the first
``__lazy_modules__`` counts too, and so does one that names ``TYPE_CHECKING`` where ``up-type-checking-lazy-import``
is selected. When no file passes, the run reads no Python environment and reports nothing from these rules.

How SMP318 and SMP319 judge a lazy import
-----------------------------------------

.. mermaid::

    flowchart TD
        gate{"A linted file may<br/>defer an import?"} -->|no| idle["No load facts,<br/>no environment"]
        gate -->|yes| site["Each module a lazy import defers,<br/>and each package holding it"]
        site --> exempt{"A package of the importer<br/>or ban-lazy under TID254?"}
        exempt -->|yes| quiet["Not reported"]
        exempt -->|no| walk["Walk the module's load"]
        walk --> effect{"Changes<br/>shared state?"}
        effect -->|yes| filter318{"filter-lazy-effects<br/>reports it?"}
        filter318 -->|yes| smp318["SMP318 lists the effect"]
        walk --> reach{"Runs code of another<br/>project module?"}
        reach -->|yes| proven{"Read and<br/>proven harmless?"}
        proven -->|no| filter319{"filter-lazy-effects<br/>reports it?"}
        filter319 -->|yes| unsafe["SMP319 lists the code"]
        proven -->|yes| fine["Not reported"]
        classDef blue fill:#9cc0e3,stroke:#1f4f7d,color:#062d59
        classDef yellow fill:#f2d27a,stroke:#6b5410,color:#062d59
        classDef green fill:#93cfa9,stroke:#1d5e3a,color:#0b2e1a
        classDef orange fill:#f0b48c,stroke:#8a3d12,color:#3d1606
        class site,walk blue
        class gate,exempt,effect,reach,proven,filter318,filter319 yellow
        class idle,quiet,fine green
        class smp318,unsafe orange

The walk covers module level, class bodies, decorators, defaults and bases, and the module's own functions those
statements call. :ref:`imports.filter-lazy-effects <filter-lazy-effects>` decides which report items stay, by rule,
detector, subject and module, and ``uncertain-lazy-import`` skips a line ``side-effect-lazy-import`` reports.

A load runs a lambda's defaults where it is defined, and its body where it is called: by name, at once, or by a builtin
it is passed to. ``sorted``, ``min`` and ``max`` run their ``key``, and ``functools.reduce`` its function, at the call.
``map``, ``filter`` and ``iter(callable, sentinel)`` run theirs only when the result is iterated at load. Calling a
``functools.partial`` runs the function it holds, and calling a function or class of the module through a dict, list or
loop variable runs it.

Building or using a class of the module runs its ``__new__``, an instance's ``__getattr__`` for an attribute it lacks,
``__class_getitem__`` on ``C[...]``, a metaclass's ``__prepare__``, and a base object's ``__mro_entries__``.
``importlib.import_module("name")``, ``importlib.import_module(".name", __package__)`` or with ``__name__``, and
``__import__("name")`` load the module as an import statement does, unless the module rebinds ``__package__`` or
``__name__``.

The walk does not see:

- blocking or slow I/O at load, as reading files, the network or a subprocess: it changes timing, not shared state;
- a write whose target needs value tracking beyond the forms listed below, as ``sys.modules[name]`` with a computed key;
- ``getattr``, ``importlib.import_module`` or ``__import__`` with a name other than a string literal, or a relative
  name against a package argument other than ``__package__`` or ``__name__``;
- an alias made in a class body;
- an unbound method of a class other than ``bytearray``, ``dict``, ``list``, ``object``, ``set`` and ``type``;
- ``__setattr__`` with a computed name;
- a ``decimal`` context reached other than by writing to ``decimal.getcontext()`` directly;
- consumption of a generator expression not bound to one module-level name, which counts as run where it is made.

.. _lazy-effect-detectors:

Detectors
---------

An entry of :ref:`imports.filter-lazy-effects <filter-lazy-effects>` names a rule, tier, family or detector as its
kind, and globs the subject. Every ``side-effect-lazy-import`` and ``order-dependent-lazy-import`` detector but
``shared-random`` and ``assertion`` reports by default; an ``uncertain-lazy-import`` detector does when its tier does. A
detector without a subject never matches a subject glob. A detector in two rules matches in both unless the entry
names the rule.

.. csv-table:: side-effect-lazy-import (SMP318)
    :header-rows: 1
    :delim: |
    :quote: ~
    :widths: 26 14 40 20

    Detector | Family | Reports | Subject
    ``imported-module-assignment`` | ``module-write`` | ~a store, delete, ``setattr`` or ``delattr`` on an
    imported name's attribute or item; a method or augmented assignment that changes in place a list, dict or set
    another project module binds; ``register`` on another project module's decorated function or class; also through
    ``getattr`` with a literal name, ``importlib.import_module`` or ``__import__`` of a literal, a walrus,
    ``type.__setattr__`` or ``object.__setattr__``, unbound builtin methods, in-place ``operator`` functions, and the
    methods of ``vars(x)`` or ``x.__dict__``~| the place before ``[``, as ``os.environ``
    ``imported-var-argument`` | ``module-write`` | ~a listed call that sets attributes on an imported
    name~| that name
    ``builtins-import-override`` | ``import-hook`` | a store to ``builtins.__import__`` | none
    ``sys-modules-access`` | ``sys-modules`` | a use of ``sys.modules`` except ``sys.modules[__name__]`` | none
    ``subclasses-access`` | ``subclasses`` | a ``__subclasses__()`` call | the receiver, when named
    ``subclass-registration`` | ``subclasses`` | ~a subclass of a class whose ``__subclasses__()`` another project
    module calls, unless the subclass imports that module~| the walked base
    ``process-call`` | ``process-state`` | a call of a process-wide function | the function
    ``chroot-call`` | ``process-state`` | a call of ``os.chroot`` | none
    ``exec-call`` | ``hidden-code`` | ~a call of ``exec``, or of ``eval`` with a computed string: simplint cannot read
    the code it runs~| none
    ``custom-finalizer`` | ``hidden-code`` | ~an instance of the module's own class that defines ``__del__``, which
    runs when the instance is collected~| the class
    ``logger-change`` | ``process-state`` | ~``setLevel``, ``addHandler``, ``removeHandler``, ``addFilter``,
    ``removeFilter`` or a store on a logger, the root logger included~| the logger member
    ``shared-random`` | ``process-state`` | ~off by default: a call of a ``random`` module function that draws from
    the shared generator, as ``random.choice``~| the function
    ``names-only-in-stub`` | ``stub-only-names`` | ~a companion ``.pyi`` declares public names the module never
    binds, reported at the module's own imports~| none
    ``prohibited-call`` | ``hidden-code`` | ~``open``, ``input``, ``breakpoint``, ``__import__``, or ``getattr``,
    ``setattr`` or ``delattr`` with a computed name on an object the module does not define, except a ``getattr`` on a
    module or a standard library object~| the function, as ``builtins.open``
    ``unhandled-exception`` | ``raises`` | ~a ``raise`` or ``sys.exit()``, also one a function of the module the load
    calls reaches outside its branches, outside a ``try`` whose handler catches it and outside an ``if`` clause reached
    only through tests of the platform or the Python version~| the exception class
    ``assertion`` | ``raises`` | ~off by default: an ``assert`` whose test may fail and checks more than the platform
    or the Python version, where ``unhandled-exception`` would report a ``raise``~| none

.. csv-table:: uncertain-lazy-import (SMP319)
    :header-rows: 1
    :delim: |
    :quote: ~
    :widths: 26 14 10 50

    Detector | Family | Tier | Reports
    ``unsafe-function-call`` | ``call`` | ``unsafe`` | a call of a function or class, also as an argument
    ``unproven-function-call`` | ``call`` | ``unproven`` | the same
    ``unknown-function-call`` | ``call`` | ``unknown`` | the same
    ``unsafe-decorator-call`` | ``decorator`` | ``unsafe`` | a decorator, or the factory of ``@factory(...)``
    ``unproven-decorator-call`` | ``decorator`` | ``unproven`` | the same
    ``unknown-decorator-call`` | ``decorator`` | ``unknown`` | the same
    ``init-subclass`` | ``subclass-hook`` | ``unsafe`` | ~a base's ``__init_subclass__``, also for a base held in a
    variable~
    ``metaclass`` | ``subclass-hook`` | ``unsafe`` | a metaclass a class statement runs, also one a base brings
    ``unproven-subclass-hook`` | ``subclass-hook`` | ``unproven`` | either of the two above
    ``unknown-base`` | ``subclass-hook`` | ``unknown`` | either of the two above
    ``unsafe-method-call`` | ``method`` | ``unsafe`` | ~a method a call or statement form runs on a module-level
    instance, a property getter, ``__get__``, or a ``__getattr__`` hook~
    ``unproven-method-call`` | ``method`` | ``unproven`` | the same
    ``unknown-method-call`` | ``method`` | ``unknown`` | the same
    ``attribute-read`` | ``method`` | ``unknown`` | a read of an attribute whose code simplint cannot read
    ``module-getattr`` | ``method`` | ``unknown`` | a read of a name a module binds only through its ``__getattr__``
    ``unknown-object`` | ``method`` | ``unknown`` | a use of a module variable whose value simplint cannot tell

The tier says what the walk found in the code. An ``unsafe`` entry names its cause after the callee, as changes
``pkg.reg.HANDLERS``, or imports ``pkg.side``, whose load changes ``os.environ``. An import is a cause only when its
module has not loaded before the lazy import runs. An eager import above the lazy one, unconditional and at module
level, the target's packages and what the target's load loads first make it a no-op.

.. _lazy-import-tiers:

.. csv-table:: uncertain-lazy-import tiers
    :header-rows: 1
    :delim: |
    :quote: ~
    :widths: 14 10 76

    Tier | Default | What puts a call in it
    ``unsafe`` | ✓ | ~the walk found a change that outlives the call: to a module's name, by a ``global`` or
    ``nonlocal`` store, to a module object or existing class it is passed or called through, a process-wide call, or an
    import whose load changes state~
    ``unproven`` | ✗ | ~the walk read the code but could not rule a change out: a ``raise``, a change to an object
    the statement builds or the definition it makes, or to an object the walk cannot name, or a ``global`` store to a
    name of the callee's own module under a test that it is still empty, as ``if CACHE is None:``, which fills it once
    whichever call comes first, and the report names it~
    ``unknown`` | ✗ | code simplint cannot read, as a compiled module or a dependency outside the run

The last column tells which of the deferred imports a report lands on: those the code concerns when it shows which,
else the module, once at line 1, column 1, where only a ``# noqa`` on that line or a file-level directive silences it.
An entry's module glob matches the importing module, except for ``deferred-import-error`` and the three submodule
detectors, where it matches the module the report names.

.. csv-table:: order-dependent-lazy-import (SMP320)
    :header-rows: 1
    :delim: |
    :quote: ~
    :widths: 22 12 30 14 22

    Detector | Family | Reports | Subject | Reported on
    ``exec-call`` | ``hidden-code`` | a call of ``exec`` or ``eval`` with an argument | none | ~each import whose
    name a literal string reads; the module when the string is computed or runs more such code~
    ``custom-finalizer`` | ``hidden-code`` | ``__del__`` in a class body | the class | ~each import whose name the
    finalizer reads, through the module's functions, the methods of the class and its bases in the module, and the
    callables its parameters default to; the module when it calls other code of the module or a callable the instance
    holds~
    ``sys-modules-access`` | ``sys-modules`` | a use of ``sys.modules`` except ``sys.modules[__name__]`` | none | ~each
    import loading the module a literal key names, a submodule of it or a package holding it; else the module~
    ``subclasses-access`` | ``subclasses`` | ~a ``__subclasses__()`` call, also through ``getattr`` or a name bound
    to it~| the class, when named | ~each import
    loading a module that defines a subclass; the module when the run does not define the class~
    ``builtins-import-override`` | ``import-hook`` | a store or delete of ``builtins.__import__`` | none | the module
    ``chroot-call`` | ``process-state`` | a use of ``os.chroot`` | none | the module
    ``namespace-dict-access`` | ``import-order`` | ~``globals()`` by any name, ``locals()`` or ``vars()`` at module
    level, the module's own ``vars()`` or ``__dict__``, the current frame's ``f_globals``, or a module function's
    ``__globals__``~| none | ~each import binding a literal key, or a key a loop over
    literal strings takes; else the module~
    ``shadowed-submodule`` | ``import-order`` | ~in a package, a binding of a submodule's name after a lazy
    ``from . import name``, which then gets that binding~| the submodule | the import
    ``implicit-submodule`` | ``import-order`` | ~in a package, a read or ``del`` of a submodule's name that only
    loading it binds~| the submodule | the import
    ``submodule-name-collision`` | ``import-order`` | ~in a package, a deferred ``from .fence import fence``, whose
    name loading the submodule rebinds to the module~| the submodule | the import
    ``deferred-import-error`` | ``raises`` | ~an import of a module outside the project that a file of the run, tests
    included, imports inside a ``try`` catching ``ImportError`` or ``contextlib.suppress(ImportError)``, or of its
    submodule, unless the importing file's own guard runs first; and, in a module of the project another file imports
    so, an import of a module outside the run; neither for the standard library~| the imported module | the import

.. _installed-packages:

Installed packages
------------------

``side-effect-lazy-import`` also reads a deferred module no project file provides from the project's Python
environment, which ``missing-lazy-module`` and ``up-type-checking-lazy-import`` read too. simplint finds it as ty
does, in the order :ref:`imports.python <python>` lists.

A module counts as installed when ``site-packages`` holds it, or a path line of an editable install's ``.pth`` file
leads to it; a project module of the same name comes first. simplint reads the module and the ``__init__.py`` of each
package that holds it, not the modules they import.

.. _which-code-is-harmless:

Which code is harmless
----------------------

``uncertain-lazy-import`` reports code of another project module unless it proves that code harmless: the body changes
only objects it builds, and runs only harmless code. A body may:

- bind and delete its own locals, and change objects it builds, as a list display, but not one reached through them;
- set attributes on ``self`` in ``__init__`` or ``__post_init__``;
- call or decorate with a harmless project function or class, a compiled class, or a listed standard-library callable,
  as ``len`` or ``sorted``; ``sorted(key=f)`` and ``map(f, ...)`` need ``f`` harmless too, also a function of the
  module itself or a lambda;
- raise or assert inside a ``try`` whose handler catches that class; ``except Exception`` does not catch
  ``SystemExit``, ``KeyboardInterrupt`` or ``GeneratorExit``, and a bare ``raise`` re-raises what its clause caught, so
  the handler must catch every class the clause names;
- use ``with`` on ``contextlib.suppress``, or on an instance whose ``__enter__`` and ``__exit__`` are harmless;
- import any module, or a project module whose load is harmless.

simplint trusts annotations: a parameter, return or module variable annotated ``str``, ``bytes``, ``int``, ``float``,
``bool``, ``None``, or a ``tuple`` or ``frozenset`` of those, is taken to hold one; a module variable annotated as a
``dict``, ``list`` or ``set`` of those holds one too.

A decorator that only sets attributes on what it decorates, as ``set_module`` in pandas and NumPy does, or hands it to
a helper that only does that, is harmless where it decorates. A class decorator that hands back the class it is given,
as a registering one does, runs once, where it decorates: calling the class later does not run it again. A dataclass or
attrs class is harmless to build when its default factories, converters, validators and ``__post_init__`` are.

A module ``__getattr__`` that passes ``importlib.import_module`` the module a constant table of names gives the name
asked for, reads the name from it and may keep it in ``globals()`` is judged per name: reading one of its names imports
only the module the table gives that name.

Anything else makes a body not proven harmless, among it:

- a store, delete or method call on a parameter, a module variable or another object, and ``global`` or ``nonlocal``;
- an uncaught ``raise`` or ``assert``, or calling itself through any chain of calls;
- calling a parameter, a computed value, as ``getattr(obj, name)()``, or a name nothing defines;
- any other ``with``, any ``async with``, and a nested class with bases or keywords.

The methods Python calls on a value for a builtin operation run what the value's class defines, as for any form:
``in`` compares with ``__eq__``, ``**x`` reads ``keys``, ``[0] * x`` and ``type(0)(x)`` take ``__index__``, ``%``
formatting, ``print`` and ``map(str, ...)`` convert by each specifier, ``string.Template`` reads its mapping,
``copy.deepcopy`` runs ``__deepcopy__``, a ``dict`` subclass falls back to ``__missing__``, calling ``G[int]()`` runs
``__setattr__``, and a dataclass reads each field default through its ``__get__``. A builtin value, or a class that
defines no such method, runs nothing.

Calling ``functools.partial(f)`` where it is made calls ``f``, and advancing a generator another module made runs its
function.

Some paths Python takes are not followed, so what runs through them goes unreported:

- evaluating annotations or a ``type`` alias's value on demand, as ``__annotations__``, ``typing.get_type_hints``,
  ``annotationlib.get_annotations``, ``inspect.signature``, ``@dataclass`` or ``__value__`` do;
- a project subclass of ``str``, ``int`` or another annotated builtin type passed where the annotation names the
  builtin, whose overrides the trusted annotation hides;
- a codec search function ``codecs.register`` installed, which ``str.encode`` runs;
- a module variable rebound through ``module.__dict__`` or ``sys.modules[name]``, so the value it was first bound to is
  trusted.

A module-level ``for`` target, ``with ... as``, ``match`` capture or ``:=`` binds its name again, as a store through
``vars(module)`` from another module does, so the name holds anything.

Code of the standard library and installed packages is judged at its origin: never reported at load time, and harmless
inside a function only when simplint's list of harmless standard-library callables holds it.

What a listed callable runs on its arguments is judged where it is called: a builtin, as ``len``, runs the dunder
methods it is known to, while a function written in Python, as ``os.path.abspath`` or ``textwrap.dedent``, may call
any method. Such a function is harmless only on builtin values and on instances whose every method is harmless, and is
reported on a project object even when the methods it calls change nothing.

The same holds for a builtin value's
method, as ``"a".find(".", start)``, and for what a listed callable made, as an ``ExitStack``'s ``callback``.

A module variable or class attribute bound only to a literal, as ``VERSION = "1.2"``, or once to what a listed callable
made, as ``re.compile("a")``, holds that value only while nothing else sets it. A ``global`` statement, a write through
``globals()``, ``setattr``, ``cls.NAME = ...`` in a classmethod, or a store from any module, as
``other.VERSION = ...``, makes it hold anything. So does a metaclass of the run that defines the attribute or
``__getattribute__``.

A compiled module is read through its stub: building an instance of one of its classes is trusted, calling one of its
functions is reported. A name the stub does not define counts as a class when written in CapWords. A project submodule
with neither source nor stub, as an extension built in place, is reported as unread code; a stub beside it lets
simplint trust its classes.

Fix rounds
==========

A fix can change what the index records. Folding ``user.uuid = 7`` into ``MagicMock(uuid=7)`` leaves no assignment to
a ``uuid`` attribute, which lets the dataclass with that field freeze.

With ``--fix`` or ``--diff``, simplint handles these dependencies in rounds.

#. Lint and fix every file.
#. If a round rewrote a file, collect its facts again. Recheck files whose index entries changed and rewritten files
   with findings tied to old source ranges, such as an import cycle.
#. Stop when a round rewrites nothing, or after the eighth round, whose reports then stand.

.. mermaid::

    flowchart TD
        first["Lint and fix every file"] --> rewrote{"Any file rewritten?"}
        rewrote -->|no| done["Done"]
        rewrote -->|yes| facts["Collect the facts of<br/>rewritten files again"]
        facts --> relint["Lint and fix files whose<br/>index answers changed"]
        relint --> limit{"Eighth round?"}
        limit -->|no| rewrote
        limit -->|yes| stop["Stop: last reports stand"]
        classDef blue fill:#9cc0e3,stroke:#1f4f7d,color:#062d59
        classDef yellow fill:#f2d27a,stroke:#6b5410,color:#062d59
        classDef green fill:#93cfa9,stroke:#1d5e3a,color:#0b2e1a
        class first,facts,relint blue
        class rewrote,limit yellow
        class done,stop green

The eight-round limit stops fixes that keep undoing each other's facts.

.. _fix-safety:

Fix safety
==========

Fixes come in two strengths, as in `Ruff <https://docs.astral.sh/ruff/linter/#fix-safety>`__. Each rule page says which
kind its fix is.

.. list-table::
    :header-rows: 1
    :widths: 20 80

    * - Kind
      - Behavior
    * - ✓ **safe**
      - Keeps behavior. ``--fix`` applies it.
    * - ✗ **unsafe**
      - May change behavior. By default, applying it requires ``--fix --unsafe-fixes``.

These settings control simplint's own fixes. :doc:`/how-to/select-rules` describes how to change a rule's fix
classification. When cleaning up a new Ruff finding introduced by an edit, simplint can also apply an unsafe Ruff fix.

Depending on the rule, any of the following can prevent a fix.

- the statement shares its line with another
- a string spans several lines
- the new name would collide with an existing one

After each round of fixes, simplint parses the result for the file's target Python version. A fix that adds syntax that
version does not accept is reverted and reported as a bug in the fix, the same as a fix that breaks the syntax.
