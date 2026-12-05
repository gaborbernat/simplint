A class with a generic base, such as `class IniLoader(Loader[str])`, now inherits from that base in the project's class
graph instead of losing it. [`missing-override`](../src/rules/classes/missing_override.md) (SMP710) now reports methods
that override such a base, and [`long-tuple-return`](../src/rules/logic/long_tuple_return.md) (SMP528) leaves them
alone, since the base sets the return shape. The same graph decides which classes are exceptions
([`error-message-matching`](../src/rules/logic/error_message_matching.md) SMP507,
[`indistinct-error-class`](../src/rules/classes/indistinct_error_class.md) SMP704,
[`exception-init-args`](../src/rules/classes/exception_init_args.md) SMP705), enums
([`test-only-parameter`](../src/rules/api/test_only_parameter.md) SMP410) and Hatch hooks
([`unused-definition`](../src/rules/api/unused_definition.md) SMP409), and which methods a public subclass exposes from
a private base ([`undocumented-public-api`](../src/rules/docstrings/undocumented_public_api.md) SMP903 and the other
public API rules).
