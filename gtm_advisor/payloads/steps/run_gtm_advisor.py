"""Logical service boundary; domain work belongs to the specialist."""
from mn_sdk.blueprint.steps import InputSpec, OutputSpec, StepSpec, agent, flow_output, run_input

INPUTS = [
    "request", "company_name", "product_brief", "website_url", "sender_name", "sender_email", "mailing_address",
    "leads_file", "example_customers", "competitors", "monthly_budget_usd", "review_plan_first", "sync_crm", "output_folder",
]
STEP = StepSpec(
    input=InputSpec(fields={name: run_input(name) for name in INPUTS}),
    flow=agent("gtm_operator"),
    output=OutputSpec(fields={"status": flow_output()}),
)
