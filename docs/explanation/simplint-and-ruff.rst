simplint and Ruff
#################

simplint adds checks for Python code that Ruff leaves to reviewers. It generally defers to Ruff when their rules
overlap. See :doc:`/explanation/design-principles` for exceptions, including cases where only simplint can offer a fix.

Shared settings
===============

simplint uses `Ruff <https://docs.astral.sh/ruff/>`__'s configuration resolver for file exclusions and settings such
as the Python target version. It also reads its own ``[tool.simplint]`` table. See :doc:`/configuration/project` for
version inference and :doc:`/how-to/suppress-a-report` for the suppression comments the tools recognize.

Where they meet
===============

Run ``ruff check --fix``, then ``simplint check --fix``, then ``ruff format``. When a simplint fix introduces a
finding from an enabled Ruff rule, simplint tries Ruff's fix. If that leaves new findings, simplint can withdraw its
own fix and still report the original problem.

Some rule pairs require a configuration change before simplint will run. See :doc:`/how-to/resolve-ruff-conflicts`.

Where simplint leaves a case to a Ruff rule, it asks only whether the Ruff configuration selects that rule. A
``per-file-ignores`` entry or a ``noqa`` comment that silences the Ruff rule in one file does not bring the case back
to simplint, so in that file neither tool reports it.

To set up both tools on one project, see :doc:`/how-to/pair-with-ruff`.

Lazy imports
============

Ruff's `lazy-import-mismatch <https://docs.astral.sh/ruff/rules/lazy-import-mismatch/>`__ (TID254) enforces the
project's ``require-lazy`` and ``ban-lazy`` lists, and
`lazy-import-immediately-resolved <https://docs.astral.sh/ruff/rules/lazy-import-immediately-resolved/>`__ (TID255)
reports a lazy import that its module uses while it loads. Neither infers what the imported module does while it
loads. :doc:`side-effect-lazy-import </rules/SMP318>` and :doc:`uncertain-lazy-import </rules/SMP319>` report a lazy
import of a module that changes shared state, or runs code not proven harmless, while it loads. Both leave a module
``ban-lazy`` names to TID254 when Ruff selects it.

:doc:`missing-lazy-module </rules/SMP314>` and :doc:`up-type-checking-lazy-import </rules/SMP306>` never make an
import lazy that ``ban-lazy`` names or that :doc:`side-effect-lazy-import </rules/SMP318>` or
:doc:`order-dependent-lazy-import </rules/SMP320>` would report, whether or not those rules run. A module
``require-lazy`` names that :doc:`side-effect-lazy-import </rules/SMP318>` reports is a conflict; see
:doc:`/how-to/resolve-ruff-conflicts`.
