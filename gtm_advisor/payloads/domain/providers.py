"""The only way out to external services: vendor choice, reuse, prices and the spending cap.

The bundled connector is a mock. A real connector replaces it by offering the same
`list_tools` and `call_tool` functions.
"""
import mn_mock_connector_skill as mock_connector

from .state import digest

DAY = 86400


class BudgetReached(RuntimeError):
    """The next call could pass the monthly cap."""


class Providers:
    def __init__(self, state, *, monthly_budget_usd, reuse_days=30, seed=0, connector=mock_connector):
        self.state = state
        self.budget = float(monthly_budget_usd)
        self.reuse_seconds = float(reuse_days) * DAY
        self.seed = int(seed)
        self.connector = connector
        self.tools = connector.list_tools()

    def offers(self, capability):
        """Tools for one capability, cheapest first."""
        found = [tool for tool in self.tools if tool["capability"] == capability]
        if not found:
            raise ValueError(f"No provider offers {capability}")
        return sorted(found, key=lambda tool: tool["price"]["usd"])

    def price(self, capability):
        return self.offers(capability)[0]["price"]["usd"]

    def choices(self, capability, name):
        """The values that a tool input accepts."""
        schema = self.offers(capability)[0]["input"]["properties"][name]
        return list(schema.get("items", schema)["enum"])

    def call(self, tool, arguments, *, most_results=1):
        """Return the saved answer, or ask the vendor if its price fits in the budget."""
        key = digest({"tool": tool["id"], "arguments": arguments, "seed": self.seed})
        saved = self.state.saved_answer(key, self.reuse_seconds)
        if saved:
            return saved
        price = tool["price"]
        worst = 0 if price["charged_on"] == "never" else price["usd"]
        if price["charged_on"] == "result":
            worst *= arguments.get("limit", most_results)
        if worst and self.state.spent_this_month() + worst > self.budget:
            raise BudgetReached(tool["id"])
        try:
            answer = self.connector.call_tool(tool["id"], arguments, seed=self.seed)
        except OSError:
            answer = {"tool": tool["id"], "provider": tool["provider"], "status": "error", "data": None, "cost_usd": 0.0}
        self.state.save_answer(key, tool["id"], answer)
        return answer

    def first(self, capability, arguments, **options):
        """Ask each vendor in turn, cheapest first, until one has data."""
        for tool in self.offers(capability):
            answer = self.call(tool, arguments, **options)
            if answer["status"] == "ok":
                return answer["data"]
        return None

    def act(self, capability, arguments):
        """Perform an external action. It is never repeated or reused here."""
        tool = self.offers(capability)[0]
        return self.connector.call_tool(tool["id"], arguments, seed=self.seed)
