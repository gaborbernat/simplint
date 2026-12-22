Rule settings
#############

.. _max-paragraph-words:

Paragraph length
================

:doc:`long-paragraph </rules/SMP002>` reports a comment paragraph, and :doc:`long-docstring-paragraph </rules/SMP904>` a
docstring paragraph, longer than ``max-paragraph-words`` words:

.. code-block:: toml

    [tool.simplint]
    max-paragraph-words = 100  # the default is 100

``--config "max-paragraph-words = 80"`` replaces the value, and ``--show-settings`` prints it as
``linter.max_paragraph_words``.

.. _naming:

Naming
======

Some frameworks read a module variable by its exact name, so renaming it, to the ``UPPER_CASE`` form that
:doc:`module-variable-case </rules/SMP102>` asks for or to the underscore prefix that :doc:`module-variable-prefix
</rules/SMP404>` asks for, breaks the program. Both rules already leave alone the names `Sphinx
<https://www.sphinx-doc.org/>`__, `Alembic <https://alembic.sqlalchemy.org/>`__, `gunicorn <https://gunicorn.org/>`__
and WSGI or ASGI servers read. List any other in ``naming.keep-names``:

.. code-block:: toml

    [tool.simplint.naming]
    keep-names = ["urlpatterns"]  # the default is []

``--config "naming.keep-names = ['urlpatterns']"`` replaces the list, and ``--show-settings`` prints it as
``linter.naming.keep_names``.

``naming.meaningless-names`` holds the words that :doc:`meaningless-name </rules/SMP103>` reports, such as ``foo`` and
``baz``. ``naming.catch-all-modules`` holds the module and package names that :doc:`catch-all-module </rules/SMP104>`
reports, such as ``utils`` and ``helpers``. Both lists replace their defaults when set, and ``--show-settings`` prints
them as ``linter.naming.meaningless_names`` and ``linter.naming.catch_all_modules``.

.. code-block:: toml

    [tool.simplint.naming]
    meaningless-names = ["foo", "baz", "tmp"]  # the default holds 4 words
    catch-all-modules = ["utils", "helpers"]  # the default holds 7 names

.. _module-attributes:

Module attributes
=================

:doc:`module-attribute-import </rules/SMP304>` asks for a name imported from its module rather than reached through the
module, as ``findings.DbWriter`` after ``from . import findings``. A module that tests patch attribute by attribute must
stay reached through the module, so list it, by its absolute dotted name, in ``imports.module-attributes``:

.. code-block:: toml

    [tool.simplint.imports]
    module-attributes = ["pkg.findings"]  # the default is []

``--config "imports.module-attributes = ['pkg.findings']"`` replaces the list, and ``--show-settings`` prints it as
``linter.imports.module_attributes``.

The rule checks the modules of the run by default. ``imports.module-attribute-scope`` widens it: ``"stdlib"`` adds the
standard library, ``"third-party"`` every other module, and an absolute module name adds that module and its
submodules, so a project can adopt the rule one dependency at a time.

A module imported under the alias Ruff's ``flake8-import-conventions`` asks for, as ``numpy`` under ``np``, stays read
through its alias, and so does a module its ``banned-from`` lists. A module outside the run is reported without a fix,
since the run does not show which names it defines.

.. code-block:: toml

    [tool.simplint.imports]
    module-attribute-scope = ["project", "stdlib", "requests"]  # the default is ["project"]

``--show-settings`` prints it as ``linter.imports.module_attribute_scope``.

.. _require-lazy-modules:

Lazy modules
============

:doc:`missing-lazy-module </rules/SMP314>` asks for an import nothing reads while the module loads to be listed in
``__lazy_modules__``, so Python 3.15 loads it on first use. It checks only the modules that already assign
``__lazy_modules__``, so a project adopts lazy imports one module at a time. ``imports.require-lazy-modules`` makes it
check every module, and its fix then adds the list where a module has none:

.. code-block:: toml

    [tool.simplint.imports]
    require-lazy-modules = true  # the default is false

``--show-settings`` prints it as ``linter.imports.require_lazy_modules``.

.. _filter-lazy-effects:

.. _python:

Lazy side effects
=================

