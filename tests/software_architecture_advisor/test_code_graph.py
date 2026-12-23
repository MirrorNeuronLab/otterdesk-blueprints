"""The graph skill analyses the captured code; reviewers see cited rows of the result."""
import hashlib
import json

import pytest


def relations(*pairs):
    return {pair: [f'E{n}'] for n, pair in enumerate(pairs)}


def test_structure_finds_long_cycles_cut_points_and_central_modules(architecture_paths):
    from domain.code_graph import module_structure
    # app -> a -> b -> c -> a, and c is the only way to db.
    found = module_structure(['a', 'app', 'b', 'c', 'db', 'unused'],
        relations(('app', 'a'), ('a', 'b'), ('b', 'c'), ('c', 'a'), ('c', 'db')))
    assert found['cycles'] == [{'modules': ['a', 'b', 'c'], 'loop': [
        {'source': 'a', 'target': 'b'}, {'source': 'b', 'target': 'c'}, {'source': 'c', 'target': 'a'}]}]
    assert found['bridge_modules'] == ['a', 'c'] and found['separates_into'] == {'a': 2, 'c': 2}
    assert {r['id'] for r in found['central_modules'][:3]} == {'a', 'b', 'c'}
    empty = module_structure(['only'], {})
    assert empty == {'cycles': [], 'bridge_modules': [], 'separates_into': {}, 'central_modules': []}


def test_reviewer_sees_each_cycle_with_the_imports_that_prove_it(tmp_path, architecture_paths):
    from domain.catalog_store import CatalogStore
    from domain.code_graph import module_structure, structure_context
    pairs = [('a', 'b'), ('b', 'c'), ('c', 'a')]
    sources, modules = {}, ['a', 'b', 'c']
    for source, target in pairs:
        text = f'"""Module {source}."""\nimport {target}\n'
        sources[f'{source}.py'] = {'text': text, 'sha256': hashlib.sha256(text.encode()).hexdigest()}
    snapshot = {'snapshot_id': 's1', 'sources': sources}
    known = relations(*pairs)
    facts = {'snapshot': 's1', **module_structure(modules, known), 'fan_in': dict.fromkeys(modules, 1),
             'fan_out': dict.fromkeys(modules, 1),
             'dependencies': [{'source': s, 'target': t, 'evidence_ids': known[s, t], 'source_locations': [
                 {'path': f'{s}.py', 'sha256': sources[f'{s}.py']['sha256'], 'line_start': 2, 'line_end': 2}]}
                 for s, t in pairs]}
    store = CatalogStore(tmp_path)
    task = {'kind': 'aspect_analysis', 'aspect_id': 'AR-04-02'}
    assert structure_context(store, snapshot, task) == (None, [])
    store.path('analysis').mkdir()
    store.path('analysis/dependencies.json').write_text(json.dumps(facts))
    query, evidence = structure_context(store, snapshot, task)
    cycle = query['rows'][0]
    assert cycle['loop'] == ['a', 'b', 'c', 'a'] and cycle['modules_in_group'] == 3
    cited = {e['id']: e['excerpt'] for e in evidence}
    assert [cited[i] for i in cycle['source_evidence_ids']] == ['import b\n', 'import c\n', 'import a\n']
    assert {r['module'] for r in query['rows'][1:]} == {'a', 'b', 'c'}
    assert structure_context(store, snapshot, {'aspect_id': 'AR-22-04'}) == (None, [])
    sources['a.py']['sha256'] = 'changed'
    with pytest.raises(ValueError, match='witness changed'):
        structure_context(store, snapshot, task)
