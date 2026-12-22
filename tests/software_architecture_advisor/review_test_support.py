"""Run one admitted review through the stock SDK block worker."""
import os
from pathlib import Path
from unittest.mock import patch


def review_task(ctx, reference, node, model):
    from domain.catalog_store import CatalogStore
    from domain.review_admission import reconcile, review_path
    from mn_sdk.blueprints import blueprint_definition, read_blueprint
    from mn_sdk.integrations.block_worker import run
    from mn_sdk.step_runtime import StepContext

    store = CatalogStore(ctx['run_dir'])
    # Core never repeats a finished step, so a second call only reconciles.
    if not store.path(review_path(node['id'])).exists():
        source = Path(__file__).resolve().parents[2]/'software_architecture_advisor'
        definition = blueprint_definition(read_blueprint(source))
        parameters = definition['agents']['registry']['architecture_packet_reviewer']['with']
        run_id = os.environ['MN_WORKFLOW_RUN_ID']
        with patch.dict(os.environ, {'MN_RUN_DIR': str(store.root), 'MN_SDK_COMPONENTS_JSON': '["blueprint-blocks"]'}):
            run(StepContext(step_id=node['id'], run_id=run_id, job_id='test',
                agent_id='architecture_packet_reviewer', idempotency_key=run_id+'/'+node['id'],
                environment=dict(os.environ), config=ctx['config'],
                message={'_mn_step': {'step_input': {k: v for k, v in node.items() if k != 'id'}}}),
                resources={'llm': model}, **parameters)
    reconcile(store)
