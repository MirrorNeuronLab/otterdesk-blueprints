"""Exercise the uploaded worker with a different same-version SDK on its host."""

from pathlib import Path

from mn_sdk.blueprints import compile_blueprint, read_blueprint
from mn_sdk.submission_preparation import normalize_host_local_uploads

PACKAGE = Path(__file__).resolve().parents[1] / 'software_verifier_suite'


def test_all_phases_start_at_the_uploaded_root_with_live_supervision():
    manifest = compile_blueprint(read_blueprint(PACKAGE)).manifest
    normalize_host_local_uploads(manifest)
    workers = [node['config'] for node in manifest['agents']['nodes']
               if node.get('agent_type') == 'executor']
    assert len(manifest['workflow']['steps']) == 8
    assert len(workers) == 8 + sum(len(c['templates']) for c in manifest['workflow']['child_workflows'].values())
    assert manifest['workflow']['execution']['supervision'] == 'activity'
    native = [worker for worker in workers if worker['runner_module'] == 'MirrorNeuron.Runner.Wasmtime']
    assert len(native) == len(workers)
    assert all(worker['beacon_enabled'] and worker['agent_beacon_required'] for worker in workers)
    operations = {worker['wasm_config']['operation'] for worker in native}
    assert {'admit', 'coordinate', 'plan-round', 'review-rules', 'publish-suite',
            'open-inquiries', 'plan-inquiries', 'connect-conclusions'} <= operations
    assert all('command' not in worker for worker in native)
    assert all(worker.get('wasm_capabilities') for worker in native if worker['wasm_config']['operation'] != 'admit')


def test_changed_submitted_wasm_is_rejected_before_capture(tmp_path):
    from test_sdk_package_contracts import native_manifest
    from wit_workflow_fixture import invoke_phase
    import pytest

    bundle = tmp_path / 'bundle'
    manifest = native_manifest(PACKAGE, bundle)
    capture = next(n['config'] for n in manifest['agents']['nodes'] if n.get('config',{}).get('wasm_config',{}).get('operation')=='coordinator-capture')
    component = bundle / 'payloads' / capture['wasm_component']
    component.write_bytes(component.read_bytes() + b'tampered')
    with pytest.raises(ValueError,match='submission digest'):
        invoke_phase(capture,{}, {'MN_BUNDLE_ROOT':str(bundle/'payloads'),'MN_RUN_DIR':str(tmp_path/'run'),'MN_RUN_ID':'capture-test'})
    assert not (tmp_path/'run'/'capture.json').exists()
