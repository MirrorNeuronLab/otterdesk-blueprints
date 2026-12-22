"""Run the suite's Git helpers the way a user does, on real temporary repositories."""
from hashlib import sha256
import json
from pathlib import Path
import subprocess
import sys

import pytest

SUITE = Path(__file__).resolve().parents[1] / 'software_verifier_suite'
PREPARE = SUITE / 'scripts/prepare_comparison.py'
RECORD = SUITE / 'scripts/record_evidence.py'
PYTEST = [sys.executable, '-m', 'pytest', '-q', '-p', 'no:cacheprovider', '--junitxml', '{junit}']


def git(repo, *arguments):
    done = subprocess.run(['git', '-C', str(repo), '-c', 'user.name=Test', '-c', 'user.email=test@example.invalid',
                           '-c', 'commit.gpgsign=false', *arguments], check=True, capture_output=True, text=True)
    return done.stdout.strip()


def commit(repo, files, message):
    for name, text in files.items():
        path = repo / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text)
    git(repo, 'add', '-A')
    git(repo, 'commit', '-q', '-m', message)
    return git(repo, 'rev-parse', 'HEAD')


@pytest.fixture
def repository(tmp_path):
    repo = tmp_path / 'repo'
    repo.mkdir()
    git(repo, 'init', '-q')
    base = commit(repo, {'SPEC.md': 'Names are required.\n', 'src/app.py': 'def name(v):\n    return v or "none"\n',
                         'credentials.py': 'SECRET = 1\n'}, 'base')
    head = commit(repo, {'src/app.py': 'def name(v):\n    return v\n', 'src/extra.py': 'X = 1\n'}, 'head')
    return repo, base, head


def run(script, *arguments):
    # The helper promises standard-library use, so isolate it from this environment's packages.
    return subprocess.run([sys.executable, '-B', '-S', str(script), *map(str, arguments)], capture_output=True, text=True)


def test_prepared_comparison_pins_both_revisions(repository, tmp_path):
    repo, base, head = repository
    output = tmp_path / 'review'
    done = run(PREPARE, '--repo', repo, '--base', base, '--head', head, '--output', output)
    assert done.returncode == 0, done.stderr
    descriptor = json.loads((output / 'code-verifier-comparison.json').read_text())
    assert [descriptor[side]['commit'] for side in ('base', 'head')] == [base, head]
    assert (output / 'base/src/app.py').read_text().endswith('"none"\n')
    assert (output / 'head/src/extra.py').is_file()
    assert not list(output.rglob('credentials.py')) and descriptor['head']['omitted'] == 1
    pairs = [[path, sha256((output / 'head' / path).read_bytes()).hexdigest()]
             for path in ('SPEC.md', 'src/app.py', 'src/extra.py')]
    assert descriptor['head']['sha256'] == sha256(json.dumps(pairs, separators=(',', ':')).encode()).hexdigest()


def test_prepared_comparison_refuses_an_existing_folder_or_a_stale_ci_result(repository, tmp_path):
    repo, base, head = repository
    (tmp_path / 'used').mkdir()
    done = run(PREPARE, '--repo', repo, '--base', base, '--output', tmp_path / 'used')
    assert done.returncode == 1 and 'new output folder' in done.stderr
    (tmp_path / 'junit.xml').write_text('<testsuite><testcase classname="t" name="n"/></testsuite>')
    (tmp_path / 'map.json').write_text('{"name-rule": ["t::n"]}')
    options = ('--junit', tmp_path / 'junit.xml', '--rule-map', tmp_path / 'map.json', '--ci-commit')
    done = run(PREPARE, '--repo', repo, '--base', base, '--output', tmp_path / 'stale', *options, base)
    assert done.returncode == 1 and 'exact proposed Git commit' in done.stderr
    done = run(PREPARE, '--repo', repo, '--base', base, '--output', tmp_path / 'fresh', *options, head)
    assert done.returncode == 0, done.stderr
    ci = json.loads((tmp_path / 'fresh/code-verifier-comparison.json').read_text())['ci']
    assert ci['checks'] == [{'rule_id': 'name-rule', 'test': 't::n', 'status': 'passed'}]