:doc:`side-effect-lazy-import </rules/SMP318>` reports a lazy import of a module that changes shared state while it
loads. The opt-in :doc:`uncertain-lazy-import </rules/SMP319>` reports one of a module that runs code of other project
modules while it loads. :doc:`order-dependent-lazy-import </rules/SMP320>` reports a module's own lazy import when the
module's code depends on when it loads. :doc:`missing-lazy-module </rules/SMP314>` and
:doc:`up-type-checking-lazy-import </rules/SMP306>` leave eager an import that ``side-effect-lazy-import`` or
``order-dependent-lazy-import`` would report, so the one list below decides what they may make lazy too.

``imports.filter-lazy-effects`` is an ordered list of entries, ``action:subject:kind:module``. Trailing fields may be
left out, and an empty field matches anything:

.. list-table::
    :header-rows: 1
    :widths: 15 85

    * - Field
      - Matches
    * - action
      - ``error`` reports what the entry matches, ``ignore`` drops it
    * - subject
      - a glob on the dotted name the report shows: the place an effect changes, as ``os.environ``, or the code that
        runs, as ``atexit.register``
    * - kind
      - a rule (``SMP318`` or ``side-effect-lazy-import`` and its siblings), a tier, a family, or a detector, as
        :ref:`Detectors <lazy-effect-detectors>` lists them
    * - module
      - a glob on the lazily imported module, or for SMP320 on the module
        :ref:`its detector <lazy-effect-detectors>` blames

Field order follows Python's ``-W`` option and ``filterwarnings``; matching uses globs, not regular expressions.

Each report is decided by the last entry that matches it. The built-in entries come first: every SMP318 and SMP320
detector reports, and SMP319 reports the ``unsafe`` tier but not the ``unproven`` or ``unknown`` tiers. A glob matches
the whole name, case-sensitively, ``*`` crosses dots, and a backslash is literal on every platform. A subject glob
never matches a detector without a subject.

An unknown action or kind, more than four fields, an invalid glob, a brace or leading or trailing whitespace in a glob,
or a subject glob on a kind whose detectors have no subject **fails the configuration**. Each report ends with the
entry that accepts it, as ``ignore::SMP318:app.plugins.audio``, ready to paste.

.. code-block:: toml

    [tool.simplint.imports]
    filter-lazy-effects = [  # the default is []
        "error::unproven",  # report the unproven tier too
        "ignore::logger-change",  # configuring loggers on first use is fine
        "ignore:atexit.register:process-call",  # so is registering exit handlers
        "ignore:::app.plugins.*",  # the plugins register themselves on purpose
        "ignore::SMP320:tests.*",  # test modules may depend on load order
    ]

``--show-settings`` prints it as ``linter.imports.filter_lazy_effects``, the entries as written.

``imports.python`` names the environment whose installed packages SMP306, SMP314 and SMP318 read, and whose
distribution metadata tells SMP312 and SMP313 the modules a requirement installs: its directory, or the interpreter
inside it. simplint finds the environment as ty does, reading ``pyvenv.cfg`` and the directory layout without starting
an interpreter. The first source that names an environment wins:

.. csv-table::
    :header-rows: 1
    :delim: |
    :quote: ~
    :widths: 5 60 35

    # | Source | If it names no readable environment
    1 | ``--python``, relative to the working directory | the run fails
    2 | ``imports.python``, relative to the project root; ``false`` reads none and ends the search | the run fails
    3 | ~`ty <https://docs.astral.sh/ty/>`__'s ``environment.python``, relative to the file that sets it: a ``ty.toml``
    in the project directory, else ``[tool.ty.environment]`` in ``pyproject.toml``~| the run fails
    4 | ``VIRTUAL_ENV`` | a warning, then no installed packages
    5 | ``CONDA_PREFIX`` of an active Conda or Pixi environment other than the base one | ~a warning, then no installed
    packages~
    6 | ``.venv`` in the project directory, else in the directory of the settings file | skipped
    7 | ``CONDA_PREFIX`` of the base Conda environment | a warning, then no installed packages
    8 | ``python3``, else ``python``, on ``PATH``, when its environment holds a ``site-packages`` directory | skipped

A ``ty.toml`` hides ``[tool.ty]`` of ``pyproject.toml`` as it does for ty, even when it sets no
``environment.python``. simplint reads no other ty setting, and neither ty's user configuration nor
``TY_CONFIG_FILE``. ``--isolated`` reads no configuration and looks nowhere, so only ``--python`` names an environment
then.

.. code-block:: toml

    [tool.simplint.imports]
    python = ".venv-3.15"  # the default looks for one

