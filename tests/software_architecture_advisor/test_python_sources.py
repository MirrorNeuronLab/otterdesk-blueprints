"""Python source locators keep whole static scope and never execute captured code."""

import pytest

from mn_sdk.blueprint.memory import validate_sections


@pytest.fixture
def adapter():
    from domain.python_sources import PythonCodeAdapter
    return PythonCodeAdapter()


def test_decorators_nested_definitions_unicode_and_imports_are_source_bound(adapter):
    text = """from pkg.retry import policy as p
# café
@p
def outer():
    def inner():
        return "évidence"
    return inner()
"""
    sections = adapter.sections(text, "code.py")
    span = adapter.locate("Find outer in code.py", sections)[0]
    assert (span.start_line, span.end_line) == (3, 7)
    assert adapter.locate("Find outer.inner", sections)[0].start_line == 5
    assert (
        adapter.locate("Which import provides policy?", sections)[0].name
        == "pkg.retry.policy"
    )
    assert not adapter.locate("Find missing_function", sections)


def test_syntax_failure_is_not_hidden_and_non_python_has_no_invented_ast(adapter):
    with pytest.raises(SyntaxError):
        adapter.sections("def invalid(:", "bad.py")
    assert adapter.sections("function example() {}", "example.js") == []


def test_module_import_questions_keep_conditional_and_function_local_statements(adapter):
    text = "from .records import top\ndef check():\n    if True:\n        from .records import validate_export\n"
    spans = adapter.locate(
        "Which import links this source to records?",
        adapter.sections(text, "example.py"),
    )
    assert [(s.start_line, s.end_line) for s in spans] == [(1, 1), (4, 4)]


@pytest.mark.parametrize(
    "prompt",
    [
        "Find the important implementation of check",
        "Find the definition of check and its imports",
    ],
)
def test_definition_intent_retains_whole_definition_when_imports_are_mentioned(adapter, prompt):
    text = "def check():\n    from records import validate\n    return validate()\n"
    spans = adapter.locate(prompt, adapter.sections(text, "example.py"))
    assert [(s.name, s.start_line, s.end_line) for s in spans] == [("check", 1, 3)]


def test_key_question_finds_whole_enclosing_definition_without_executing_source(adapter):
    text = """raise RuntimeError("Never execute this source")
def check(config):
    if config["max_distinct_hypotheses"] < 1:
        raise ValueError("not enough")
    return config.get("retry-count", 2)
"""
    sections = adapter.sections(text, "config.py")
    found = adapter.locate(
        "Which parameter read uses max_distinct_hypotheses in config.py?", sections
    )
    assert len(found) == 1 and (found[0].start_line, found[0].end_line) == (2, 5)
    assert found[0].literal_keys == ("max_distinct_hypotheses", "retry-count")
    assert (
        adapter.locate("Where is the configuration key `retry-count` read?", sections)
        == found
    )
    assert not adapter.locate("Find the configuration key missing_key", sections)


def test_nearest_definition_owns_reads_and_dynamic_keys_writes_literals_are_not_reads(adapter):
    text = """def outer(config, key):
    config["write_only"] = True
    label = "not_a_read"
    def inner():
        return config.get("inner_key")
    return config[key]
"""
    sections = adapter.sections(text, "code.py")
    assert [(s.name, s.literal_keys) for s in sections] == [
        ("outer", ()),
        ("outer.inner", ("inner_key",)),
    ]
    assert [
        s.name for s in adapter.locate("Find uses of parameter inner_key", sections)
    ] == ["outer.inner"]
    for key in ("write_only", "not_a_read", "dynamic_key"):
        assert not adapter.locate("Find uses of parameter " + key, sections)
    assert [s.name for s in adapter.locate("Find function outer", sections)] == [
        "outer"
    ]


def test_module_key_reads_preserve_whole_conditional_statement_and_nested_definition(adapter):
    text = """if settings.get("enable_feature"):
    active = config["endpoint"]
    def feature(config):
        return config["feature_mode"]
"""
    sections = adapter.sections(text, "guarded.py")
    outer = adapter.locate("Find uses of configuration endpoint", sections)
    assert len(outer) == 1 and (outer[0].start_line, outer[0].end_line) == (1, 4)
    assert outer[0].qualification == "static_key_use"
    assert outer[0].literal_keys == ("enable_feature", "endpoint")
    child = adapter.locate("Find reads of key feature_mode", sections)
    assert len(child) == 1 and child[0].name == "feature"


def test_async_get_aliases_and_import_intent_remain_distinct(adapter):
    text = """from config import retry
async def load(config):
    return config.get("retry", 3)
"""
    sections = adapter.sections(text, "code.py")
    assert [
        s.name for s in adapter.locate("Which import provides retry?", sections)
    ] == ["config.retry"]
    assert [
        s.name for s in adapter.locate("Where is parameter retry used?", sections)
    ] == ["load"]


def test_same_definition_and_lines_in_different_files_do_not_share_key_metadata(adapter):
    first = adapter.sections('def check(c):\n    return c["first_key"]\n', "first.py")
    second = adapter.sections(
        'def check(c):\n    return c["second_key"]\n', "second.py"
    )
    assert not adapter.locate("Find parameter first_key", second)
    assert adapter.locate("Find parameter first_key", first) == first


def test_match_branch_definitions_keep_their_literal_read_owner(adapter):
    text = """match mode:
    case "feature":
        def feature(c):
            return c["branch_key"]
"""
    sections = adapter.sections(text, "code.py")
    assert [
        s.name for s in adapter.locate("Find reads of key branch_key", sections)
    ] == ["feature"]


