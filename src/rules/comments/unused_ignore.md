Reports selectors in `# simplint: ignore[...]` comments that no longer suppress a report under the active rule settings.
Enable it with `--extend-select SMP009` when checking for obsolete ignores.

## Why is this bad?

An obsolete ignore can hide a future report from the same rule on that line. Other checkers offer similar checks,
including Ruff's [unused-suppression-comment](https://docs.astral.sh/ruff/rules/unused-suppression-comment/), mypy's
[`--warn-unused-ignores`](https://mypy.readthedocs.io/en/stable/command_line.html#cmdoption-mypy-warn-unused-ignores)
and pyright's
[`reportUnnecessaryTypeIgnoreComment`](https://microsoft.github.io/pyright/#/configuration?id=reportUnnecessaryTypeIgnoreComment).

## Example

```python report
value = 1  # simplint: ignore[single-letter-name]
```

Use instead:

```python ok
value = 1
```

## What it does

simplint rechecks the file with candidate selectors removed. If a new report appears, it tries smaller groups. It offers
one safe fix for the removals that expose no new report.

### Active on

- **Unused selectors**. A selector can be removed when the same reports remain visible.

  ```python report
  total = sum(values)  # simplint: ignore[single-letter-name]
  ```

  ```python fixed
  total = sum(values)
  ```

- **Several selectors**. The fix can remove an unused selector while keeping another in the same comment.

  ```python report select=SMP101
  x = sum(values)  # simplint: ignore[single-letter-name, meaningless-name]
  ```

  ```python fixed
  x = sum(values)  # simplint: ignore[single-letter-name]
  ```

- **A comment after the directive**: when its last selector is unused, the directive goes with the prose comment that
  gives its reason, while another tool's directive later on the line, such as `# noqa: E501`, stays.

  ```python report
  value = 1  # simplint: ignore[single-letter-name]  # wire order  # noqa: E501
  ```

  ```python fixed
  value = 1  # noqa: E501
  ```

- **Selectors for rules outside a narrow `--select`**: the rule checks the rules currently selected for the file, so
  selectors for rules outside that selection can appear unused. Use the project's normal settings when cleaning up
  ignores.

  ```python report select=SMP009
  for i in range(3):  # simplint: ignore[single-letter-name]
      print(i)
  ```

### Exceptions

- **Selectors that still suppress a report**. A removal must leave every previously hidden report suppressed, including
  reports from other rules.

  ```python ok select=SMP101
  def scale(values: list[float]) -> list[float]:
      x = 2  # simplint: ignore[single-letter-name]
      return [value * x for value in values]
  ```
