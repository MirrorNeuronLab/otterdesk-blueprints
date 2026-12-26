"""Publish the cycle status, the tables and the report."""
from mn_sdk.blueprint.motifs import run_status_service
from mn_sdk.common.committed_artifacts import CommittedJsonStore
from mn_sdk.common.files import atomic_write_json, atomic_write_text

from .exports import accounts_csv, contacts_csv
from .reporting import document, view
from .runtime_services import runtime_context_for_step
from .state import State


def publish_results(runtime, status):
    from mn_sdk.web_ui import static_run_report_handle
    from mn_web_report_skill import render_report_html

    state = State(runtime["job_data_dir"])
    data = view(state)
    tables = {"accounts.csv": accounts_csv(data["accounts"]), "contacts.csv": contacts_csv(data["contacts"], state.suppressed)}
    report = document(status, data)
    page = render_report_html(report)
    for root in dict.fromkeys([runtime["run_dir"], runtime["output_folder"]]):
        store = CommittedJsonStore(root)
        for name, text in tables.items():
            atomic_write_text(store.path(name), text, create_parents=True, mode=0o600)
        atomic_write_text(store.path("web/index.html"), page, create_parents=True, mode=0o644)
        handle = static_run_report_handle(store.run_dir, "web/index.html", title=report["title"])
        atomic_write_json(store.path("web_ui.json"), handle, mode=0o644)


def run_service(context=None, **options):
    from .cycle import cycle

    def needs_review(error):
        return {"status": "needs_review", "error_type": type(error).__name__,
                "message": "The cycle could not finish. Check the setup and the local model."}

    return run_status_service(
        context, source_file=__file__, prepare=runtime_context_for_step, cycle=cycle,
        on_cycle_error=needs_review, project=publish_results, minimum_interval=15,
        retry_initial_seconds=30, retry_max_seconds=900,
        projection_warning="GTM status saved. The report and tables could not be updated.",
    )
