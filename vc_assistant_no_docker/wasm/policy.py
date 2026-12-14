"""WIT export for vc_assistant."""
import json
from wit_world import exports
from wit_world.imports import scoring_framework
from policy_wire import invoke
from domain.packet_queue import build_queue
from domain.valuation.berkus import score_inputs as berkus_inputs
from domain.valuation.scorecard import score_inputs as scorecard_inputs
from domain.valuation.risk_factor import score_inputs as risk_factor_inputs
from domain.valuation.venture_capital import score_inputs as venture_capital_inputs
from domain.valuation.first_chicago import score_inputs as first_chicago_inputs
from domain.valuation.comparables import score_inputs as comparables_inputs
from domain.valuation.cost_to_duplicate import score_inputs as cost_to_duplicate_inputs


class CompanyPackets(exports.CompanyPackets):
    def build_queue(self, arguments_json):
        return invoke(build_queue, arguments_json)

def cost_inputs(facts):
    status = scoring_framework.evidence_status(json.dumps(facts["ip_asset_facts"]["score"]), None)
    return cost_to_duplicate_inputs(facts, status)


class Valuation(exports.Valuation):
    def berkus(self, arguments_json):
        return invoke(berkus_inputs, arguments_json)

    def scorecard(self, arguments_json):
        return invoke(scorecard_inputs, arguments_json)

    def risk_factor(self, arguments_json):
        return invoke(risk_factor_inputs, arguments_json)

    def venture_capital(self, arguments_json):
        return invoke(venture_capital_inputs, arguments_json)

    def first_chicago(self, arguments_json):
        return invoke(first_chicago_inputs, arguments_json)

    def comparables(self, arguments_json):
        return invoke(comparables_inputs, arguments_json)

    def cost_to_duplicate(self, arguments_json):
        return invoke(cost_inputs, arguments_json)