APP = 'def add(queue, item):\n    if item not in queue:\n        queue.append(item)\n    return len(queue)\n'
TESTS = """from app import add


def test_new_item():
    assert add([], "a") == 1


def test_retry():
    queue = ["a"]
    assert add(queue, "a") == 1


def test_known_defect():
    assert add([], "a") == 2
"""


def recorded(tmp_path, suites, *, head_tests=TESTS):
    repo = tmp_path / 'repo'
    repo.mkdir()
    git(repo, 'init', '-q')
    config = {'target': 'test-host', 'suites': suites}
    base = commit(repo, {'app.py': APP, 'test_app.py': TESTS, 'verifier.json': json.dumps(config)}, 'base')
    head = commit(repo, {'app.py': APP.replace('    if item not in queue:\n    ', ''), 'test_app.py': head_tests}, 'head')
    status = git(repo, 'status', '--porcelain'), git(repo, 'worktree', 'list')
    done = run(RECORD, '--repo', repo, '--base', base, '--head', head, '--output', tmp_path / 'review')
    assert (git(repo, 'status', '--porcelain'), git(repo, 'worktree', 'list')) == status
    return done, tmp_path / 'review'


def test_recorded_tests_name_the_new_regression_and_keep_the_old_defect_apart(tmp_path):
    from block_workflow_fixture import run_sample
    done, folder = recorded(tmp_path, [{'id': 'unit', 'command': PYTEST, 'requirement': 'The unit tests pass.'}],
                            head_tests=TESTS + '\n\ndef test_added():\n    assert add([], "b") == 1\n')
    assert done.returncode == 0, done.stderr
    scope = json.loads((folder / 'verification-scope.json').read_text())
    assert [(c['id'], len(c['cases'])) for c in scope['checks']] == [('unit', 3), ('unit-new', 1)]
    values = {'input_folder': str(folder)}
    outcome = run_sample('functional_verifier', inputs=values, config={'inputs': {'payload': values}}, runs_root=tmp_path)
    report = outcome['final_artifact']
    found = {f['case']: f for f in report['findings'] if 'case' in f}
    retry, old = found['test_app::test_retry'], found['test_app::test_known_defect']
    assert report['verdict'] == 'FAIL'
    assert (retry['change'], old['change']) == ('New regression', 'Existing defect')
    assert (retry['evidence']['path'], retry['evidence']['line']) == ('test_app.py', 10)
    assert {c['id']: c['status'] for c in report['checks']}['unit-new'] == 'passed'
    assert next(c for c in report['change_results'] if c['check_id'] == 'unit')['classification'] == 'New regression'
    page = (tmp_path / outcome['run_id'] / 'web/index.html').read_text()
    assert 'New regression. test_app::test_retry failed in 1 of 1 recorded runs.' in page and 'test_app.py:10' in page


def test_a_recorder_failure_explains_itself_and_records_nothing_misleading(tmp_path):
    crash = [sys.executable, '-c', 'import sys; print("no module named x"); sys.exit(3)', '{junit}']
    done, folder = recorded(tmp_path, [{'id': 'unit', 'command': crash}])
    assert done.returncode == 1 and 'exited with 3' in done.stderr and 'no module named x' in done.stderr
    assert not (folder / 'verification-scope.json').exists()


def test_a_crash_after_passing_tests_and_a_slow_command_are_not_passes(tmp_path):
    script = ("import pathlib, sys; pathlib.Path(sys.argv[1]).write_text("
              "'<testsuite><testcase classname=\"t\" name=\"ok\"/></testsuite>'); sys.exit(2)")
    done, folder = recorded(tmp_path, [{'id': 'unit', 'command': [sys.executable, '-c', script, '{junit}']}])
    assert done.returncode == 0, done.stderr
    check, = json.loads((folder / 'verification-scope.json').read_text())['checks']
    record = json.loads((folder / 'evidence' / f"{check['receipt_sha256']}.json").read_text())
    assert record['cases'] == {'t::ok': ['passed'], '(the test command finished cleanly)': ['failed']}
    (tmp_path / 'slow').mkdir()
    slow = {'id': 'unit', 'timeout_seconds': 1, 'command': [sys.executable, '-c', 'import time; time.sleep(30)', '{junit}']}
    done, _ = recorded(tmp_path / 'slow', [slow])
    assert done.returncode == 1 and 'more than 1 seconds' in done.stderr