def test_explicit_short_method_name_read_does_not_become_parameter_intent(adapter):
    text = "class Store:\n    def read(self):\n        return self.value\n"
    sections = adapter.sections(text, "store.py")
    found = adapter.locate(
        "Show source context for store.py symbol read; preserve its complete definition entry.",
        sections,
    )
    assert [s.name for s in found] == ["Store.read"]


def selected(adapter, text, query):
    from domain.python_sources import dependency_closure
    sections = adapter.sections(text, "original.py")
    validate_sections(text, sections)
    return dependency_closure(sections, adapter.locate(query, sections))


def test_local_constants_helpers_import_aliases_and_cycles_are_retained_once(adapter):
    text = """from outside import check as external
LIMIT = 4
def helper(n):
    return verify(n) if n > LIMIT else external(n)
def verify(n):
    return helper(n)
def unused():
    return "irrelevant"
"""
    spans = selected(adapter, text, "Find the implementation of verify")
    assert [s.name for s in spans] == [
        "verify",
        "helper",
        "@binding:2",
        "outside.check",
    ]
    assert len({s for s in spans}) == len(spans)
    assert not any(s.name == "unused" for s in spans)
    assert next(s for s in spans if s.name == "helper").end_line == 4


def test_lexical_shadowing_does_not_borrow_module_values(adapter):
    text = """LIMIT = 999
def helper():
    raise RuntimeError("unrelated")
def verify(LIMIT, helper):
    return helper(LIMIT)
"""
    assert [s.name for s in selected(adapter, text, "Find function verify")] == ["verify"]


def test_guarded_rebindings_keep_all_alternatives_and_the_complete_guard(adapter):
    text = """LIMIT = 2
if enabled:
    LIMIT = 5
    def helper():
        return LIMIT
else:
    def helper():
        return LIMIT + 1
def verify():
    return helper()
"""
    spans = selected(adapter, text, "Find implementation of verify")
    assert {"verify", "@binding:2", "@binding:1", "helper"} == {s.name for s in spans}
    assert len([s for s in spans if s.name == "helper"]) == 2
    guard = next(s for s in spans if s.name == "@binding:2")
    assert (guard.start_line, guard.end_line) == (2, 8)


def test_method_and_nested_function_preserve_their_enclosing_lexical_scope(adapter):
    text = """DEFAULT = 7
class Checker:
    def helper(self):
        return DEFAULT
    def verify(self):
        return self.helper()
def outer(limit):
    def inner():
        return limit
    return inner()
"""
    methods = selected(adapter, text, "Find definition of Checker.verify")
    assert {s.name for s in methods} == {"Checker.verify", "Checker", "@binding:1"}
    assert next(s for s in methods if s.name == "Checker").end_line == 6
    assert {s.name for s in selected(adapter, text, "Find function outer.inner")} == {
        "outer.inner",
        "outer",
    }


def test_defaults_annotations_and_decorators_keep_static_bindings_without_execution(adapter):
    text = """raise RuntimeError("Source must never execute")
from outside import wrap
DEFAULT = 3
class Result:
    pass
@wrap
def verify(n: Result = DEFAULT) -> Result:
    return n
"""
    assert {s.name for s in selected(adapter, text, "Find implementation of verify")} == {
        "verify",
        "outside.wrap",
        "Result",
        "@binding:3",
    }


def test_dependency_metadata_cannot_cross_originals(adapter):
    from domain.python_sources import dependency_closure
    a = adapter.sections("LIMIT = 2\ndef check():\n    return LIMIT\n", "a.py")
    b = adapter.sections("def check():\n    return 3\n", "b.py")
    assert a[-1].name == "@binding:1"
    assert not b[0].dependencies
    with pytest.raises(ValueError, match="invent source locations"):
        dependency_closure(b, [a[0]])


def test_binding_comprehension_keeps_global_helper_without_borrowing_local_target(adapter):
    text = """item = "unrelated"
def helper(value):
    return value * 2
VALUES = [helper(item) for item in range(3)]
def check():
    return VALUES
"""
    assert {s.name for s in selected(adapter, text, "Find implementation of check")} == {
        "check",
        "@binding:4",
        "helper",
    }


@pytest.mark.parametrize("text", ["", "one", "é\r\n\n中🙂\n", "a\u2028b\nlast"])
def test_line_offsets_match_the_sdk_source_compiler(text):
    from domain.graph_source_support import line_offsets
    from mn_sdk.membrane.intelligent_system import source_context
    assert tuple(line_offsets(text)) == source_context.line_offsets(text)


def test_query_pooling_matches_the_sdk_source_unit_pooling():
    from domain.source_embeddings import pool
    from mn_sdk.membrane.intelligent_system import source_units
    pieces = [(3, [1.0, -2.0]), (5, [0.5, 4.0])]
    expected = source_units.pool(
        [{"source_id": "q", "revision": "q", "start_byte": start, "end_byte": end, "values": values}
         for start, end, values in ((0, 3, pieces[0][1]), (3, 8, pieces[1][1]))],
        source_id="q", revision="q", start=0, end=8)
    assert pool(pieces) == pytest.approx(expected)


@pytest.mark.parametrize("pieces", [[], [(1, [0.0])], [(1, [1.0]), (1, [1.0, 2.0])],
                                    [(1, [1.0]), (1, [-1.0])], [(1, [float("nan")])]])
def test_query_pooling_rejects_unusable_vectors(pieces):
    from domain.source_embeddings import pool
    with pytest.raises(ValueError):
        pool(pieces)
