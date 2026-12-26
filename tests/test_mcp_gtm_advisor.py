"""MCP contract and behavior for gtm_advisor."""
from mcp_contract_support import BlueprintMcpHarness


def test_gtm_advisor_shared_mcp(tmp_path):
    harness = BlueprintMcpHarness("gtm_advisor", tmp_path)
    harness.assert_shared_contract()


def test_gtm_advisor_run_controls(tmp_path):
    harness = BlueprintMcpHarness("gtm_advisor", tmp_path)
    harness.assert_lifecycle()
