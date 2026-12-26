"""WIT exports for gtm_advisor."""
from domain.policy import check_plan, render_email, score_account
from policy_wire import invoke
from wit_world import exports


class GtmPolicy(exports.GtmPolicy):
    def check_plan(self, arguments_json):
        return invoke(check_plan, arguments_json)

    def score_account(self, arguments_json):
        return invoke(score_account, arguments_json)

    def render_email(self, arguments_json):
        return invoke(render_email, arguments_json)
