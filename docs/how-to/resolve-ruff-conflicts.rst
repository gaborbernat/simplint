.. _resolve-ruff-conflicts:

Resolve conflicts with Ruff
###########################

Some settings make simplint and `Ruff <https://docs.astral.sh/ruff/>`__ ask for opposite changes. For example,
one rule may remove an import that the other requires.

simplint checks every file's settings before it lints any, and **exits with status 2** when it finds such a pair. The
error names:

- both rules, and whether their fixes undo each other or one only reports what the other removes
- why they clash
- how to resolve it, the recommended way first
- the configuration files their settings come from
- the first file they meet in

.. code-block:: text

    simplint failed
      Cause: simplint and Ruff rules work against each other, so fixing never leaves the code clean:
      - SMP301 (future-annotations) and Ruff's I002 (missing-required-import) undo each other's fixes.
        Why: SMP301 removes `from __future__ import annotations` on Python 3.14+; I002 adds it back because `lint.isort.required-imports` lists it.
        Fix: drop the import from `required-imports`, or ignore SMP301 in `[tool.simplint]`.
        simplint settings: /project/pyproject.toml; Ruff settings: /project/pyproject.toml; first file: src/app.py

The pairs are:

.. list-table::
    :header-rows: 1
    :widths: 20 25 55

    * - simplint
      - Ruff
      - Conflict and resolution
    * - :doc:`function-docstring </rules/SMP901>`
      - `undocumented-public-class <https://docs.astral.sh/ruff/rules/undocumented-public-class/>`__,
        `undocumented-public-method <https://docs.astral.sh/ruff/rules/undocumented-public-method/>`__,
        `undocumented-public-function <https://docs.astral.sh/ruff/rules/undocumented-public-function/>`__,
        `undocumented-magic-method <https://docs.astral.sh/ruff/rules/undocumented-magic-method/>`__,
        `undocumented-public-nested-class <https://docs.astral.sh/ruff/rules/undocumented-public-nested-class/>`__,
        `undocumented-public-init <https://docs.astral.sh/ruff/rules/undocumented-public-init/>`__
      - :doc:`function-docstring </rules/SMP901>` removes the docstrings these ask for. Ignore them, and let
        :doc:`undocumented-public-api </rules/SMP903>` ask for documentation on the public API.
    * - :doc:`test-module-docstring </rules/SMP902>`
      - `undocumented-public-module <https://docs.astral.sh/ruff/rules/undocumented-public-module/>`__,
        `undocumented-public-package <https://docs.astral.sh/ruff/rules/undocumented-public-package/>`__
      - :doc:`test-module-docstring </rules/SMP902>` removes the module docstrings of tests these ask for. Turn them off
        for test files in Ruff's ``per-file-ignores``.
    * - :doc:`future-annotations </rules/SMP301>`
      - `missing-required-import <https://docs.astral.sh/ruff/rules/missing-required-import/>`__
      - :doc:`future-annotations </rules/SMP301>` removes ``from __future__ import annotations`` on Python 3.14 and
        newer, which `missing-required-import <https://docs.astral.sh/ruff/rules/missing-required-import/>`__ adds back
        when ``lint.isort.required-imports`` lists it. Drop it from the list once the project targets Python 3.14.
    * - :doc:`up-utf8-encoding-default </rules/SMP521>`
      - `unspecified-encoding <https://docs.astral.sh/ruff/rules/unspecified-encoding/>`__
      - :doc:`up-utf8-encoding-default </rules/SMP521>` removes ``encoding="utf-8"`` on Python 3.15 and newer, which
        `unspecified-encoding <https://docs.astral.sh/ruff/rules/unspecified-encoding/>`__ adds back. Ignore one of the
        two.
    * - :doc:`absolute-sibling-import </rules/SMP302>`
      - `relative-imports <https://docs.astral.sh/ruff/rules/relative-imports/>`__
      - :doc:`absolute-sibling-import </rules/SMP302>` makes imports from the file's own package relative, which
        `relative-imports <https://docs.astral.sh/ruff/rules/relative-imports/>`__ turns back when
        ``lint.flake8-tidy-imports.ban-relative-imports`` is ``"all"``. Set it to ``"parents"``.
    * - :doc:`rst-returns </rules/SMP923>`, :doc:`rst-missing-raises </rules/SMP924>`
      - `missing-docstring-returns-section <https://docs.astral.sh/ruff/rules/missing-docstring-returns-section/>`__,
        `missing-docstring-yields-section <https://docs.astral.sh/ruff/rules/missing-docstring-yields-section/>`__,
        `undocumented-raised-exception <https://docs.astral.sh/ruff/rules/undocumented-raised-exception/>`__
      - With ``docstring-style = "rst"``, :doc:`rst-returns </rules/SMP923>` asks for the ``:returns:`` and ``:yields:``
        fields that `missing-docstring-returns-section <https://docs.astral.sh/ruff/rules/missing-docstring-returns-section/>`__ and
        `missing-docstring-yields-section <https://docs.astral.sh/ruff/rules/missing-docstring-yields-section/>`__ read as missing
        sections, and :doc:`rst-missing-raises </rules/SMP924>` for the ``:raises:`` fields
        `undocumented-raised-exception <https://docs.astral.sh/ruff/rules/undocumented-raised-exception/>`__ reads the same
        way, since those know Google and numpydoc sections only. Ignore the Ruff rules.

Things to know when resolving a conflict:

- Per-file ignores on either side count, so a Ruff rule turned off for tests does not conflict there.
- In preview, the message shows the rule name first unless Ruff's ``output-prefer-rule-codes`` setting requests codes.
- Change the setting that causes the conflict or disable one of the rules for the affected files.
- ``--show-settings`` and ``--show-files`` do not check for conflicts, so they help find where a rule comes from.

.. note::

    Other combinations clash only on some code, such as :doc:`single-user-constant </rules/SMP202>` inlining a value
    into a comparison Ruff's `magic-value-comparison <https://docs.astral.sh/ruff/rules/magic-value-comparison/>`__
    reports. simplint then offers no fix for that report and keeps it, and the run goes on.

    Ruff's unused-import (F401) clashes with :doc:`missing-from-all </rules/SMP401>` on an import that its own file
    never reads but another module imports. Ruff's safe fix deletes that import, while
    :doc:`missing-from-all </rules/SMP401>` reports it and lists the name in ``__all__``. The run does not stop for it,
    and the rule page names how to keep Ruff's fix from breaking the importer.

    Ruff's ``lint.flake8-tidy-imports.require-lazy`` can name a module that changes shared state while it loads.
    `lazy-import-mismatch <https://docs.astral.sh/ruff/rules/lazy-import-mismatch/>`__ (TID254) then asks for a lazy
    import of it, and :doc:`side-effect-lazy-import </rules/SMP318>` reports that lazy import. If the effects may wait
    for the first use, add the entry the report ends with to simplint's ``imports.filter-lazy-effects``. Otherwise
    drop it from ``require-lazy`` so it stays eager.