Finding no environment is not an error: the rules then check only the project's own modules. The search runs for the
three lazy-import rules only when one of them is selected and a linted file may defer an import, as :ref:`the gate
<lazy-import-gate>` decides. SMP312 and SMP313 look whenever the project lists a requirement, and never fail or warn: a
source that names no readable environment leaves them matching requirements by name.

``--show-settings`` prints the setting as ``linter.imports.python``, with the flag or file and key it came from, or
``discover`` when none sets it, and the environment found, with where it came from, as
``linter.imports.python_environment``. That origin text is ty's own, so a path from a setting shows as
``environment.python``.

.. _logic:

Logic
=====

:doc:`single-caller-helper </rules/SMP505>` considers inlining a private helper only when it has **fewer than**
``max-helper-statements`` statements and the caller and helper together have **at most** ``max-caller-statements``.
The defaults allow a one- or two-statement helper and a combined count of 20. These counts exclude a leading docstring
and count a nested block as one statement in its enclosing body.

:doc:`duplicate-code </rules/SMP530>` reports at least ``min-duplicate-statements`` consecutive statements repeated
across modules. :doc:`long-tuple-return </rules/SMP528>`, :doc:`cognitive-complexity </rules/SMP529>` and
:doc:`expression-complexity </rules/SMP561>` report a tuple length, function score or expression depth above its limit.

.. code-block:: toml

    [tool.simplint.logic]
    max-helper-statements = 3      # the default is 3
    max-caller-statements = 20     # the default is 20
    min-duplicate-statements = 6   # the default is 6
    max-tuple-elements = 2         # the default is 2
    max-cognitive-complexity = 20  # the default is 20
    max-expression-complexity = 8  # the default is 8

``--config "logic.max-caller-statements = 30"`` replaces a value, and ``--show-settings`` prints them as
``linter.logic.max_helper_statements``, ``linter.logic.max_caller_statements``,
``linter.logic.min_duplicate_statements``, ``linter.logic.max_tuple_elements``,
``linter.logic.max_cognitive_complexity`` and ``linter.logic.max_expression_complexity``.

.. _classes:

Classes
=======

:doc:`too-many-attributes </rules/SMP711>` reports a class whose instances hold more attributes than its limit, counting
the attributes its methods set on the instance and a dataclass's fields:

.. code-block:: toml

    [tool.simplint.classes]
    max-instance-attributes = 12  # the default is 12

``--show-settings`` prints it as ``linter.classes.max_instance_attributes``.

.. _docstring-markup:

Docstring markup
================

The :doc:`reStructuredText rules </groups/docstrings>` check the field lists of `reStructuredText docstrings
<https://www.sphinx-doc.org/en/master/usage/domains/python.html#info-field-lists>`__, as Sphinx renders them:

.. code-block:: toml

    [tool.simplint]
    docstring-style = "rst"  # unset by default, which turns the reStructuredText rules off

Every docstring has to be **accurate**:

- no field for a parameter or attribute that does not exist
- no ``:returns:`` on a function that returns nothing, no ``:yields:`` on one that is not a generator
- ``:ivar:`` and ``:cvar:`` for instance and class attributes
- no types, which belong in annotations
- every field needs a description that says more than the name
- a field list needs a blank line above it
- a constructor parameter is documented once, in the class docstring or in ``__init__``
- roles such as ``:class:`` need their target in backticks, and inline literals need closing
- the public API leaves out internal names with a leading underscore

A docstring of the public API also has to be **complete**:

- a ``:param:`` for each parameter
- ``:returns:`` or ``:yields:`` when the function hands back a value
- ``:raises:`` for each exception it explicitly raises and does not catch. :doc:`rst-unraised-exception </rules/SMP925>`
  also checks for documented exceptions it cannot trace through the function
- an ``:ivar:`` or ``:cvar:`` for each attribute of a class

Write descriptions for missing fields yourself. Some rules can correct existing fields, such as changing
``:returns:`` to ``:yields:`` on a generator.

.. note::

    `Ruff <https://docs.astral.sh/ruff/>`__'s `missing-docstring-returns-section
    <https://docs.astral.sh/ruff/rules/missing-docstring-returns-section/>`__, `missing-docstring-yields-section
    <https://docs.astral.sh/ruff/rules/missing-docstring-yields-section/>`__ and `undocumented-raised-exception
    <https://docs.astral.sh/ruff/rules/undocumented-raised-exception/>`__ read Google and numpydoc sections only, so they
    report the ``:returns:``, ``:yields:`` and ``:raises:`` fields as missing; see :ref:`resolve-ruff-conflicts`.
